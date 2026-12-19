use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::declaration::config;
use crate::merged_settings::{self, Declared, MergedSettings};

const DECLARED: &str = "/etc/workstation/packages.json";
const HOME_APPS: &str = "nix/profiles/home-manager/home-path/share/applications";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageInventory {
    apps: Vec<Package>,
    default_apps: [(); 0],
    replaced: [(); 0],
    merges: Vec<MergedSettings>,
    problems: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Package {
    name: String,
    path: Option<PathBuf>,
    bundle_id: Option<String>,
    source: &'static str,
    detail: Option<String>,
}

#[derive(Deserialize)]
struct DeclaredPackages {
    pacman: BTreeSet<String>,
    aur: BTreeSet<String>,
}

type Versions = BTreeMap<String, String>;

impl PackageInventory {
    pub fn read() -> Self {
        let mut problems = Vec::new();
        let declared = declared(&mut problems);
        let mut apps = packages(
            &query("-Qe", &mut problems),
            &query("-Q", &mut problems),
            declared.as_ref(),
        );
        apps.extend(home_apps());
        apps.sort_by_key(|app| app.name.to_lowercase());
        let merges: BTreeMap<String, Declared> = config("merges.json", &mut problems);
        Self {
            apps,
            default_apps: [],
            replaced: [],
            merges: merged_settings::read(merges, |_| None),
            problems,
        }
    }
}

fn declared(problems: &mut Vec<String>) -> Option<DeclaredPackages> {
    let found = std::fs::read_to_string(DECLARED)
        .map_err(|error| error.to_string())
        .and_then(|raw| serde_json::from_str(&raw).map_err(|error| error.to_string()));
    found
        .map_err(|error| {
            problems.push(format!(
                "{DECLARED} could not be read, so declared packages are unknown: {error}"
            ));
        })
        .ok()
}

fn query(list: &str, problems: &mut Vec<String>) -> Versions {
    let output = match Command::new("pacman").arg(list).output() {
        Ok(output) => output,
        Err(error) => {
            problems.push(format!("pacman {list} did not run: {error}"));
            return Versions::new();
        }
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(name, version)| (name.to_string(), version.to_string()))
        .collect()
}

fn packages(
    explicit: &Versions,
    installed: &Versions,
    declared: Option<&DeclaredPackages>,
) -> Vec<Package> {
    let package = |name: &str, source, detail: &str| Package {
        name: name.to_string(),
        path: None,
        bundle_id: None,
        source,
        detail: Some(detail.to_string()),
    };
    let Some(declared) = declared else {
        return explicit
            .iter()
            .map(|(name, version)| package(name, "unchecked", version))
            .collect();
    };
    let undeclared = explicit
        .iter()
        .filter(|(name, _)| !declared.pacman.contains(*name) && !declared.aur.contains(*name))
        .map(|(name, version)| package(name, "undeclared", version));
    let wanted = [("pacman", &declared.pacman), ("aur", &declared.aur)]
        .into_iter()
        .flat_map(|(source, names)| names.iter().map(move |name| (source, name)))
        .map(|(source, name)| match installed.get(name) {
            Some(version) => package(name, source, version),
            None => package(name, "missing", source),
        });
    undeclared.chain(wanted).collect()
}

fn home_apps() -> Vec<Package> {
    let folder = wsctl_core::paths::state_home().join(HOME_APPS);
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|entry| desktop_name(&entry))
        .map(|name| Package {
            name,
            path: None,
            bundle_id: None,
            source: "home-manager",
            detail: None,
        })
        .collect()
}

fn desktop_name(entry: &str) -> Option<String> {
    let section = entry.split("[Desktop Entry]").nth(1)?;
    let lines = || section.lines().take_while(|line| !line.starts_with('['));
    if lines().any(|line| line.trim() == "NoDisplay=true") {
        return None;
    }
    lines()
        .find_map(|line| line.strip_prefix("Name="))
        .map(|name| name.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_shows_in_both_directions_and_a_dependency_still_counts_as_installed() {
        let versions = |names: &[&str]| -> Versions {
            names
                .iter()
                .map(|name| (name.to_string(), "1".to_string()))
                .collect()
        };
        let declared = DeclaredPackages {
            pacman: BTreeSet::from(["git", "mesa", "gone"].map(str::to_string)),
            aur: BTreeSet::from(["yay".to_string()]),
        };

        let found = packages(
            &versions(&["git", "stray", "yay"]),
            &versions(&["git", "stray", "mesa", "yay"]),
            Some(&declared),
        );

        let mut sources: Vec<_> = found
            .iter()
            .map(|package| (package.name.as_str(), package.source))
            .collect();
        sources.sort_unstable();
        assert_eq!(
            sources,
            [
                ("git", "pacman"),
                ("gone", "missing"),
                ("mesa", "pacman"),
                ("stray", "undeclared"),
                ("yay", "aur"),
            ]
        );
    }
}
