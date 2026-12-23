pub mod lock;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use lock::Lock;

const ABANDONED_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdatesReport {
    pub checked_at: u64,
    #[serde(flatten)]
    pub pending: Pending,
    pub vulnerabilities: Part<Vec<Vulnerability>>,
    pub advisories: Part<Vec<Advisory>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    #[serde(default, rename = "pending_checked_at")]
    pub checked_at: Option<u64>,
    #[serde(default)]
    pub flake: Option<PathBuf>,
    #[serde(default)]
    pub configuration: Option<Part<Vec<Change>>>,
    pub inputs: Part<Vec<Input>>,
    pub packages: Part<Vec<Package>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub title: String,
    pub detail: String,
    pub action: String,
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
    pub action: Option<String>,
}

#[derive(Deserialize)]
struct InputRecord {
    name: String,
    locked: String,
    latest: String,
    current: Option<bool>,
    behind: Option<u32>,
    action: Option<String>,
}

impl From<InputRecord> for Input {
    fn from(record: InputRecord) -> Self {
        Self {
            current: record.current.unwrap_or(record.behind == Some(0)),
            name: record.name,
            locked: record.locked,
            latest: record.latest,
            action: record.action,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub installed: String,
    pub latest: String,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub app: Option<PathBuf>,
}

pub const PACMAN_SNAPSHOT: &str = "pacman.snapshot";

impl Package {
    pub fn is_snapshot(&self) -> bool {
        self.name == PACMAN_SNAPSHOT
    }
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

impl<T> Part<Vec<T>> {
    pub fn items(&self) -> &[T] {
        match self {
            Self::Checked { items, .. } => items,
            Self::Failed { .. } => &[],
        }
    }
}

impl Pending {
    pub fn behind(&self) -> impl Iterator<Item = &Input> {
        self.inputs.items().iter().filter(|input| !input.current)
    }

    fn match_present(&mut self, checked_at: u64, applied: Option<u64>) {
        if let Some(Part::Checked { items, .. }) = &mut self.configuration
            && applied > Some(checked_at)
        {
            items.clear();
        }
        let lock = self.flake.as_deref().map(Lock::read);
        if let (Some(Ok(lock)), Part::Checked { items, skipped }) = (lock, &mut self.inputs) {
            match_lock(items, skipped, &lock);
        }
        if let Part::Checked { items, .. } = &mut self.packages {
            items.retain(|package| !updated_since(package, checked_at));
        }
    }
}

fn match_lock(inputs: &mut Vec<Input>, skipped: &mut Vec<String>, lock: &Lock) {
    inputs.retain_mut(|input| {
        let Some(present) = lock.root_inputs().find(|root| root.name == input.name) else {
            return false;
        };
        let locked = present.revision();
        if locked == input.locked {
            return true;
        }
        if locked != input.latest {
            skipped.push(format!("{}: the lock moved after the check", input.name));
            return false;
        }
        input.locked = locked;
        input.current = true;
        true
    });
}

#[cfg(target_os = "macos")]
fn updated_since(package: &Package, checked_at: u64) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Some(app) = &package.app else {
        return false;
    };
    let changed = std::fs::metadata(app.join("Contents/Info.plist"))
        .is_ok_and(|info| info.ctime() >= checked_at as i64);
    changed
        && apps::bundle_version::BundleVersion::read(app)
            .is_some_and(|version| version.reaches(&package.latest) == Some(true))
}

#[cfg(not(target_os = "macos"))]
fn updated_since(_package: &Package, _checked_at: u64) -> bool {
    false
}

impl UpdatesReport {
    pub fn path() -> PathBuf {
        wsctl_core::paths::state("updates.json")
    }

    pub fn load() -> Result<Option<Self>> {
        let path = Self::path();
        let raw = match std::fs::read(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            raw => raw.with_context(|| format!("could not read {}", path.display()))?,
        };
        let mut report: Self = serde_json::from_slice(&raw)
            .with_context(|| format!("could not parse {}", path.display()))?;
        let checked_at = report.pending_checked_at();
        report
            .pending
            .match_present(checked_at, wsctl_core::applied::last());
        Ok(Some(report))
    }

    pub fn pending_checked_at(&self) -> u64 {
        self.pending.checked_at.unwrap_or(self.checked_at)
    }

    pub fn vulnerable_packages(&self) -> usize {
        self.vulnerabilities
            .items()
            .iter()
            .map(|found| found.package.as_str())
            .collect::<BTreeSet<_>>()
            .len()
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
    use super::*;

    #[test]
    fn a_report_saved_by_an_older_wsctl_still_loads() {
        let old = r#"{
            "checked_at": 7,
            "inputs": {"items": [{"name": "nixpkgs", "locked": "a", "latest": "b", "behind": 3}]},
            "packages": {"items": [{"name": "pacman.snapshot", "installed": "2026-12-21", "latest": "2026-12-23"}]},
            "vulnerabilities": {"error": "vulnix failed"},
            "advisories": {"items": [{"name":"Python","installed":"3.15.2","ids":["CVE-1"],"severity":"medium","fixed":null,"url":"https://osv.dev/CVE-1"}]}
        }"#;
        let report: UpdatesReport = serde_json::from_str(old).unwrap();
        assert_eq!(report.pending.behind().count(), 1);
        assert_eq!(report.pending_checked_at(), 7);
        assert!(report.pending.packages.items()[0].is_snapshot());
        assert!(!report.advisories.items()[0].fix_unknown);
    }

    #[test]
    fn an_input_moved_after_the_check_is_never_reported_from_the_old_lock() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join("flake.lock"),
            r#"{"root": "root", "nodes": {
                "root": {"inputs": {"kept": "kept", "taken": "taken", "beyond": "beyond"}},
                "kept": {"locked": {"rev": "old"}},
                "taken": {"locked": {"rev": "new"}},
                "beyond": {"locked": {"rev": "newer"}}
            }}"#,
        )
        .unwrap();
        let input = |name: &str| Input {
            name: name.into(),
            locked: "old".into(),
            latest: "new".into(),
            current: false,
            action: None,
        };
        let mut inputs = ["kept", "taken", "beyond", "gone"].map(input).to_vec();
        let mut skipped = Vec::new();
        match_lock(
            &mut inputs,
            &mut skipped,
            &Lock::read(folder.path()).unwrap(),
        );
        let left: Vec<_> = inputs
            .iter()
            .map(|i| (i.name.as_str(), i.current))
            .collect();
        assert_eq!(left, [("kept", false), ("taken", true)]);
        assert_eq!(skipped, ["beyond: the lock moved after the check"]);
    }
}
