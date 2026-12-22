use std::collections::{BTreeMap, BTreeSet};

use super::units::SliceDisk;
use crate::interval::share;
use crate::snapshot::{DiskAhead, Group, Process, Snapshot, Transfer};

const LEAST_ENDED_CPU_NS: u64 = 50_000_000;

pub fn credit(
    groups: &mut BTreeMap<u64, Group>,
    processes: &mut BTreeMap<u32, Process>,
    disk_grown: &BTreeMap<u64, Transfer>,
    known: Option<&Snapshot>,
) -> BTreeMap<u64, Transfer> {
    let Some(known) = known else {
        return BTreeMap::new();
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
    for (id, group) in groups {
        let total = known.groups.get(id).map(|g| g.counters).unwrap_or_default();
        let grown = disk_grown
            .get(id)
            .or_else(|| by_processes.get(id))
            .copied()
            .unwrap_or_default();
        group.counters.disk_read = total.disk_read + grown.received;
        group.counters.disk_written = total.disk_written + grown.sent;
    }
    by_processes
}

pub fn credit_slices(
    groups: &mut BTreeMap<u64, Group>,
    slices: &[SliceDisk],
    disk_grown: &BTreeMap<u64, Transfer>,
    by_processes: &BTreeMap<u64, Transfer>,
    known: Option<&Snapshot>,
) -> BTreeMap<u64, DiskAhead> {
    let Some(known) = known else {
        return BTreeMap::new();
    };
    let mut ahead_now = BTreeMap::new();
    for slice in slices {
        let earlier = known.disk_ahead.get(&slice.slice);
        let ahead = earlier.copied().unwrap_or_default();
        let claims = |amount: fn(&Transfer) -> u64| -> Vec<Claim> {
            let of = |id: &u64| {
                let processes = by_processes.get(id).map_or(0, amount);
                Claim {
                    named: disk_grown.get(id).map_or(processes, amount),
                    processes,
                }
            };
            slice.units.iter().map(of).collect()
        };
        let (grown, inside) = (&slice.grown, &slice.grown_inside);
        let read = settle(
            grown.received.saturating_sub(inside.received),
            Ahead {
                last_minute: ahead.last_minute.received,
                minute_before: ahead.minute_before.received,
            },
            &claims(|moved| moved.received),
        );
        let written = settle(
            grown.sent.saturating_sub(inside.sent),
            Ahead {
                last_minute: ahead.last_minute.sent,
                minute_before: ahead.minute_before.sent,
            },
            &claims(|moved| moved.sent),
        );
        for (index, id) in slice.units.iter().enumerate() {
            if let Some(group) = groups.get_mut(id) {
                group.counters.disk_read += read.shares[index];
                group.counters.disk_written += written.shares[index];
            }
        }
        if slice.ended_cpu_ns >= LEAST_ENDED_CPU_NS
            && let Some(group) = groups.get_mut(&slice.ended_jobs)
        {
            group.counters.disk_read += read.unnamed;
            group.counters.disk_written += written.unnamed;
        }
        ahead_now.insert(
            slice.slice,
            DiskAhead {
                last_minute: Transfer {
                    received: read.ahead.last_minute,
                    sent: written.ahead.last_minute,
                },
                minute_before: Transfer {
                    received: read.ahead.minute_before,
                    sent: written.ahead.minute_before,
                },
            },
        );
    }
    ahead_now
}

struct Claim {
    named: u64,
    processes: u64,
}

struct Settled {
    shares: Vec<u64>,
    unnamed: u64,
    ahead: Ahead,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Ahead {
    last_minute: u64,
    minute_before: u64,
}

fn settle(on_disk: u64, before: Ahead, claims: &[Claim]) -> Settled {
    let named: u64 = claims.iter().map(|claim| claim.named).sum();
    let after_oldest = on_disk.saturating_sub(before.minute_before);
    let after_pending = after_oldest.saturating_sub(before.last_minute);
    let remainder = after_pending.saturating_sub(named);
    let missing = |claim: &Claim| claim.processes.saturating_sub(claim.named);
    let all_missing: u64 = claims.iter().map(missing).sum();
    let shares: Vec<u64> = claims
        .iter()
        .map(|claim| share(remainder.min(all_missing), missing(claim), all_missing))
        .collect();
    Settled {
        unnamed: remainder - shares.iter().sum::<u64>(),
        shares,
        ahead: Ahead {
            last_minute: named.saturating_sub(after_pending),
            minute_before: before.last_minute.saturating_sub(after_oldest),
        },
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

    fn settled(on_disk: u64, before: Ahead, claims: &[(u64, u64)]) -> Settled {
        let claims: Vec<Claim> = claims
            .iter()
            .map(|&(named, processes)| Claim { named, processes })
            .collect();
        settle(on_disk, before, &claims)
    }

    fn ended_jobs(minutes: &[(u64, u64)]) -> Vec<u64> {
        let mut ahead = Ahead::default();
        minutes
            .iter()
            .map(|&(named, on_disk)| {
                let settled = settled(on_disk, ahead, &[(named, named)]);
                ahead = settled.ahead;
                settled.unnamed
            })
            .collect()
    }

    #[test]
    fn a_long_burst_that_reaches_the_disk_late_is_not_an_ended_job() {
        assert_eq!(ended_jobs(&[(100, 0), (0, 100)]), [0, 0]);
        assert_eq!(ended_jobs(&[(911, 66), (1228, 1159), (0, 914)]), [0, 0, 0]);
        assert_eq!(
            ended_jobs(&[(911, 66), (1228, 1159), (0, 1000)]),
            [0, 0, 86]
        );
    }

    #[test]
    fn writes_that_never_reach_the_disk_stop_hiding_ended_jobs_after_two_minutes() {
        assert_eq!(
            ended_jobs(&[(500, 0), (0, 0), (0, 0), (0, 400)]),
            [0, 0, 0, 400]
        );
        assert_eq!(ended_jobs(&[(30, 430)]), [400]);
    }

    #[test]
    fn services_share_only_what_reached_the_disk_without_a_name() {
        let shares = |on_disk, claims: &[(u64, u64)]| {
            let settled = settled(on_disk, Ahead::default(), claims);
            (settled.shares, settled.unnamed)
        };
        assert_eq!(shares(60, &[(0, 90), (0, 30)]), (vec![45, 15], 0));
        assert_eq!(shares(200, &[(100, 160), (20, 0)]), (vec![60, 0], 20));
        assert_eq!(shares(100, &[(100, 700)]), (vec![0], 0));
    }

    #[test]
    fn a_reaped_child_is_not_written_twice() {
        let mut known = Snapshot::default();
        known.groups.insert(7, Group::default());
        known.processes = [(10, writer(1, 100)), (11, writer(10, 40))].into();
        let mut groups: BTreeMap<u64, Group> = [(7, Group::default())].into();
        let mut processes: BTreeMap<u32, Process> =
            [(10, writer(1, 165)), (12, writer(10, 5))].into();
        credit(&mut groups, &mut processes, &BTreeMap::new(), Some(&known));

        assert_eq!(processes[&10].counters.disk_written, 25);
        assert_eq!(processes[&12].counters.disk_written, 5);
        assert_eq!(groups[&7].counters.disk_written, 30);
    }
}
