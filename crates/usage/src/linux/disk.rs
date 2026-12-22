use std::collections::{BTreeMap, BTreeSet};

use crate::snapshot::{Group, Process, Snapshot, Transfer};

pub fn credit(
    groups: &mut BTreeMap<u64, Group>,
    processes: &mut BTreeMap<u32, Process>,
    without_disk: &BTreeSet<u64>,
    known: Option<&Snapshot>,
) {
    let Some(known) = known else {
        return;
    };
    let already_counted = reaped_by_the_living(processes, known);
    for id in without_disk {
        if let (Some(group), Some(earlier)) = (groups.get_mut(id), known.groups.get(id)) {
            group.counters.disk_read = earlier.counters.disk_read;
            group.counters.disk_written = earlier.counters.disk_written;
        }
    }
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
        if without_disk.contains(&process.group)
            && let Some(group) = groups.get_mut(&process.group)
        {
            group.counters.disk_read += read;
            group.counters.disk_written += written;
        }
    }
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
    fn a_reaped_child_is_not_written_twice() {
        let mut known = Snapshot::default();
        known.groups.insert(7, Group::default());
        known.processes = [(10, writer(1, 100)), (11, writer(10, 40))].into();
        let mut groups: BTreeMap<u64, Group> = [(7, Group::default())].into();
        let mut processes: BTreeMap<u32, Process> =
            [(10, writer(1, 165)), (12, writer(10, 5))].into();
        credit(&mut groups, &mut processes, &[7].into(), Some(&known));

        assert_eq!(processes[&10].counters.disk_written, 25);
        assert_eq!(processes[&12].counters.disk_written, 5);
        assert_eq!(groups[&7].counters.disk_written, 30);
    }
}
