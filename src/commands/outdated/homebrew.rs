use std::fs::File;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use apps::brew;
use apps::bundle;
use apps::bundle_version::BundleVersion;
use serde::Deserialize;
use updates::Package;

use super::super::deadline;

const LIMIT: Duration = Duration::from_secs(300);
const LOCK_LIMIT: Duration = Duration::from_secs(60);
const OFFICIAL_TAPS: [&str; 2] = ["homebrew/core", "homebrew/cask"];
const BREW_ACTION: &str = "Run brew update, then brew upgrade";
const APP_ACTION: &str = "Check for updates in the app";

#[derive(Deserialize)]
struct Installed {
    formulae: Vec<Formula>,
    casks: Vec<Cask>,
}

#[derive(Deserialize)]
struct Formula {
    name: String,
    versions: Versions,
    #[serde(default)]
    revision: u32,
    installed: Vec<Keg>,
    outdated: bool,
    tap: Option<String>,
    #[serde(default)]
    pinned: bool,
}

#[derive(Deserialize)]
struct Versions {
    stable: Option<String>,
}

#[derive(Deserialize)]
struct Keg {
    version: String,
}

#[derive(Deserialize)]
struct Cask {
    token: String,
    version: String,
    installed: Option<String>,
    auto_updates: Option<bool>,
    tap: Option<String>,
}

pub fn check() -> Result<(Vec<Package>, Vec<String>)> {
    let prefix = brew::prefix();
    if !prefix.join("bin/brew").exists() {
        return Ok(Default::default());
    }
    let installed = with_current_metadata()?;
    let mut packages = Vec::new();
    let mut skipped = Vec::new();
    for formula in installed.formulae.into_iter().filter(|f| !f.pinned) {
        if formula.outdated {
            packages.push(outdated_formula(formula));
        } else {
            skipped.extend(unrefreshed(&formula.name, formula.tap.as_deref()));
        }
    }
    let known = apps::cask::installed(&prefix);
    let bundles = bundle::installed();
    for cask in installed.casks {
        let app = known
            .iter()
            .find(|known| known.token == cask.token)
            .and_then(|known| known.main_app(&bundles))
            .map(|app| app.path.as_path());
        match compare(&cask, app) {
            Ok(Some(outdated)) => packages.push(outdated),
            Ok(None) => skipped.extend(unrefreshed(&cask.token, cask.tap.as_deref())),
            Err(error) => skipped.push(format!("{}: {error:#}", cask.token)),
        }
    }
    Ok((packages, skipped))
}

fn unrefreshed(name: &str, tap: Option<&str>) -> Option<String> {
    let tap = tap.unwrap_or("an unknown tap");
    (!OFFICIAL_TAPS.contains(&tap))
        .then(|| format!("{name}: it comes from {tap}, which only brew update refreshes"))
}

fn outdated_formula(formula: Formula) -> Package {
    let stable = formula.versions.stable.unwrap_or_default();
    Package {
        name: formula.name,
        installed: formula
            .installed
            .last()
            .map(|keg| keg.version.clone())
            .unwrap_or_default(),
        latest: match formula.revision {
            0 => stable,
            revision => format!("{stable}_{revision}"),
        },
        action: Some(BREW_ACTION.into()),
        app: None,
    }
}

fn compare(cask: &Cask, app: Option<&Path>) -> Result<Option<Package>> {
    if cask.version == "latest" {
        bail!("Homebrew does not state its version");
    }
    let updates_itself = cask.auto_updates == Some(true);
    let receipt = cask.installed.as_deref();
    let bundle = app.and_then(BundleVersion::read);
    let current = bundle
        .as_ref()
        .and_then(|bundle| bundle.reaches(&cask.version))
        .or_else(|| (!updates_itself).then_some(false))
        .map(|current| current || receipt == Some(&cask.version));
    if current == Some(true) || (current.is_none() && receipt == Some(&cask.version)) {
        return Ok(None);
    }
    let shown = bundle.as_ref().map(BundleVersion::shown).or(receipt);
    let installed = shown.context("found no installed version")?.to_string();
    if current.is_none() {
        bail!(
            "it updates itself, and {installed} cannot be compared with {}",
            cask.version
        );
    }
    Ok(Some(Package {
        name: cask.token.clone(),
        installed,
        latest: cask.version.clone(),
        action: Some(
            if updates_itself {
                APP_ACTION
            } else {
                BREW_ACTION
            }
            .into(),
        ),
        app: app.map(Path::to_path_buf),
    }))
}

fn wait_for(lock: &File) -> Result<()> {
    let give_up = Instant::now() + deadline::left(LOCK_LIMIT);
    while lock.try_lock().is_err() {
        if Instant::now() > give_up {
            bail!("another Homebrew check is still running");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

fn with_current_metadata() -> Result<Installed> {
    let folder = dirs::cache_dir()
        .context("no cache directory")?
        .join("workstation");
    std::fs::create_dir_all(&folder)?;
    let lock = File::create(folder.join("homebrew.lock"))?;
    wait_for(&lock)?;
    let cache = folder.join("homebrew");
    if cache.exists() {
        std::fs::remove_dir_all(&cache)?;
    }
    let out = deadline::run(
        Command::new("brew")
            .args(["info", "--json=v2", "--installed"])
            .env("HOMEBREW_CACHE", &cache)
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_ANALYTICS", "1"),
        LIMIT,
    );
    let _ = std::fs::remove_dir_all(&cache);
    let out = out?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let error = stderr.lines().find(|line| line.starts_with("Error:"));
        let reason: String = error
            .unwrap_or("no reason given")
            .chars()
            .take(200)
            .collect();
        bail!("brew info failed: {reason}");
    }
    serde_json::from_slice(&out.stdout).context("could not read what brew info printed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cask_without_a_readable_bundle_is_never_guessed() {
        let cask = |installed: &str, auto_updates| Cask {
            token: "tool".into(),
            version: "2.0".into(),
            installed: Some(installed.into()),
            auto_updates,
            tap: None,
        };
        assert!(compare(&cask("1.0", Some(true)), None).is_err());
        assert!(compare(&cask("2.0", Some(true)), None).unwrap().is_none());
        assert!(compare(&cask("1.0", None), None).unwrap().is_some());
        assert!(compare(&cask("2.0", None), None).unwrap().is_none());
    }
}
