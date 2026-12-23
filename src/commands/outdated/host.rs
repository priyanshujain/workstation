use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::super::apply::Target;
use super::super::deadline;

const EVALUATION: &str = include_str!("host.nix");
const LIMIT: Duration = Duration::from_secs(600);
const INPUT_MARK: &str = "trace: wsctl-input ";
const REVISION_MARK: &str = "trace: wsctl-revision";

pub struct Host {
    configuration: Configuration,
    used: BTreeSet<String>,
    depends_on_commit: bool,
}

#[derive(Deserialize)]
struct Configuration {
    applied: BTreeMap<PathBuf, PathBuf>,
    tracked: BTreeSet<String>,
    #[cfg(target_os = "linux")]
    snapshot: Option<String>,
}

impl Host {
    pub fn evaluate(target: &Target) -> Result<Self> {
        let arguments = serde_json::json!({
            "flake": resolved_url(target)?,
            "host": target.host,
            "user": std::env::var("USER").unwrap_or_default(),
        });
        let expression =
            format!("({EVALUATION}) (builtins.fromJSON (builtins.getEnv \"WSCTL_HOST\"))");
        let out = deadline::run(
            Command::new("nix")
                .args(["eval", "--impure", "--json", "--expr", &expression])
                .env("WSCTL_HOST", arguments.to_string()),
            LIMIT,
        )?;
        let log = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            let error = log.lines().rev().find(|line| line.contains("error:"));
            bail!(
                "could not evaluate {}: {}",
                target.attr(),
                error.unwrap_or("nix eval failed").trim()
            );
        }
        Ok(Self {
            configuration: serde_json::from_slice(&out.stdout)?,
            used: log
                .lines()
                .filter_map(|line| line.strip_prefix(INPUT_MARK))
                .map(str::to_string)
                .collect(),
            depends_on_commit: log.lines().any(|line| line == REVISION_MARK),
        })
    }

    pub fn uses(&self, nar_hash: &str) -> bool {
        self.used.contains(nar_hash)
    }

    pub fn tracks(&self, input: &str) -> bool {
        self.configuration.tracked.contains(input)
    }

    #[cfg(target_os = "linux")]
    pub fn snapshot(&self) -> Option<&str> {
        self.configuration.snapshot.as_deref()
    }

    pub fn is_applied(&self) -> Result<bool> {
        let applied = self
            .configuration
            .applied
            .iter()
            .all(|(profile, built)| active(profile).is_some_and(|active| active == *built));
        if !applied && self.depends_on_commit {
            bail!("the configuration contains its own commit, so every commit changes it");
        }
        Ok(applied)
    }
}

fn resolved_url(target: &Target) -> Result<String> {
    let raw = deadline::output(
        "nix",
        &[
            "flake",
            "metadata",
            "--no-write-lock-file",
            "--json",
            &target.flake,
        ],
        LIMIT,
    )?;
    let metadata: serde_json::Value = serde_json::from_str(&raw)?;
    let url = metadata["resolvedUrl"].as_str();
    Ok(url.context("nix flake metadata named no URL")?.to_string())
}

fn active(profile: &Path) -> Option<PathBuf> {
    if profile.is_absolute() {
        return profile.canonicalize().ok();
    }
    let user = std::env::var("USER").unwrap_or_default();
    [
        wsctl_core::paths::state_home().join("nix/profiles"),
        Path::new("/nix/var/nix/profiles/per-user").join(user),
    ]
    .iter()
    .find_map(|profiles| profiles.join(profile).canonicalize().ok())
}
