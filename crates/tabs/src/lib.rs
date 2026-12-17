mod chromium;
mod config;
mod database;
#[cfg(target_os = "macos")]
mod safari;
mod store;
mod terminal;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use agents::process::Table;
use anyhow::Result;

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
