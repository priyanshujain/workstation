use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use crate::app_record::{AppDetail, AppRef, Handled, Origin, package_named};
use crate::default_types;
use crate::desktop_apps::{self, DesktopApp};
use crate::disk_usage::Amount;

const PACMAN_RECORDS: &str = "/var/lib/pacman/local";

pub fn read(key: &str) -> Result<AppDetail, String> {
    if let Some(name) = package_named(key) {
        let origin = from_pacman(name).ok_or_else(|| format!("{name} is not installed"))?;
        return Ok(AppDetail::of_package(name, origin));
    }
    let installed = desktop_apps::installed();
    let found = installed
        .iter()
        .find(|app| app.file.as_os_str() == key || app.id() == key);
    let Some(found) = found else {
        if default_types::declared().values().any(|app| app == key) {
            return Ok(detail(AppRef::not_installed(key), Origin::default()));
        }
        return Err(format!("{key} is not an app on this device"));
    };
    let origin = match &found.package {
        Some(package) => from_pacman(package).unwrap_or_default(),
        None => from_nix(&found.file).unwrap_or_default(),
    };
    Ok(detail(
        DesktopApp::to_ref(found),
        Origin {
            description: found.comment.clone().or(origin.description),
            last_used: last_used(&found.file),
            ..origin
        },
    ))
}

fn detail(app: AppRef, origin: Origin) -> AppDetail {
    let declared = default_types::declared();
    let own: BTreeSet<&str> = declared
        .iter()
        .filter(|(_, owner)| Some(*owner) == app.bundle_id.as_ref())
        .map(|(kind, _)| kind.as_str())
        .collect();
    let state = if app.path.is_some() {
        "matches"
    } else {
        "unset"
    };
    let handled = |key: &str, kind: &str| Handled {
        key: key.to_string(),
        description: default_types::description(kind),
        state,
        opens_in: None,
    };
    AppDetail {
        extensions: default_types::extensions(&own)
            .iter()
            .map(|(extension, kind)| handled(extension, kind))
            .collect(),
        content_types: own.iter().map(|kind| handled(kind, kind)).collect(),
        schemes: Vec::new(),
        replaces: Vec::new(),
        replaced_by: None,
        origin,
        app,
    }
}

fn from_pacman(package: &str) -> Option<Origin> {
    let output = Command::new("pacman")
        .args(["-Qi", "--", package])
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    let version = field(&listing, "Version");
    Some(Origin {
        description: field(&listing, "Description"),
        size: field(&listing, "Installed Size")
            .and_then(|size| bytes(&size))
            .map(Amount::new),
        package: Some(package.to_string()),
        installed: version
            .as_ref()
            .and_then(|version| installed_at(package, version)),
        reason: field(&listing, "Install Reason"),
        required_by: field(&listing, "Required By"),
        licence: field(&listing, "Licenses"),
        website: field(&listing, "URL"),
        version,
        ..Origin::default()
    })
}

fn installed_at(package: &str, version: &str) -> Option<u64> {
    let record = Path::new(PACMAN_RECORDS).join(format!("{package}-{version}/desc"));
    let record = std::fs::read_to_string(record).ok()?;
    let after = record.split_once("%INSTALLDATE%\n")?.1;
    after.lines().next()?.parse().ok()
}

fn from_nix(file: &Path) -> Option<Origin> {
    let real = file.canonicalize().ok()?;
    let name = real
        .strip_prefix("/nix/store")
        .ok()?
        .components()
        .next()?
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    let store_path = format!("/nix/store/{name}");
    let size = Command::new("nix-store")
        .args(["--query", "--size", &store_path])
        .output()
        .ok()
        .and_then(|output| String::from_utf8_lossy(&output.stdout).trim().parse().ok());
    let package = name.split_once('-')?.1;
    Some(Origin {
        version: version_in(package),
        size: size.map(Amount::new),
        package: Some(package.to_string()),
        store_path: Some(store_path),
        ..Origin::default()
    })
}

fn version_in(package: &str) -> Option<String> {
    let at = package
        .match_indices('-')
        .map(|(at, _)| at + 1)
        .find(|at| package[*at..].starts_with(|c: char| c.is_ascii_digit()))?;
    Some(package[at..].to_string())
}

fn last_used(file: &Path) -> Option<i64> {
    let entry = std::fs::read_to_string(file).ok()?;
    let command = entry.lines().find_map(|line| line.strip_prefix("Exec="))?;
    let program = command.split_whitespace().next()?.trim_matches('"');
    let program = if program.starts_with('/') {
        PathBuf::from(program)
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|folder| folder.join(program))
            .find(|path| path.is_file())?
    };
    let used = program.metadata().ok()?.accessed().ok()?;
    i64::try_from(used.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
}

fn bytes(size: &str) -> Option<u64> {
    let (number, unit) = size.split_once(' ')?;
    let scale = match unit {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((number.parse::<f64>().ok()? * scale) as u64)
}

fn field(listing: &str, key: &str) -> Option<String> {
    listing
        .lines()
        .filter_map(|line| line.split_once(" : "))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty() && value != "None")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_name_splits_at_its_version_not_at_every_dash() {
        assert_eq!(version_in("zed-editor-1.32.0"), Some("1.32.0".into()));
        assert_eq!(version_in("margin-mail-0.1.3"), Some("0.1.3".into()));
        assert_eq!(version_in("home-manager-path"), None);
    }
}
