use std::time::{Duration, SystemTime};

use disk::conventions::Recovery;
use disk::overview::{self, DiskOverview};
use disk::report::{self, Report};
use disk::summary::{self, Line};
use disk::util::format_size;
use serde::{Deserialize, Serialize};

use crate::remembered::Remembered;

const KEEP: Duration = Duration::from_secs(60);

static LATEST: Remembered<DiskUsage> = Remembered::for_a_while(KEEP);

#[derive(Serialize, Clone)]
pub struct DiskUsage {
    pub space: Option<Space>,
    pub measurement: Option<Measurement>,
    #[serde(skip)]
    report_written: Option<SystemTime>,
}

#[derive(Serialize, Clone)]
pub struct Space {
    pub used: Amount,
    pub free: Amount,
    pub total: Amount,
}

#[derive(Serialize, Clone)]
pub struct Measurement {
    pub age: String,
    pub safe: Amount,
    pub kinds: Vec<KindShare>,
}

#[derive(Serialize, Clone)]
pub struct KindShare {
    pub name: String,
    pub size: Amount,
    verdict: &'static str,
    notes: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Amount {
    pub bytes: u64,
    pub text: String,
}

impl Amount {
    pub fn new(bytes: u64) -> Self {
        Self {
            bytes,
            text: format_size(bytes),
        }
    }
}

impl DiskUsage {
    pub fn read() -> Self {
        let written = report_written();
        LATEST.get_unless(|known| known.report_written != written, Self::measure)
    }

    fn measure() -> Self {
        let report_written = report_written();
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
            report_written,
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
                    notes: line.notes,
                })
                .collect(),
        }
    }
}

fn report_written() -> Option<SystemTime> {
    std::fs::metadata(report::cache_path()?)
        .ok()?
        .modified()
        .ok()
}

fn safe_to_clean(lines: &[Line]) -> u64 {
    lines
        .iter()
        .filter(|line| line.recovery == Recovery::Safe)
        .map(|line| line.size)
        .sum()
}
