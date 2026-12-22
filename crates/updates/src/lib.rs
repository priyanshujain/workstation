use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const ABANDONED_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdatesReport {
    pub checked_at: u64,
    pub inputs: Part<Vec<Input>>,
    pub packages: Part<Vec<Package>>,
    pub vulnerabilities: Part<Vec<Vulnerability>>,
    pub advisories: Part<Vec<Advisory>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Part<T> {
    Checked {
        items: T,
        #[serde(default)]
        skipped: Vec<String>,
    },
    Failed {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "InputRecord")]
pub struct Input {
    pub name: String,
    pub locked: String,
    pub latest: String,
    pub current: bool,
}

#[derive(Deserialize)]
struct InputRecord {
    name: String,
    locked: String,
    latest: String,
    current: Option<bool>,
    behind: Option<u32>,
}

impl From<InputRecord> for Input {
    fn from(record: InputRecord) -> Self {
        Self {
            current: record.current.unwrap_or(record.behind == Some(0)),
            name: record.name,
            locked: record.locked,
            latest: record.latest,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub installed: String,
    pub latest: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vulnerability {
    pub package: String,
    pub version: String,
    pub ids: Vec<String>,
    pub severity: Option<f32>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Advisory {
    pub name: String,
    pub installed: String,
    pub ids: Vec<String>,
    pub severity: Option<String>,
    pub fixed: Option<String>,
    #[serde(default)]
    pub fix_unknown: bool,
    #[serde(default)]
    pub waiting_on: Option<String>,
    pub url: String,
}

impl<T> From<Result<(T, Vec<String>)>> for Part<T> {
    fn from(result: Result<(T, Vec<String>)>) -> Self {
        match result {
            Ok((items, skipped)) => Self::Checked { items, skipped },
            Err(error) => Self::Failed {
                error: format!("{error:#}"),
            },
        }
    }
}

impl UpdatesReport {
    pub fn path() -> PathBuf {
        wsctl_core::paths::state("updates.json")
    }

    pub fn load() -> Option<Self> {
        let raw = std::fs::read(Self::path()).ok()?;
        serde_json::from_slice(&raw).ok()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        remove_abandoned_partials(&path);
        let partial = path.with_extension(format!("json.{}.partial", std::process::id()));
        std::fs::write(&partial, serde_json::to_vec_pretty(self)?)
            .and_then(|()| std::fs::rename(&partial, &path))
            .with_context(|| format!("failed to write {}", path.display()))
    }
}

fn remove_abandoned_partials(path: &Path) {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        let abandoned = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > ABANDONED_AFTER));
        if file.starts_with(&prefix) && file.ends_with(".partial") && abandoned {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Advisory;

    #[test]
    fn a_report_saved_before_fix_unknown_existed_still_loads() {
        let old = r#"{"name":"Python","installed":"3.15.2","ids":["CVE-1"],"severity":"medium","fixed":null,"url":"https://osv.dev/CVE-1"}"#;
        let advisory: Advisory = serde_json::from_str(old).unwrap();
        assert!(!advisory.fix_unknown);
    }
}
