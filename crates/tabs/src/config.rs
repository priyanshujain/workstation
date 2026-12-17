use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
pub struct Config {
    #[cfg(target_os = "macos")]
    #[serde(default)]
    pub safari: bool,
    #[serde(default)]
    pub rex: Rex,
    #[serde(default)]
    pub chromium: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Rex {
    #[serde(default)]
    pub resume: bool,
}

pub fn load() -> Result<Config> {
    let path = wsctl_core::paths::config("tabs.json");
    if !path.exists() {
        return Ok(Config::default());
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&raw).with_context(|| format!("failed to parse {}", path.display()))
}
