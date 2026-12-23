use std::time::Duration;

use anyhow::{Result, ensure};
use disk::util::format_size;
use serde::Serialize;
use usage::{History, Period, Recording, Recordings, Report, Waste};

const MACHINE: &str = if cfg!(target_os = "macos") {
    "Mac"
} else {
    "machine"
};
const WASTE_PERIOD: Period = Period::Day;
const COLLECTION_GRACE: Duration = Duration::from_secs(900);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resources {
    pub latest: Option<i64>,
    pub failure: Option<String>,
    pub report: Option<Report>,
    pub recordings: Vec<Recording>,
    pub recordings_problem: Option<String>,
}

pub struct IdleUser {
    pub title: String,
    pub detail: String,
    pub cause: &'static str,
}

pub fn read(period: Period) -> Result<Resources> {
    let history = History::system();
    let now = now();
    let (recordings, recordings_problem) = match recordings().all(&history, now) {
        Ok(found) => (found, None),
        Err(error) => (Vec::new(), Some(format!("{error:#}"))),
    };
    Ok(Resources {
        latest: history.latest()?.map(|sample| sample.machine.end),
        failure: history.failure().map(|failure| failure.message),
        report: usage::report(&history.period(period, now)?),
        recordings,
        recordings_problem,
    })
}

pub fn recorded() -> Result<Vec<Recording>> {
    recordings().all(&History::system(), now())
}

pub fn start_recording(name: &str) -> Result<()> {
    ensure!(
        History::system().latest()?.is_some(),
        "this machine records no usage yet, so there is nothing to measure"
    );
    recordings().start(name, now())
}

pub fn stop_recording() -> Result<String> {
    recordings().stop(now())
}

pub fn problem(now: u64) -> Option<String> {
    let history = History::system();
    let now = now as i64;
    let failure = history
        .failure()
        .filter(|failure| now - failure.at < COLLECTION_GRACE.as_secs() as i64);
    if let Some(failure) = failure {
        return Some(failure.message);
    }
    let checked = history
        .hours(now - WASTE_PERIOD.seconds(), now)
        .and_then(|_| history.stopped_for(COLLECTION_GRACE));
    match checked {
        Ok(false) => None,
        Ok(true) => Some("The collector has stopped or never started.".into()),
        Err(error) => Some(format!("{error:#}")),
    }
}

pub fn idle_users() -> Vec<IdleUser> {
    let history = History::system();
    let now = now();
    let _ = recordings().all(&history, now);
    let hours = history.hours(now - WASTE_PERIOD.seconds(), now);
    usage::idle_waste(&hours.unwrap_or_default(), &usage::quittable_programs())
        .iter()
        .map(idle_user)
        .collect()
}

fn idle_user(waste: &Waste) -> IdleUser {
    let did = if waste.cpu_cores >= usage::IDLE_CPU_CORES_LIMIT {
        "used the CPU"
    } else if waste.written_per_second >= usage::IDLE_WRITTEN_PER_SECOND_LIMIT {
        "wrote to disk"
    } else {
        "used the GPU"
    };
    let tool = waste
        .tool
        .as_ref()
        .map(|tool| format!(", most of the CPU in {tool}"))
        .unwrap_or_default();
    IdleUser {
        title: format!("{} {did} while the {MACHINE} was idle", waste.app),
        detail: format!(
            "{:.2} cores, {:.0}% GPU, {}/s written over {:.1} idle hours{tool}.",
            waste.cpu_cores,
            waste.gpu_share * 100.0,
            format_size(waste.written_per_second as u64),
            waste.idle_seconds / 3600.0,
        ),
        cause: "See idle use on the Resources page",
    }
}

fn recordings() -> Recordings {
    Recordings::at(&wsctl_core::paths::state("recordings.json"))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}
