use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use serde::Deserialize;

use crate::app_record::{AppRef, DefaultApp, Inventory, Listed, by_types, in_order};
use crate::declaration::config;
use crate::default_types;
use crate::desktop_apps::{self, DesktopApp};
use crate::merged_settings::{self, Declared};

const DECLARED: &str = "/etc/workstation/packages.json";

#[derive(Deserialize)]
struct DeclaredPackages {
    pacman: BTreeSet<String>,
    aur: BTreeSet<String>,
}

type Versions = BTreeMap<String, String>;

pub fn read() -> Inventory {
    let mut problems = Vec::new();
    let declared = declared(&mut problems);
    let mut packages = packages(
        &query("-Qe", &mut problems),
        &query("-Q", &mut problems),
        declared.as_ref(),
    );
    let desktop = desktop_apps::installed();
    let apps = desktop
        .iter()
        .map(|app| described(app, &packages))
        .collect();
    packages.retain(|package| {
        !desktop
            .iter()
            .any(|app| app.package.as_ref() == Some(&package.app.name))
    });
    let merges: BTreeMap<String, Declared> = config("merges.json", &mut problems);
    Inventory {
        apps,
        packages: in_order(packages),
        default_apps: default_apps(&desktop),
        replaced: Vec::new(),
        merges: merged_settings::read(merges, |_| None),
        problems,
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
) -> Vec<Listed> {
    let Some(declared) = declared else {
        return explicit
            .iter()
            .map(|(name, version)| Listed::package(name, "unchecked", version))
            .collect();
    };
    let undeclared = explicit
        .iter()
        .filter(|(name, _)| !declared.pacman.contains(*name) && !declared.aur.contains(*name))
        .map(|(name, version)| Listed::package(name, "undeclared", version));
    let wanted = [("pacman", &declared.pacman), ("aur", &declared.aur)]
        .into_iter()
        .flat_map(|(source, names)| names.iter().map(move |name| (source, name)))
        .map(|(source, name)| match installed.get(name) {
            Some(version) => Listed::package(name, source, version),
            None => Listed::package(name, "missing", source),
        });
    undeclared.chain(wanted).collect()
}

fn described(app: &DesktopApp, packages: &[Listed]) -> Listed {
    let owner = app
        .package
        .as_ref()
        .and_then(|name| packages.iter().find(|package| package.app.name == *name));
    Listed {
        app: app.to_ref(),
        source: match (&app.package, owner) {
            (None, _) => "home-manager",
            (Some(_), Some(package)) => package.source,
            (Some(_), None) => "dependency",
        },
        detail: app.package.clone(),
    }
}

fn default_apps(desktop: &[DesktopApp]) -> Vec<DefaultApp> {
    let declared = default_types::declared();
    let mut owned: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (kind, app) in &declared {
        owned.entry(app).or_default().insert(kind);
    }
    let grouped = owned.into_iter().map(|(id, kinds)| DefaultApp {
        app: desktop
            .iter()
            .find(|app| app.id() == id)
            .map_or_else(|| AppRef::not_installed(id), DesktopApp::to_ref),
        types: kinds.len() + default_types::extensions(&kinds).len(),
        schemes: 0,
    });
    by_types(grouped.collect())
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
            .map(|package| (package.app.name.as_str(), package.source))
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
