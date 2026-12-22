use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::combine::minute_rates;
use crate::history::History;
use crate::row::{Amounts, AppRow, Capacity, Part, Sample, Unmeasured};

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Hour,
    Day,
    Week,
    Month,
    Quarter,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Energy,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Report {
    pub from: i64,
    pub to: i64,
    pub awake_seconds: f64,
    pub idle_seconds: f64,
    pub idle_known: bool,
    pub cores: u32,
    pub resources: Vec<Resource>,
    pub memory: MemoryUse,
    pub apps: Vec<AppUse>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Resource {
    pub kind: Kind,
    pub capacity: Option<f64>,
    pub average: Option<f64>,
    pub busy: Option<f64>,
    pub left: Option<f64>,
    pub idle: Option<f64>,
    pub unattributed: Option<f64>,
    pub unattributed_total: Option<f64>,
    pub total: Option<f64>,
    pub apps_only: bool,
    pub partly_measured: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MemoryUse {
    pub capacity: i64,
    pub used: i64,
    pub used_peak: i64,
    pub compressed: i64,
    pub compressed_peak: i64,
    pub swap: i64,
    pub swap_peak: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppUse {
    pub name: String,
    pub context: Option<String>,
    pub cpu_seconds: f64,
    pub cpu_cores: f64,
    pub cpu_share: f64,
    pub gpu_seconds: f64,
    pub gpu_share: f64,
    pub memory: i64,
    pub memory_peak: i64,
    pub disk_read: i64,
    pub disk_written: i64,
    pub network: Option<i64>,
    pub energy_joules: Option<f64>,
    pub idle: Option<IdleUse>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IdleUse {
    pub cpu_cores: f64,
    pub gpu_share: f64,
    pub memory: i64,
    pub disk_per_second: f64,
    pub network_per_second: f64,
    pub watts: f64,
}

#[derive(Debug, Default)]
pub(crate) struct Totals {
    pub used: Amounts,
    memory_seconds: f64,
    pub memory_peak: i64,
}

pub(crate) type Identity = (String, Option<String>);

impl Period {
    pub const ALL: [Self; 5] = [
        Self::Hour,
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Quarter,
    ];

    pub fn seconds(self) -> i64 {
        match self {
            Self::Hour => HOUR,
            Self::Day => DAY,
            Self::Week => 7 * DAY,
            Self::Month => 30 * DAY,
            Self::Quarter => 90 * DAY,
        }
    }
}

impl History {
    pub fn period(&self, period: Period, now: i64) -> Result<Vec<Sample>> {
        let from = now - period.seconds();
        if period.seconds() <= DAY {
            return self.minutes(from, now);
        }
        let mut samples = self.hours(from, now)?;
        let combined_to = samples.iter().map(|s| s.machine.end).max();
        samples.extend(self.minutes(combined_to.unwrap_or(from), now)?);
        Ok(samples)
    }
}

pub fn report(samples: &[Sample]) -> Option<Report> {
    let all: Vec<&Sample> = samples.iter().collect();
    let last = all.iter().max_by_key(|s| s.machine.end)?;
    let capacity = last.machine.capacity;
    let awake = awake_of(&all);
    let idle: Vec<&Sample> = all.iter().copied().filter(|s| s.machine.idle).collect();
    Some(Report {
        from: all.iter().map(|s| s.machine.start).min()?,
        to: last.machine.end,
        awake_seconds: awake,
        idle_seconds: awake_of(&idle),
        idle_known: all.iter().any(|s| !missing(s, Unmeasured::Input)),
        cores: cores(capacity),
        resources: [
            Kind::Cpu,
            Kind::Memory,
            Kind::Gpu,
            Kind::Disk,
            Kind::Network,
            Kind::Energy,
        ]
        .into_iter()
        .map(|kind| resource(kind, &all, capacity))
        .collect(),
        memory: memory_use(&all, capacity),
        apps: apps(&all, &idle, cores(capacity)),
    })
}

fn resource(kind: Kind, all: &[&Sample], capacity: Capacity) -> Resource {
    let gap = match kind {
        Kind::Gpu => Some(Unmeasured::GpuTotal),
        Kind::Network => Some(Unmeasured::Network),
        Kind::Energy => Some(Unmeasured::EnergyTotal),
        Kind::Cpu | Kind::Memory | Kind::Disk => None,
    };
    let apps_only =
        kind != Kind::Network && gap.is_some_and(|gap| all.iter().all(|s| missing(s, gap)));
    let nothing_known = match kind {
        Kind::Network => Some(Unmeasured::Network),
        Kind::Gpu => Some(Unmeasured::Gpu),
        _ => None,
    };
    let measured: Vec<&Sample> = all
        .iter()
        .copied()
        .filter(|s| nothing_known.is_none_or(|gap| !missing(s, gap)))
        .collect();
    let whole: Vec<&Sample> = measured
        .iter()
        .copied()
        .filter(|s| gap.is_none_or(|gap| !missing(s, gap)))
        .collect();
    let compared: Vec<&Sample> = whole
        .iter()
        .copied()
        .filter(|s| kind != Kind::Energy || !missing(s, Unmeasured::AppEnergy))
        .collect();
    let active: Vec<&Sample> = measured
        .iter()
        .copied()
        .filter(|s| !s.machine.idle)
        .collect();
    let idle: Vec<&Sample> = measured
        .iter()
        .copied()
        .filter(|s| s.machine.idle)
        .collect();
    let capacity = match kind {
        Kind::Cpu => Some(f64::from(cores(capacity))),
        Kind::Memory => Some(capacity.memory as f64),
        Kind::Gpu => Some(1.0),
        Kind::Disk | Kind::Network | Kind::Energy => None,
    };
    let busy = percentile_95(&active, kind);
    Resource {
        kind,
        capacity,
        average: average(&measured, |s| mean_level(s, kind)),
        busy,
        left: capacity
            .zip(busy)
            .map(|(capacity, busy)| (capacity - busy).max(0.0)),
        idle: average(&idle, |s| mean_level(s, kind)),
        unattributed: average(&compared, |s| unattributed(s, kind)),
        unattributed_total: (kind != Kind::Memory && !compared.is_empty()).then(|| {
            compared
                .iter()
                .map(|s| amount(&s.machine.unattributed, kind))
                .sum()
        }),
        total: (kind != Kind::Memory && !measured.is_empty())
            .then(|| measured.iter().map(|s| amount(&s.machine.used, kind)).sum()),
        apps_only,
        partly_measured: !measured.is_empty()
            && (measured.len() < all.len() || (!apps_only && whole.len() < measured.len())),
    }
}

pub(crate) fn mean_level(sample: &Sample, kind: Kind) -> f64 {
    let machine = &sample.machine;
    match kind {
        Kind::Memory => machine.memory.used as f64,
        _ => divided(amount(&machine.used, kind), machine.awake_seconds),
    }
}

fn amount(used: &Amounts, kind: Kind) -> f64 {
    match kind {
        Kind::Cpu => used.cpu_us as f64 / 1e6,
        Kind::Gpu => used.gpu_us as f64 / 1e6,
        Kind::Disk => (used.disk_read + used.disk_written) as f64,
        Kind::Network => (used.network_in + used.network_out) as f64,
        Kind::Energy => used.energy_uj as f64 / 1e6,
        Kind::Memory => 0.0,
    }
}

fn unattributed(sample: &Sample, kind: Kind) -> f64 {
    let machine = &sample.machine;
    match kind {
        Kind::Memory => machine.memory.unattributed as f64,
        _ => divided(amount(&machine.unattributed, kind), machine.awake_seconds),
    }
}

fn percentile_95(samples: &[&Sample], kind: Kind) -> Option<f64> {
    let mut values: Vec<(f64, f64)> = samples
        .iter()
        .flat_map(|s| minute_rates(&s.machine))
        .map(|(awake_seconds, rates)| {
            let value = match kind {
                Kind::Cpu => rates.cpu_cores,
                Kind::Memory => rates.memory as f64,
                Kind::Gpu => rates.gpu_share,
                Kind::Disk => rates.disk_per_second as f64,
                Kind::Network => rates.network_per_second as f64,
                Kind::Energy => rates.watts,
            };
            (value, awake_seconds)
        })
        .collect();
    values.sort_by(|a, b| a.0.total_cmp(&b.0));
    let reach = values.iter().map(|(_, weight)| weight).sum::<f64>() * 0.95;
    let mut passed = 0.0;
    values
        .iter()
        .find(|(_, weight)| {
            passed += weight;
            passed >= reach - 1e-9
        })
        .map(|(value, _)| *value)
}

fn average(samples: &[&Sample], value: impl Fn(&Sample) -> f64) -> Option<f64> {
    let awake = awake_of(samples);
    (awake > 0.0).then(|| {
        samples
            .iter()
            .map(|s| value(s) * s.machine.awake_seconds)
            .sum::<f64>()
            / awake
    })
}

fn memory_use(all: &[&Sample], capacity: Capacity) -> MemoryUse {
    let mean =
        |value: fn(&Sample) -> i64| average(all, |s| value(s) as f64).unwrap_or_default() as i64;
    let top = |value: fn(&Sample) -> i64| all.iter().map(|s| value(s)).max().unwrap_or_default();
    MemoryUse {
        capacity: capacity.memory,
        used: mean(|s| s.machine.memory.used),
        used_peak: top(|s| s.machine.memory.used_peak),
        compressed: mean(|s| s.machine.memory.compressed),
        compressed_peak: top(|s| s.machine.memory.compressed_peak),
        swap: mean(|s| s.machine.memory.swap),
        swap_peak: top(|s| s.machine.memory.swap_peak),
    }
}

fn apps(all: &[&Sample], idle: &[&Sample], cores: u32) -> Vec<AppUse> {
    let awake = awake_of(all);
    let idle_awake = awake_of(idle);
    let network_known = all.iter().any(|s| !missing(s, Unmeasured::Network));
    let energy_known = all.iter().any(|s| !missing(s, Unmeasured::AppEnergy));
    let idle_totals = totals(idle, identity);
    totals(all, identity)
        .into_iter()
        .map(|((name, context), total)| {
            let used = total.used;
            let at_idle = (idle_awake > 0.0).then(|| {
                idle_totals
                    .get(&(name.clone(), context.clone()))
                    .map(|total| idle_use(total, idle_awake))
                    .unwrap_or_default()
            });
            let cpu_seconds = used.cpu_us as f64 / 1e6;
            let gpu_seconds = used.gpu_us as f64 / 1e6;
            let cpu_cores = divided(cpu_seconds, awake);
            AppUse {
                name,
                context,
                cpu_seconds,
                cpu_cores,
                cpu_share: divided(cpu_cores, f64::from(cores)),
                gpu_seconds,
                gpu_share: divided(gpu_seconds, awake),
                memory: total.memory(awake),
                memory_peak: total.memory_peak,
                disk_read: used.disk_read,
                disk_written: used.disk_written,
                network: network_known.then_some(used.network_in + used.network_out),
                energy_joules: energy_known.then_some(used.energy_uj as f64 / 1e6),
                idle: at_idle,
            }
        })
        .collect()
}

fn idle_use(total: &Totals, awake: f64) -> IdleUse {
    let used = &total.used;
    let rate = |amount: i64| divided(amount as f64, awake);
    IdleUse {
        cpu_cores: rate(used.cpu_us) / 1e6,
        gpu_share: rate(used.gpu_us) / 1e6,
        memory: total.memory(awake),
        disk_per_second: rate(used.disk_read + used.disk_written),
        network_per_second: rate(used.network_in + used.network_out),
        watts: rate(used.energy_uj) / 1e6,
    }
}

impl Totals {
    pub(crate) fn memory(&self, awake: f64) -> i64 {
        divided(self.memory_seconds, awake) as i64
    }
}

pub(crate) fn totals<K: Ord + Clone>(
    samples: &[&Sample],
    key: impl Fn(&AppRow) -> K,
) -> BTreeMap<K, Totals> {
    let mut totals: BTreeMap<K, Totals> = BTreeMap::new();
    for sample in samples {
        let mut peaks: BTreeMap<K, i64> = BTreeMap::new();
        for app in &sample.apps {
            let key = key(app);
            *peaks.entry(key.clone()).or_default() += app.memory_peak;
            let total = totals.entry(key).or_default();
            total.used += app.used;
            total.memory_seconds += app.memory as f64 * sample.machine.awake_seconds;
        }
        for (key, peak) in peaks {
            if let Some(total) = totals.get_mut(&key) {
                total.memory_peak = total.memory_peak.max(peak);
            }
        }
    }
    totals
}

pub(crate) fn identity(row: &AppRow) -> Identity {
    match (row.part, &row.tool) {
        (Part::Tool, Some(tool)) => (tool.clone(), Some(row.app.clone())),
        (Part::FinishedCommands, _) => (format!("{}, finished commands", row.app), None),
        _ => (row.app.clone(), None),
    }
}

pub(crate) fn awake_of(samples: &[&Sample]) -> f64 {
    samples.iter().map(|s| s.machine.awake_seconds).sum()
}

pub(crate) fn missing(sample: &Sample, what: Unmeasured) -> bool {
    sample.machine.unmeasured.contains(&what)
}

fn cores(capacity: Capacity) -> u32 {
    capacity.performance_cores + capacity.efficiency_cores
}

pub(crate) fn divided(amount: f64, whole: f64) -> f64 {
    if whole > 0.0 { amount / whole } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::{Busiest, MachineRow};

    fn minute(cpu_seconds: i64, idle: bool, unmeasured: Vec<Unmeasured>) -> Sample {
        Sample {
            machine: MachineRow {
                end: 60,
                awake_seconds: 60.0,
                idle,
                capacity: Capacity {
                    performance_cores: 4,
                    efficiency_cores: 4,
                    memory: 1000,
                },
                used: Amounts {
                    cpu_us: cpu_seconds * 1_000_000,
                    ..Amounts::default()
                },
                unmeasured,
                ..MachineRow::default()
            },
            apps: Vec::new(),
        }
    }

    fn of(report: &Report, kind: Kind) -> &Resource {
        report.resources.iter().find(|r| r.kind == kind).unwrap()
    }

    #[test]
    fn headroom_ignores_idle_minutes_and_the_busiest_twentieth() {
        let mut samples: Vec<Sample> = (0..19).map(|_| minute(60, false, Vec::new())).collect();
        samples.push(minute(480, false, Vec::new()));
        samples.extend((0..40).map(|_| minute(420, true, Vec::new())));
        let report = report(&samples).unwrap();
        assert_eq!(of(&report, Kind::Cpu).busy, Some(1.0));
        assert_eq!(of(&report, Kind::Cpu).left, Some(7.0));
    }

    #[test]
    fn an_hour_row_averages_its_use_and_not_its_busiest_minute() {
        let mut hour = minute(60, false, Vec::new());
        hour.machine.busiest = Some(Busiest {
            cpu_cores: 6.0,
            ..Busiest::default()
        });
        let report = report(&[hour]).unwrap();
        assert_eq!(of(&report, Kind::Cpu).average, Some(1.0));
        assert_eq!(of(&report, Kind::Cpu).busy, Some(6.0));
    }

    #[test]
    fn busy_time_is_the_same_from_minutes_and_from_combined_hours() {
        let samples: Vec<Sample> = (0..180)
            .map(|minute_of| {
                minute(
                    if minute_of < 60 { minute_of * 8 } else { 30 },
                    false,
                    Vec::new(),
                )
            })
            .collect();
        let hours: Vec<Sample> = samples
            .chunks(60)
            .filter_map(crate::combine::combine)
            .collect();
        assert_eq!(hours.len(), 3);
        for kind in [Kind::Cpu, Kind::Memory] {
            let from_minutes = report(&samples).unwrap();
            let from_hours = report(&hours).unwrap();
            assert_eq!(of(&from_minutes, kind).busy, of(&from_hours, kind).busy);
        }
    }

    #[test]
    fn an_unmeasured_resource_has_no_figures_instead_of_zero() {
        let samples = [minute(
            1,
            false,
            vec![Unmeasured::Network, Unmeasured::GpuTotal],
        )];
        let report = report(&samples).unwrap();
        let network = of(&report, Kind::Network);
        assert_eq!(
            (network.average, network.busy, network.total),
            (None, None, None)
        );
        assert_eq!(of(&report, Kind::Gpu).unattributed, None);
    }
}
