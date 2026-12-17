mod folder;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use time::OffsetDateTime;
use time::macros::format_description;

const DIRECTORY_NOT_FOUND: i32 = 3;
const VERSIONS: &str = "versions";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    rclone: PathBuf,
    pub destination: String,
    pub sets: BTreeMap<String, Set>,
    #[serde(skip)]
    restored: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Set {
    pub path: String,
    #[serde(default)]
    pub filters: Vec<String>,
    #[serde(default)]
    pub receive_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    BackedUp,
    Received,
    NotInstalled,
}

pub fn config_path() -> PathBuf {
    wsctl_core::paths::config("backup.json")
}

impl Backup {
    pub fn load() -> Result<Option<Self>> {
        let path = config_path();
        if !path.exists() {
            return Ok(None);
        }
        Self::load_from(&path, wsctl_core::paths::state("restored.json")).map(Some)
    }

    pub fn load_from(config: &Path, restored: PathBuf) -> Result<Self> {
        let raw = std::fs::read_to_string(config)
            .with_context(|| format!("failed to read {}", config.display()))?;
        let backup: Self = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse {}", config.display()))?;
        Ok(Self { restored, ..backup })
    }

    pub fn run(&self, mut report: impl FnMut(&str, &Result<Outcome>)) -> Result<()> {
        let version = OffsetDateTime::now_utc().format(format_description!(
            "[year]-[month]-[day]T[hour]-[minute]-[second]Z"
        ))?;
        let mut failed = Vec::new();
        for (name, set) in &self.sets {
            let outcome = self.run_set(name, set, &version);
            if outcome.is_err() {
                failed.push(name.as_str());
            }
            report(name, &outcome);
        }
        if !failed.is_empty() {
            bail!("not backed up: {}", failed.join(", "));
        }
        Ok(())
    }

    fn run_set(&self, name: &str, set: &Set, version: &str) -> Result<Outcome> {
        let Some(local) = folder::resolve(&set.path) else {
            return Ok(Outcome::NotInstalled);
        };
        let stored = self.stored(name);
        if !self.restored()?.contains(name) {
            self.fetch(&stored, &local, &["--ignore-existing"])?;
            self.mark_restored(name)?;
        }
        if set.receive_only {
            self.fetch(&stored, &local, &["--update"])?;
            return Ok(Outcome::Received);
        }
        if !local.exists() {
            return Ok(Outcome::NotInstalled);
        }
        let replaced = format!("{}/{VERSIONS}/{version}/{name}", self.destination);
        let mut copy = self.copy(path(&local)?, &stored);
        copy.args(["--backup-dir", &replaced]);
        for filter in &set.filters {
            copy.args(["--filter", filter]);
        }
        complete(copy)?;
        Ok(Outcome::BackedUp)
    }

    pub fn versions(&self) -> Result<Vec<String>> {
        let mut list = self.rclone();
        list.args(["lsf", "--dirs-only"])
            .arg(format!("{}/{VERSIONS}", self.destination));
        let output = list.output().context("could not start rclone")?;
        if output.status.code() == Some(DIRECTORY_NOT_FOUND) {
            return Ok(Vec::new());
        }
        if !output.status.success() {
            bail!("{}", explain(&output.stderr));
        }
        let mut versions: Vec<String> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| line.trim_end_matches('/').to_string())
            .collect();
        versions.sort();
        Ok(versions)
    }

    pub fn restore(&self, name: &str, version: Option<&str>) -> Result<PathBuf> {
        let set = self.sets.get(name).ok_or_else(|| {
            let known: Vec<_> = self.sets.keys().map(String::as_str).collect();
            anyhow!("no backup named {name}; there are {}", known.join(", "))
        })?;
        let local = folder::resolve(&set.path)
            .ok_or_else(|| anyhow!("nothing on this machine matches {}", set.path))?;
        let source = match version {
            Some(version) => {
                if !self.versions()?.iter().any(|known| known == version) {
                    bail!("no version {version}");
                }
                format!("{}/{VERSIONS}/{version}/{name}", self.destination)
            }
            None => self.stored(name),
        };
        let mut copy = self.copy(&source, path(&local)?);
        copy.arg("--ignore-times");
        complete(copy)?;
        self.mark_restored(name)?;
        Ok(local)
    }

    fn fetch(&self, stored: &str, local: &Path, options: &[&str]) -> Result<()> {
        let mut copy = self.copy(stored, path(local)?);
        copy.args(options);
        let output = copy.output().context("could not start rclone")?;
        if output.status.success() || output.status.code() == Some(DIRECTORY_NOT_FOUND) {
            return Ok(());
        }
        bail!("{}", explain(&output.stderr))
    }

    fn copy(&self, from: &str, to: &str) -> Command {
        let mut command = self.rclone();
        command.args(["copy", from, to]);
        command
    }

    fn rclone(&self) -> Command {
        let mut command = Command::new(&self.rclone);
        command.stdin(Stdio::null());
        command
    }

    fn stored(&self, name: &str) -> String {
        format!("{}/{name}", self.destination)
    }

    fn restored(&self) -> Result<BTreeSet<String>> {
        if !self.restored.exists() {
            return Ok(BTreeSet::new());
        }
        let raw = std::fs::read_to_string(&self.restored)?;
        serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse {}", self.restored.display()))
    }

    fn mark_restored(&self, name: &str) -> Result<()> {
        let mut restored = self.restored()?;
        if !restored.insert(name.to_string()) {
            return Ok(());
        }
        if let Some(parent) = self.restored.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.restored, serde_json::to_vec(&restored)?)
            .with_context(|| format!("failed to write {}", self.restored.display()))
    }
}

fn complete(mut command: Command) -> Result<()> {
    let output = command.output().context("could not start rclone")?;
    if !output.status.success() {
        bail!("{}", explain(&output.stderr));
    }
    Ok(())
}

fn explain(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("rclone failed without a message")
        .to_string()
}

fn path(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow!("{} is not valid UTF-8", path.display()))
}
