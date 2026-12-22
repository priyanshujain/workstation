use std::collections::BTreeMap;
use std::ffi::{CStr, c_int, c_void};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use block2::{Block, RcBlock};

use crate::snapshot::{Socket, Transfer};

type Reference = *const c_void;
type Create = unsafe extern "C" fn(
    Reference,
    *mut c_void,
    &Block<dyn Fn(*mut c_void, *mut c_void)>,
) -> *mut c_void;
type AddAll = unsafe extern "C" fn(*mut c_void) -> c_int;
type Query = unsafe extern "C" fn(*mut c_void, &Block<dyn Fn()>);
type Describe = unsafe extern "C" fn(*mut c_void, &Block<dyn Fn(Reference)>);

const FRAMEWORK: &CStr =
    c"/System/Library/PrivateFrameworks/NetworkStatistics.framework/NetworkStatistics";
const SIGNED_64_BIT: isize = 4;
const LONGEST_ANSWER: Duration = Duration::from_secs(5);

unsafe extern "C" {
    fn dispatch_queue_create(label: *const i8, attributes: Reference) -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryGetValue(dictionary: Reference, key: Reference) -> Reference;
    fn CFNumberGetValue(number: Reference, kind: isize, value: *mut c_void) -> bool;
    fn CFHash(value: Reference) -> usize;
}

#[derive(Clone, Copy)]
struct Keys {
    pid: Reference,
    started: Reference,
    provider: Reference,
    received: [Reference; 3],
    sent: [Reference; 3],
}

pub fn sockets() -> Result<BTreeMap<u64, Socket>> {
    // SAFETY: the path is a valid C string and the framework stays loaded.
    let framework = unsafe { libc::dlopen(FRAMEWORK.as_ptr(), libc::RTLD_LAZY) };
    ensure!(
        !framework.is_null(),
        "this macOS version has no NetworkStatistics"
    );
    let find = |name: &CStr| symbol(framework, name);
    // SAFETY: a key is an exported CFString constant.
    let key = |name: &CStr| Ok::<_, anyhow::Error>(unsafe { *find(name)?.cast::<Reference>() });
    let keys = Keys {
        pid: key(c"kNStatSrcKeyPID")?,
        started: key(c"kNStatSrcKeyStartAbsoluteTime")?,
        provider: key(c"kNStatSrcKeyProvider")?,
        received: [
            key(c"kNStatSrcKeyRxWiFiBytes")?,
            key(c"kNStatSrcKeyRxWiredBytes")?,
            key(c"kNStatSrcKeyRxCellularBytes")?,
        ],
        sent: [
            key(c"kNStatSrcKeyTxWiFiBytes")?,
            key(c"kNStatSrcKeyTxWiredBytes")?,
            key(c"kNStatSrcKeyTxCellularBytes")?,
        ],
    };
    // SAFETY: the signatures match the functions nettop calls in this framework.
    let (create, add_tcp, add_udp, count, describe_all, describe) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Create>(find(c"NStatManagerCreate")?),
            std::mem::transmute::<*mut c_void, AddAll>(find(c"NStatManagerAddAllTCP")?),
            std::mem::transmute::<*mut c_void, AddAll>(find(c"NStatManagerAddAllUDP")?),
            std::mem::transmute::<*mut c_void, Query>(find(c"NStatManagerQueryAllSources")?),
            std::mem::transmute::<*mut c_void, Query>(find(
                c"NStatManagerQueryAllSourcesDescriptions",
            )?),
            std::mem::transmute::<*mut c_void, Describe>(find(c"NStatSourceSetDescriptionBlock")?),
        )
    };

    let (found, described) = channel();
    let on_description = RcBlock::new(move |description: Reference| {
        let _ = found.send(keys.read(description));
    });
    let on_source = RcBlock::new(move |source: *mut c_void, _: *mut c_void| {
        // SAFETY: the framework passes a live source and copies the block.
        unsafe { describe(source, &on_description) };
    });
    let (finished, answers) = channel();
    let on_finish = RcBlock::new(move || {
        let _ = finished.send(());
    });
    // SAFETY: the manager and its queue live until the process exits, as do the copied blocks.
    unsafe {
        let queue = dispatch_queue_create(c"usage.network".as_ptr(), std::ptr::null());
        let manager = create(std::ptr::null(), queue, &on_source);
        ensure!(!manager.is_null(), "NetworkStatistics refused a manager");
        ensure!(
            add_tcp(manager) != 0 && add_udp(manager) != 0,
            "NetworkStatistics refused to list the sockets"
        );
        count(manager, &on_finish);
        wait(&answers)?;
        describe_all(manager, &on_finish);
        wait(&answers)?;
    }

    let mut sockets: BTreeMap<u64, Socket> = BTreeMap::new();
    for description in described.try_iter() {
        let (id, socket) = description.context("NetworkStatistics left out an expected value")?;
        let known = sockets.entry(id).or_insert(Socket {
            pid: socket.pid,
            ..Socket::default()
        });
        known.bytes.received += socket.bytes.received;
        known.bytes.sent += socket.bytes.sent;
    }
    ensure!(!sockets.is_empty(), "NetworkStatistics listed no sockets");
    Ok(sockets)
}

fn wait(answers: &Receiver<()>) -> Result<()> {
    answers
        .recv_timeout(LONGEST_ANSWER)
        .context("NetworkStatistics did not answer in time")
}

impl Keys {
    fn read(&self, description: Reference) -> Option<(u64, Socket)> {
        let total = |keys: &[Reference; 3]| -> Option<u64> {
            keys.iter().map(|key| number(description, *key)).sum()
        };
        let pid = number(description, self.pid)?;
        let mut id = DefaultHasher::new();
        // SAFETY: the dictionary is alive during the callback and the value is checked for null.
        let provider = unsafe {
            let provider = CFDictionaryGetValue(description, self.provider);
            (!provider.is_null()).then(|| CFHash(provider))?
        };
        (pid, provider, number(description, self.started)?).hash(&mut id);
        let bytes = Transfer {
            received: total(&self.received)?,
            sent: total(&self.sent)?,
        };
        Some((
            id.finish(),
            Socket {
                pid: pid.try_into().ok()?,
                bytes,
            },
        ))
    }
}

fn number(dictionary: Reference, key: Reference) -> Option<u64> {
    let mut value = 0i64;
    // SAFETY: the dictionary is alive during the callback and the value is checked for null.
    let read = unsafe {
        let number = CFDictionaryGetValue(dictionary, key);
        !number.is_null() && CFNumberGetValue(number, SIGNED_64_BIT, (&raw mut value).cast())
    };
    read.then_some(value as u64)
}

fn symbol(framework: *mut c_void, name: &CStr) -> Result<*mut c_void> {
    // SAFETY: the framework is loaded and `name` is a valid C string.
    let address = unsafe { libc::dlsym(framework, name.as_ptr()) };
    ensure!(
        !address.is_null(),
        "NetworkStatistics has no {}",
        name.to_string_lossy()
    );
    Ok(address)
}
