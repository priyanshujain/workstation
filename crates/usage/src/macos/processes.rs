use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{c_int, c_void};
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, ensure};

use super::ticks_to_ns;
use crate::snapshot::{Counters, Process, Program, Snapshot};

const SHORT_INFO: c_int = 13;
const COALITION_INFO: c_int = 20;
const RUSAGE_V6: c_int = 6;
const MOST_PROCESSES: usize = 32768;
const COMPONENT_BUNDLES: [&str; 5] = ["framework", "xpc", "appex", "dext", "plugin"];

#[repr(C)]
#[derive(Default)]
struct ShortInfo {
    pid: u32,
    parent: u32,
    process_group: u32,
    status: u32,
    command: [u8; 16],
    flags: u32,
    ids: [u32; 6],
    reserved: u32,
}

#[repr(C)]
#[derive(Default)]
struct CoalitionInfo {
    resource: u64,
    jetsam: u64,
    reserved: [u64; 3],
}

#[repr(C)]
#[derive(Default)]
struct Rusage {
    uuid: [u8; 16],
    user_time: u64,
    system_time: u64,
    wakeups: [u64; 2],
    pageins: u64,
    wired: u64,
    resident: u64,
    footprint: u64,
    started: u64,
    exited: u64,
    child_user_time: u64,
    child_system_time: u64,
    child_counters: [u64; 4],
    disk_read: u64,
    disk_written: u64,
    cpu_time_by_qos: [u64; 7],
    billed_system_time: u64,
    serviced_system_time: u64,
    logical_writes: u64,
    lifetime_max_footprint: u64,
    instructions: u64,
    cycles: u64,
    billed_energy: u64,
    serviced_energy: u64,
    interval_max_footprint: u64,
    runnable_time: u64,
    flags: u64,
    performance_user_time: u64,
    performance_system_time: u64,
    performance_instructions: u64,
    performance_cycles: u64,
    energy_nj: u64,
    rest: [u64; 15],
}

pub fn processes(known: Option<&Snapshot>) -> Result<BTreeMap<u32, Process>> {
    let pids = listed()?;
    Ok(pids
        .into_iter()
        .filter_map(|pid| {
            let earlier = known.and_then(|snapshot| snapshot.processes.get(&(pid as u32)));
            Some((pid as u32, process(pid, earlier)?))
        })
        .collect())
}

fn listed() -> Result<Vec<c_int>> {
    let mut pids = vec![0 as c_int; MOST_PROCESSES];
    let size = std::mem::size_of_val(pids.as_slice()) as c_int;
    // SAFETY: the buffer is valid for `size` bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    ensure!(
        count > 0,
        "cannot list processes: {}",
        std::io::Error::last_os_error()
    );
    pids.truncate(count as usize);
    Ok(pids)
}

fn process(pid: c_int, earlier: Option<&Process>) -> Option<Process> {
    let short: ShortInfo = info(pid, SHORT_INFO)?;
    let used = rusage(pid)?;
    let started_ns = ticks_to_ns(used.started);
    let command = short.command();
    let same_process = earlier.filter(|earlier| earlier.started_ns == started_ns);
    let group = match same_process {
        Some(earlier) => earlier.group,
        None => info::<CoalitionInfo>(pid, COALITION_INFO)?.resource,
    };
    let unchanged = same_process.filter(|earlier| earlier.command == command);
    let program = match unchanged {
        Some(earlier) => earlier.program.clone(),
        None => program(pid).unwrap_or_else(|| Program {
            name: command.clone(),
            ..Program::default()
        }),
    };
    Some(Process {
        started_ns,
        parent: short.parent,
        process_group: short.process_group,
        group,
        command,
        program,
        tool: None,
        counters: Counters {
            cpu_ns: ticks_to_ns(used.user_time + used.system_time),
            cpu_performance_ns: ticks_to_ns(
                used.performance_user_time + used.performance_system_time,
            ),
            disk_read: used.disk_read,
            disk_written: used.disk_written,
            energy_nj: used.energy_nj,
        },
        reaped_cpu_ns: ticks_to_ns(used.child_user_time + used.child_system_time),
        memory: used.footprint,
        memory_peak: used.lifetime_max_footprint.max(used.footprint),
    })
}

fn info<T: Default>(pid: c_int, flavor: c_int) -> Option<T> {
    let mut value = T::default();
    let size = size_of::<T>() as c_int;
    // SAFETY: `value` is a plain C structure of `size` bytes.
    let written =
        unsafe { libc::proc_pidinfo(pid, flavor, 0, (&raw mut value).cast::<c_void>(), size) };
    (written == size).then_some(value)
}

fn rusage(pid: c_int) -> Option<Rusage> {
    let mut used = Rusage::default();
    // SAFETY: `Rusage` has the size and layout of rusage_info_v6.
    let result = unsafe { libc::proc_pid_rusage(pid, RUSAGE_V6, (&raw mut used).cast()) };
    (result == 0).then_some(used)
}

fn program(pid: c_int) -> Option<Program> {
    path(pid).map(|path| named(&path))
}

fn path(pid: c_int) -> Option<PathBuf> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is valid for its whole length.
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    path.truncate(usize::try_from(length).ok().filter(|length| *length > 0)?);
    String::from_utf8(path).ok().map(PathBuf::from)
}

pub fn quittable_programs() -> BTreeSet<String> {
    listed()
        .unwrap_or_default()
        .into_iter()
        .filter_map(path)
        .filter(|path| !part_of_macos(path))
        .map(|path| named(&path).label().to_string())
        .collect()
}

fn part_of_macos(path: &Path) -> bool {
    let inside = |folder: &str| path.starts_with(folder);
    let system = ["/System", "/usr", "/bin", "/sbin", "/Library/Apple"]
        .into_iter()
        .any(inside);
    let user_facing = path
        .components()
        .any(|part| part.as_os_str() == "Applications");
    system && !inside("/usr/local") && !(user_facing && !inside("/Library/Apple"))
}

fn named(path: &Path) -> Program {
    let folders: Vec<&str> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let is_version = |name: &str| {
        name.starts_with(|c: char| c.is_ascii_digit())
            && name
                .chars()
                .all(|c| c.is_ascii_digit() || ".-_".contains(c))
    };
    let name = folders
        .iter()
        .rev()
        .find(|name| !is_version(name) && !["versions", "bin"].contains(name))
        .copied()
        .unwrap_or_default();
    let name = name
        .strip_prefix('.')
        .and_then(|name| name.strip_suffix("-wrapped"))
        .unwrap_or(name);
    let extension = |folder: &str| {
        folder
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
    };
    Program {
        name: name.to_string(),
        bundle: folders
            .iter()
            .find_map(|folder| folder.strip_suffix(".app"))
            .map(str::to_string),
        component: folders.iter().any(|folder| {
            extension(folder).is_some_and(|kind| COMPONENT_BUNDLES.contains(&kind.as_str()))
        }),
    }
}

impl ShortInfo {
    fn command(&self) -> String {
        let end = self
            .command
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(self.command.len());
        String::from_utf8_lossy(&self.command[..end]).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_becomes_a_program_or_bundle_name_without_its_folders() {
        let name = |path: &str| named(Path::new(path)).label().to_string();
        assert_eq!(
            name("/home/me/.local/share/claude/versions/2.1.351"),
            "claude"
        );
        assert_eq!(name("/nix/store/abc-tool/bin/.tool-wrapped"), "tool");
        assert_eq!(
            name("/Applications/Outer.app/Contents/Helpers/Inner.app/Contents/MacOS/Inner"),
            "Outer"
        );
    }

    #[test]
    fn apps_shipped_with_macos_can_be_quit_and_its_services_cannot() {
        let services = [
            "/System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer",
            "/usr/libexec/trustd",
            "/Library/Apple/System/Library/CoreServices/XProtect.app/Contents/MacOS/XProtect",
        ];
        assert!(services.iter().all(|path| part_of_macos(Path::new(path))));
        let apps = [
            "/System/Applications/Notes.app/Contents/MacOS/Notes",
            "/usr/local/bin/tool",
            "/nix/store/abc-tool/bin/tool",
        ];
        assert!(!apps.iter().any(|path| part_of_macos(Path::new(path))));
    }

    #[test]
    fn this_process_reads_back_with_the_layout_this_macos_uses() {
        let own = process(std::process::id() as c_int, None).unwrap();
        assert!(own.counters.cpu_performance_ns <= own.counters.cpu_ns);
        assert!(own.memory > 0 && own.memory_peak / own.memory < 100);
        assert!(own.group > 0 && own.started_ns > 0);
    }
}
