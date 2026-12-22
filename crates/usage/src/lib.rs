mod attribution;
mod collector;
mod combine;
mod history;
mod interval;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod program;
mod recording;
mod report;
mod row;
mod snapshot;
mod state;
mod waste;

pub use collector::collect;
pub use combine::combine;
pub use history::{Failure, History, system_directory};
pub use recording::{Peaks, RecordedApp, Recording, RecordingReport, Recordings};
pub fn quittable_programs() -> std::collections::BTreeSet<String> {
    #[cfg(target_os = "macos")]
    return macos::quittable_programs();
    #[cfg(target_os = "linux")]
    return linux::quittable_programs();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    Default::default()
}

pub use report::{AppUse, IdleUse, Kind, MemoryUse, Period, Report, Resource, report};
pub use row::{
    Amounts, AppRow, Busiest, Capacity, MachineRow, Memory, MinuteRates, Part, Sample, Unmeasured,
};
pub use waste::{IDLE_CPU_CORES_LIMIT, IDLE_WRITTEN_PER_SECOND_LIMIT, Waste, idle_waste};
