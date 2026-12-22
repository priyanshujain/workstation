use anyhow::{Result, ensure};
use disk::util::format_size;
use serde::Serialize;
use usage::{History, Period, Recording, Recordings, Report, Waste};

const WASTE_PERIOD: Period = Period::Day;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resources {
    pub latest: Option<i64>,
    pub failure: Option<String>,
    pub report: Option<Report>,
    pub recordings: Vec<Recording>,
}

pub struct IdleUser {
    pub title: String,
    pub detail: String,
    pub cause: &'static str,
}

pub fn read(period: Period) -> Result<Resources> {
    let history = History::system();
    let now = now();
    Ok(Resources {
        latest: history.latest()?.map(|sample| sample.machine.end),
        failure: history.failure().map(|failure| failure.message),
        report: usage::report(&history.period(period, now)?),
        recordings: recordings().all(&history, now)?,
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

pub fn idle_users() -> Vec<IdleUser> {
    let history = History::system();
    let now = now();
    let _ = recordings().all(&history, now);
    let hours = history.hours(now - WASTE_PERIOD.seconds(), now);
    usage::idle_waste(&hours.unwrap_or_default())
        .iter()
        .map(idle_user)
        .collect()
}

fn idle_user(waste: &Waste) -> IdleUser {
    let writes = waste.written_per_second >= usage::IDLE_WRITTEN_PER_SECOND_LIMIT;
    let computes = waste.cpu_cores >= usage::IDLE_CPU_CORES_LIMIT;
    let (title, cause) = if computes {
        (
            "keeps the CPU busy while the machine is idle",
            "Likely cause: background work that goes on with nobody there",
        )
    } else if writes {
        (
            "keeps writing to disk while the machine is idle",
            "Likely cause: it rewrites the same files again and again",
        )
    } else {
        (
            "keeps the GPU busy while the machine is idle",
            "Likely cause: a window or model that keeps drawing or computing",
        )
    };
    let tool = waste
        .tool
        .as_ref()
        .map(|tool| format!(", mostly {tool}"))
        .unwrap_or_default();
    IdleUser {
        title: format!("{} {title}", waste.app),
        detail: format!(
            "{:.2} cores, {:.0}% GPU, {}/s written over {:.1} idle hours{tool}.",
            waste.cpu_cores,
            waste.gpu_share * 100.0,
            format_size(waste.written_per_second as u64),
            waste.idle_seconds / 3600.0,
        ),
        cause,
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
