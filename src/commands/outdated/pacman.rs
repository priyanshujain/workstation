use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use updates::{PACMAN_SNAPSHOT, Package};

use super::super::{deadline, snapshot};
use super::host::Host;

const LIMIT: Duration = Duration::from_secs(300);
const NOTHING_NEW: i32 = 2;

pub fn check(host: &Result<Host, String>) -> Result<(Vec<Package>, Vec<String>)> {
    let host = host.as_ref().map_err(|error| anyhow::anyhow!("{error}"))?;
    match host.snapshot() {
        Some(pinned) => Ok((newer_snapshot(pinned)?, Vec::new())),
        None => mirrors(),
    }
}

fn newer_snapshot(pinned: &str) -> Result<Vec<Package>> {
    let published = snapshot::newest_published().context("newest pacman snapshot")?;
    let latest = snapshot::newer_of(pinned, published);
    if latest == pinned {
        return Ok(Vec::new());
    }
    Ok(vec![Package {
        name: PACMAN_SNAPSHOT.into(),
        installed: pinned.to_string(),
        latest,
        action: Some("Run wsctl upgrade --snapshot".into()),
        app: None,
    }])
}

fn mirrors() -> Result<(Vec<Package>, Vec<String>)> {
    let out = deadline::run(&mut Command::new("checkupdates"), LIMIT)?;
    if out.status.code() == Some(NOTHING_NEW) {
        return Ok(Default::default());
    }
    if !out.status.success() {
        bail!(
            "checkupdates failed with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let mut packages = Vec::new();
    let mut skipped = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.nth(1)) {
            (Some(name), Some(installed), Some(latest)) => packages.push(Package {
                name: name.to_string(),
                installed: installed.to_string(),
                latest: latest.to_string(),
                action: Some("Run sudo pacman -Syu".into()),
                app: None,
            }),
            _ => skipped.push(format!("{line}: not a checkupdates line")),
        }
    }
    Ok((packages, skipped))
}
