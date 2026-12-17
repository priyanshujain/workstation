mod chromium;
mod config;
mod database;
mod resume;
#[cfg(target_os = "macos")]
mod safari;
mod store;
mod terminal;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use agents::process::Table;
use anyhow::Result;

pub use resume::{Resumed, resume_rex, resume_rex_after_restart};
pub use store::{Closed, Store};

pub const TERMINAL: &str = "Rex";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tab {
    pub key: String,
    pub pane: String,
    pub place: String,
    pub title: String,
    pub cwd: String,
    pub program: String,
    pub session: Option<String>,
    pub flags: String,
}

pub struct Reading {
    pub app: String,
    pub tabs: Result<Vec<Tab>>,
}

pub fn read_all() -> Result<Vec<Reading>> {
    let config = config::load()?;
    let table = Table::snapshot();
    let mut readings = vec![Reading {
        app: TERMINAL.into(),
        tabs: terminal::read(&table),
    }];
    #[cfg(target_os = "macos")]
    if config.safari {
        readings.push(Reading {
            app: "Safari".into(),
            tabs: safari::read(&table),
        });
    }
    for (name, folder) in &config.chromium {
        readings.push(Reading {
            app: name.clone(),
            tabs: chromium::read(&browser_data().join(folder), &table),
        });
    }
    Ok(readings)
}

pub fn resume_command(agents: &agents::config::Config, tab: &Tab) -> Option<String> {
    let id = tab.session.as_deref()?;
    let resume = agents::sessions::resume_command(agents, &tab.program, id, &tab.flags)?;
    if tab.cwd.is_empty() {
        return Some(resume);
    }
    Some(format!("cd {} && {resume}", quoted(&tab.cwd)))
}

fn quoted(path: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@".contains(c);
    if path.chars().all(plain) {
        return path.to_string();
    }
    format!("'{}'", path.replace('\'', r"'\''"))
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn browser_data() -> PathBuf {
    if cfg!(target_os = "macos") {
        dirs::data_dir().unwrap_or_default()
    } else {
        wsctl_core::paths::config_home()
    }
}
