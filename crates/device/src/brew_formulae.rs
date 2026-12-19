use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::app_record::{Listed, Origin};
use crate::disk_usage::Amount;

const ACTIVATION: &str = "/run/current-system/activate";

pub fn installed() -> Vec<Listed> {
    let declared = declared("brew");
    kegs()
        .into_iter()
        .map(|(name, keg)| {
            let source = if declared.contains(&name) {
                "formula"
            } else if receipt(&keg)["installed_on_request"] == true {
                "undeclared"
            } else {
                "dependency"
            };
            Listed::package(&name, source, &version_of(&keg))
        })
        .collect()
}

pub fn origin(name: &str) -> Option<Origin> {
    let kegs = kegs();
    let (_, keg) = kegs.iter().find(|(found, _)| found == name)?;
    let receipt = receipt(keg);
    let formula = std::fs::read_to_string(keg.join(format!(".brew/{name}.rb"))).unwrap_or_default();
    let required_by: Vec<&str> = kegs
        .iter()
        .filter(|(_, keg)| needs(keg, name))
        .map(|(other, _)| other.as_str())
        .collect();
    let reason = match receipt["installed_on_request"].as_bool()? {
        true => "Explicitly installed",
        false => "Installed as a dependency for another package",
    };
    Some(Origin {
        description: stated(&formula, "desc"),
        version: Some(version_of(keg)),
        size: Some(Amount::new(disk::util::dir_size(keg))),
        package: Some(name.to_string()),
        installed: receipt["time"].as_u64(),
        reason: Some(reason.to_string()),
        required_by: (!required_by.is_empty()).then(|| required_by.join("  ")),
        licence: stated(&formula, "license"),
        website: stated(&formula, "homepage"),
        ..Origin::default()
    })
}

pub fn declared(kind: &str) -> BTreeSet<String> {
    let activation = std::fs::read_to_string(ACTIVATION).unwrap_or_default();
    let brewfile = activation
        .split(|c: char| c == '\'' || c == '"' || c.is_whitespace())
        .find(|word| word.starts_with("/nix/store/") && word.ends_with("-Brewfile"));
    brewfile
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let name = line.trim().strip_prefix(kind)?.strip_prefix(" \"")?;
            name.split('"').next()
        })
        .map(|name| name.rsplit('/').next().unwrap_or(name).to_string())
        .collect()
}

pub fn prefix() -> PathBuf {
    std::env::var_os("HOMEBREW_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(if cfg!(target_arch = "aarch64") {
                "/opt/homebrew"
            } else {
                "/usr/local"
            })
        })
}

fn kegs() -> Vec<(String, PathBuf)> {
    std::fs::read_dir(prefix().join("Cellar"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter_map(|name| {
            let keg = prefix().join("opt").join(&name).canonicalize().ok()?;
            Some((name, keg))
        })
        .collect()
}

fn version_of(keg: &Path) -> String {
    keg.file_name()
        .map(|version| version.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn receipt(keg: &Path) -> Value {
    std::fs::read_to_string(keg.join("INSTALL_RECEIPT.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn needs(keg: &Path, name: &str) -> bool {
    receipt(keg)["runtime_dependencies"]
        .as_array()
        .is_some_and(|all| all.iter().any(|needed| needed["full_name"] == name))
}

fn stated(formula: &str, word: &str) -> Option<String> {
    let line = formula.lines().find_map(|line| {
        line.strip_prefix("  ")?
            .strip_prefix(word)?
            .strip_prefix(' ')
    })?;
    let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    let joined = if line.starts_with("any_of") {
        quoted.join(" or ")
    } else {
        quoted.join(" and ")
    };
    (!joined.is_empty()).then_some(joined)
}
