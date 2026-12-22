use crate::report::{awake_of, divided, totals};
use crate::row::{Part, Sample};

pub const IDLE_CPU_CORES_LIMIT: f64 = 0.10;
pub const IDLE_GPU_SHARE_LIMIT: f64 = 0.10;
pub const IDLE_WRITTEN_PER_SECOND_LIMIT: f64 = 1_000_000.0;
pub const LEAST_IDLE_SECONDS: f64 = 1800.0;

const NOT_AN_APP: &str = "Ended jobs";

#[derive(Debug, Clone, PartialEq)]
pub struct Waste {
    pub app: String,
    pub tool: Option<String>,
    pub idle_seconds: f64,
    pub cpu_cores: f64,
    pub gpu_share: f64,
    pub written_per_second: f64,
}

pub fn idle_waste(samples: &[Sample]) -> Vec<Waste> {
    let idle: Vec<&Sample> = samples.iter().filter(|s| s.machine.idle).collect();
    let awake = awake_of(&idle);
    if awake < LEAST_IDLE_SECONDS {
        return Vec::new();
    }
    let by_tool = totals(&idle, |row| (row.app.clone(), row.tool.clone()));
    let mut found: Vec<Waste> = totals(&idle, |row| (row.part == Part::Small, row.app.clone()))
        .into_iter()
        .filter(|((small, app), _)| !small && app != NOT_AN_APP)
        .map(|((_, app), total)| {
            let rate = |amount: i64| divided(amount as f64, awake);
            let tool = by_tool
                .iter()
                .filter(|((name, _), _)| *name == app)
                .max_by_key(|(_, part)| (part.used.cpu_us, part.used.disk_written))
                .and_then(|((_, tool), _)| tool.clone());
            Waste {
                tool,
                idle_seconds: awake,
                cpu_cores: rate(total.used.cpu_us) / 1e6,
                gpu_share: rate(total.used.gpu_us) / 1e6,
                written_per_second: rate(total.used.disk_written),
                app,
            }
        })
        .filter(|waste| {
            waste.cpu_cores >= IDLE_CPU_CORES_LIMIT
                || waste.gpu_share >= IDLE_GPU_SHARE_LIMIT
                || waste.written_per_second >= IDLE_WRITTEN_PER_SECOND_LIMIT
        })
        .collect();
    found.sort_by(|a, b| b.cpu_cores.total_cmp(&a.cpu_cores));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::{Amounts, AppRow, MachineRow};

    fn sample(seconds: f64, idle: bool, cpu_cores: f64) -> Sample {
        Sample {
            machine: MachineRow {
                awake_seconds: seconds,
                idle,
                ..MachineRow::default()
            },
            apps: vec![AppRow {
                app: "Notes".into(),
                used: Amounts {
                    cpu_us: (seconds * cpu_cores * 1e6) as i64,
                    ..Amounts::default()
                },
                ..AppRow::default()
            }],
        }
    }

    #[test]
    fn only_use_while_idle_counts_and_only_after_enough_idle_time() {
        assert!(idle_waste(&[sample(600.0, true, 1.0)]).is_empty());
        assert!(idle_waste(&[sample(3600.0, true, 0.05), sample(3600.0, false, 4.0)]).is_empty());
        let found = idle_waste(&[sample(3600.0, true, 0.5)]);
        assert_eq!(found[0].app, "Notes");
        assert_eq!(found[0].cpu_cores, 0.5);
    }
}
