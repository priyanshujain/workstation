use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::{Context, Result, ensure};

use super::{number, read};
use crate::snapshot::{Counters, Machine, Snapshot, Transfer};

const NS_PER_TICK: u64 = 10_000_000;
const SECTOR_BYTES: u64 = 512;
const BUSY_COLUMNS: [usize; 6] = [0, 1, 2, 5, 6, 7];
const POWER_ZONES: &str = "/sys/class/powercap";

pub struct Clock {
    pub wall_seconds: i64,
    pub awake_ns: u64,
    pub elapsed_ns: u64,
}

pub fn clock() -> Result<Clock> {
    Ok(Clock {
        wall_seconds: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs()
            .try_into()?,
        awake_ns: clock_ns(libc::CLOCK_MONOTONIC)?,
        elapsed_ns: clock_ns(libc::CLOCK_BOOTTIME)?,
    })
}

fn clock_ns(clock: libc::clockid_t) -> Result<u64> {
    // SAFETY: the structure is plain integers and the call only writes it.
    let (result, time) = unsafe {
        let mut time: libc::timespec = std::mem::zeroed();
        (libc::clock_gettime(clock, &mut time), time)
    };
    ensure!(result == 0, std::io::Error::last_os_error());
    Ok(time.tv_sec.unsigned_abs() * 1_000_000_000 + time.tv_nsec.unsigned_abs())
}

pub fn input_idle_seconds(now: i64) -> Option<u64> {
    let numbered = |name: &str| !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
    let terminals = entries("/dev/pts")
        .filter(|(name, _)| numbered(name))
        .chain(entries("/dev").filter(|(name, _)| name.strip_prefix("tty").is_some_and(numbered)));
    let last_input = terminals
        .filter_map(|(_, path)| Some(std::fs::metadata(path).ok()?.atime()))
        .max()?;
    Some((now - last_input).max(0).unsigned_abs())
}

pub fn machine(cpu_ns: u64, known: Option<&Snapshot>) -> Result<Machine> {
    let performance = performance_cpus();
    let busy = busy_ns_by_cpu()?;
    let fast = |cpu: u32| performance.is_empty() || performance.contains(&cpu);
    let performance_cores = busy.keys().filter(|cpu| fast(**cpu)).count() as u32;
    let memory = memory()?;
    let of = |name: &str| memory.get(name).copied().unwrap_or(0);
    let compressed = of("Zswap");
    Ok(Machine {
        performance_cores,
        efficiency_cores: busy.len() as u32 - performance_cores,
        counters: Counters {
            cpu_ns,
            cpu_performance_ns: busy
                .iter()
                .filter(|(cpu, _)| fast(**cpu))
                .map(|(_, busy)| busy)
                .sum(),
            ..Counters::default()
        },
        energy_nj: energy_nj(known),
        gpu_percent: None,
        memory_capacity: of("MemTotal"),
        memory_used: of("MemTotal").saturating_sub(of("MemAvailable")),
        memory_compressed: compressed,
        memory_before_compression: compressed,
        swap_used: of("SwapTotal").saturating_sub(of("SwapFree")),
        disks: disks(),
        interfaces: interfaces(),
    })
}

fn busy_ns_by_cpu() -> Result<BTreeMap<u32, u64>> {
    let statistics = read(Path::new("/proc/stat"))?;
    let found: BTreeMap<u32, u64> = statistics
        .lines()
        .filter_map(|line| {
            let mut fields = line.strip_prefix("cpu")?.split_whitespace();
            let cpu = fields.next().filter(|_| !line.starts_with("cpu "))?;
            let ticks: Vec<u64> = fields.filter_map(number).collect();
            let busy: u64 = BUSY_COLUMNS.iter().filter_map(|at| ticks.get(*at)).sum();
            Some((cpu.parse().ok()?, busy * NS_PER_TICK))
        })
        .collect();
    ensure!(!found.is_empty(), "/proc/stat lists no processors");
    Ok(found)
}

fn performance_cpus() -> Vec<u32> {
    std::fs::read_to_string("/sys/devices/cpu_core/cpus")
        .map(|list| ranges(&list))
        .unwrap_or_default()
}

fn ranges(list: &str) -> Vec<u32> {
    list.trim()
        .split(',')
        .filter_map(|range| {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            Some(first.parse().ok()?..=last.parse().ok()?)
        })
        .flatten()
        .collect()
}

fn memory() -> Result<BTreeMap<String, u64>> {
    let found: BTreeMap<String, u64> = read(Path::new("/proc/meminfo"))?
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((
                name.into(),
                number(value.trim().strip_suffix(" kB")?)? * 1024,
            ))
        })
        .collect();
    found
        .get("MemAvailable")
        .context("/proc/meminfo has no MemAvailable")?;
    Ok(found)
}

fn energy_nj(known: Option<&Snapshot>) -> Option<u64> {
    let zone = ["psys", "package-0"].iter().find_map(|wanted| {
        entries(POWER_ZONES).map(|(_, path)| path).find(|path| {
            std::fs::read_to_string(path.join("name")).is_ok_and(|name| name.trim() == *wanted)
        })
    })?;
    let value = |name: &str| number(&std::fs::read_to_string(zone.join(name)).ok()?);
    let now = value("energy_uj")? * 1000;
    let range = value("max_energy_range_uj")? * 1000;
    let before = known.and_then(|earlier| earlier.machine.energy_nj);
    Some(before.map_or(now, |before| unwrapped(before, now, range)))
}

fn unwrapped(total_before: u64, counter: u64, range: u64) -> u64 {
    let counter_before = total_before % range;
    total_before + (counter + range - counter_before) % range
}

fn disks() -> BTreeMap<u64, Transfer> {
    entries("/sys/block")
        .filter(|(_, path)| path.join("device").exists())
        .filter_map(|(_, path)| {
            let statistics = std::fs::read_to_string(path.join("stat")).ok()?;
            let fields: Vec<u64> = statistics.split_whitespace().filter_map(number).collect();
            let transfer = Transfer {
                received: fields.get(2)? * SECTOR_BYTES,
                sent: fields.get(6)? * SECTOR_BYTES,
            };
            let device = std::fs::read_to_string(path.join("dev")).ok()?;
            let (major, minor) = device.trim().split_once(':')?;
            Some((number(major)? << 32 | number(minor)?, transfer))
        })
        .collect()
}

fn interfaces() -> BTreeMap<String, Transfer> {
    physical_interfaces()
        .filter_map(|name| {
            let folder = Path::new("/sys/class/net").join(&name).join("statistics");
            let value = |file: &str| number(&std::fs::read_to_string(folder.join(file)).ok()?);
            let transfer = Transfer {
                received: value("rx_bytes")?,
                sent: value("tx_bytes")?,
            };
            Some((name, transfer))
        })
        .collect()
}

pub fn physical_interfaces() -> impl Iterator<Item = String> {
    entries("/sys/class/net")
        .filter(|(_, path)| path.join("device").exists())
        .map(|(name, _)| name)
}

fn entries(folder: &str) -> impl Iterator<Item = (String, std::path::PathBuf)> + use<> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_energy_counter_that_wraps_keeps_counting() {
        assert_eq!(unwrapped(90, 95, 100), 95);
        assert_eq!(unwrapped(95, 5, 100), 105);
        assert_eq!(unwrapped(105, 30, 100), 130);
    }

    #[test]
    fn processor_lists_with_ranges_and_single_numbers_are_expanded() {
        assert_eq!(ranges("0-3,8,10-11\n"), [0, 1, 2, 3, 8, 10, 11]);
        assert!(ranges("").is_empty());
    }
}
