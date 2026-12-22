use std::ops::{AddAssign, Sub};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub machine: MachineRow,
    pub apps: Vec<AppRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "row", rename_all = "snake_case")]
pub enum Row {
    App(AppRow),
    Machine(Box<MachineRow>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    #[default]
    App,
    Tool,
    FinishedCommands,
    Small,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppRow {
    pub end: i64,
    pub app: String,
    pub part: Part,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(flatten)]
    pub used: Amounts,
    #[serde(skip_serializing_if = "is_zero")]
    pub memory: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub memory_peak: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Amounts {
    #[serde(skip_serializing_if = "is_zero")]
    pub cpu_us: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub cpu_performance_us: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub disk_read: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub disk_written: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub network_in: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub network_out: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub gpu_us: i64,
    #[serde(skip_serializing_if = "is_zero")]
    pub energy_uj: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MachineRow {
    pub start: i64,
    pub end: i64,
    pub awake_seconds: f64,
    pub idle: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_idle_seconds: Option<u64>,
    pub capacity: Capacity,
    pub used: Amounts,
    pub unattributed: Amounts,
    pub overcounted: Amounts,
    pub memory: Memory,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_percent: Option<u32>,
    #[serde(skip_serializing_if = "is_zero")]
    pub ended_groups: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmeasured: Vec<Unmeasured>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busiest: Option<Busiest>,
    #[serde(skip_serializing_if = "MinuteRates::is_empty")]
    pub minute_rates: MinuteRates,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MinuteRates {
    pub awake_seconds: Vec<f64>,
    pub cpu_cores: Vec<f64>,
    pub gpu_share: Vec<f64>,
    pub memory: Vec<i64>,
    pub disk_per_second: Vec<i64>,
    pub network_per_second: Vec<i64>,
    pub watts: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unmeasured {
    GpuTotal,
    EnergyTotal,
    Network,
    Input,
    Gpu,
    AppEnergy,
    AppCoreSplit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capacity {
    pub performance_cores: u32,
    pub efficiency_cores: u32,
    pub memory: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub used: i64,
    pub used_peak: i64,
    pub compressed: i64,
    pub compressed_peak: i64,
    pub before_compression: i64,
    pub swap: i64,
    pub swap_peak: i64,
    pub unattributed: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Busiest {
    pub cpu_cores: f64,
    pub gpu_share: f64,
    pub memory: i64,
    pub disk_per_second: i64,
    pub network_per_second: i64,
    pub watts: f64,
}

impl MinuteRates {
    pub fn is_empty(&self) -> bool {
        self.awake_seconds.is_empty()
    }

    pub(crate) fn push(&mut self, awake_seconds: f64, rates: Busiest) {
        self.awake_seconds.push(awake_seconds);
        self.cpu_cores.push(rates.cpu_cores);
        self.gpu_share.push(rates.gpu_share);
        self.memory.push(rates.memory);
        self.disk_per_second.push(rates.disk_per_second);
        self.network_per_second.push(rates.network_per_second);
        self.watts.push(rates.watts);
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (f64, Busiest)> + '_ {
        (0..self.awake_seconds.len()).filter_map(|minute| {
            let rates = Busiest {
                cpu_cores: *self.cpu_cores.get(minute)?,
                gpu_share: *self.gpu_share.get(minute)?,
                memory: *self.memory.get(minute)?,
                disk_per_second: *self.disk_per_second.get(minute)?,
                network_per_second: *self.network_per_second.get(minute)?,
                watts: *self.watts.get(minute)?,
            };
            Some((self.awake_seconds[minute], rates))
        })
    }
}

impl Amounts {
    fn each(self, other: Self, apply: impl Fn(i64, i64) -> i64) -> Self {
        Self {
            cpu_us: apply(self.cpu_us, other.cpu_us),
            cpu_performance_us: apply(self.cpu_performance_us, other.cpu_performance_us),
            disk_read: apply(self.disk_read, other.disk_read),
            disk_written: apply(self.disk_written, other.disk_written),
            network_in: apply(self.network_in, other.network_in),
            network_out: apply(self.network_out, other.network_out),
            gpu_us: apply(self.gpu_us, other.gpu_us),
            energy_uj: apply(self.energy_uj, other.energy_uj),
        }
    }

    pub fn excess_over(self, limit: Self) -> Self {
        self.each(limit, |used, limit| (used - limit).max(0))
    }
}

impl AddAssign for Amounts {
    fn add_assign(&mut self, other: Self) {
        *self = self.each(other, |a, b| a + b);
    }
}

impl Sub for Amounts {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        self.each(other, |a, b| a - b)
    }
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}
