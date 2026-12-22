use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::number;
use super::units::Units;
use crate::program::named;
use crate::snapshot::{Counters, Process, Program, Snapshot, Transfer};

const NS_PER_TICK: u64 = 10_000_000;
const DELETED: &str = " (deleted)";
const SERVICE_MANAGER: &str = "systemd";

struct Status {
    command: String,
    parent: u32,
    process_group: u32,
    has_terminal: bool,
    own_ticks: u64,
    reaped_ticks: u64,
    started_ticks: u64,
}

pub fn processes(units: &Units, known: Option<&Snapshot>) -> BTreeMap<u32, Process> {
    let found: Vec<(u32, Status)> = units
        .members
        .keys()
        .filter_map(|&pid| Some((pid, status(pid)?)))
        .collect();
    let interactive: BTreeSet<u64> = found
        .iter()
        .filter(|(_, status)| status.has_terminal)
        .map(|(pid, _)| units.members[pid].unit)
        .collect();
    let page = page_size();
    found
        .into_iter()
        .map(|(pid, status)| {
            let unit = units.members[&pid].unit;
            let session = interactive.contains(&unit)
                || units.groups[&unit].owner.as_deref() == Some("Login sessions");
            let reads_disk = session || units.without_disk.contains(&unit);
            let earlier = known.and_then(|snapshot| snapshot.processes.get(&pid));
            (
                pid,
                process(pid, status, unit, session, reads_disk, page, earlier),
            )
        })
        .collect()
}

fn process(
    pid: u32,
    status: Status,
    unit: u64,
    session: bool,
    reads_disk: bool,
    page: u64,
    earlier: Option<&Process>,
) -> Process {
    let started_ns = status.started_ticks * NS_PER_TICK;
    let unchanged = earlier
        .filter(|earlier| earlier.started_ns == started_ns && earlier.command == status.command);
    let mut program = match unchanged {
        Some(earlier) => earlier.program.clone(),
        None => executable(pid).map_or_else(
            || Program {
                name: status.command.clone(),
                ..Program::default()
            },
            |path| named(&path),
        ),
    };
    program.component = !session;
    let manages_others = program.name == SERVICE_MANAGER;
    let memory = private_memory(pid).unwrap_or(0) * page;
    Process {
        started_ns,
        parent: status.parent,
        process_group: status.process_group,
        group: unit,
        command: status.command,
        tool: None,
        counters: Counters {
            cpu_ns: status.own_ticks * NS_PER_TICK,
            ..Counters::default()
        },
        disk_with_reaped: (reads_disk && !manages_others).then(|| disk(pid)).flatten(),
        reaped_cpu_ns: if session {
            status.reaped_ticks * NS_PER_TICK
        } else {
            0
        },
        memory,
        memory_peak: memory,
        program,
    }
}

fn status(pid: u32) -> Option<Status> {
    parse(&std::fs::read_to_string(file(pid, "stat")).ok()?)
}

fn parse(text: &str) -> Option<Status> {
    let (start, rest) = text.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let field = |index: usize| number(fields.get(index)?);
    Some(Status {
        command: start.split_once('(')?.1.to_string(),
        parent: field(1)?.try_into().ok()?,
        process_group: field(2)?.try_into().ok()?,
        has_terminal: *fields.get(4)? != "0",
        own_ticks: field(11)? + field(12)?,
        reaped_ticks: field(13)? + field(14)?,
        started_ticks: field(19)?,
    })
}

fn executable(pid: u32) -> Option<PathBuf> {
    let path = std::fs::read_link(file(pid, "exe")).ok()?;
    let text = path.to_str()?;
    Some(PathBuf::from(text.strip_suffix(DELETED).unwrap_or(text)))
}

fn private_memory(pid: u32) -> Option<u64> {
    let text = std::fs::read_to_string(file(pid, "statm")).ok()?;
    let mut pages = text.split_whitespace().skip(1).filter_map(number);
    Some(pages.next()?.saturating_sub(pages.next()?))
}

fn disk(pid: u32) -> Option<Transfer> {
    let text = std::fs::read_to_string(file(pid, "io")).ok()?;
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(number)
    };
    Some(Transfer {
        received: value("read_bytes:")?,
        sent: value("write_bytes:")?,
    })
}

pub fn file(pid: u32, name: &str) -> PathBuf {
    Path::new("/proc").join(pid.to_string()).join(name)
}

fn page_size() -> u64 {
    // SAFETY: the call only reads a constant.
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.unsigned_abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_with_spaces_and_brackets_keeps_its_fields_in_place() {
        let text = "42 (tmux: (server) x) S 7 40 40 34816 40 4194304 1 2 3 4 150 50 900 100 20 0 1 0 5000 1 2";
        let status = parse(text).unwrap();
        assert_eq!(status.command, "tmux: (server) x");
        assert_eq!((status.parent, status.process_group), (7, 40));
        assert!(status.has_terminal);
        assert_eq!((status.own_ticks, status.reaped_ticks), (200, 1000));
        assert_eq!(status.started_ticks, 5000);
    }
}
