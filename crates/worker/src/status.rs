use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::Places;
use crate::child;
use crate::config::{Config, Task};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub started: Option<u64>,
    pub finished: Option<u64>,
    pub success: Option<bool>,
    pub message: Option<String>,
    pub pid: Option<u32>,
    pub program: Option<String>,
    pub started_awake: Option<u64>,
}

impl Status {
    pub fn failed(&self) -> bool {
        self.success == Some(false)
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let partial = path.with_extension("partial");
        std::fs::write(&partial, serde_json::to_vec(self)?)
            .and_then(|()| std::fs::rename(&partial, path))
            .with_context(|| format!("failed to write {}", path.display()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Running { since: u64 },
    Succeeded { at: u64 },
    Failed { at: u64, message: String },
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub task: Task,
    pub phase: Phase,
    pub awake_for: Option<u64>,
    pub declared: Option<u64>,
}

pub fn entries(places: &Places) -> Result<Vec<Entry>> {
    if !places.config.exists() {
        return Ok(Vec::new());
    }
    let declared = std::fs::symlink_metadata(&places.config)
        .and_then(|link| link.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|since| since.as_secs());
    Ok(Config::load(&places.config)?
        .tasks
        .into_iter()
        .map(|(name, task)| {
            let status = Status::load(&places.status(&name));
            Entry {
                name,
                task,
                phase: phase(&status),
                awake_for: awake_for(&status),
                declared,
            }
        })
        .collect())
}

fn awake_for(status: &Status) -> Option<u64> {
    let started = status.started_awake.filter(|_| child::alive(status))?;
    Some(awake_seconds()?.saturating_sub(started))
}

pub fn awake_seconds() -> Option<u64> {
    #[cfg(target_os = "macos")]
    const AWAKE: libc::clockid_t = libc::CLOCK_UPTIME_RAW;
    #[cfg(not(target_os = "macos"))]
    const AWAKE: libc::clockid_t = libc::CLOCK_MONOTONIC;
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: time is a valid timespec for the call to fill.
    let read = unsafe { libc::clock_gettime(AWAKE, &mut time) } == 0;
    read.then(|| u64::try_from(time.tv_sec).ok()).flatten()
}

fn phase(status: &Status) -> Phase {
    if child::alive(status)
        && let Some(since) = status.started
    {
        return Phase::Running { since };
    }
    match (status.finished, status.success) {
        (Some(at), Some(true)) => Phase::Succeeded { at },
        (Some(at), _) => Phase::Failed {
            at,
            message: status.message.clone().unwrap_or_default(),
        },
        (None, _) => status
            .started
            .map_or(Phase::Waiting, |since| Phase::Running { since }),
    }
}

pub fn span(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        _ => format!("{}d", seconds / 86_400),
    }
}

pub fn request(places: &Places, name: &str) -> Result<()> {
    let config = Config::load(&places.config)?;
    if !config.tasks.contains_key(name) {
        let known: Vec<_> = config.tasks.keys().map(String::as_str).collect();
        bail!("no task named {name}; there are {}", known.join(", "));
    }
    std::fs::create_dir_all(&places.state)?;
    std::fs::write(places.request(name), "")
        .with_context(|| format!("failed to ask for {name} to run"))
}
