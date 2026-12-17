use std::path::Path;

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
}

pub fn entries(places: &Places) -> Result<Vec<Entry>> {
    if !places.config.exists() {
        return Ok(Vec::new());
    }
    Ok(Config::load(&places.config)?
        .tasks
        .into_iter()
        .map(|(name, task)| {
            let phase = phase(&Status::load(&places.status(&name)));
            Entry { name, task, phase }
        })
        .collect())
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
