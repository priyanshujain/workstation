use std::collections::{BTreeMap, BTreeSet};

use super::units::SliceDisk;
use crate::snapshot::{Group, Process, Snapshot, Transfer};

const LEAST_ENDED_CPU_NS: u64 = 50_000_000;

pub fn credit(
    groups: &mut BTreeMap<u64, Group>,
    processes: &mut BTreeMap<u32, Process>,
    disk_grown: &BTreeMap<u64, Transfer>,
    known: Option<&Snapshot>,
) {
    let Some(known) = known else {
        return;
    };
    let already_counted = reaped_by_the_living(processes, known);
    let mut by_processes: BTreeMap<u64, Transfer> = BTreeMap::new();
    for (pid, process) in processes {
        let Some(now) = process.disk_with_reaped else {
            continue;
        };
        let earlier = same_process(known, *pid, process);
        let before = match earlier {
            Some(earlier) => match earlier.disk_with_reaped {
                Some(before) => before,
                None => continue,
            },
            None => Transfer::default(),
        };
        let counted = already_counted.get(pid).copied().unwrap_or_default();
        let read = now
            .received
            .saturating_sub(before.received + counted.received);
        let written = now.sent.saturating_sub(before.sent + counted.sent);
        let total = earlier.map(|earlier| earlier.counters).unwrap_or_default();
        process.counters.disk_read = total.disk_read + read;
        process.counters.disk_written = total.disk_written + written;
        let unit = by_processes.entry(process.group).or_default();
        unit.received += read;
        unit.sent += written;
    }
    for (id, by_unit) in disk_grown {
        let Some(group) = groups.get_mut(id) else {
            continue;
        };
        let total = known.groups.get(id).map(|g| g.counters).unwrap_or_default();
        let by_processes = by_processes.get(id).copied().unwrap_or_default();
        group.counters.disk_read = total.disk_read + by_unit.received.max(by_processes.received);
        group.counters.disk_written = total.disk_written + by_unit.sent.max(by_processes.sent);
    }
}

pub fn credit_ended_jobs(
    groups: &mut BTreeMap<u64, Group>,
    slices: &[SliceDisk],
    known: Option<&Snapshot>,
) -> BTreeMap<u64, Transfer> {
    let Some(known) = known else {
        return BTreeMap::new();
    };
    let mut ahead_now = BTreeMap::new();
    for slice in slices {
        let mut named = slice.grown_inside;
        for id in &slice.units {
            let before = known.groups.get(id).map(|g| g.counters).unwrap_or_default();
            if let Some(group) = groups.get(id) {
                named.received += group.counters.disk_read.saturating_sub(before.disk_read);
                named.sent += group
                    .counters
                    .disk_written
                    .saturating_sub(before.disk_written);
            }
        }
        let ahead = known
            .disk_ahead
            .get(&slice.slice)
            .copied()
            .unwrap_or_default();
        let (read, read_ahead) = ended(slice.grown.received, named.received, ahead.received);
        let (written, written_ahead) = ended(slice.grown.sent, named.sent, ahead.sent);
        if slice.ended_cpu_ns >= LEAST_ENDED_CPU_NS
            && let Some(group) = groups.get_mut(&slice.ended_jobs)
        {
            group.counters.disk_read += read;
            group.counters.disk_written += written;
        }
        ahead_now.insert(
            slice.slice,
            Transfer {
                received: read_ahead,
                sent: written_ahead,
            },
        );
    }
    ahead_now
}

fn ended(on_disk: u64, named: u64, ahead_before: u64) -> (u64, u64) {
    (
        on_disk.saturating_sub(named + ahead_before),
        named.saturating_sub(on_disk),
    )
}

fn reaped_by_the_living(
    processes: &BTreeMap<u32, Process>,
    known: &Snapshot,
) -> BTreeMap<u32, Transfer> {
    let alive = |pid: u32, process: &Process| {
        processes
            .get(&pid)
            .is_some_and(|now| now.started_ns == process.started_ns)
    };
    let mut counted: BTreeMap<u32, Transfer> = BTreeMap::new();
    for (&pid, process) in &known.processes {
        let Some(moved) = process.disk_with_reaped.filter(|_| !alive(pid, process)) else {
            continue;
        };
        let mut ancestor = process.parent;
        let mut passed = BTreeSet::from([pid]);
        while let Some(parent) = known.processes.get(&ancestor)
            && !alive(ancestor, parent)
            && passed.insert(ancestor)
        {
            ancestor = parent.parent;
        }
        let total = counted.entry(ancestor).or_default();
        total.received += moved.received;
        total.sent += moved.sent;
    }
    counted
}

fn same_process<'a>(known: &'a Snapshot, pid: u32, process: &Process) -> Option<&'a Process> {
    known
        .processes
        .get(&pid)
        .filter(|earlier| earlier.started_ns == process.started_ns)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writer(parent: u32, written: u64) -> Process {
        Process {
            parent,
            group: 7,
            disk_with_reaped: Some(Transfer {
                received: 0,
                sent: written,
            }),
            ..Process::default()
        }
    }

    #[test]
    fn writes_that_reach_the_disk_a_minute_later_are_not_ended_jobs() {
        assert_eq!(ended(0, 100, 0), (0, 100));
        assert_eq!(ended(100, 0, 100), (0, 0));
        assert_eq!(ended(430, 30, 0), (400, 0));
    }

    #[test]
    fn a_reaped_child_is_not_written_twice() {
        let mut known = Snapshot::default();
        known.groups.insert(7, Group::default());
        known.processes = [(10, writer(1, 100)), (11, writer(10, 40))].into();
        let mut groups: BTreeMap<u64, Group> = [(7, Group::default())].into();
        let mut processes: BTreeMap<u32, Process> =
            [(10, writer(1, 165)), (12, writer(10, 5))].into();
        let by_unit = |sent| [(7, Transfer { received: 0, sent })].into();
        credit(&mut groups, &mut processes, &by_unit(0), Some(&known));

        assert_eq!(processes[&10].counters.disk_written, 25);
        assert_eq!(processes[&12].counters.disk_written, 5);
        assert_eq!(groups[&7].counters.disk_written, 30);
        credit(&mut groups, &mut processes, &by_unit(90), Some(&known));
        assert_eq!(groups[&7].counters.disk_written, 90);
    }
}
