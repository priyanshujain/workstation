use std::path::PathBuf;
use std::process::Command;

use serde::Serialize;

use crate::desktop_apps;

const FACTS: [(&str, &str); 7] = [
    ("Version", "Version"),
    ("Installed Size", "Size on disk"),
    ("Install Date", "Installed"),
    ("Install Reason", "Reason"),
    ("Required By", "Required by"),
    ("Licenses", "Licence"),
    ("URL", "Website"),
];

#[derive(Serialize)]
pub struct PackageDetail {
    name: String,
    description: Option<String>,
    icon: Option<PathBuf>,
    facts: Vec<(&'static str, String)>,
}

pub fn read(key: &str) -> Result<PackageDetail, String> {
    match key.split_once(':') {
        Some(("package", name)) => package(name),
        Some(("desktop", name)) => desktop(name),
        _ => Err(format!("{key} is not an app on this device")),
    }
}

fn package(name: &str) -> Result<PackageDetail, String> {
    let output = Command::new("pacman")
        .args(["-Qi", "--", name])
        .env("LC_ALL", "C")
        .output()
        .map_err(|error| format!("pacman did not run: {error}"))?;
    if !output.status.success() {
        return Err(format!("{name} is declared but not installed"));
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    Ok(PackageDetail {
        description: field(&listing, "Description"),
        icon: desktop_apps::by_package().remove(name).flatten(),
        facts: FACTS
            .iter()
            .filter_map(|(key, label)| Some((*label, field(&listing, key)?)))
            .collect(),
        name: name.to_string(),
    })
}

fn desktop(name: &str) -> Result<PackageDetail, String> {
    let app = desktop_apps::from_home_manager()
        .into_iter()
        .find(|app| app.name == name)
        .ok_or_else(|| format!("{name} is not installed"))?;
    let mut facts = Vec::new();
    if let Some(command) = app.command {
        facts.push(("Command", command));
    }
    facts.push(("Desktop entry", app.file.display().to_string()));
    Ok(PackageDetail {
        name: app.name,
        description: app.comment,
        icon: app.icon,
        facts,
    })
}

fn field(listing: &str, key: &str) -> Option<String> {
    listing
        .lines()
        .filter_map(|line| line.split_once(" : "))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty() && value != "None")
}
