use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use worker::remote_docker::{Health, health};

const DOWN_AFTER: Duration = Duration::from_secs(15);

static SILENT_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

pub struct Outage {
    pub status: String,
    pub detail: String,
    pub action: String,
}

pub enum Connection {
    Up,
    Reconnecting,
    Down(Outage),
}

pub fn connection() -> Connection {
    let health = health();
    let mut silent_since = SILENT_SINCE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(health) = health else {
        let since = silent_since.get_or_insert_with(Instant::now);
        return if since.elapsed() < DOWN_AFTER {
            Connection::Reconnecting
        } else {
            Connection::Down(Outage {
                status: "Down".into(),
                detail: "Remote Docker does not respond on this Mac. Workstation restarts it."
                    .into(),
                action: "If this stays for some minutes, open it and click Restart".into(),
            })
        };
    };
    *silent_since = None;
    Connection::of(health)
}

impl Connection {
    fn of(health: Health) -> Self {
        if health.silent_seconds < DOWN_AFTER.as_secs() {
            return if health.problem.is_empty() {
                Self::Up
            } else {
                Self::Reconnecting
            };
        }
        let host = health.host;
        let (detail, action) = match health.problem.as_str() {
            "unreachable" => (
                format!("This Mac cannot connect to {host}. It keeps trying."),
                format!("Check that {host} is on and that this Mac is online"),
            ),
            "engineDown" => (
                format!("{host} is on, but Docker does not run there."),
                format!("Start Docker on {host}"),
            ),
            _ => (
                format!("Docker on {host} does not answer. This Mac is reconnecting."),
                format!("If this stays for some minutes, check {host}"),
            ),
        };
        Self::Down(Outage {
            status: format!("Down for {}", worker::span(health.silent_seconds)),
            detail,
            action,
        })
    }
}
