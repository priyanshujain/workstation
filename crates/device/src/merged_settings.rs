use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use wsctl_core::home_patterns;

use crate::tilde;

#[derive(Serialize)]
pub struct MergedSettings {
    name: String,
    app: Option<AppLink>,
    files: Vec<MergedFile>,
}

#[derive(Serialize)]
pub struct AppLink {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Serialize, Clone)]
pub struct MergedFile {
    path: String,
    found: bool,
}

#[derive(Deserialize)]
pub struct Declared {
    files: Vec<String>,
}

const KEEP: Duration = Duration::from_secs(60);

type Expanded = BTreeMap<String, Vec<MergedFile>>;

static EXPANDED: Mutex<Option<(Instant, String, Expanded)>> = Mutex::new(None);

pub fn forget() {
    expanded().take();
}

pub fn read(
    declared: BTreeMap<String, Declared>,
    owner: impl Fn(&str) -> Option<AppLink>,
) -> Vec<MergedSettings> {
    let identity = identity();
    let mut known = expanded();
    let (read_at, files) = match known.take() {
        Some((at, seen, files)) if seen == identity && at.elapsed() < KEEP => (at, files),
        _ => {
            let home = dirs::home_dir().unwrap_or_default();
            let files = declared
                .iter()
                .map(|(name, merge)| {
                    let files = merge
                        .files
                        .iter()
                        .flat_map(|pattern| expand(&home, pattern))
                        .collect();
                    (name.clone(), files)
                })
                .collect();
            (Instant::now(), files)
        }
    };
    let merges = declared
        .into_keys()
        .map(|name| MergedSettings {
            app: owner(&name),
            files: files.get(&name).cloned().unwrap_or_default(),
            name,
        })
        .collect();
    *known = Some((read_at, identity, files));
    merges
}

fn expanded() -> MutexGuard<'static, Option<(Instant, String, Expanded)>> {
    EXPANDED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn identity() -> String {
    let path = wsctl_core::paths::config("merges.json");
    format!(
        "{:?} {:?}",
        path.canonicalize().ok(),
        path.metadata().and_then(|meta| meta.modified()).ok()
    )
}

fn expand(home: &Path, pattern: &str) -> Vec<MergedFile> {
    if !home_patterns::stays_inside(pattern) {
        return vec![MergedFile {
            path: format!("{pattern} (outside your home folder, not checked)"),
            found: false,
        }];
    }
    let found = home_patterns::expand(home, &[pattern.to_string()]).unwrap_or_default();
    if found.is_empty() {
        return vec![MergedFile {
            path: format!("~/{}", friendly(pattern)),
            found: false,
        }];
    }
    found
        .iter()
        .map(|file| MergedFile {
            path: tilde::shorten(&home.join(file)),
            found: true,
        })
        .collect()
}

fn friendly(pattern: &str) -> String {
    let parts: Vec<&str> = pattern.split('/').collect();
    let last = parts.len() - 1;
    parts
        .iter()
        .enumerate()
        .map(
            |(index, part)| match (part.find(['*', '?', '[']), index == last) {
                (None, _) => part.to_string(),
                (Some(0), true) => "any matching file".to_string(),
                (Some(0), false) => "any folder".to_string(),
                (Some(at), _) => format!("{} (any version)", &part[..at]),
            },
        )
        .collect::<Vec<_>>()
        .join("/")
}
