use std::time::SystemTime;

use disk::conventions::Recovery;
use disk::overview::{self, DiskOverview};
use disk::report::{self, Report};
use disk::summary::{self, Line};
use disk::util::format_size;
use serde::Serialize;

#[derive(Serialize)]
pub struct DiskUsage {
    pub space: Option<Space>,
    pub measurement: Option<Measurement>,
}

#[derive(Serialize)]
pub struct Space {
    pub used: Amount,
    pub free: Amount,
    pub total: Amount,
}

#[derive(Serialize)]
pub struct Measurement {
    pub age: String,
    pub safe: Amount,
    pub kinds: Vec<KindShare>,
}

#[derive(Serialize)]
pub struct KindShare {
    pub name: String,
    pub size: Amount,
    verdict: &'static str,
}

#[derive(Serialize)]
pub struct Amount {
    pub bytes: u64,
    pub text: String,
}

impl Amount {
    fn new(bytes: u64) -> Self {
        Self {
            bytes,
            text: format_size(bytes),
        }
    }
}

impl DiskUsage {
    pub fn read() -> Self {
        let overview = overview::disk_overview();
        let measurement = report::load(SystemTime::now())
            .map(|report| Measurement::new(&report, overview.as_ref()));
        Self {
            space: overview.map(|overview| Space {
                used: Amount::new(overview.used()),
                free: Amount::new(overview.free),
                total: Amount::new(overview.total),
            }),
            measurement,
        }
    }
}

impl Measurement {
    fn new(report: &Report, overview: Option<&DiskOverview>) -> Self {
        let mut lines = summary::of_report(
            report,
            overview,
            &overview::read_other_volumes(),
            dirs::home_dir().as_deref(),
        );
        lines.sort_by_key(|line| std::cmp::Reverse(line.size));
        Self {
            age: report::age_of(report.generated_at),
            safe: Amount::new(safe_to_clean(&lines)),
            kinds: lines
                .into_iter()
                .map(|line| KindShare {
                    size: Amount::new(line.size),
                    verdict: line.recovery.label(),
                    name: line.name,
                })
                .collect(),
        }
    }
}

fn safe_to_clean(lines: &[Line]) -> u64 {
    lines
        .iter()
        .filter(|line| line.recovery == Recovery::Safe)
        .map(|line| line.size)
        .sum()
}
