use std::collections::BTreeSet;

use crate::attribution::SHELLS;
use crate::report::{awake_of, divided, totals};
use crate::row::{Part, Sample};

pub const IDLE_CPU_CORES_LIMIT: f64 = 0.25;
pub const IDLE_GPU_SHARE_LIMIT: f64 = 0.10;
pub const IDLE_WRITTEN_PER_SECOND_LIMIT: f64 = 1_000_000.0;
pub const LEAST_IDLE_SECONDS: f64 = 1800.0;

const NOT_AN_APP: &str = "Ended jobs";
const CONTAINER: &str = "Container ";
const TERMINAL_LOGIN: &str = "login";

#[derive(Debug, Clone, PartialEq)]
pub struct Waste {
    pub app: String,
    pub tool: Option<String>,
    pub idle_seconds: f64,
    pub cpu_cores: f64,
    pub gpu_share: f64,
    pub written_per_second: f64,
}

pub fn idle_waste(samples: &[Sample], can_be_quit: &BTreeSet<String>) -> Vec<Waste> {
    let terminals: BTreeSet<&str> = samples
        .iter()
        .flat_map(|s| &s.apps)
        .filter(|row| {
            row.tool
                .as_deref()
                .is_some_and(|tool| tool == TERMINAL_LOGIN || SHELLS.contains(&tool))
        })
        .map(|row| row.app.as_str())
        .collect();
    let idle: Vec<&Sample> = samples.iter().filter(|s| s.machine.idle).collect();
    let awake = awake_of(&idle);
    if awake < LEAST_IDLE_SECONDS {
        return Vec::new();
    }
    let by_tool = totals(&idle, |row| (row.app.clone(), row.tool.clone()));
    let mut found: Vec<Waste> = totals(&idle, |row| (row.part == Part::Small, row.app.clone()))
        .into_iter()
        .filter(|((small, app), _)| {
            !small
                && app != NOT_AN_APP
                && !terminals.contains(app.as_str())
                && (can_be_quit.contains(app) || app.starts_with(CONTAINER))
        })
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

    fn found(samples: &[Sample]) -> Vec<Waste> {
        idle_waste(samples, &["Notes".to_string()].into())
    }

    #[test]
    fn only_use_while_idle_counts_and_only_after_enough_idle_time() {
        assert!(found(&[sample(600.0, true, 1.0)]).is_empty());
        assert!(found(&[sample(3600.0, true, 0.05), sample(3600.0, false, 4.0)]).is_empty());
        let listed = found(&[sample(3600.0, true, 0.5)]);
        assert_eq!(listed[0].app, "Notes");
        assert_eq!(listed[0].cpu_cores, 0.5);
    }

    #[test]
    fn system_processes_and_terminals_are_not_listed() {
        let busy = sample(3600.0, true, 1.0);
        assert!(idle_waste(std::slice::from_ref(&busy), &BTreeSet::new()).is_empty());
        let mut terminal = busy.clone();
        terminal.apps.push(AppRow {
            app: "Notes".into(),
            tool: Some("zsh".into()),
            ..AppRow::default()
        });
        assert!(found(&[terminal]).is_empty());
    }
}
