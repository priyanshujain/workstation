use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use apps::launch_services;
use console::style;
use serde::Deserialize;
use wsctl_core::privilege::confirm;

#[derive(Deserialize)]
struct Rules {
    #[serde(default)]
    types: BTreeMap<String, String>,
    #[serde(default)]
    replace: BTreeMap<String, String>,
    #[serde(default)]
    schemes: BTreeMap<String, String>,
}

pub enum Target {
    ContentType(String),
    Scheme(String),
}

impl Target {
    fn handler(&self) -> Option<String> {
        match self {
            Target::ContentType(found) => launch_services::handler(found),
            Target::Scheme(scheme) => launch_services::scheme_handler(scheme),
        }
    }

    fn set_handler(&self, bundle_id: &str) -> Result<()> {
        match self {
            Target::ContentType(found) => launch_services::set_handler(found, bundle_id),
            Target::Scheme(scheme) => launch_services::set_scheme_handler(scheme, bundle_id),
        }
    }
}

pub struct Mismatch {
    pub target: Target,
    pub label: String,
    pub current: Option<String>,
    pub wanted: String,
}

pub struct Report {
    pub managed: usize,
    pub mismatches: Vec<Mismatch>,
    pub unmapped: Vec<String>,
}

fn rules_path() -> PathBuf {
    wsctl_core::paths::config("default-apps.json")
}

fn load() -> Result<Option<Rules>> {
    let path = rules_path();
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path)?;
    let rules = serde_json::from_str(&raw)
        .with_context(|| format!("could not parse {}", path.display()))?;
    Ok(Some(rules))
}

fn content_type(key: &str) -> Option<String> {
    if key.contains('.') {
        Some(key.to_string())
    } else {
        launch_services::type_for_extension(key)
    }
}

fn same_app(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn declared_types(bundle_id: &str) -> Result<Vec<String>> {
    let Some(app) = launch_services::app_path(bundle_id) else {
        return Ok(Vec::new());
    };
    let info = plist::Value::from_file(app.join("Contents/Info.plist"))
        .with_context(|| format!("could not read the Info.plist of {}", app.display()))?;
    let documents = info
        .as_dictionary()
        .and_then(|d| d.get("CFBundleDocumentTypes"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let strings = |document: &plist::Value, key: &str| -> Vec<String> {
        document
            .as_dictionary()
            .and_then(|d| d.get(key))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_string().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut types = Vec::new();
    for document in &documents {
        types.extend(strings(document, "LSItemContentTypes"));
        types.extend(
            strings(document, "CFBundleTypeExtensions")
                .iter()
                .filter(|e| *e != "*")
                .filter_map(|e| launch_services::type_for_extension(e)),
        );
    }
    Ok(types)
}

pub fn report() -> Result<Option<Report>> {
    let Some(rules) = load()? else {
        return Ok(None);
    };
    let mut wanted = BTreeMap::new();
    for (from, to) in &rules.replace {
        for declared in declared_types(from)? {
            if launch_services::handler(&declared).is_some_and(|h| same_app(&h, from)) {
                wanted.insert(declared.clone(), (to.clone(), declared));
            }
        }
    }
    let mut unmapped = Vec::new();
    for (key, app) in &rules.types {
        match content_type(key) {
            Some(found) if !launch_services::knows(&found) => {
                unmapped.push(format!("macOS does not know {found}"))
            }
            Some(found) => {
                let label = if key.contains('.') {
                    key.clone()
                } else {
                    format!(".{key}")
                };
                wanted.insert(found, (app.clone(), label));
            }
            None => unmapped.push(format!("macOS has no content type for .{key}")),
        }
    }
    for base in launch_services::UNASSIGNABLE {
        if wanted.remove(*base).is_some() {
            unmapped.push(format!("macOS will not reassign {base}"));
        }
    }
    let mut targets: Vec<_> = wanted
        .into_iter()
        .map(|(found, (app, label))| (Target::ContentType(found), app, label))
        .collect();
    for (scheme, app) in &rules.schemes {
        if launch_services::is_scheme(scheme) {
            let target = Target::Scheme(scheme.clone());
            targets.push((target, app.clone(), scheme.clone()));
        } else {
            unmapped.push(format!("{scheme} is not a URL scheme"));
        }
    }
    let managed = targets.len();
    let mismatches = targets
        .into_iter()
        .filter_map(|(target, wanted, label)| {
            let current = target.handler();
            let matches = current.as_deref().is_some_and(|c| same_app(c, &wanted));
            (!matches).then_some(Mismatch {
                target,
                label,
                current,
                wanted,
            })
        })
        .collect();
    Ok(Some(Report {
        managed,
        mismatches,
        unmapped,
    }))
}

pub fn describe(mismatch: &Mismatch) -> String {
    format!(
        "{}: {} -> {}",
        mismatch.label,
        mismatch.current.as_deref().unwrap_or("nothing"),
        mismatch.wanted
    )
}

pub fn run(yes: bool) -> Result<()> {
    let report = report()?
        .with_context(|| format!("no default apps declared in {}", rules_path().display()))?;
    if report.mismatches.is_empty() {
        println!(
            "all {} types and schemes open in their declared app",
            report.managed
        );
        return Ok(());
    }
    for mismatch in &report.mismatches {
        println!("  {}", describe(mismatch));
    }
    println!(
        "macOS asks once per change; choose the new app in each of the {} dialogs.",
        report.mismatches.len()
    );
    if !confirm(yes, "Set them now?")? {
        return Ok(());
    }
    for mismatch in &report.mismatches {
        match mismatch.target.set_handler(&mismatch.wanted) {
            Ok(())
                if mismatch
                    .target
                    .handler()
                    .is_some_and(|h| same_app(&h, &mismatch.wanted)) =>
            {
                println!("{} {}", style("✓").green(), mismatch.label);
            }
            Ok(()) => println!(
                "{} {} kept its old app",
                style("!").yellow(),
                mismatch.label
            ),
            Err(e) => println!("{} {}: {e:#}", style("×").red(), mismatch.label),
        }
    }
    Ok(())
}
