mod child;
mod config;
mod history;
pub mod remote_docker;
mod runner;
mod schedule;
mod status;

pub use config::{Config, Task};
pub use history::{Run, history};
pub use runner::{Stop, run, run_until_signalled};
pub use status::{Entry, Phase, entries, request, span};

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Places {
    pub config: PathBuf,
    pub state: PathBuf,
    pub logs: PathBuf,
}

impl Default for Places {
    fn default() -> Self {
        Self {
            config: wsctl_core::paths::config("tasks.json"),
            state: wsctl_core::paths::state("tasks"),
            logs: wsctl_core::paths::logs(),
        }
    }
}

impl Places {
    pub fn log(&self, name: &str) -> PathBuf {
        self.logs.join(format!("{name}.log"))
    }

    fn status(&self, name: &str) -> PathBuf {
        self.state.join(format!("{name}.json"))
    }

    fn history(&self, name: &str) -> PathBuf {
        self.state.join(format!("{name}.history.jsonl"))
    }

    fn request(&self, name: &str) -> PathBuf {
        self.state.join(format!("{name}.request"))
    }
}
