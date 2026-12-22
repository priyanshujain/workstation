use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};

use crate::row::{
    Amounts, AppRow, Capacity, MachineRow, Memory, MinuteRates, Part, Sample, Unmeasured,
};
use crate::snapshot::{Counters, Group, Process, Snapshot, Transfer};

const IDLE_AFTER_SECONDS: u64 = 300;
const INIT: u32 = 1;
const SMALL_CPU_US: i64 = 50_000;
const SMALL_GPU_US: i64 = 10_000;
const SMALL_BYTES: i64 = 256 * 1024;
const SMALL_MEMORY: i64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default)]
struct Use {
    counters: Counters,
    gpu_ns: u64,
    network: Transfer,
    memory: u64,
    memory_peak: u64,
}

type Tool = Option<String>;

pub fn between(earlier: &Snapshot, now: &Snapshot) -> Result<Sample> {
    let elapsed_seconds = (now.elapsed_ns - earlier.elapsed_ns) as f64 / 1e9;
    let awake_seconds = (now.awake_ns - earlier.awake_ns) as f64 / 1e9;
    let end = now.wall_seconds;
    let mut rows: BTreeMap<(String, Part, Tool), AppRow> = BTreeMap::new();
    let mut overcounted = Amounts::default();
    let mut groups_cpu_ns = 0;
    let mut groups_gpu = Amounts::default();

    let reaped = newly_reaped(earlier, now);
    let mut tools = measured_tools(earlier, now);
    let newest_known = earlier.groups.keys().next_back().copied().unwrap_or(0);
    for (id, group) in &now.groups {
        let before = match earlier.groups.get(id) {
            Some(before) => before.clone(),
            None if *id > newest_known => Group::default(),
            None => group.clone(),
        };
        let total = group.counters.since(&before.counters);
        let gpu_ns = group.gpu_ns.saturating_sub(before.gpu_ns);
        let gpu_energy_nj = group.gpu_energy_nj.saturating_sub(before.gpu_energy_nj);
        groups_cpu_ns += total.cpu_ns;
        groups_gpu += stored(&Counters::default(), gpu_ns);

        let owner = group.owner.clone().unwrap_or_else(|| "Ended jobs".into());
        let parts = split(
            total,
            gpu_ns,
            gpu_energy_nj,
            tools.remove(id).unwrap_or_default(),
            reaped.get(id).cloned().unwrap_or_default(),
        );
        overcounted += parts.overcounted;
        for (part, tool, used) in parts.rows {
            let row = rows
                .entry((owner.clone(), part, tool.clone()))
                .or_insert_with(|| AppRow {
                    end,
                    app: owner.clone(),
                    part,
                    tool,
                    ..AppRow::default()
                });
            row.used += amounts(&used);
            row.memory += used.memory as i64;
            row.memory_peak += used.memory_peak as i64;
        }
    }

    let machine = now.machine.counters.since(&earlier.machine.counters);
    let ended_groups = earlier
        .groups
        .keys()
        .filter(|id| !now.groups.contains_key(id))
        .count() as i64;
    check_against_machine(groups_cpu_ns, machine.cpu_ns, ended_groups > 0)?;

    let apps = fold_small(rows.into_values().collect(), end, 1);
    let mut attributed = Amounts::default();
    let mut attributed_memory = 0;
    for app in &apps {
        attributed += app.used;
        attributed_memory += app.memory;
    }

    let mut unmeasured = vec![Unmeasured::GpuTotal];
    let mut used = stored(&machine, 0);
    used.gpu_us = attributed.gpu_us;
    let disks = moved(&earlier.machine.disks, &now.machine.disks);
    used.disk_read = disks.received as i64;
    used.disk_written = disks.sent as i64;
    let interfaces = moved(&earlier.machine.interfaces, &now.machine.interfaces);
    used.network_in = interfaces.received as i64;
    used.network_out = interfaces.sent as i64;
    match (earlier.machine.energy_nj, now.machine.energy_nj) {
        (Some(before), Some(after)) => {
            used.energy_uj = (after.saturating_sub(before) / 1000) as i64;
        }
        _ => {
            used.energy_uj = attributed.energy_uj;
            unmeasured.push(Unmeasured::EnergyTotal);
        }
    }
    if earlier.sockets.is_none() || now.sockets.is_none() {
        unmeasured.push(Unmeasured::Network);
    }
    if now.input_idle_seconds.is_none() {
        unmeasured.push(Unmeasured::Input);
    }
    unmeasured.extend(&now.unmeasured);

    let average = |before: u64, after: u64| (before.midpoint(after)) as i64;
    let peak = |before: u64, after: u64| before.max(after) as i64;
    let (then, today) = (&earlier.machine, &now.machine);
    let memory_used = average(then.memory_used, today.memory_used);
    let compressed = average(then.memory_compressed, today.memory_compressed);
    let before_compression = average(
        then.memory_before_compression,
        today.memory_before_compression,
    );
    Ok(Sample {
        machine: MachineRow {
            start: end - elapsed_seconds.round() as i64,
            end,
            awake_seconds: milliseconds(awake_seconds),
            idle: now.input_idle_seconds.is_some_and(|seconds| {
                seconds >= IDLE_AFTER_SECONDS.max(awake_seconds.ceil() as u64)
            }),
            input_idle_seconds: now.input_idle_seconds,
            capacity: Capacity {
                performance_cores: today.performance_cores,
                efficiency_cores: today.efficiency_cores,
                memory: today.memory_capacity as i64,
            },
            used,
            unattributed: used - attributed,
            overcounted,
            memory: Memory {
                used: memory_used,
                used_peak: peak(then.memory_used, today.memory_used),
                compressed,
                before_compression,
                compressed_peak: peak(then.memory_compressed, today.memory_compressed),
                swap: average(then.swap_used, today.swap_used),
                swap_peak: peak(then.swap_used, today.swap_used),
                unattributed: memory_used - compressed + before_compression - attributed_memory,
            },
            gpu_percent: today.gpu_percent,
            ended_groups,
            unmeasured,
            busiest: None,
            minute_rates: MinuteRates::default(),
        },
        apps,
    })
}

fn same_process<'a>(snapshot: &'a Snapshot, pid: u32, process: &Process) -> Option<&'a Process> {
    snapshot
        .processes
        .get(&pid)
        .filter(|other| other.started_ns == process.started_ns)
}

fn started_since(earlier: &Snapshot, process: &Process) -> bool {
    process.started_ns >= earlier.awake_ns
}

fn newly_reaped(earlier: &Snapshot, now: &Snapshot) -> BTreeMap<u64, BTreeMap<Tool, u64>> {
    let mut pending: BTreeMap<u32, i128> = BTreeMap::new();
    for (&pid, process) in &now.processes {
        let before = match same_process(earlier, pid, process) {
            Some(before) if before.reaped_cpu_ns <= process.reaped_cpu_ns => before.reaped_cpu_ns,
            Some(_) => 0,
            None if started_since(earlier, process) => 0,
            None => process.reaped_cpu_ns,
        };
        pending.insert(pid, (process.reaped_cpu_ns - before).into());
    }

    let mut finished_tools: BTreeMap<u32, (u64, Tool)> = BTreeMap::new();
    let ended = |pid: u32, process: &Process| same_process(now, pid, process).is_none();
    for (&pid, process) in &earlier.processes {
        if !ended(pid, process) {
            continue;
        }
        let known = process.counters.cpu_ns + process.reaped_cpu_ns;
        let mut ancestor = process.parent;
        let mut passed = BTreeSet::from([pid]);
        while let Some(parent) = earlier.processes.get(&ancestor)
            && ended(ancestor, parent)
            && passed.insert(ancestor)
        {
            ancestor = parent.parent;
        }
        if let Some(amount) = pending.get_mut(&ancestor) {
            *amount -= i128::from(known);
        }
        let reaper_tool = now
            .processes
            .get(&ancestor)
            .and_then(|reaper| reaper.tool.as_ref());
        if process.tool.is_some() && process.tool.as_ref() != reaper_tool {
            let largest = finished_tools.entry(ancestor).or_default();
            if known >= largest.0 {
                *largest = (known, process.tool.clone());
            }
        }
    }

    let mut reaped: BTreeMap<u64, BTreeMap<Tool, u64>> = BTreeMap::new();
    for (pid, amount) in pending {
        if amount <= 0 || pid <= INIT {
            continue;
        }
        let reaper = &now.processes[&pid];
        let tool = finished_tools
            .remove(&pid)
            .map_or_else(|| reaper.tool.clone(), |(_, tool)| tool);
        *reaped
            .entry(reaper.group)
            .or_default()
            .entry(tool)
            .or_default() += amount as u64;
    }
    reaped
}

fn measured_tools(earlier: &Snapshot, now: &Snapshot) -> BTreeMap<u64, BTreeMap<Tool, Use>> {
    let mut by_process: BTreeMap<u32, Use> = BTreeMap::new();
    for (&pid, process) in &now.processes {
        let mut used = Use {
            memory: process.memory / 2,
            memory_peak: process.memory,
            ..Use::default()
        };
        match same_process(earlier, pid, process) {
            Some(before) => {
                used.counters = process.counters.since(&before.counters);
                used.memory = before.memory.midpoint(process.memory);
                used.memory_peak = if process.memory_peak > before.memory_peak {
                    process.memory_peak
                } else {
                    before.memory.max(process.memory)
                };
            }
            None if started_since(earlier, process) => {
                used.counters = process.counters;
                used.memory_peak = process.memory_peak;
            }
            None => {}
        }
        by_process.insert(pid, used);
    }

    if let (Some(before), Some(sockets)) = (&earlier.sockets, &now.sockets) {
        for (generation, socket) in sockets {
            if let Some(used) = by_process.get_mut(&socket.pid) {
                let moved = socket
                    .bytes
                    .since(before.get(generation).map(|earlier| &earlier.bytes));
                used.network.received += moved.received;
                used.network.sent += moved.sent;
            }
        }
    }
    for (id, client) in &now.gpu_clients {
        if let Some(used) = by_process.get_mut(&client.pid) {
            let before = earlier.gpu_clients.get(id).map_or(0, |c| c.busy_ns);
            used.gpu_ns += client.busy_ns.saturating_sub(before);
        }
    }

    let mut groups: BTreeMap<u64, BTreeMap<Tool, Use>> = BTreeMap::new();
    for (pid, used) in by_process {
        let process = &now.processes[&pid];
        groups
            .entry(process.group)
            .or_default()
            .entry(process.tool.clone())
            .or_default()
            .add(&used);
    }
    for process in earlier
        .processes
        .iter()
        .filter(|(pid, process)| same_process(now, **pid, process).is_none())
        .map(|(_, process)| process)
    {
        let ended = Use {
            memory: process.memory / 2,
            memory_peak: process.memory_peak,
            ..Use::default()
        };
        groups
            .entry(process.group)
            .or_default()
            .entry(process.tool.clone())
            .or_default()
            .add(&ended);
    }
    groups
}

struct Parts {
    rows: Vec<(Part, Tool, Use)>,
    overcounted: Amounts,
}

fn split(
    total: Counters,
    gpu_ns: u64,
    gpu_energy_nj: u64,
    mut tools: BTreeMap<Tool, Use>,
    reaped: BTreeMap<Tool, u64>,
) -> Parts {
    if tools.keys().chain(reaped.keys()).all(Option::is_none) {
        let measured = tools.remove(&None).unwrap_or_default();
        let mut used = Use {
            counters: total,
            gpu_ns,
            ..measured
        };
        used.counters.energy_nj += gpu_energy_nj;
        return Parts {
            rows: vec![(Part::App, None, used)],
            overcounted: Amounts::default(),
        };
    }

    let tools_gpu_ns: u64 = tools.values().map(|used| used.gpu_ns).sum();
    for used in tools.values_mut() {
        used.gpu_ns = share(used.gpu_ns, gpu_ns, tools_gpu_ns.max(gpu_ns));
        used.counters.energy_nj += share(gpu_energy_nj, used.gpu_ns, gpu_ns);
    }

    let mut measured = Counters::default();
    let mut measured_gpu_ns = 0;
    for used in tools.values() {
        measured.add(&used.counters);
        measured_gpu_ns += used.gpu_ns;
    }
    let mut total = total;
    total.energy_nj += gpu_energy_nj;
    let mut overcounted = stored(&measured, 0).excess_over(stored(&total, 0));
    let mut finished = Use {
        counters: total.since(&measured),
        gpu_ns: gpu_ns.saturating_sub(measured_gpu_ns),
        ..Use::default()
    };

    let pool = finished.counters;
    let reaped_ns: u64 = reaped.values().sum();
    overcounted.cpu_us += (reaped_ns.saturating_sub(pool.cpu_ns) / 1000) as i64;
    for (tool, cpu_ns) in reaped {
        let cpu_ns = share(cpu_ns, pool.cpu_ns, reaped_ns.max(pool.cpu_ns));
        let cpu_performance_ns = share(pool.cpu_performance_ns, cpu_ns, pool.cpu_ns);
        let used = &mut tools.entry(tool).or_default().counters;
        used.cpu_ns += cpu_ns;
        used.cpu_performance_ns += cpu_performance_ns;
        finished.counters.cpu_ns -= cpu_ns;
        finished.counters.cpu_performance_ns -= cpu_performance_ns;
    }

    let mut rows: Vec<_> = tools
        .into_iter()
        .map(|(tool, used)| {
            let part = if tool.is_some() {
                Part::Tool
            } else {
                Part::App
            };
            (part, tool, used)
        })
        .collect();
    rows.push((Part::FinishedCommands, None, finished));
    Parts { rows, overcounted }
}

fn check_against_machine(groups_ns: u64, machine_ns: u64, some_ended: bool) -> Result<()> {
    const SLACK_NS: u64 = 3_000_000_000;
    ensure!(
        groups_ns <= machine_ns + machine_ns / 4 + SLACK_NS
            && (some_ended || machine_ns <= groups_ns.saturating_mul(4) + SLACK_NS),
        "the app totals ({:.1} CPU s) do not fit the machine total ({:.1} CPU s), so this interval was not stored. A macOS update may have changed the coalition counters",
        groups_ns as f64 / 1e9,
        machine_ns as f64 / 1e9,
    );
    Ok(())
}

pub(crate) fn fold_small(rows: Vec<AppRow>, end: i64, minutes: i64) -> Vec<AppRow> {
    let (small, mut kept): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| is_small(row, minutes));
    let mut folded = AppRow {
        end,
        app: "Small processes".into(),
        part: Part::Small,
        ..AppRow::default()
    };
    for row in small {
        folded.used += row.used;
        folded.memory += row.memory;
        folded.memory_peak += row.memory_peak;
    }
    kept.push(folded);
    kept
}

fn is_small(row: &AppRow, minutes: i64) -> bool {
    let used = &row.used;
    row.part == Part::Small
        || (used.cpu_us < SMALL_CPU_US * minutes
            && used.gpu_us < SMALL_GPU_US * minutes
            && used.disk_read + used.disk_written < SMALL_BYTES * minutes
            && used.network_in + used.network_out < SMALL_BYTES * minutes
            && row.memory < SMALL_MEMORY)
}

fn moved<K: Ord>(earlier: &BTreeMap<K, Transfer>, now: &BTreeMap<K, Transfer>) -> Transfer {
    let mut total = Transfer::default();
    for (key, transfer) in now {
        let moved = transfer.since(earlier.get(key));
        total.received += moved.received;
        total.sent += moved.sent;
    }
    total
}

pub(crate) fn share(amount: u64, part: u64, whole: u64) -> u64 {
    if whole == 0 {
        return 0;
    }
    (u128::from(amount) * u128::from(part) / u128::from(whole)) as u64
}

fn stored(counters: &Counters, gpu_ns: u64) -> Amounts {
    Amounts {
        cpu_us: (counters.cpu_ns / 1000) as i64,
        cpu_performance_us: (counters.cpu_performance_ns / 1000) as i64,
        disk_read: counters.disk_read as i64,
        disk_written: counters.disk_written as i64,
        gpu_us: (gpu_ns / 1000) as i64,
        energy_uj: (counters.energy_nj / 1000) as i64,
        ..Amounts::default()
    }
}

fn amounts(used: &Use) -> Amounts {
    Amounts {
        network_in: used.network.received as i64,
        network_out: used.network.sent as i64,
        ..stored(&used.counters, used.gpu_ns)
    }
}

fn milliseconds(seconds: f64) -> f64 {
    (seconds * 1000.0).round() / 1000.0
}

impl Counters {
    fn add(&mut self, other: &Counters) {
        self.cpu_ns += other.cpu_ns;
        self.cpu_performance_ns += other.cpu_performance_ns;
        self.disk_read += other.disk_read;
        self.disk_written += other.disk_written;
        self.energy_nj += other.energy_nj;
    }
}

impl Use {
    fn add(&mut self, other: &Use) {
        self.counters.add(&other.counters);
        self.gpu_ns += other.gpu_ns;
        self.network.received += other.network.received;
        self.network.sent += other.network.sent;
        self.memory += other.memory;
        self.memory_peak += other.memory_peak;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Program;

    const SECOND: u64 = 1_000_000_000;
    const TERMINAL: u64 = 7;

    fn at(seconds: u64, terminal_cpu: u64) -> Snapshot {
        let mut snapshot = Snapshot {
            wall_seconds: 1_000_000 + seconds as i64,
            awake_ns: seconds * SECOND,
            elapsed_ns: seconds * SECOND,
            input_idle_seconds: Some(0),
            ..Snapshot::default()
        };
        snapshot.machine.counters.cpu_ns = terminal_cpu * SECOND;
        snapshot.groups.insert(
            TERMINAL,
            Group {
                owner: Some("Terminal".into()),
                counters: cpu(terminal_cpu),
                ..Group::default()
            },
        );
        snapshot
    }

    fn cpu(seconds: u64) -> Counters {
        Counters {
            cpu_ns: seconds * SECOND,
            ..Counters::default()
        }
    }

    fn run(
        snapshot: &mut Snapshot,
        pid: u32,
        parent: u32,
        tool: &str,
        started: u64,
        own: u64,
        reaped: u64,
    ) {
        snapshot.processes.insert(
            pid,
            Process {
                started_ns: started * SECOND,
                parent,
                group: TERMINAL,
                program: Program {
                    name: tool.into(),
                    ..Program::default()
                },
                tool: Some(tool.into()),
                counters: cpu(own),
                reaped_cpu_ns: reaped * SECOND,
                ..Process::default()
            },
        );
    }

    fn cpu_seconds(sample: &Sample, part: Part, tool: Option<&str>) -> i64 {
        sample
            .apps
            .iter()
            .filter(|row| row.part == part && row.tool.as_deref() == tool)
            .map(|row| row.used.cpu_us / 1_000_000)
            .sum()
    }

    #[test]
    fn a_child_sampled_before_it_ended_is_not_counted_twice() {
        let mut before = at(100, 50);
        run(&mut before, 10, 5, "cargo", 90, 4, 20);
        run(&mut before, 11, 10, "cargo", 95, 6, 0);
        let mut after = at(160, 90);
        run(&mut after, 10, 5, "cargo", 90, 5, 55);

        let sample = between(&before, &after).unwrap();
        assert_eq!(cpu_seconds(&sample, Part::Tool, Some("cargo")), 30);
        assert_eq!(cpu_seconds(&sample, Part::FinishedCommands, None), 10);
        assert_eq!(sample.machine.unattributed.cpu_us, 0);
    }

    #[test]
    fn a_build_that_ended_with_its_whole_chain_keeps_its_name() {
        let mut before = at(100, 50);
        run(&mut before, 9, 5, "zsh", 10, 0, 0);
        run(&mut before, 10, 9, "cargo", 90, 4, 20);
        run(&mut before, 11, 10, "cargo", 95, 6, 0);
        let mut after = at(160, 90);
        run(&mut after, 9, 5, "zsh", 10, 0, 65);

        let sample = between(&before, &after).unwrap();
        assert_eq!(cpu_seconds(&sample, Part::Tool, Some("cargo")), 35);
        assert_eq!(cpu_seconds(&sample, Part::Tool, Some("zsh")), 0);
        assert_eq!(cpu_seconds(&sample, Part::FinishedCommands, None), 5);
    }

    #[test]
    fn a_process_that_ended_keeps_its_memory_peak() {
        let mut before = at(100, 50);
        run(&mut before, 10, 5, "cargo", 90, 1, 0);
        let cargo = before.processes.get_mut(&10).unwrap();
        cargo.memory = 200;
        cargo.memory_peak = 500;
        let sample = between(&before, &at(160, 60)).unwrap();
        let memory: i64 = sample.apps.iter().map(|row| row.memory).sum();
        let peak: i64 = sample.apps.iter().map(|row| row.memory_peak).sum();
        assert_eq!((memory, peak), (100, 500));
    }

    #[test]
    fn a_reused_pid_is_a_new_process_and_a_reset_counter_counts_from_zero() {
        let mut before = at(100, 50);
        run(&mut before, 10, 5, "make", 90, 30, 0);
        run(&mut before, 12, 5, "sh", 20, 1, 40);
        let mut after = at(160, 70);
        run(&mut after, 10, 5, "make", 130, 8, 0);
        run(&mut after, 12, 5, "sh", 20, 1, 3);

        let sample = between(&before, &after).unwrap();
        assert_eq!(cpu_seconds(&sample, Part::Tool, Some("make")), 8);
        assert_eq!(cpu_seconds(&sample, Part::Tool, Some("sh")), 3);
    }

    #[test]
    fn tools_that_exceed_their_app_are_reported_as_overcounted() {
        let mut before = at(100, 50);
        run(&mut before, 10, 5, "make", 90, 1, 0);
        let mut after = at(160, 60);
        run(&mut after, 10, 5, "make", 90, 9, 7);

        let sample = between(&before, &after).unwrap();
        assert_eq!(cpu_seconds(&sample, Part::Tool, Some("make")), 10);
        assert_eq!(sample.machine.overcounted.cpu_us, 5_000_000);
        assert_eq!(sample.machine.unattributed.cpu_us, 0);
    }

    #[test]
    fn use_no_app_explains_stays_unattributed_even_when_negative() {
        let mut before = at(100, 50);
        let mut after = at(160, 60);
        after.machine.counters.cpu_ns = 61 * SECOND;
        before.machine.energy_nj = Some(0);
        after.machine.energy_nj = Some(3 * SECOND);
        after.groups.get_mut(&TERMINAL).unwrap().counters.energy_nj = 5 * SECOND;

        let machine = between(&before, &after).unwrap().machine;
        assert_eq!(machine.unattributed.cpu_us, 1_000_000);
        assert_eq!(machine.unattributed.energy_uj, -2_000_000);
    }

    #[test]
    fn a_socket_counts_only_what_it_moved_since_the_last_sample() {
        let socket = |received| crate::snapshot::Socket {
            pid: 10,
            bytes: Transfer { received, sent: 0 },
        };
        let mut before = at(100, 50);
        run(&mut before, 10, 5, "curl", 90, 1, 0);
        before.sockets = Some([(1, socket(9_000_000)), (2, socket(500))].into());
        let mut after = at(160, 60);
        run(&mut after, 10, 5, "curl", 90, 2, 0);
        after.sockets = Some([(2, socket(700)), (3, socket(4_000_000))].into());

        let sample = between(&before, &after).unwrap();
        let received: i64 = sample.apps.iter().map(|row| row.used.network_in).sum();
        assert_eq!(received, 4_000_200);
    }

    #[test]
    fn idle_and_capacity_count_awake_time_only() {
        let before = at(100, 50);
        let mut after = at(2100, 60);
        after.awake_ns = 160 * SECOND;
        after.input_idle_seconds = Some(400);
        let machine = between(&before, &after).unwrap().machine;
        assert!(machine.idle);
        assert_eq!(machine.awake_seconds, 60.0);
        assert_eq!(machine.end - machine.start, 2000);

        after.input_idle_seconds = Some(299);
        assert!(!between(&before, &after).unwrap().machine.idle);
        after.awake_ns = 700 * SECOND;
        after.input_idle_seconds = Some(400);
        assert!(!between(&before, &after).unwrap().machine.idle);
    }

    #[test]
    fn a_busy_app_that_quit_leaves_its_use_unattributed() {
        let mut before = at(100, 50);
        before.groups.insert(3, Group::default());
        let mut after = at(160, 51);
        after.machine.counters.cpu_ns = 90 * SECOND;
        let machine = between(&before, &after).unwrap().machine;
        assert_eq!(machine.unattributed.cpu_us, 39_000_000);

        before.groups.remove(&3);
        assert!(between(&before, &after).is_err());
    }

    #[test]
    fn app_totals_that_cannot_be_true_are_refused() {
        let before = at(100, 50);
        let mut after = at(160, 60);
        after.groups.get_mut(&TERMINAL).unwrap().counters = cpu(5000);
        assert!(between(&before, &after).is_err());
    }
}
