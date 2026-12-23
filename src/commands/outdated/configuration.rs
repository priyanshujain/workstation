use std::process::Command;

use anyhow::{Result, bail};
use updates::Change;

use super::super::apply::Target;
use super::super::deadline;
use super::host::Host;
use super::inputs::{GIT_LIMIT, head};

pub fn check(target: &Target, host: &Result<Host, String>) -> Result<(Vec<Change>, Vec<String>)> {
    let mut changes = Vec::new();
    let mut skipped = Vec::new();
    match behind_remote(target) {
        Ok(change) => changes.extend(change),
        Err(error) => skipped.push(format!("remote of the configuration: {error:#}")),
    }
    let applied = match host {
        Ok(host) => host.is_applied().map_err(|error| format!("{error:#}")),
        Err(error) => Err(error.clone()),
    };
    match applied {
        Ok(true) => {}
        Ok(false) => changes.push(Change {
            title: "The configuration is not applied".into(),
            detail: format!("{} differs from what this machine runs.", target.flake),
            action: "Run wsctl apply".into(),
        }),
        Err(error) => skipped.push(format!("whether the configuration is applied: {error}")),
    }
    Ok((changes, skipped))
}

fn behind_remote(target: &Target) -> Result<Option<Change>> {
    let Ok(branch) = git(target, &["symbolic-ref", "--short", "HEAD"]) else {
        return Ok(None);
    };
    let setting = |name: &str| git(target, &["config", &format!("branch.{branch}.{name}")]);
    let (Ok(remote), Ok(reference)) = (setting("remote"), setting("merge")) else {
        return Ok(None);
    };
    let latest = head(&git(target, &["remote", "get-url", &remote])?, &reference)?;
    if git(target, &["merge-base", "--is-ancestor", &latest, "HEAD"]).is_ok() {
        return Ok(None);
    }
    let unpushed = git(target, &["rev-list", "--count", "@{upstream}..HEAD"])?;
    let (detail, action) = if unpushed == "0" {
        ("Another machine pushed a newer one.", "Run wsctl apply")
    } else {
        (
            "It also has commits that are not pushed.",
            "Rebase it on its remote, then run wsctl apply",
        )
    };
    Ok(Some(Change {
        title: "The configuration is behind its remote".into(),
        detail: detail.into(),
        action: action.into(),
    }))
}

fn git(target: &Target, args: &[&str]) -> Result<String> {
    let out = deadline::run(
        Command::new("git").arg("-C").arg(&target.flake).args(args),
        GIT_LIMIT,
    )?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
