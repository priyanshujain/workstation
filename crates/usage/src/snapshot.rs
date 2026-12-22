use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::row::Unmeasured;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub boot: String,
    pub wall_seconds: i64,
    pub awake_ns: u64,
    pub elapsed_ns: u64,
    pub input_idle_seconds: Option<u64>,
    pub machine: Machine,
    pub groups: BTreeMap<u64, Group>,
    pub processes: BTreeMap<u32, Process>,
    pub sockets: Option<BTreeMap<u64, Socket>>,
    pub gpu_clients: BTreeMap<u64, GpuClient>,
    pub last_input: Option<i64>,
    pub enclosing: BTreeMap<u64, Counters>,
    pub disk_ahead: BTreeMap<u64, DiskAhead>,
    pub unmeasured: Vec<Unmeasured>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DiskAhead {
    pub last_minute: Transfer,
    pub minute_before: Transfer,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub performance_cores: u32,
    pub efficiency_cores: u32,
    pub counters: Counters,
    pub energy_nj: Option<u64>,
    pub gpu_percent: Option<u32>,
    pub memory_capacity: u64,
    pub memory_used: u64,
    pub memory_compressed: u64,
    pub memory_before_compression: u64,
    pub swap_used: u64,
    pub disks: BTreeMap<u64, Transfer>,
    pub interfaces: BTreeMap<String, Transfer>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Counters {
    pub cpu_ns: u64,
    pub cpu_performance_ns: u64,
    pub disk_read: u64,
    pub disk_written: u64,
    pub energy_nj: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    pub received: u64,
    pub sent: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub owner: Option<String>,
    pub counters: Counters,
    pub gpu_ns: u64,
    pub gpu_energy_nj: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Process {
    pub started_ns: u64,
    pub parent: u32,
    pub process_group: u32,
    pub group: u64,
    pub command: String,
    pub program: Program,
    pub tool: Option<String>,
    pub counters: Counters,
    pub disk_with_reaped: Option<Transfer>,
    pub reaped_cpu_ns: u64,
    pub memory: u64,
    pub memory_peak: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    pub bundle: Option<String>,
    pub component: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Socket {
    pub pid: u32,
    pub bytes: Transfer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct GpuClient {
    pub pid: u32,
    pub busy_ns: u64,
}

impl Program {
    pub fn label(&self) -> &str {
        self.bundle.as_deref().unwrap_or(&self.name)
    }
}

impl Counters {
    pub fn since(&self, earlier: &Counters) -> Counters {
        Counters {
            cpu_ns: self.cpu_ns.saturating_sub(earlier.cpu_ns),
            cpu_performance_ns: self
                .cpu_performance_ns
                .saturating_sub(earlier.cpu_performance_ns),
            disk_read: self.disk_read.saturating_sub(earlier.disk_read),
            disk_written: self.disk_written.saturating_sub(earlier.disk_written),
            energy_nj: self.energy_nj.saturating_sub(earlier.energy_nj),
        }
    }
}

impl Transfer {
    pub fn since(&self, earlier: Option<&Transfer>) -> Transfer {
        let after_reset = |now: u64, before: u64| now.checked_sub(before).unwrap_or(now);
        let earlier = earlier.copied().unwrap_or_default();
        Transfer {
            received: after_reset(self.received, earlier.received),
            sent: after_reset(self.sent, earlier.sent),
        }
    }
}
