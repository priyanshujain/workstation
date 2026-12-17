use std::process::Command;

use tauri::AppHandle;
use worker::{Config, Places};

use crate::disk_usage::DiskUsage;
use crate::task_rows::{self, TaskRow};
use crate::window::{self, TaskRequest};

const FULL_DISK_ACCESS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

#[tauri::command]
pub fn requested_task(app: AppHandle) -> Option<TaskRequest> {
    window::take_requested_task(&app)
}

#[tauri::command]
pub fn show(app: AppHandle) {
    window::show(&app);
}

#[tauri::command(async)]
pub fn disk_usage() -> DiskUsage {
    DiskUsage::read()
}

#[tauri::command(async)]
pub fn task_rows() -> Result<Vec<TaskRow>, String> {
    task_rows::read(&Places::default()).map_err(|error| format!("{error:#}"))
}

#[tauri::command(async)]
pub fn run_task(name: String) -> Result<(), String> {
    worker::request(&Places::default(), &name).map_err(|error| format!("{error:#}"))
}

#[tauri::command(async)]
pub fn show_log(name: String) -> Result<(), String> {
    let places = Places::default();
    let config = Config::load(&places.config).map_err(|error| format!("{error:#}"))?;
    if !config.tasks.contains_key(&name) {
        return Err(format!("no task named {name}"));
    }
    launch(
        Command::new("/usr/bin/open")
            .args(["-a", "Console"])
            .arg(places.log(&name)),
    )
}

#[tauri::command(async)]
pub fn open_full_disk_access() -> Result<(), String> {
    launch(Command::new("/usr/bin/open").arg(FULL_DISK_ACCESS))
}

fn launch(command: &mut Command) -> Result<(), String> {
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}
