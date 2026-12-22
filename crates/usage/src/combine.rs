use std::collections::{BTreeMap, BTreeSet};

use crate::row::{Amounts, AppRow, Busiest, MachineRow, Memory, Sample, Unmeasured};

pub fn combine(samples: &[Sample]) -> Option<Sample> {
    let last = samples.last()?;
    let awake: f64 = samples.iter().map(|s| s.machine.awake_seconds).sum();
    let end = last.machine.end;

    let mut apps: BTreeMap<_, (AppRow, f64)> = BTreeMap::new();
    for sample in samples {
        for app in &sample.apps {
            let key = (app.app.clone(), app.part, app.tool.clone());
            let (total, memory_seconds) = apps.entry(key).or_insert_with(|| {
                let empty = AppRow {
                    end,
                    used: Amounts::default(),
                    memory: 0,
                    ..app.clone()
                };
                (empty, 0.0)
            });
            total.used += app.used;
            total.memory_peak = total.memory_peak.max(app.memory_peak);
            *memory_seconds += app.memory as f64 * sample.machine.awake_seconds;
        }
    }
    let apps = apps
        .into_values()
        .map(|(mut app, memory_seconds)| {
            app.memory = ratio(memory_seconds, awake) as i64;
            app
        })
        .collect();

    let average = |level: fn(&Memory) -> i64| {
        let weighted = samples
            .iter()
            .map(|s| level(&s.machine.memory) as f64 * s.machine.awake_seconds)
            .sum();
        ratio(weighted, awake) as i64
    };
    let peak = |level: fn(&Memory) -> i64| {
        samples
            .iter()
            .map(|s| level(&s.machine.memory))
            .max()
            .unwrap_or_default()
    };
    let mut machine = MachineRow {
        start: samples.iter().map(|s| s.machine.start).min()?,
        end,
        awake_seconds: awake,
        idle: samples.iter().all(|s| s.machine.idle),
        capacity: last.machine.capacity,
        memory: Memory {
            used: average(|m| m.used),
            used_peak: peak(|m| m.used_peak),
            compressed: average(|m| m.compressed),
            compressed_peak: peak(|m| m.compressed_peak),
            before_compression: average(|m| m.before_compression),
            swap: average(|m| m.swap),
            swap_peak: peak(|m| m.swap_peak),
            unattributed: average(|m| m.unattributed),
        },
        unmeasured: samples
            .iter()
            .flat_map(|s| s.machine.unmeasured.iter().copied())
            .collect::<BTreeSet<Unmeasured>>()
            .into_iter()
            .collect(),
        busiest: Some(busiest(samples)),
        ..MachineRow::default()
    };
    for sample in samples {
        machine.used += sample.machine.used;
        machine.unattributed += sample.machine.unattributed;
        machine.overcounted += sample.machine.overcounted;
        machine.ended_groups += sample.machine.ended_groups;
    }
    Some(Sample { machine, apps })
}

fn busiest(samples: &[Sample]) -> Busiest {
    let rates: Vec<Busiest> = samples.iter().map(|s| rate(&s.machine)).collect();
    let high = |value: fn(&Busiest) -> f64| {
        let mut values: Vec<f64> = rates.iter().map(value).collect();
        values.sort_by(f64::total_cmp);
        values[(values.len() * 95).div_ceil(100) - 1]
    };
    Busiest {
        cpu_cores: high(|r| r.cpu_cores),
        gpu_share: high(|r| r.gpu_share),
        memory: high(|r| r.memory as f64) as i64,
        disk_per_second: high(|r| r.disk_per_second as f64) as i64,
        network_per_second: high(|r| r.network_per_second as f64) as i64,
        watts: high(|r| r.watts),
    }
}

pub(crate) fn rate(machine: &MachineRow) -> Busiest {
    if let Some(busiest) = machine.busiest {
        return busiest;
    }
    let used = &machine.used;
    let per_second = |amount: i64| ratio(amount as f64, machine.awake_seconds);
    let thousandths = |value: f64| (value * 1000.0).round() / 1000.0;
    Busiest {
        cpu_cores: thousandths(per_second(used.cpu_us) / 1e6),
        gpu_share: thousandths(per_second(used.gpu_us) / 1e6),
        memory: machine.memory.used,
        disk_per_second: per_second(used.disk_read + used.disk_written) as i64,
        network_per_second: per_second(used.network_in + used.network_out) as i64,
        watts: thousandths(per_second(used.energy_uj) / 1e6),
    }
}

fn ratio(amount: f64, whole: f64) -> f64 {
    if whole > 0.0 { amount / whole } else { 0.0 }
}
