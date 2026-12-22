use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_void};

use crate::snapshot::{GpuClient, Transfer};

type Object = u32;
type Reference = *const c_void;

const UTF8: u32 = 0x0800_0100;
const SIGNED_64_BIT: isize = 4;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> Reference;
    fn IOServiceGetMatchingServices(port: u32, matching: Reference, iterator: *mut Object) -> i32;
    fn IOIteratorNext(iterator: Object) -> Object;
    fn IOObjectRelease(object: Object) -> i32;
    fn IORegistryEntryFromPath(port: u32, path: *const c_char) -> Object;
    fn IORegistryEntryGetChildIterator(
        entry: Object,
        plane: *const c_char,
        iterator: *mut Object,
    ) -> i32;
    fn IORegistryEntryGetParentEntry(
        entry: Object,
        plane: *const c_char,
        parent: *mut Object,
    ) -> i32;
    fn IORegistryEntryGetRegistryEntryID(entry: Object, id: *mut u64) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: Object,
        key: Reference,
        allocator: Reference,
        options: u32,
    ) -> Reference;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: Reference,
        text: *const c_char,
        encoding: u32,
    ) -> Reference;
    fn CFStringGetCString(text: Reference, buffer: *mut c_char, size: isize, encoding: u32)
    -> bool;
    fn CFGetTypeID(value: Reference) -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFArrayGetCount(array: Reference) -> isize;
    fn CFArrayGetValueAtIndex(array: Reference, index: isize) -> Reference;
    fn CFDictionaryGetValue(dictionary: Reference, key: Reference) -> Reference;
    fn CFNumberGetValue(number: Reference, kind: isize, value: *mut c_void) -> bool;
    fn CFDataGetBytePtr(data: Reference) -> *const u8;
    fn CFDataGetLength(data: Reference) -> isize;
    fn CFRelease(reference: Reference);
}

struct Entry(Object);

impl Drop for Entry {
    fn drop(&mut self) {
        // SAFETY: the object is owned by this value and released once.
        unsafe { IOObjectRelease(self.0) };
    }
}

impl Entry {
    fn all(class: &CStr) -> Vec<Self> {
        let mut iterator = 0;
        // SAFETY: the matching dictionary is consumed by the call.
        let result = unsafe {
            IOServiceGetMatchingServices(0, IOServiceMatching(class.as_ptr()), &mut iterator)
        };
        if result == 0 {
            Self::collect(iterator)
        } else {
            Vec::new()
        }
    }

    fn children(&self, plane: &CStr) -> Vec<Self> {
        let mut iterator = 0;
        // SAFETY: the entry is alive and the iterator is released by `collect`.
        let result =
            unsafe { IORegistryEntryGetChildIterator(self.0, plane.as_ptr(), &mut iterator) };
        if result == 0 {
            Self::collect(iterator)
        } else {
            Vec::new()
        }
    }

    fn parent(&self) -> Option<Self> {
        let mut parent = 0;
        // SAFETY: the entry is alive and the parent is owned by the new value.
        let result =
            unsafe { IORegistryEntryGetParentEntry(self.0, c"IOService".as_ptr(), &mut parent) };
        (result == 0).then_some(Self(parent))
    }

    fn collect(iterator: Object) -> Vec<Self> {
        let iterator = Self(iterator);
        // SAFETY: the iterator is alive and each object is owned by the new value.
        std::iter::from_fn(|| {
            let next = unsafe { IOIteratorNext(iterator.0) };
            (next != 0).then_some(Self(next))
        })
        .collect()
    }

    fn id(&self) -> Option<u64> {
        let mut id = 0;
        // SAFETY: the entry is alive.
        let result = unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) };
        (result == 0).then_some(id)
    }

    fn property(&self, key: &Key) -> Option<Owned> {
        // SAFETY: the entry and key are alive and the created value is released once.
        Owned::new(unsafe { IORegistryEntryCreateCFProperty(self.0, key.0.0, std::ptr::null(), 0) })
    }
}

struct Key(Owned);

impl Key {
    fn new(name: &str) -> Option<Self> {
        let name = CString::new(name).ok()?;
        // SAFETY: the name is a valid C string and the created string is released once.
        Owned::new(unsafe { CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), UTF8) })
            .map(Self)
    }
}

#[derive(Clone, Copy)]
struct Value<'a> {
    reference: Reference,
    owner: std::marker::PhantomData<&'a Owned>,
}

impl<'a> Value<'a> {
    fn new(reference: Reference) -> Option<Self> {
        (!reference.is_null()).then_some(Self {
            reference,
            owner: std::marker::PhantomData,
        })
    }

    fn is(self, kind: unsafe extern "C" fn() -> usize) -> Option<Reference> {
        // SAFETY: the reference is alive while its owner is borrowed.
        unsafe { CFGetTypeID(self.reference) == kind() }.then_some(self.reference)
    }

    fn get(self, key: &Key) -> Option<Value<'a>> {
        let dictionary = self.is(CFDictionaryGetTypeID)?;
        // SAFETY: the value is a dictionary and the key is alive.
        Self::new(unsafe { CFDictionaryGetValue(dictionary, key.0.0) })
    }

    fn items(self) -> Option<impl Iterator<Item = Value<'a>>> {
        let array = self.is(CFArrayGetTypeID)?;
        // SAFETY: the value is an array and every index is below its count.
        let count = unsafe { CFArrayGetCount(array) };
        Some(
            (0..count).filter_map(move |index| {
                Value::new(unsafe { CFArrayGetValueAtIndex(array, index) })
            }),
        )
    }

    fn number(self) -> Option<u64> {
        let number = self.is(CFNumberGetTypeID)?;
        let mut value = 0i64;
        // SAFETY: the value is a number and the target holds 64 bits.
        unsafe { CFNumberGetValue(number, SIGNED_64_BIT, (&raw mut value).cast()) }
            .then_some(value as u64)
    }

    fn text(self) -> Option<String> {
        let text = self.is(CFStringGetTypeID)?;
        let mut buffer = [0u8; 256];
        // SAFETY: the value is a string and the buffer holds the given size.
        let copied = unsafe {
            CFStringGetCString(
                text,
                buffer.as_mut_ptr().cast(),
                buffer.len() as isize,
                UTF8,
            )
        };
        let text = CStr::from_bytes_until_nul(&buffer).ok()?;
        copied.then(|| text.to_string_lossy().into_owned())
    }

    fn first_byte(self) -> Option<u8> {
        let data = self.is(CFDataGetTypeID)?;
        // SAFETY: the value is data and a byte is read only when there is one.
        unsafe { (CFDataGetLength(data) > 0).then(|| *CFDataGetBytePtr(data)) }
    }
}

struct Owned(Reference);

impl Owned {
    fn new(reference: Reference) -> Option<Self> {
        (!reference.is_null()).then_some(Self(reference))
    }

    fn value(&self) -> Value<'_> {
        Value {
            reference: self.0,
            owner: std::marker::PhantomData,
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the reference is not null and is released once.
        unsafe { CFRelease(self.0) };
    }
}

pub fn gpu_clients() -> Option<BTreeMap<u64, GpuClient>> {
    let queues = Key::new("AppUsage")?;
    let busy = Key::new("accumulatedGPUTime")?;
    let creator = Key::new("IOUserClientCreator")?;
    let read = |client: Entry| {
        let busy_ns = client
            .property(&queues)?
            .value()
            .items()?
            .filter_map(|queue| queue.get(&busy)?.number())
            .sum();
        if busy_ns == 0 {
            return None;
        }
        let creator = client.property(&creator)?.value().text()?;
        let pid = creator
            .strip_prefix("pid ")?
            .split(',')
            .next()?
            .parse()
            .ok()?;
        Some((client.id()?, GpuClient { pid, busy_ns }))
    };
    let clients = Entry::all(c"IOAccelerator")
        .iter()
        .flat_map(|accelerator| accelerator.children(c"IOService"))
        .filter_map(read)
        .collect();
    Some(clients)
}

pub fn gpu_percent() -> Option<u32> {
    let accelerators = Entry::all(c"IOAccelerator");
    let statistics = accelerators
        .first()?
        .property(&Key::new("PerformanceStatistics")?)?;
    let percent = statistics
        .value()
        .get(&Key::new("Device Utilization %")?)?
        .number()?;
    percent.try_into().ok()
}

pub fn input_idle_seconds() -> Option<u64> {
    let idle = Entry::all(c"IOHIDSystem")
        .first()?
        .property(&Key::new("HIDIdleTime")?)?;
    Some(idle.value().number()? / 1_000_000_000)
}

pub fn system_energy_nj() -> Option<u64> {
    let telemetry = Entry::all(c"AppleSmartBattery")
        .first()?
        .property(&Key::new("PowerTelemetryData")?)?;
    telemetry
        .value()
        .get(&Key::new("AccumulatedSystemLoad")?)?
        .number()?
        .checked_mul(1_000_000)
        .filter(|total| *total > 0)
}

pub fn disks() -> Option<BTreeMap<u64, Transfer>> {
    let statistics = Key::new("Statistics")?;
    let read = Key::new("Bytes (Read)")?;
    let written = Key::new("Bytes (Write)")?;
    let transfer = |driver: &Entry| {
        let statistics = driver.property(&statistics)?;
        let transfer = Transfer {
            received: statistics.value().get(&read)?.number()?,
            sent: statistics.value().get(&written)?.number()?,
        };
        Some((driver.id()?, transfer))
    };
    let disks = Entry::all(c"IOBlockStorageDriver")
        .iter()
        .filter(|driver| !is_disk_image(driver).unwrap_or(false))
        .filter_map(transfer)
        .collect();
    Some(disks)
}

fn is_disk_image(driver: &Entry) -> Option<bool> {
    let protocol = driver
        .parent()?
        .property(&Key::new("Protocol Characteristics")?)?;
    let interconnect = protocol
        .value()
        .get(&Key::new("Physical Interconnect")?)?
        .text()?;
    Some(interconnect == "Virtual Interface")
}

pub fn performance_cpus() -> Option<Vec<bool>> {
    let (number, cluster) = (Key::new("logical-cpu-id")?, Key::new("cluster-type")?);
    // SAFETY: the path is a valid C string and the entry is owned by the new value.
    let entry = unsafe { IORegistryEntryFromPath(0, c"IODeviceTree:/cpus".as_ptr()) };
    if entry == 0 {
        return None;
    }
    let mut cpus: Vec<(u64, bool)> = Entry(entry)
        .children(c"IODeviceTree")
        .iter()
        .filter_map(|cpu| {
            let id = cpu.property(&number)?.value().number()?;
            let cluster = cpu.property(&cluster)?.value().first_byte()?;
            Some((id, cluster == b'P'))
        })
        .collect();
    cpus.sort_unstable();
    Some(
        cpus.into_iter()
            .map(|(_, performance)| performance)
            .collect(),
    )
}
