use std::process::Command;

use tauri::AppHandle;
use updates::UpdatesReport;
use worker::{Config, Places, Run};

use crate::app_detail::{self, AppDetail};
use crate::app_icon;
use crate::app_inventory::AppInventory;
use crate::attention::{self, Item};
use crate::backup_sets::BackupSets;
use crate::disk_clean::{self, CleanResult};
use crate::disk_kind::{self, DiskKind};
use crate::disk_usage::DiskUsage;
use crate::display_list::Displays;
use crate::open_tabs::OpenTabs;
use crate::pending_updates;
use crate::system_info::SystemInfo;
use crate::task_rows::{self, TaskRow};
use crate::window;

const FULL_DISK_ACCESS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

#[tauri::command]
pub fn opening_page(app: AppHandle) -> String {
    window::opening_page(&app)
}

#[tauri::command(async)]
pub fn remember_page(page: String) -> Result<(), String> {
    window::remember_page(&page)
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
pub fn action_items() -> Vec<Item> {
    attention::read(&DiskUsage::read(), task_rows::now())
}

#[tauri::command(async)]
pub fn system_info(app: AppHandle) -> SystemInfo {
    SystemInfo::read(app.package_info().version.to_string())
}

#[tauri::command(async)]
pub fn app_inventory() -> AppInventory {
    objc2::rc::autoreleasepool(|_| AppInventory::read())
}

#[tauri::command(async)]
pub fn app_icon(path: String, size: u32) -> Result<String, String> {
    app_icon::data_url(&path, size)
}

#[tauri::command(async)]
pub fn app_detail(key: String) -> Result<AppDetail, String> {
    app_detail::read(&key)
}

#[tauri::command(async)]
pub fn disk_kind(name: String) -> Result<DiskKind, String> {
    disk_kind::read(&name)
}

#[tauri::command(async)]
pub fn clean_disk(app: AppHandle, kind: String, paths: Vec<String>) -> Result<CleanResult, String> {
    disk_clean::run(&app, &kind, paths)
}

#[tauri::command(async)]
pub fn open_tabs() -> Result<OpenTabs, String> {
    std::thread::spawn(OpenTabs::read)
        .join()
        .map_err(|_| "reading the open tabs failed".to_string())
}

#[tauri::command(async)]
pub fn displays() -> Displays {
    Displays::read()
}

#[tauri::command(async)]
pub fn backup_sets() -> BackupSets {
    BackupSets::read()
}

#[tauri::command(async)]
pub fn run_history(name: String) -> Result<Vec<Run>, String> {
    let places = Places::default();
    known_task(&places, &name)?;
    Ok(worker::history(&places, &name))
}

#[tauri::command(async)]
pub fn updates_report() -> Option<UpdatesReport> {
    UpdatesReport::load()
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
    known_task(&places, &name)?;
    launch(
        Command::new("/usr/bin/open")
            .args(["-a", "Console"])
            .arg(places.log(&name)),
    )
}

#[tauri::command(async)]
pub fn open_advisory(url: String) -> Result<(), String> {
    if !pending_updates::is_advisory_link(&url) {
        return Err("only advisory links from the updates report can open".into());
    }
    launch(Command::new("/usr/bin/open").arg(url))
}

#[tauri::command(async)]
pub fn open_full_disk_access() -> Result<(), String> {
    launch(Command::new("/usr/bin/open").arg(FULL_DISK_ACCESS))
}

fn known_task(places: &Places, name: &str) -> Result<(), String> {
    let config = Config::load(&places.config).map_err(|error| format!("{error:#}"))?;
    if config.tasks.contains_key(name) {
        Ok(())
    } else {
        Err(format!("no job named {name}"))
    }
}

fn launch(command: &mut Command) -> Result<(), String> {
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}
