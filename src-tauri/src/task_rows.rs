use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use worker::{Entry, Phase, Places};

const FAILED: &str = "failed";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    pub name: String,
    pub title: String,
    pub phase: &'static str,
    since: Option<u64>,
    status: String,
    message: Option<String>,
    pub needs_full_disk_access: bool,
    keeps_running: bool,
    has_log: bool,
}

pub fn read(places: &Places) -> Result<Vec<TaskRow>, impl std::fmt::Display + use<>> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    worker::entries(places).map(|entries| {
        entries
            .into_iter()
            .map(|entry| TaskRow::new(entry, places, now))
            .collect()
    })
}

impl TaskRow {
    pub fn problem(&self) -> Option<String> {
        (self.phase == FAILED).then(|| {
            if self.needs_full_disk_access {
                format!("{} needs Full Disk Access", self.title)
            } else {
                format!("{} failed", self.title)
            }
        })
    }

    fn new(entry: Entry, places: &Places, now: u64) -> Self {
        let (phase, since, status) = match &entry.phase {
            Phase::Waiting => ("waiting", None, "Waiting to run".into()),
            Phase::Running { since } => (
                "running",
                Some(*since),
                format!("Running for {}", worker::span(now.saturating_sub(*since))),
            ),
            Phase::Succeeded { at } => (
                "succeeded",
                Some(*at),
                format!("Done {}", ago(now.saturating_sub(*at))),
            ),
            Phase::Failed { at, .. } => (
                FAILED,
                Some(*at),
                format!("Failed {}", ago(now.saturating_sub(*at))),
            ),
        };
        let message = match entry.phase {
            Phase::Failed { message, .. } => Some(readable(&message)),
            _ => None,
        };
        Self {
            needs_full_disk_access: message
                .as_ref()
                .is_some_and(|message| message.contains("Full Disk Access")),
            has_log: places.log(&entry.name).exists(),
            name: entry.name,
            title: entry.task.title,
            phase,
            since,
            status,
            message,
            keeps_running: entry.task.keep_running,
        }
    }
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "just now".into(),
        _ => format!("{} ago", worker::span(seconds)),
    }
}

fn readable(message: &str) -> String {
    let message = message.trim();
    let message = message.strip_prefix("Error:").unwrap_or(message).trim();
    if message.is_empty() {
        "It stopped without a message.".into()
    } else {
        message.into()
    }
}
