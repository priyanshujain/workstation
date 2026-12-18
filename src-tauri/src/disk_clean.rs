use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError, mpsc};

use block2::RcBlock;
use disk::candidates::{self, Candidate};
use disk::cleanup::CleanAction;
use disk::conventions::Kind;
use disk::liveness::Liveness;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSButton, NSModalResponse, NSWindow,
};
use objc2_foundation::{NSRect, NSString};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::disk_kind::{self, Snapshot};
use crate::disk_usage::Amount;
use crate::tilde;

const LABEL: &str = "main";
const PROGRESS: &str = "disk-clean-progress";
const LISTED_IN_SHEET: usize = 5;

static CLEANING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Default)]
pub struct CleanResult {
    cancelled: bool,
    freed: Option<Amount>,
    cleaned: Vec<Outcome>,
    failed: Vec<Outcome>,
    skipped: Vec<Outcome>,
    gone: Vec<String>,
}

#[derive(Serialize)]
struct Outcome {
    path: String,
    detail: String,
}

struct Sheet {
    title: String,
    detail: String,
}

pub fn run(app: &AppHandle, kind: &str, paths: Vec<String>) -> Result<CleanResult, String> {
    let _only_one = only_one()?;
    let snapshot = Snapshot::load(kind)?;
    let (wanted, gone) = requested(&snapshot, paths)?;
    let mut result = CleanResult {
        gone: gone
            .iter()
            .map(|path| tilde::shorten(Path::new(path)))
            .collect(),
        ..CleanResult::default()
    };
    if wanted.is_empty() {
        return Ok(result);
    }
    progress(app, format!("Measuring {}…", count(wanted.len(), "folder")));
    let closed = disk::platform::closed_paths();
    let chosen = candidates::choose(candidates::discover(&closed), &wanted, &closed)
        .map_err(|error| format!("{error:#}"))?;
    let chosen = candidates::measured(chosen, &closed);
    let live = Liveness::snapshot();
    let mut ready = Vec::new();
    let mut held = Vec::new();
    for candidate in chosen {
        match disk_kind::blocker(&candidate.target, &live) {
            Some((state, reason)) => {
                held.push((state, noun(&candidate)));
                result.skipped.push(Outcome {
                    path: shown(&candidate),
                    detail: reason,
                });
            }
            None => ready.push(candidate),
        }
    }
    if ready.is_empty() {
        return Ok(result);
    }
    progress(app, "Waiting for you to confirm…".into());
    let sheet = sheet(&snapshot, &ready, &held);
    if !confirm(app, sheet)? {
        result.cancelled = true;
        return Ok(result);
    }
    let mut freed = 0;
    for (index, candidate) in ready.iter().enumerate() {
        progress(
            app,
            format!(
                "Cleaning {} of {}: {}",
                index + 1,
                ready.len(),
                shown(candidate)
            ),
        );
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
    progress(app, format!("Measuring {kind} again…"));
    disk::report::load_refreshing(
        &disk::projects::default_roots(),
        disk::projects::MAX_DEPTH,
        false,
        &[kind.to_string()],
    );
    Ok(result)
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
    if !snapshot.is_safe() {
        return Err(format!(
            "{} is not marked safe to clean",
            snapshot.line.name
        ));
    }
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
    Ok(wanted
        .into_iter()
        .partition(|path| Path::new(path).symlink_metadata().is_ok()))
}

fn shown(candidate: &Candidate) -> String {
    candidate
        .target
        .path()
        .map_or_else(|| candidate.id.clone(), tilde::shorten)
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

fn progress(app: &AppHandle, text: String) {
    let _ = app.emit_to(LABEL, PROGRESS, text);
}

fn confirm(app: &AppHandle, sheet: Sheet) -> Result<bool, String> {
    let (answer, answered) = mpsc::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let Some(pointer) = handle
            .get_webview_window(LABEL)
            .and_then(|window| window.ns_window().ok())
        else {
            return;
        };
        // SAFETY: the settings window is alive on the main thread while this closure runs.
        let sheet_window = unsafe { &*(pointer as *const NSWindow) };
        let alert = NSAlert::new(main);
        alert.setAlertStyle(NSAlertStyle::Warning);
        alert.setMessageText(&NSString::from_str(&sheet.title));
        alert.setInformativeText(&NSString::from_str(&sheet.detail));
        alert
            .addButtonWithTitle(&NSString::from_str("Clean"))
            .setHasDestructiveAction(true);
        let cancel = alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        cancel.setKeyEquivalent(&NSString::from_str("\r"));
        let escape = NSButton::initWithFrame(NSButton::alloc(main), NSRect::ZERO);
        escape.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        // SAFETY: the alert keeps the Cancel button alive for as long as this button exists.
        unsafe {
            escape.setTarget(Some(&cancel));
            escape.setAction(Some(sel!(performClick:)));
        }
        escape.setTransparent(true);
        alert.layout();
        if let Some(content) = alert.window().contentView() {
            content.addSubview(&escape);
        }
        let handler = RcBlock::new(move |response: NSModalResponse| {
            let _ = answer.send(response == NSAlertFirstButtonReturn);
        });
        alert.beginSheetModalForWindow_completionHandler(sheet_window, Some(&handler));
    })
    .map_err(|error| error.to_string())?;
    Ok(answered.recv().unwrap_or(false))
}
