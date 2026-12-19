use std::sync::{Mutex, TryLockError, mpsc};

use block2::RcBlock;
use device::Request;
use device::disk_clean::{CleanPlan, CleanResult, Sheet};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSButton, NSModalResponse, NSWindow,
};
use objc2_foundation::{NSRect, NSString};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::fleet;

const LABEL: &str = "main";
const PROGRESS: &str = "disk-clean-progress";

static CLEANING: Mutex<()> = Mutex::new(());

pub fn run(
    app: &AppHandle,
    device: &str,
    kind: String,
    paths: Vec<String>,
) -> Result<CleanResult, String> {
    let _only_one = match CLEANING.try_lock() {
        Err(TryLockError::WouldBlock) => return Err("a clean is already running".into()),
        guard => guard,
    };
    let progress = |text: String| {
        let _ = app.emit_to(LABEL, PROGRESS, text);
    };
    let plan = Request::PlanClean {
        kind: kind.clone(),
        paths,
    };
    let mut plan: CleanPlan = parsed(fleet::ask(device, plan, &progress)?)?;
    if plan.ready.is_empty() {
        return Ok(plan.nothing_ready());
    }
    let devices = fleet::devices();
    if devices.len() > 1
        && let Some(named) = devices.iter().find(|known| known.id == device)
    {
        plan.sheet.detail = format!("On {}:\n{}", named.name, plan.sheet.detail);
    }
    progress("Waiting for you to confirm…".into());
    if !confirm(app, std::mem::take(&mut plan.sheet))? {
        return Ok(plan.cancelled());
    }
    let clean = Request::Clean {
        kind,
        paths: std::mem::take(&mut plan.ready),
    };
    let result = fleet::ask(device, clean, &progress).map_err(|problem| {
        if fleet::is_connected(device) {
            problem
        } else {
            format!("{problem}. The clean may still go on, look again when {device} is back.")
        }
    })?;
    Ok(plan.finished(parsed(result)?))
}

fn parsed<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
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
