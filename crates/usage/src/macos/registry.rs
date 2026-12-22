use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_void};

use plist::Value;

use crate::snapshot::{GpuClient, Transfer};

type Object = u32;
type Reference = *const c_void;

const UTF8: u32 = 0x0800_0100;
const BINARY_FORMAT: isize = 200;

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
    fn CFPropertyListCreateData(
        allocator: Reference,
        list: Reference,
        format: isize,
        options: usize,
        error: *mut Reference,
    ) -> Reference;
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

    fn property(&self, key: &str) -> Option<Value> {
        let key = CString::new(key).ok()?;
        // SAFETY: every created reference is checked for null and released once.
        unsafe {
            let key = Owned::new(CFStringCreateWithCString(
                std::ptr::null(),
                key.as_ptr(),
                UTF8,
            ))?;
            let value = Owned::new(IORegistryEntryCreateCFProperty(
                self.0,
                key.0,
                std::ptr::null(),
                0,
            ))?;
            let data = Owned::new(CFPropertyListCreateData(
                std::ptr::null(),
                value.0,
                BINARY_FORMAT,
                0,
                std::ptr::null_mut(),
            ))?;
            let bytes = std::slice::from_raw_parts(
                CFDataGetBytePtr(data.0),
                CFDataGetLength(data.0) as usize,
            );
            Value::from_reader(std::io::Cursor::new(bytes)).ok()
        }
    }
}

struct Owned(Reference);

impl Owned {
    fn new(reference: Reference) -> Option<Self> {
        (!reference.is_null()).then_some(Self(reference))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the reference is not null and is released once.
        unsafe { CFRelease(self.0) };
    }
}

fn number(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value
        .as_unsigned_integer()
        .or_else(|| value.as_signed_integer().map(|signed| signed as u64))
}

pub fn gpu_clients() -> BTreeMap<u64, GpuClient> {
    Entry::all(c"IOAccelerator")
        .iter()
        .flat_map(|accelerator| accelerator.children(c"IOService"))
        .filter_map(|client| {
            let usage = client.property("AppUsage")?;
            let busy_ns = usage
                .as_array()?
                .iter()
                .filter_map(|queue| number(queue.as_dictionary()?.get("accumulatedGPUTime")))
                .sum();
            if busy_ns == 0 {
                return None;
            }
            let creator = client.property("IOUserClientCreator")?;
            let pid = creator
                .as_string()?
                .strip_prefix("pid ")?
                .split(',')
                .next()?
                .parse()
                .ok()?;
            Some((client.id()?, GpuClient { pid, busy_ns }))
        })
        .collect()
}

pub fn gpu_percent() -> Option<u32> {
    let statistics = Entry::all(c"IOAccelerator")
        .first()?
        .property("PerformanceStatistics")?;
    number(statistics.as_dictionary()?.get("Device Utilization %"))?
        .try_into()
        .ok()
}

pub fn input_idle_seconds() -> Option<u64> {
    let idle = Entry::all(c"IOHIDSystem")
        .first()?
        .property("HIDIdleTime")?;
    Some(number(Some(&idle))? / 1_000_000_000)
}

pub fn system_energy_nj() -> Option<u64> {
    let telemetry = Entry::all(c"AppleSmartBattery")
        .first()?
        .property("PowerTelemetryData")?;
    let millijoules = number(telemetry.as_dictionary()?.get("AccumulatedSystemLoad"))?;
    millijoules
        .checked_mul(1_000_000)
        .filter(|total| *total > 0)
}

pub fn disks() -> BTreeMap<u64, Transfer> {
    Entry::all(c"IOBlockStorageDriver")
        .iter()
        .filter(|driver| !is_disk_image(driver))
        .filter_map(|driver| {
            let statistics = driver.property("Statistics")?;
            let statistics = statistics.as_dictionary()?;
            let transfer = Transfer {
                received: number(statistics.get("Bytes (Read)"))?,
                sent: number(statistics.get("Bytes (Write)"))?,
            };
            Some((driver.id()?, transfer))
        })
        .collect()
}

fn is_disk_image(driver: &Entry) -> bool {
    driver
        .parent()
        .and_then(|device| device.property("Protocol Characteristics"))
        .and_then(|protocol| {
            let interconnect = protocol.as_dictionary()?.get("Physical Interconnect")?;
            Some(interconnect.as_string()? == "Virtual Interface")
        })
        .unwrap_or(false)
}

pub fn performance_cpus() -> Vec<bool> {
    // SAFETY: the path is a valid C string and the entry is owned by the new value.
    let entry = unsafe { IORegistryEntryFromPath(0, c"IODeviceTree:/cpus".as_ptr()) };
    if entry == 0 {
        return Vec::new();
    }
    let mut cpus: Vec<(u64, bool)> = Entry(entry)
        .children(c"IODeviceTree")
        .iter()
        .filter_map(|cpu| {
            let id = number(Some(&cpu.property("logical-cpu-id")?))?;
            let cluster = cpu.property("cluster-type")?;
            Some((id, cluster.as_data()?.first() == Some(&b'P')))
        })
        .collect();
    cpus.sort_unstable();
    cpus.into_iter()
        .map(|(_, performance)| performance)
        .collect()
}
