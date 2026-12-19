use std::path::PathBuf;
use std::process::Command;

use device::Request;
use device::disk_clean::CleanResult;
use serde_json::Value;
use tauri::AppHandle;
use updates::{Part, UpdatesReport};
use worker::Places;

use crate::confirm_clean;
use crate::fleet::{self, Device};
use crate::window::{self, Place};

const FULL_DISK_ACCESS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

#[tauri::command]
pub fn opening_page(app: AppHandle) -> Place {
    window::opening_page(&app)
}

#[tauri::command(async)]
pub fn remember_page(place: Place) -> Result<(), String> {
    window::remember_page(&place)
}

#[tauri::command]
pub fn show(app: AppHandle) {
    window::show(&app);
}

#[tauri::command(async)]
pub fn devices() -> Vec<Device> {
    fleet::devices()
}

#[tauri::command]
pub async fn ask(device: String, request: Request) -> Result<Value, String> {
    off_the_runtime(move || {
        if request.deletes() {
            return Err("cleaning needs a confirmation".into());
        }
        fleet::ask(&device, request, &|_| {})
    })
    .await
}

#[tauri::command]
pub async fn clean_disk(
    app: AppHandle,
    device: String,
    kind: String,
    paths: Vec<String>,
) -> Result<CleanResult, String> {
    off_the_runtime(move || confirm_clean::run(&app, &device, kind, paths)).await
}

#[tauri::command]
pub async fn show_log(device: String, name: String) -> Result<(), String> {
    off_the_runtime(move || {
        let text = fleet::ask(&device, Request::TaskLog { name: name.clone() }, &|_| {})?;
        let log = if fleet::is_this_mac(&device) {
            Places::default().log(&name)
        } else {
            copy_log(&device, &name, text.as_str().unwrap_or_default())?
        };
        launch(
            Command::new("/usr/bin/open")
                .args(["-a", "Console"])
                .arg(log),
        )
    })
    .await
}

#[tauri::command]
pub async fn open_advisory(device: String, url: String) -> Result<(), String> {
    off_the_runtime(move || {
        let report: Option<UpdatesReport> =
            serde_json::from_value(fleet::ask(&device, Request::UpdatesReport, &|_| {})?)
                .map_err(|error| error.to_string())?;
        let listed = report.is_some_and(|report| match report.advisories {
            Part::Checked { items, .. } => items.iter().any(|advisory| advisory.url == url),
            Part::Failed { .. } => false,
        });
        if !listed || !url.starts_with("https://") {
            return Err("only advisory links from the updates report can open".into());
        }
        launch(Command::new("/usr/bin/open").arg(url))
    })
    .await
}

#[tauri::command(async)]
pub fn open_full_disk_access() -> Result<(), String> {
    launch(Command::new("/usr/bin/open").arg(FULL_DISK_ACCESS))
}

async fn off_the_runtime<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}

fn copy_log(device: &str, name: &str, text: &str) -> Result<PathBuf, String> {
    let folder = dirs::cache_dir()
        .ok_or("no cache folder")?
        .join("workstation/device-logs")
        .join(device.replace('/', "_"));
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let log = folder.join(format!("{name}.log"));
    std::fs::write(&log, text).map_err(|error| error.to_string())?;
    Ok(log)
}

fn launch(command: &mut Command) -> Result<(), String> {
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}
