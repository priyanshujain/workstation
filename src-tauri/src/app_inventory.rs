use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use apps::bundle::{self, AppBundle};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const ACTIVATION: &str = "/run/current-system/activate";
const APP_STORE_CHECK: &str = "app-store-";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInventory {
    apps: Vec<InstalledApp>,
    default_apps: Vec<DefaultApp>,
    replaced: Vec<Replacement>,
    merges: Vec<Merge>,
    problems: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstalledApp {
    name: String,
    bundle_id: Option<String>,
    source: &'static str,
    detail: Option<String>,
}

#[derive(Serialize)]
struct DefaultApp {
    app: String,
    types: Vec<String>,
}

#[derive(Serialize)]
struct Replacement {
    from: String,
    to: String,
}

#[derive(Serialize, Deserialize)]
struct Merge {
    #[serde(skip_deserializing)]
    name: String,
    files: Vec<String>,
}

#[derive(Deserialize, Default)]
struct DefaultAppRules {
    #[serde(default)]
    types: BTreeMap<String, String>,
    #[serde(default)]
    replace: BTreeMap<String, String>,
}

struct Cask {
    token: String,
    declared: bool,
    names: BTreeSet<String>,
}

impl AppInventory {
    pub fn read() -> Self {
        let mut problems = Vec::new();
        let checks: BTreeMap<String, String> = config("checks.json", &mut problems);
        let casks = casks();
        let bundles = installed();
        let names: BTreeMap<String, String> = bundles
            .iter()
            .filter_map(|app| Some((app.bundle_id.clone()?.to_lowercase(), app.name.clone())))
            .collect();
        let name_of = |id: &str| {
            names
                .get(&id.to_lowercase())
                .cloned()
                .unwrap_or_else(|| id.to_string())
        };
        let rules: DefaultAppRules = config("default-apps.json", &mut problems);
        let merges: BTreeMap<String, Merge> = config("merges.json", &mut problems);
        Self {
            apps: bundles
                .iter()
                .map(|app| describe(app, &casks, &checks))
                .collect(),
            default_apps: default_apps(&rules, &name_of),
            replaced: rules
                .replace
                .iter()
                .map(|(from, to)| Replacement {
                    from: name_of(from),
                    to: name_of(to),
                })
                .collect(),
            merges: merges
                .into_iter()
                .map(|(name, merge)| Merge { name, ..merge })
                .collect(),
            problems,
        }
    }
}

fn config<T: for<'de> Deserialize<'de> + Default>(name: &str, problems: &mut Vec<String>) -> T {
    let path = wsctl_core::paths::config(name);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return T::default();
    };
    serde_json::from_str(&raw).unwrap_or_else(|error| {
        problems.push(format!("{} could not be read: {error}", path.display()));
        T::default()
    })
}

fn installed() -> Vec<AppBundle> {
    let mut found: Vec<AppBundle> = bundle::search_dirs()
        .iter()
        .flat_map(|folder| std::fs::read_dir(folder).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "app"))
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
        })
        .map(|path| AppBundle::read(&path))
        .collect();
    found.sort_by_key(|app| app.name.to_lowercase());
    found
}

fn describe(app: &AppBundle, casks: &[Cask], checks: &BTreeMap<String, String>) -> InstalledApp {
    let folder = app
        .path
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy());
    let cask = casks.iter().find(|cask| claims(cask, app));
    let slug = apps::brew::slug(&app.name);
    let (source, detail) = if app.is_nix_managed() {
        let source = if folder.as_deref() == Some("Home Manager Apps") {
            "home-manager"
        } else {
            "nix-darwin"
        };
        (source, None)
    } else if let Some(cask) = cask {
        let source = if cask.declared { "cask" } else { "undeclared" };
        (source, Some(format!("Homebrew cask {}", cask.token)))
    } else if checks.contains_key(&format!("{APP_STORE_CHECK}{}", app.name)) {
        ("app-store", None)
    } else if checks.contains_key(&slug) {
        ("check", Some(format!("Check {slug}")))
    } else if app
        .bundle_id
        .as_deref()
        .is_some_and(|id| id.starts_with("com.apple."))
    {
        ("built-in", None)
    } else {
        ("undeclared", None)
    };
    InstalledApp {
        name: app.name.clone(),
        bundle_id: app.bundle_id.clone(),
        source,
        detail,
    }
}

fn claims(cask: &Cask, app: &AppBundle) -> bool {
    let file = format!("{}.app", app.name);
    if cask.names.contains(&file)
        || apps::brew::match_cask(&app.name, std::slice::from_ref(&cask.token)).is_some()
    {
        return true;
    }
    let Some(id) = app.bundle_id.as_deref() else {
        return false;
    };
    cask.names.iter().any(|name| {
        name == id || (name.matches('.').count() >= 2 && id.starts_with(&format!("{name}.")))
    })
}

fn casks() -> Vec<Cask> {
    let declared = declared_casks();
    let room = homebrew_prefix().join("Caskroom");
    let Ok(entries) = std::fs::read_dir(&room) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|token| !token.starts_with('.'))
        .map(|token| Cask {
            names: receipt_names(&room.join(&token).join(".metadata/INSTALL_RECEIPT.json")),
            declared: declared.contains(&token),
            token,
        })
        .collect()
}

fn homebrew_prefix() -> PathBuf {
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
        Command::new("/usr/sbin/pkgutil")
            .args(arguments)
            .output()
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

fn declared_casks() -> BTreeSet<String> {
    let Ok(activation) = std::fs::read_to_string(ACTIVATION) else {
        return BTreeSet::new();
    };
    let brewfile = activation
        .split(|c: char| c == '\'' || c == '"' || c.is_whitespace())
        .find(|word| word.starts_with("/nix/store/") && word.ends_with("-Brewfile"));
    brewfile
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("cask \"")?.split('"').next())
        .map(str::to_string)
        .collect()
}

fn default_apps(rules: &DefaultAppRules, name_of: &dyn Fn(&str) -> String) -> Vec<DefaultApp> {
    let mut by_app: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (kind, app) in &rules.types {
        by_app.entry(name_of(app)).or_default().push(kind.clone());
    }
    let mut grouped: Vec<DefaultApp> = by_app
        .into_iter()
        .map(|(app, types)| DefaultApp { app, types })
        .collect();
    grouped.sort_by_key(|group| std::cmp::Reverse(group.types.len()));
    grouped
}
