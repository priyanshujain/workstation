use std::collections::BTreeMap;
use std::ffi::{CStr, c_int, c_void};

use anyhow::{Context, Result, ensure};

use super::{registry, ticks_to_ns};
use crate::snapshot::{Counters, Machine, Transfer};

const CPU_LOAD: c_int = 2;
const VM_INFO64: c_int = 4;
const NS_PER_TICK: u64 = 10_000_000;
const IDLE: usize = 2;
const IFDATA_GENERAL: c_int = 1;
const NETLINK_GENERIC: c_int = 0;
const IFMIB_SYSTEM: c_int = 1;
const IFMIB_IFDATA: c_int = 2;
const ETHERNET: u8 = 6;
const VIRTUAL_PREFIXES: [&str; 7] = ["utun", "ipsec", "ppp", "bridge", "vmenet", "feth", "vnic"];

unsafe extern "C" {
    fn mach_host_self() -> u32;
    fn mach_absolute_time() -> u64;
    fn mach_continuous_time() -> u64;
    fn host_processor_info(
        host: u32,
        flavor: c_int,
        cpus: *mut u32,
        info: *mut *mut u32,
        count: *mut u32,
    ) -> c_int;
    fn host_statistics64(host: u32, flavor: c_int, info: *mut c_void, count: *mut u32) -> c_int;
}

pub struct Clock {
    pub wall_seconds: i64,
    pub awake_ns: u64,
    pub elapsed_ns: u64,
}

pub fn clock() -> Result<Clock> {
    // SAFETY: both calls only read a clock.
    let (awake, elapsed) = unsafe { (mach_absolute_time(), mach_continuous_time()) };
    Ok(Clock {
        wall_seconds: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64,
        awake_ns: ticks_to_ns(awake),
        elapsed_ns: ticks_to_ns(elapsed),
    })
}

pub fn boot_session() -> Result<String> {
    let mut text = [0u8; 64];
    let length = read_named(c"kern.bootsessionuuid", &mut text)?;
    Ok(CStr::from_bytes_until_nul(&text[..length])?
        .to_str()?
        .to_string())
}

pub fn machine(interfaces: BTreeMap<String, Transfer>) -> Result<Machine> {
    let performance = registry::performance_cpus().unwrap_or_default();
    let busy = busy_ns_by_cpu()?;
    let fast = |cpu: usize| performance.get(cpu).copied().unwrap_or(false);
    let performance_cores = (0..busy.len()).filter(|cpu| fast(*cpu)).count() as u32;
    let memory = memory()?;
    Ok(Machine {
        performance_cores,
        efficiency_cores: busy.len() as u32 - performance_cores,
        counters: Counters {
            cpu_ns: busy.iter().sum(),
            cpu_performance_ns: busy
                .iter()
                .enumerate()
                .filter(|(cpu, _)| fast(*cpu))
                .map(|(_, busy)| busy)
                .sum(),
            ..Counters::default()
        },
        energy_nj: registry::system_energy_nj(),
        gpu_percent: registry::gpu_percent(),
        memory_capacity: number(c"hw.memsize")?,
        memory_used: memory.used,
        memory_compressed: memory.compressed,
        memory_before_compression: memory.before_compression,
        swap_used: swap_used()?,
        disks: registry::disks().unwrap_or_default(),
        interfaces,
    })
}

fn busy_ns_by_cpu() -> Result<Vec<u64>> {
    let (mut cpus, mut info, mut count) = (0, std::ptr::null_mut(), 0);
    // SAFETY: the kernel returns `count` integers, four for each CPU, freed by process exit.
    let ticks = unsafe {
        let result =
            host_processor_info(mach_host_self(), CPU_LOAD, &mut cpus, &mut info, &mut count);
        ensure!(result == 0 && !info.is_null(), "cannot read the CPU load");
        std::slice::from_raw_parts(info, count as usize)
    };
    Ok(ticks
        .as_chunks::<4>()
        .0
        .iter()
        .map(|cpu| {
            let busy: u64 = cpu
                .iter()
                .enumerate()
                .filter(|(state, _)| *state != IDLE)
                .map(|(_, ticks)| u64::from(*ticks))
                .sum();
            busy * NS_PER_TICK
        })
        .collect())
}

struct Memory {
    used: u64,
    compressed: u64,
    before_compression: u64,
}

fn memory() -> Result<Memory> {
    // SAFETY: the structure is plain integers and `count` holds its size in words.
    let (statistics, page) = unsafe {
        let mut statistics: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = (size_of::<libc::vm_statistics64>() / size_of::<u32>()) as u32;
        let result = host_statistics64(
            mach_host_self(),
            VM_INFO64,
            (&raw mut statistics).cast(),
            &mut count,
        );
        ensure!(result == 0, "cannot read the memory statistics");
        (statistics, libc::sysconf(libc::_SC_PAGESIZE) as u64)
    };
    let app = statistics
        .internal_page_count
        .saturating_sub(statistics.purgeable_count);
    let pages = [app, statistics.wire_count, statistics.compressor_page_count];
    let compressed = u64::from(statistics.compressor_page_count) * page;
    Ok(Memory {
        used: pages.iter().map(|count| u64::from(*count)).sum::<u64>() * page,
        compressed,
        before_compression: statistics.total_uncompressed_pages_in_compressor * page,
    })
}

fn swap_used() -> Result<u64> {
    let mut usage = [0u8; 32];
    read_named(c"vm.swapusage", &mut usage)?;
    Ok(u64::from_ne_bytes(usage[16..24].try_into()?))
}

fn number(name: &CStr) -> Result<u64> {
    let mut value = [0u8; 8];
    read_named(name, &mut value)?;
    Ok(u64::from_ne_bytes(value))
}

fn read_named(name: &CStr, buffer: &mut [u8]) -> Result<usize> {
    let mut length = buffer.len();
    // SAFETY: the buffer is valid for `length` bytes.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    ensure!(
        result == 0,
        "cannot read {}: {}",
        name.to_string_lossy(),
        std::io::Error::last_os_error()
    );
    Ok(length)
}

#[repr(C)]
struct InterfaceData {
    name: [u8; libc::IFNAMSIZ],
    header: [u32; 9],
    data: libc::if_data64,
}

pub fn interfaces() -> Result<BTreeMap<String, Transfer>> {
    let mut count: c_int = 0;
    read_path(
        &[
            libc::CTL_NET,
            libc::PF_LINK,
            NETLINK_GENERIC,
            IFMIB_SYSTEM,
            1,
        ],
        &mut count,
    )
    .context("cannot count the network interfaces")?;
    let mut found = BTreeMap::new();
    for index in 1..=count {
        // SAFETY: the structure is plain integers.
        let mut interface: InterfaceData = unsafe { std::mem::zeroed() };
        let path = [
            libc::CTL_NET,
            libc::PF_LINK,
            NETLINK_GENERIC,
            IFMIB_IFDATA,
            index,
            IFDATA_GENERAL,
        ];
        if read_path(&path, &mut interface).is_err() || interface.data.ifi_type != ETHERNET {
            continue;
        }
        let name = CStr::from_bytes_until_nul(&interface.name)?.to_str()?;
        if is_physical(name) {
            found.insert(
                name.to_string(),
                Transfer {
                    received: interface.data.ifi_ibytes,
                    sent: interface.data.ifi_obytes,
                },
            );
        }
    }
    Ok(found)
}

fn is_physical(interface: &str) -> bool {
    !VIRTUAL_PREFIXES
        .iter()
        .any(|prefix| interface.starts_with(prefix))
}

fn read_path<T>(path: &[c_int], value: &mut T) -> Result<()> {
    let mut path = path.to_vec();
    let mut length = size_of::<T>();
    // SAFETY: `value` is a plain C structure of `length` bytes.
    let result = unsafe {
        libc::sysctl(
            path.as_mut_ptr(),
            path.len() as u32,
            (value as *mut T).cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    ensure!(result == 0, std::io::Error::last_os_error());
    Ok(())
}
