use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};

use disk::candidates::{self, Candidate};
use disk::cleanup::CleanAction;
use disk::conventions::Kind;
use disk::liveness::Liveness;
use serde::{Deserialize, Serialize};

use crate::disk_kind::{self, Snapshot};
use crate::disk_usage::Amount;
use crate::tilde;

const LISTED_IN_SHEET: usize = 5;

static CLEANING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Default)]
pub struct CleanPlan {
    pub ready: Vec<String>,
    pub sheet: Sheet,
    skipped: Vec<Outcome>,
    gone: Vec<String>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Sheet {
    pub title: String,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct CleanResult {
    cancelled: bool,
    freed: Option<Amount>,
    cleaned: Vec<Outcome>,
    failed: Vec<Outcome>,
    skipped: Vec<Outcome>,
    gone: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Outcome {
    path: String,
    detail: String,
}

struct Sorted {
    ready: Vec<Candidate>,
    held: Vec<(&'static str, &'static str)>,
    skipped: Vec<Outcome>,
}

impl CleanPlan {
    pub fn cancelled(self) -> CleanResult {
        CleanResult {
            cancelled: true,
            ..self.nothing_ready()
        }
    }

    pub fn nothing_ready(self) -> CleanResult {
        CleanResult {
            skipped: self.skipped,
            gone: self.gone,
            ..CleanResult::default()
        }
    }

    pub fn finished(self, mut result: CleanResult) -> CleanResult {
        result.skipped.extend(self.skipped);
        result.gone.extend(self.gone);
        result
    }
}

pub fn plan(
    kind: &str,
    paths: Vec<String>,
    progress: &dyn Fn(String),
) -> Result<CleanPlan, String> {
    let snapshot = safe(kind)?;
    let (wanted, gone) = requested(&snapshot, paths)?;
    let gone = shortened(&gone);
    if wanted.is_empty() {
        return Ok(CleanPlan {
            gone,
            ..CleanPlan::default()
        });
    }
    let sorted = sorted(&wanted, progress)?;
    Ok(CleanPlan {
        sheet: sheet(&snapshot, &sorted.ready, &sorted.held),
        ready: wanted
            .into_iter()
            .filter(|path| is_among(path, &sorted.ready))
            .collect(),
        skipped: sorted.skipped,
        gone,
    })
}

pub fn clean(
    kind: &str,
    paths: Vec<String>,
    progress: &dyn Fn(String),
) -> Result<CleanResult, String> {
    let _only_one = only_one()?;
    let (wanted, gone) = requested(&safe(kind)?, paths)?;
    let sorted = sorted(&wanted, progress)?;
    let mut result = CleanResult {
        gone: shortened(&gone),
        skipped: sorted.skipped,
        ..CleanResult::default()
    };
    let mut freed = 0;
    for (index, candidate) in sorted.ready.iter().enumerate() {
        progress(format!(
            "Cleaning {} of {}: {}",
            index + 1,
            sorted.ready.len(),
            shown(candidate)
        ));
        match candidate.target.clean() {
            Ok(bytes) => {
                freed += bytes;
                result.cleaned.push(Outcome {
                    path: shown(candidate),
                    detail: disk::util::format_size(bytes),
                });
            }
            Err(reason) => result.failed.push(Outcome {
                path: shown(candidate),
                detail: reason
                    .strip_prefix(&format!("{}: ", candidate.target.name))
                    .unwrap_or(&reason)
                    .to_string(),
            }),
        }
    }
    result.freed = Some(Amount::new(freed));
    progress(format!("Measuring {kind} again…"));
    disk::report::load_refreshing(
        &disk::projects::default_roots(),
        disk::projects::MAX_DEPTH,
        false,
        &[disk_kind::measured_with(kind).to_string()],
    );
    Ok(result)
}

fn sorted(names: &[String], progress: &dyn Fn(String)) -> Result<Sorted, String> {
    progress(format!("Measuring {}…", count(names.len(), "folder")));
    let closed = disk::platform::closed_paths();
    let chosen = candidates::choose(candidates::discover(&closed), names, &closed)
        .map_err(|error| format!("{error:#}"))?;
    let live = Liveness::snapshot();
    let mut sorted = Sorted {
        ready: Vec::new(),
        held: Vec::new(),
        skipped: Vec::new(),
    };
    for candidate in candidates::measured(chosen, &closed) {
        match disk_kind::blocker(&candidate.target, &live) {
            Some((state, reason)) => {
                sorted.held.push((state, noun(&candidate)));
                sorted.skipped.push(Outcome {
                    path: shown(&candidate),
                    detail: reason,
                });
            }
            None => sorted.ready.push(candidate),
        }
    }
    Ok(sorted)
}

fn shortened(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(|path| tilde::shorten(Path::new(path)))
        .collect()
}

fn is_among(path: &str, candidates: &[Candidate]) -> bool {
    if disk_kind::is_command(Path::new(path)) {
        return candidates.iter().any(|candidate| candidate.id == path);
    }
    let canonical = |path: &Path| path.canonicalize().ok();
    let wanted = canonical(Path::new(path));
    wanted.is_some()
        && candidates
            .iter()
            .any(|candidate| candidate.target.path().and_then(canonical) == wanted)
}

fn safe(kind: &str) -> Result<Snapshot, String> {
    let snapshot = Snapshot::load(kind)?;
    if snapshot.is_safe() {
        Ok(snapshot)
    } else {
        Err(format!("{kind} is not marked safe to clean"))
    }
}

fn only_one() -> Result<MutexGuard<'static, ()>, String> {
    match CLEANING.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => Err("a clean is already running".into()),
    }
}

fn requested(
    snapshot: &Snapshot,
    paths: Vec<String>,
) -> Result<(Vec<String>, Vec<String>), String> {
    if paths.is_empty() {
        return Err("name at least one path to clean".into());
    }
    let listed: Vec<PathBuf> = snapshot
        .listed()
        .into_iter()
        .map(|(_, path, _, _)| path)
        .collect();
    let mut wanted: Vec<String> = Vec::new();
    for path in paths {
        if !listed
            .iter()
            .any(|known| known.as_os_str() == path.as_str())
        {
            return Err(format!(
                "{path} is not listed under {} in the disk report",
                snapshot.line.name
            ));
        }
        if !wanted.contains(&path) {
            wanted.push(path);
        }
    }
    Ok(wanted.into_iter().partition(|path| {
        let path = Path::new(path);
        disk_kind::is_command(path) || path.symlink_metadata().is_ok()
    }))
}

fn shown(candidate: &Candidate) -> String {
    candidate
        .target
        .path()
        .map_or_else(|| candidate.target.name.replace(" > ", " "), tilde::shorten)
}

fn count(number: usize, noun: &str) -> String {
    match number {
        1 => format!("1 {noun}"),
        _ => format!("{number} {noun}s"),
    }
}

fn noun(candidate: &Candidate) -> &'static str {
    match candidate.target.action() {
        CleanAction::RemoveFile(_) => "file",
        CleanAction::RunCommand(_, _) => "item",
        _ => "folder",
    }
}

fn listed(candidate: &Candidate) -> Option<String> {
    let size = candidate.target.size();
    (size.total() != Some(0)).then(|| {
        format!(
            "{}   {}",
            shown(candidate),
            candidates::total_label(&[size])
        )
    })
}

fn what_happens(kind: &str, ready: &[Candidate]) -> String {
    let actions: Vec<&CleanAction> = ready.iter().map(|item| item.target.action()).collect();
    let one = ready.len() == 1;
    if let [CleanAction::RemoveIdleChildren { idle_days, .. }, ..] = actions[..] {
        return format!("Only entries untouched for {idle_days} days are deleted.");
    }
    if let [CleanAction::RunCommand(command, arguments)] = actions[..] {
        return format!("Runs {command} {}", arguments.join(" "))
            .trim_end()
            .to_string()
            + ".";
    }
    if kind == Kind::Trash.label() {
        return "The Trash is emptied.".into();
    }
    let emptied = actions
        .iter()
        .all(|action| matches!(action, CleanAction::RemoveContents(_)));
    let deleted = actions.iter().all(|action| {
        matches!(
            action,
            CleanAction::RemoveDir(_) | CleanAction::RemoveFile(_)
        )
    });
    let verb = match (emptied, deleted) {
        (true, _) => "emptied",
        (_, true) => "deleted",
        _ => "emptied or deleted",
    };
    let subject = if one { "It is" } else { "They are" };
    format!("{subject} {verb}, not moved to the Trash.")
}

fn held_back(held: &[(&str, &str)]) -> Option<String> {
    let group = |state: &str, why: &str| {
        let matching: Vec<&str> = held
            .iter()
            .filter(|(seen, _)| *seen == state)
            .map(|(_, noun)| *noun)
            .collect();
        let noun = match matching.as_slice() {
            [] => return None,
            [first, rest @ ..] if rest.iter().all(|noun| noun == first) => *first,
            _ => "item",
        };
        Some(format!("{} {why}", count(matching.len(), noun)))
    };
    let parts: Vec<String> = [
        group("busy", "in use"),
        group("admin", "needing an administrator"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| format!("Skipped: {}.", parts.join(", ")))
}

fn sheet(snapshot: &Snapshot, ready: &[Candidate], held: &[(&str, &str)]) -> Sheet {
    let kind = &snapshot.line.name;
    let items: Vec<String> = ready.iter().filter_map(listed).collect();
    let mut detail: Vec<String> = items.iter().take(LISTED_IN_SHEET).cloned().collect();
    if items.len() > LISTED_IN_SHEET {
        detail.push(format!("and {} more", items.len() - LISTED_IN_SHEET));
    }
    if !detail.is_empty() {
        detail.push(String::new());
    }
    detail.push(what_happens(kind, ready));
    detail.push(disk_kind::comes_back(kind, snapshot.line.recovery));
    detail.extend(held_back(held));
    let sizes: Vec<_> = ready.iter().map(|item| item.target.size()).collect();
    let title = match candidates::total_label(&sizes).as_str() {
        "size unknown" => format!("Clean {kind}?"),
        label => format!("Clean {label} from {kind}?"),
    };
    Sheet {
        title,
        detail: detail.join("\n"),
    }
}
