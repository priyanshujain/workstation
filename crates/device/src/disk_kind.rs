use std::path::{Path, PathBuf};
use std::time::SystemTime;

use disk::candidates::{self, Candidate};
use disk::cleanup::{CleanAction, Target, idle_children_with};
use disk::conventions::{Kind, Recovery};
use disk::liveness::Liveness;
use disk::offers::{DOCKER_BUILD_CACHE_ID, LOG_IDLE_DAYS, NIX_GARBAGE_ID};
use disk::report::{self, Report};
use disk::summary::{self, Line};
use serde::Serialize;

use crate::disk_usage::Amount;
use crate::tilde;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskKind {
    name: String,
    verdict: &'static str,
    size: Amount,
    comes_back: String,
    measured: u64,
    owners: Vec<Owner>,
    notes: Vec<String>,
    paths: Vec<KindPath>,
    ready: Amount,
}

#[derive(Serialize)]
struct Owner {
    name: String,
    size: Amount,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct KindPath {
    path: PathBuf,
    shown: String,
    label: String,
    size: Amount,
    #[serde(skip)]
    frees: u64,
    last_used: Option<i64>,
    state: &'static str,
    reason: Option<String>,
}

pub struct Snapshot {
    pub report: Report,
    pub line: Line,
}

impl Snapshot {
    pub fn load(name: &str) -> Result<Self, String> {
        let report = report::load(SystemTime::now()).ok_or("the disk has not been measured yet")?;
        let overview = disk::overview::disk_overview();
        let line = summary::of_report(
            &report,
            overview.as_ref(),
            &disk::overview::read_other_volumes(),
            dirs::home_dir().as_deref(),
        )
        .into_iter()
        .find(|line| line.name == name)
        .ok_or_else(|| format!("the disk report has no kind named {name}"))?;
        Ok(Self { report, line })
    }

    pub fn is_safe(&self) -> bool {
        self.line.recovery == Recovery::Safe
    }

    pub fn listed(&self) -> Vec<(String, PathBuf, u64, Option<i64>)> {
        let mut paths: Vec<_> = self
            .report
            .categories
            .iter()
            .filter(|category| category.name == self.line.name)
            .flat_map(|category| &category.paths)
            .map(|path| {
                let used = path.times.accessed.max(path.times.modified);
                let size = self.report.size_without_garbage(&path.path, path.size);
                (path.label.clone(), path.path.clone(), size, used)
            })
            .collect();
        paths.sort_by_key(|(_, _, size, _)| std::cmp::Reverse(*size));
        if let Some(id) = command_of(&self.line.name) {
            paths.push((self.line.name.clone(), id.into(), self.line.size, None));
        }
        paths
    }
}

fn command_of(line: &str) -> Option<&'static str> {
    match line {
        summary::NIX_GARBAGE => Some(NIX_GARBAGE_ID),
        summary::DOCKER_BUILD_CACHE => Some(DOCKER_BUILD_CACHE_ID),
        _ => None,
    }
}

pub fn is_command(path: &Path) -> bool {
    [NIX_GARBAGE_ID, DOCKER_BUILD_CACHE_ID]
        .iter()
        .any(|id| path.as_os_str() == *id)
}

pub fn measured_with(kind: &str) -> &str {
    match kind {
        summary::NIX_GARBAGE => Kind::Nix.label(),
        summary::DOCKER_BUILD_CACHE => Kind::AppData.label(),
        _ => kind,
    }
}

pub fn read(name: &str) -> Result<DiskKind, String> {
    let snapshot = Snapshot::load(name)?;
    let closed = disk::platform::closed_paths();
    let candidates = if snapshot.is_safe() {
        candidates::discover(&closed)
    } else {
        Vec::new()
    };
    let roots = candidates::roots(&candidates);
    let live = if snapshot.is_safe() {
        Liveness::snapshot()
    } else {
        Liveness::empty()
    };
    let paths: Vec<KindPath> = snapshot
        .listed()
        .into_iter()
        .map(|(label, path, size, last_used)| {
            let (mut state, mut reason) = if snapshot.is_safe() {
                readiness(&candidates, &roots, &path, &closed, &live)
            } else {
                ("kept", None)
            };
            let frees = match state {
                "ready" => idle_bytes(&candidates, &roots, &path, &live).unwrap_or(size),
                _ => 0,
            };
            if state == "ready" && frees == 0 && size > 0 {
                state = "recent";
                reason = Some(format!("Nothing here is older than {LOG_IDLE_DAYS} days."));
            }
            KindPath {
                frees,
                shown: if is_command(&path) {
                    String::new()
                } else {
                    tilde::shorten(&path)
                },
                label,
                size: Amount::new(size),
                last_used,
                state,
                reason,
                path,
            }
        })
        .collect();
    let ready = paths.iter().map(|path| path.frees).sum();
    let line = snapshot.line;
    Ok(DiskKind {
        ready: Amount::new(ready),
        verdict: line.recovery.label(),
        size: Amount::new(line.size),
        comes_back: comes_back(&line.name, line.recovery),
        measured: snapshot
            .report
            .kind_measured
            .get(&line.name)
            .copied()
            .unwrap_or(snapshot.report.generated_at),
        owners: line
            .owners
            .into_iter()
            .map(|(name, size)| Owner {
                name,
                size: Amount::new(size),
            })
            .collect(),
        notes: idle_note(&line.name)
            .into_iter()
            .chain(line.notes)
            .collect(),
        paths,
        name: line.name,
    })
}

fn idle_bytes(
    candidates: &[Candidate],
    roots: &[Option<PathBuf>],
    path: &Path,
    live: &Liveness,
) -> Option<u64> {
    let canonical = path.canonicalize().ok()?;
    let index = roots
        .iter()
        .position(|root| root.as_ref() == Some(&canonical))?;
    let CleanAction::RemoveIdleChildren { dir, idle_days } = candidates[index].target.action()
    else {
        return None;
    };
    Some(
        idle_children_with(dir, *idle_days, live)
            .into_iter()
            .map(|(_, bytes)| bytes)
            .sum(),
    )
}

pub fn readiness(
    candidates: &[Candidate],
    roots: &[Option<PathBuf>],
    path: &Path,
    closed: &[PathBuf],
    live: &Liveness,
) -> (&'static str, Option<String>) {
    if !is_command(path) && !path.exists() {
        return ("gone", None);
    }
    match candidates::inspect(
        candidates,
        roots,
        &path.to_string_lossy(),
        closed,
        |target| blocker(target, live),
    ) {
        Ok(None) => ("ready", None),
        Ok(Some((state, reason))) => (state, Some(reason)),
        Err(error) => ("kept", Some(not_offered(&error.to_string()))),
    }
}

pub fn blocker(target: &Target, live: &Liveness) -> Option<(&'static str, String)> {
    if target.needs_root() {
        return Some((
            "admin",
            "Needs an administrator. Run wsctl disk clean in Terminal.".into(),
        ));
    }
    candidates::refusal(target, live).map(|reason| ("busy", reason))
}

fn not_offered(error: &str) -> String {
    match error.split_once(": ") {
        Some((_, reason)) => reason.to_string(),
        None => error.to_string(),
    }
}

pub fn comes_back(name: &str, recovery: Recovery) -> String {
    if name == summary::DOCKER_BUILD_CACHE {
        return "Docker builds it again, so the next image builds are slower.".into();
    }
    let kind = Kind::from_label(name);
    let sentence = match kind {
        Some(Kind::Logs) => "Apps write new logs as they run.",
        Some(Kind::SavedState) => {
            "Apps reopen without their saved windows, and it builds up again as you use them."
        }
        Some(Kind::BuildOutput) => "Rebuilds on the next build of each project.",
        Some(Kind::Temp) => "Apps create new temporary files when they need them.",
        Some(Kind::Trash) => "Its items do not come back.",
        Some(Kind::RemovedApps) => {
            "Leftovers of apps that are no longer installed. They do not come back."
        }
        _ => by_recovery(recovery),
    };
    sentence.to_string()
}

fn idle_note(name: &str) -> Option<String> {
    (Kind::from_label(name) == Some(Kind::Logs)).then(|| {
        format!(
            "A clean removes only entries untouched for {LOG_IDLE_DAYS} days, so it frees less than this total."
        )
    })
}

fn by_recovery(recovery: Recovery) -> &'static str {
    match recovery {
        Recovery::Safe => "Rebuilds on its own when an app or tool needs it again.",
        Recovery::Refetch => "Downloads again when needed, which takes time and network.",
        Recovery::Keep => "Does not come back. It holds your data or work.",
        Recovery::System => "Belongs to the system. Workstation never removes it.",
        Recovery::Unknown => "Unknown. Check what it is before you remove anything.",
    }
}
