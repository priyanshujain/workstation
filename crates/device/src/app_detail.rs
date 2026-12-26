use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use apps::launch_services;
use objc2::rc::autoreleasepool;
use serde::Deserialize;
use serde_json::Value;

use crate::app_icon;
use crate::app_record::{AppDetail, AppRef, Handled, Origin, package_named};
use crate::brew_formulae;
use crate::declaration;
use crate::disk_usage::Amount;

#[derive(Deserialize, Default)]
pub struct DefaultAppRules {
    #[serde(default)]
    pub types: BTreeMap<String, String>,
    #[serde(default)]
    pub replace: BTreeMap<String, String>,
    #[serde(default)]
    pub schemes: BTreeMap<String, String>,
}

pub fn app_named(bundle_id: &str) -> AppRef {
    let Some(path) = launch_services::app_path(bundle_id).filter(|path| path.is_dir()) else {
        return AppRef::not_installed(bundle_id);
    };
    of_bundle(path, Some(bundle_id.to_string()))
}

fn of_bundle(path: PathBuf, bundle_id: Option<String>) -> AppRef {
    let name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    AppRef::installed(name, path.clone(), Some(path), bundle_id)
}

pub fn read(key: &str) -> Result<AppDetail, String> {
    if let Some(name) = package_named(key) {
        let origin =
            brew_formulae::origin(name).ok_or_else(|| format!("{name} is not installed"))?;
        return Ok(AppDetail::of_package(name, origin));
    }
    autoreleasepool(|_| {
        let rules: DefaultAppRules = declaration::config("default-apps.json", &mut Vec::new());
        let (app, info) = if key.starts_with('/') {
            let path = app_icon::installed_bundle(key)?;
            let info = apps::plist::read(&path.join("Contents/Info.plist"));
            let bundle_id = text(info.as_ref(), "CFBundleIdentifier");
            (of_bundle(path, bundle_id), info)
        } else if declares(&rules, key) {
            let app = app_named(key);
            let info = app
                .path
                .as_ref()
                .and_then(|path| apps::plist::read(&path.join("Contents/Info.plist")));
            (app, info)
        } else {
            return Err(format!("{key} is not an app the configuration names"));
        };
        let measured = app.path.as_deref().and_then(measured);
        let id = app.bundle_id.clone().unwrap_or_default();
        let same = |other: &str| !id.is_empty() && other.eq_ignore_ascii_case(&id);
        let (content_types, extensions): (Vec<_>, Vec<_>) = rules
            .types
            .iter()
            .filter(|(_, owner)| same(owner))
            .map(|(kind, _)| kind)
            .partition(|kind| kind.contains('.'));
        Ok(AppDetail {
            origin: Origin {
                version: version(info.as_ref()),
                size: measured.map(|(bytes, _)| Amount::new(bytes)),
                last_used: measured.and_then(|(_, used)| used),
                ..Origin::default()
            },
            extensions: extensions
                .into_iter()
                .map(|extension| {
                    handled(
                        extension,
                        launch_services::type_for_extension(extension),
                        &same,
                    )
                })
                .collect(),
            content_types: content_types
                .into_iter()
                .map(|kind| handled(kind, Some(kind.clone()), &same))
                .collect(),
            schemes: rules
                .schemes
                .iter()
                .filter(|(_, owner)| same(owner))
                .map(|(scheme, _)| handled_scheme(scheme, &same))
                .collect(),
            replaces: rules
                .replace
                .iter()
                .filter(|(_, to)| same(to))
                .map(|(from, _)| app_named(from))
                .collect(),
            replaced_by: rules
                .replace
                .iter()
                .find(|(from, _)| same(from))
                .map(|(_, to)| app_named(to)),
            app,
        })
    })
}

fn declares(rules: &DefaultAppRules, bundle_id: &str) -> bool {
    rules
        .types
        .values()
        .chain(rules.replace.keys())
        .chain(rules.replace.values())
        .chain(rules.schemes.values())
        .any(|named| named == bundle_id)
}

fn text(info: Option<&Value>, key: &str) -> Option<String> {
    info?
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn version(info: Option<&Value>) -> Option<String> {
    let short = text(info, "CFBundleShortVersionString");
    let build = text(info, "CFBundleVersion");
    match (short, build) {
        (Some(short), Some(build)) if short != build => Some(format!("{short} ({build})")),
        (short, build) => short.or(build),
    }
}

fn measured(path: &Path) -> Option<(u64, Option<i64>)> {
    let real = path.canonicalize().ok();
    disk::report::load(SystemTime::now())?
        .categories
        .iter()
        .flat_map(|category| &category.paths)
        .find(|measured| measured.path == path || real.as_ref() == Some(&measured.path))
        .map(|measured| {
            (
                measured.size,
                measured.times.accessed.max(measured.times.modified),
            )
        })
}

fn handled(key: &str, content_type: Option<String>, same: &dyn Fn(&str) -> bool) -> Handled {
    let content_type = content_type.filter(|found| launch_services::knows(found));
    let description = content_type
        .as_deref()
        .and_then(launch_services::description)
        .map(|description| capitalised(&description));
    let current = content_type.as_deref().and_then(launch_services::handler);
    let (state, opens_in) = match (content_type.as_deref(), current) {
        (None, _) => ("unknown", None),
        (Some(found), _) if launch_services::UNASSIGNABLE.contains(&found) => ("fixed", None),
        (Some(_), None) => ("unset", None),
        (Some(_), Some(current)) if same(&current) => ("matches", None),
        (Some(_), Some(current)) => ("other", Some(app_named(&current).name)),
    };
    Handled {
        key: key.to_string(),
        description,
        state,
        opens_in,
    }
}

fn handled_scheme(scheme: &str, same: &dyn Fn(&str) -> bool) -> Handled {
    let (state, opens_in) = match launch_services::scheme_handler(scheme) {
        _ if !launch_services::is_scheme(scheme) => ("unknown", None),
        None => ("unset", None),
        Some(current) if same(&current) => ("matches", None),
        Some(current) => ("other", Some(app_named(&current).name)),
    };
    Handled {
        key: scheme.to_string(),
        description: None,
        state,
        opens_in,
    }
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}
