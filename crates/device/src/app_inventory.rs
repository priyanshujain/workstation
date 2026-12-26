use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use apps::bundle::{self, AppBundle};
use apps::cask::Cask;
use serde::Deserialize;

use crate::app_detail::{self, DefaultAppRules};
use crate::app_record::{AppRef, DefaultApp, Inventory, Listed, Replacement, by_types, in_order};
use crate::brew_formulae;
use crate::declaration::config;
use crate::merged_settings::{self, Declared};

const APP_STORE_CHECK: &str = "app-store-";
const XCODE_BUNDLE_ID: &str = "com.apple.dt.Xcode";
const HOME_ACTIVATION_ENTRY: &str = "_iNote \"Activating %s\" \"";
const SCRIPT_LIMIT: u64 = 1 << 20;
const HOME_SPELLINGS: [&str; 3] = ["$HOME/", "${HOME}/", "~/"];

#[derive(Deserialize, Default)]
struct XcodeConfig {
    version: String,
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

struct DeclaredCask {
    cask: Cask,
    declared: bool,
}

pub fn read() -> Inventory {
    let mut problems = Vec::new();
    let checks: BTreeMap<String, String> = config("checks.json", &mut problems);
    let casks = casks();
    let activation = HomeActivation::read(&mut problems);
    let bundles = bundle::installed();
    let by_id: BTreeMap<String, &AppBundle> = bundles
        .iter()
        .filter_map(|app| Some((app.bundle_id.clone()?.to_lowercase(), app)))
        .collect();
    let app_of = |id: &str| match by_id.get(&id.to_lowercase()) {
        Some(app) => of_bundle(app),
        None => app_detail::app_named(id),
    };
    let rules: DefaultAppRules = config("default-apps.json", &mut problems);
    let merges: BTreeMap<String, Declared> = config("merges.json", &mut problems);
    let xcode: XcodeConfig = config("xcode.json", &mut problems);
    Inventory {
        apps: bundles
            .iter()
            .map(|app| describe(app, &casks, &activation, &checks, &xcode))
            .collect(),
        packages: in_order(brew_formulae::installed()),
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

fn of_bundle(app: &AppBundle) -> AppRef {
    AppRef::installed(
        app.name.clone(),
        app.path.clone(),
        Some(app.path.clone()),
        app.bundle_id.clone(),
    )
}

fn owner(name: &str, installed: &[AppBundle]) -> Option<AppRef> {
    installed
        .iter()
        .filter(|app| {
            let slug = apps::brew::slug(&app.name);
            !slug.is_empty() && (name == slug || name.starts_with(&format!("{slug}-")))
        })
        .max_by_key(|app| app.name.len())
        .map(of_bundle)
}

fn describe(
    app: &AppBundle,
    casks: &[DeclaredCask],
    activation: &HomeActivation,
    checks: &BTreeMap<String, String>,
    xcode: &XcodeConfig,
) -> Listed {
    let folder = app
        .path
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy());
    let cask = casks.iter().find(|found| found.cask.claims(app));
    let slug = apps::brew::slug(&app.name);
    let (source, detail) = if app.is_nix_managed() {
        let source = if folder.as_deref() == Some("Home Manager Apps") {
            "home-manager"
        } else {
            "nix-darwin"
        };
        (source, None)
    } else if let Some(DeclaredCask { cask, declared }) = cask {
        let source = if *declared { "cask" } else { "undeclared" };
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
    Listed {
        app: of_bundle(app),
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

fn casks() -> Vec<DeclaredCask> {
    let declared = brew_formulae::declared("cask");
    apps::cask::installed(&apps::brew::prefix())
        .into_iter()
        .map(|cask| DeclaredCask {
            declared: declared.contains(&cask.token),
            cask,
        })
        .collect()
}

fn default_apps(rules: &DefaultAppRules, app_of: &dyn Fn(&str) -> AppRef) -> Vec<DefaultApp> {
    let mut by_app: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for app in rules.types.values() {
        by_app.entry(app.clone()).or_default().0 += 1;
    }
    for app in rules.schemes.values() {
        by_app.entry(app.clone()).or_default().1 += 1;
    }
    let grouped = by_app
        .into_iter()
        .map(|(app, (types, schemes))| DefaultApp {
            app: app_of(&app),
            types,
            schemes,
        });
    by_types(grouped.collect())
}
