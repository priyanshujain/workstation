use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use apps::bundle::{self, AppBundle};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app_detail::{AppRef, DefaultAppRules};
use crate::declaration::config;
use crate::merged_settings::{self, AppLink, Declared, MergedSettings};

const ACTIVATION: &str = "/run/current-system/activate";
const APP_STORE_CHECK: &str = "app-store-";
const XCODE_BUNDLE_ID: &str = "com.apple.dt.Xcode";
const HOME_ACTIVATION_ENTRY: &str = "_iNote \"Activating %s\" \"";
const SCRIPT_LIMIT: u64 = 1 << 20;
const HOME_SPELLINGS: [&str; 3] = ["$HOME/", "${HOME}/", "~/"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInventory {
    apps: Vec<InstalledApp>,
    default_apps: Vec<DefaultApp>,
    replaced: Vec<Replacement>,
    merges: Vec<MergedSettings>,
    problems: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstalledApp {
    name: String,
    path: PathBuf,
    bundle_id: Option<String>,
    source: &'static str,
    detail: Option<String>,
}

#[derive(Deserialize, Default)]
struct XcodeConfig {
    version: String,
}

#[derive(Serialize)]
struct DefaultApp {
    app: AppRef,
    types: usize,
}

#[derive(Serialize)]
struct Replacement {
    from: AppRef,
    to: AppRef,
}

struct ActivationStep {
    name: String,
    text: String,
}

#[derive(Default)]
struct HomeActivation {
    home: Option<PathBuf>,
    steps: Vec<ActivationStep>,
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
        let activation = HomeActivation::read(&mut problems);
        let bundles = installed();
        let by_id: BTreeMap<String, &AppBundle> = bundles
            .iter()
            .filter_map(|app| Some((app.bundle_id.clone()?.to_lowercase(), app)))
            .collect();
        let app_of = |id: &str| match by_id.get(&id.to_lowercase()) {
            Some(app) => {
                AppRef::installed(app.name.clone(), app.path.clone(), app.bundle_id.clone())
            }
            None => AppRef::of(id),
        };
        let rules: DefaultAppRules = config("default-apps.json", &mut problems);
        let merges: BTreeMap<String, Declared> = config("merges.json", &mut problems);
        let xcode: XcodeConfig = config("xcode.json", &mut problems);
        Self {
            apps: bundles
                .iter()
                .map(|app| describe(app, &casks, &activation, &checks, &xcode))
                .collect(),
            default_apps: default_apps(&rules, &app_of),
            replaced: rules
                .replace
                .iter()
                .map(|(from, to)| Replacement {
                    from: app_of(from),
                    to: app_of(to),
                })
                .collect(),
            merges: merged_settings::read(merges, |name| owner(name, &bundles)),
            problems,
        }
    }
}

fn owner(name: &str, installed: &[AppBundle]) -> Option<AppLink> {
    installed
        .iter()
        .filter(|app| {
            let slug = apps::brew::slug(&app.name);
            !slug.is_empty() && (name == slug || name.starts_with(&format!("{slug}-")))
        })
        .max_by_key(|app| app.name.len())
        .map(|app| AppLink {
            name: app.name.clone(),
            path: app.path.clone(),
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

fn describe(
    app: &AppBundle,
    casks: &[Cask],
    activation: &HomeActivation,
    checks: &BTreeMap<String, String>,
    xcode: &XcodeConfig,
) -> InstalledApp {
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
    } else if let Some(step) = activation.step_naming(app) {
        ("home-activation", Some(format!("Activation {}", step.name)))
    } else if !xcode.version.is_empty() && app.bundle_id.as_deref() == Some(XCODE_BUNDLE_ID) {
        if app.path.join("Contents/_MASReceipt").exists() {
            (
                "undeclared",
                Some("Installed from the App Store, apply replaces it with xcodes".into()),
            )
        } else {
            ("xcodes", Some(format!("xcodes {}", xcode.version)))
        }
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
        path: app.path.clone(),
        bundle_id: app.bundle_id.clone(),
        source,
        detail,
    }
}

impl HomeActivation {
    fn read(problems: &mut Vec<String>) -> Self {
        let Some(activate) = home_generation().map(|generation| generation.join("activate")) else {
            return Self::default();
        };
        let Ok(script) = std::fs::read_to_string(&activate) else {
            return Self::default();
        };
        let steps: Vec<ActivationStep> = script
            .split(HOME_ACTIVATION_ENTRY)
            .skip(1)
            .filter_map(|section| {
                let (name, body) = section.split_once('"')?;
                let scripts: String = store_paths(body).filter_map(read_script).collect();
                Some(ActivationStep {
                    name: name.to_string(),
                    text: format!("{body}{scripts}"),
                })
            })
            .collect();
        if steps.is_empty() {
            problems.push(format!(
                "{} has no activation steps Workstation can read",
                activate.display()
            ));
        }
        Self {
            home: dirs::home_dir(),
            steps,
        }
    }

    fn step_naming(&self, app: &AppBundle) -> Option<&ActivationStep> {
        let mut forms = vec![app.path.to_string_lossy().into_owned()];
        if let Some(relative) = self
            .home
            .as_ref()
            .and_then(|home| app.path.strip_prefix(home).ok())
        {
            forms.extend(HOME_SPELLINGS.map(|home| format!("{home}{}", relative.display())));
        }
        self.steps
            .iter()
            .find(|step| forms.iter().any(|form| names_path(&step.text, form)))
    }
}

fn names_path(text: &str, path: &str) -> bool {
    text.match_indices(path).any(|(at, _)| {
        text[at + path.len()..]
            .chars()
            .next()
            .is_none_or(|next| !(next.is_alphanumeric() || matches!(next, '.' | '-' | '_')))
    })
}

fn home_generation() -> Option<PathBuf> {
    let state = wsctl_core::paths::state_home();
    let per_user = std::env::var_os("USER")
        .filter(|user| !user.is_empty())
        .map(|user| {
            PathBuf::from("/nix/var/nix/profiles/per-user")
                .join(user)
                .join("home-manager")
        });
    [
        Some(state.join("home-manager/gcroots/current-home")),
        Some(state.join("nix/profiles/home-manager")),
        per_user,
    ]
    .into_iter()
    .flatten()
    .find(|path| path.exists())
}

fn store_paths(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c == '\'' || c == '"' || c.is_whitespace())
        .filter(|word| word.starts_with("/nix/store/") && word.matches('/').count() == 3)
}

fn read_script(path: &str) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > SCRIPT_LIMIT {
        return None;
    }
    std::fs::read_to_string(path).ok()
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

fn default_apps(rules: &DefaultAppRules, app_of: &dyn Fn(&str) -> AppRef) -> Vec<DefaultApp> {
    let mut by_app: BTreeMap<String, usize> = BTreeMap::new();
    for app in rules.types.values() {
        *by_app.entry(app.clone()).or_default() += 1;
    }
    let mut grouped: Vec<DefaultApp> = by_app
        .into_iter()
        .map(|(app, types)| DefaultApp {
            app: app_of(&app),
            types,
        })
        .collect();
    grouped.sort_by_key(|group| std::cmp::Reverse(group.types));
    grouped
}
