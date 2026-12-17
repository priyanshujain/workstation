use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub agents: Vec<Agent>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Agent {
    pub command: String,
    #[serde(default)]
    pub marker: Option<String>,
    #[serde(default)]
    pub session: Option<Session>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub record: Option<Source>,
    #[serde(default)]
    pub lock: Option<String>,
    #[serde(default)]
    pub names: Option<Source>,
    pub resume: Vec<String>,
    #[serde(default, rename = "keepFlags")]
    pub keep_flags: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    pub file: String,
    pub id: String,
    pub name: String,
}

pub fn path() -> PathBuf {
    wsctl_core::paths::config("agents.json")
}

pub fn load() -> Result<Config> {
    let path = path();
    if !path.exists() {
        return Ok(Config::default());
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&raw).with_context(|| format!("failed to parse {}", path.display()))
}
