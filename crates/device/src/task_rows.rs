use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use worker::{Entry, Phase, Places, Task};

use crate::remote_docker::{self, Connection, Outage};

const FAILED: &str = "failed";
const RUNNING: &str = "running";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    pub name: String,
    pub title: String,
    description: Option<String>,
    pub phase: &'static str,
    pub since: Option<u64>,
    pub status: String,
    message: Option<String>,
    pub needs_full_disk_access: bool,
    pub keeps_running: bool,
    pub interval: Option<u64>,
    has_log: bool,
    schedule: String,
    command: Vec<String>,
    #[serde(skip)]
    pub awake_for: Option<u64>,
    #[serde(skip)]
    pub declared: Option<u64>,
    #[serde(skip)]
    pub outage: Option<Outage>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

pub fn read(places: &Places) -> Result<Vec<TaskRow>, impl std::fmt::Display + use<>> {
    let now = now();
    worker::entries(places).map(|entries| {
        entries
            .into_iter()
            .map(|entry| TaskRow::new(entry, places, now).with_connection())
            .collect()
    })
}

pub fn remote_docker_is_down() -> Option<bool> {
    let rows = read(&Places::default()).ok()?;
    Some(rows.iter().any(|row| row.outage.is_some()))
}

impl TaskRow {
    fn new(entry: Entry, places: &Places, now: u64) -> Self {
        let (phase, since, status) = match &entry.phase {
            Phase::Waiting => ("waiting", None, "Waiting to run".into()),
            Phase::Running { since } => (
                RUNNING,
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
            schedule: schedule(&entry.task),
            keeps_running: entry.task.keep_running,
            interval: entry.task.interval,
            awake_for: entry.awake_for,
            declared: entry.declared,
            name: entry.name,
            title: entry.task.title,
            description: entry.task.description,
            command: entry.task.command,
            phase,
            since,
            status,
            message,
            outage: None,
        }
    }

    fn with_connection(mut self) -> Self {
        if self.name != worker::remote_docker::TASK {
            return self;
        }
        match remote_docker::connection() {
            Connection::Up => {}
            Connection::Reconnecting => {
                self.phase = RUNNING;
                self.status = "Reconnecting…".into();
                self.message = None;
            }
            Connection::Down(outage) => {
                self.phase = FAILED;
                self.status.clone_from(&outage.status);
                self.message = Some(format!("{} {}.", outage.detail, outage.action));
                self.outage = Some(outage);
            }
        }
        self
    }

    pub fn is_failed(&self) -> bool {
        self.phase == FAILED
    }

    pub fn is_running(&self) -> bool {
        self.phase == RUNNING
    }
}

fn schedule(task: &Task) -> String {
    if task.keep_running {
        return "Always running".into();
    }
    let watched = task
        .watch
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy())
        .collect::<Vec<_>>()
        .join(", ");
    match (task.interval, watched.is_empty()) {
        (Some(seconds), true) => format!("Every {}", every(seconds)),
        (Some(seconds), false) => format!("Every {} and when {watched} changes", every(seconds)),
        (None, false) => format!("When {watched} changes"),
        (None, true) => "Only when asked".into(),
    }
}

fn every(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..60 => (seconds, "second"),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    match count {
        1 => unit.to_string(),
        _ => format!("{count} {unit}s"),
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
