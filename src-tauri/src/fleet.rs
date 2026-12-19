use std::io::ErrorKind;
use std::sync::{Arc, Mutex, MutexGuard};

use device::{Remote, Request, State};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const THIS_MAC: &str = "";
const VERSION: &str = env!("CARGO_PKG_VERSION");

static REMOTES: Mutex<Vec<Arc<Remote>>> = Mutex::new(Vec::new());
static ELSEWHERE: Mutex<Vec<Attention>> = Mutex::new(Vec::new());

#[derive(Deserialize)]
struct Declared {
    devices: Vec<String>,
}

#[derive(Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    state: &'static str,
    session: u64,
    problem: Option<String>,
}

#[derive(Clone)]
pub struct Attention {
    pub urgent: bool,
    pub title: String,
}

pub fn devices() -> Vec<Device> {
    let this = Device {
        id: THIS_MAC.into(),
        name: device::system_info::hostname().unwrap_or_else(|| "This Mac".into()),
        state: "connected",
        session: 1,
        problem: None,
    };
    let others = remotes().into_iter().map(|remote| {
        let (state, problem) = match remote.state() {
            State::Connecting => ("connecting", None),
            State::Connected => ("connected", None),
            State::Offline(problem) => ("offline", Some(problem)),
        };
        Device {
            id: remote.host().into(),
            name: remote.host().into(),
            state,
            session: remote.sessions(),
            problem,
        }
    });
    std::iter::once(this).chain(others).collect()
}

pub fn is_this_mac(id: &str) -> bool {
    id == THIS_MAC
}

pub fn is_connected(id: &str) -> bool {
    devices()
        .iter()
        .any(|device| device.id == id && device.state == "connected")
}

pub fn ask(id: &str, request: Request, progress: &dyn Fn(String)) -> Result<Value, String> {
    if is_this_mac(id) {
        return device::answer(request, Some(VERSION), progress);
    }
    remotes()
        .into_iter()
        .find(|remote| remote.host() == id)
        .ok_or_else(|| format!("{id} is not a declared device"))?
        .ask(&request, progress)
}

pub fn attention_here() -> Vec<Attention> {
    attention_of(THIS_MAC)
}

pub fn last_attention_elsewhere() -> Vec<Attention> {
    lock(&ELSEWHERE).clone()
}

pub fn attention_elsewhere() -> Vec<Attention> {
    let remotes = remotes();
    let items: Vec<Attention> = std::thread::scope(|scope| {
        let askers: Vec<_> = remotes
            .iter()
            .map(|remote| scope.spawn(|| attention_of(remote.host())))
            .collect();
        askers
            .into_iter()
            .flat_map(|asker| asker.join().unwrap_or_default())
            .collect()
    });
    lock(&ELSEWHERE).clone_from(&items);
    items
}

fn attention_of(id: &str) -> Vec<Attention> {
    let Ok(Value::Array(items)) = ask(id, Request::ActionItems, &|_| {}) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| {
            let title = item["title"].as_str().unwrap_or_default();
            Attention {
                urgent: item["urgent"] == true,
                title: if is_this_mac(id) {
                    title.to_string()
                } else {
                    format!("{id}: {title}")
                },
            }
        })
        .collect()
}

fn remotes() -> Vec<Arc<Remote>> {
    let mut known = lock(&REMOTES);
    let declared = match std::fs::read(wsctl_core::paths::config("devices.json")) {
        Ok(raw) => serde_json::from_slice(&raw).ok(),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(Declared {
            devices: Vec::new(),
        }),
        Err(_) => None,
    };
    let Some(declared) = declared else {
        return known.clone();
    };
    known.retain(|remote| declared.devices.iter().any(|host| host == remote.host()));
    for host in declared.devices {
        if !known.iter().any(|remote| remote.host() == host) {
            known.push(Arc::new(Remote::new(host)));
        }
    }
    known.clone()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
