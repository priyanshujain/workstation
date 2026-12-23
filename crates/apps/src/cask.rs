use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::Value;
use wsctl_core::deadline;

use crate::brew;
use crate::bundle::AppBundle;

const PKGUTIL_LIMIT: Duration = Duration::from_secs(10);

pub struct Cask {
    pub token: String,
    names: BTreeSet<String>,
}

impl Cask {
    pub fn claims(&self, app: &AppBundle) -> bool {
        let file = format!("{}.app", app.name);
        if self.names.contains(&file)
            || brew::match_cask(&app.name, std::slice::from_ref(&self.token)).is_some()
        {
            return true;
        }
        let Some(id) = app.bundle_id.as_deref() else {
            return false;
        };
        self.names.iter().any(|name| {
            name == id || (name.matches('.').count() >= 2 && id.starts_with(&format!("{name}.")))
        })
    }

    pub fn main_app<'a>(&self, installed: &'a [AppBundle]) -> Option<&'a AppBundle> {
        let claimed: Vec<&AppBundle> = installed.iter().filter(|app| self.claims(app)).collect();
        if let [only] = claimed.as_slice() {
            return Some(only);
        }
        claimed
            .into_iter()
            .filter(|app| self.token.starts_with(&brew::slug(&app.name)))
            .max_by_key(|app| app.name.len())
    }
}

pub fn installed(prefix: &Path) -> Vec<Cask> {
    let room = prefix.join("Caskroom");
    let Ok(entries) = std::fs::read_dir(&room) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|token| !token.starts_with('.'))
        .map(|token| Cask {
            names: receipt_names(&room.join(&token).join(".metadata/INSTALL_RECEIPT.json")),
            token,
        })
        .collect()
}

fn receipt_names(receipt: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut packages = BTreeSet::new();
    if let Some(receipt) = std::fs::read_to_string(receipt)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    {
        collect_strings(
            receipt.get("uninstall_artifacts").unwrap_or(&Value::Null),
            false,
            &mut names,
            &mut packages,
        );
    }
    names.extend(packages.iter().flat_map(|package| packaged_apps(package)));
    names
}

fn collect_strings(
    value: &Value,
    package: bool,
    names: &mut BTreeSet<String>,
    packages: &mut BTreeSet<String>,
) {
    match value {
        Value::String(text) => {
            names.insert(text.clone());
            if package {
                packages.insert(text.clone());
            }
        }
        Value::Array(values) => values
            .iter()
            .for_each(|value| collect_strings(value, package, names, packages)),
        Value::Object(fields) => {
            for (key, value) in fields {
                if !matches!(
                    key.as_str(),
                    "trash" | "rmdir" | "delete" | "script" | "early_script"
                ) {
                    collect_strings(value, key == "pkgutil", names, packages);
                }
            }
        }
        _ => {}
    }
}

fn packaged_apps(package: &str) -> BTreeSet<String> {
    let run = |arguments: &[&str]| {
        deadline::run(
            Command::new("/usr/sbin/pkgutil").args(arguments),
            PKGUTIL_LIMIT,
        )
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
    };
    let info = run(&["--pkg-info", package]);
    let Some(location) = info
        .lines()
        .find_map(|line| line.strip_prefix("location: "))
    else {
        return BTreeSet::new();
    };
    run(&["--files", package])
        .lines()
        .filter_map(|file| {
            Path::new(location)
                .join(file)
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .find(|part| part.ends_with(".app"))
        })
        .collect()
}
