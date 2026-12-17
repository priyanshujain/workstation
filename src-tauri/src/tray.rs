use std::time::{SystemTime, UNIX_EPOCH};

use disk::overview::{DiskOverview, disk_overview};
use disk::util::format_size;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};
use worker::{Entry, Phase, Places};

const TRAY_ID: &str = "workstation";
const QUIT: &str = "quit";
const RUN: &str = "run:";
const LOG: &str = "log:";

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(tauri::include_image!("icons/tray.png"))
        .tooltip("Workstation")
        .menu(&menu(app)?)
        .on_menu_event(|app, event| chosen(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Enter { .. } = event
                && let Ok(menu) = menu(tray.app_handle())
            {
                let _ = tray.set_menu(Some(menu));
            }
        })
        .build(app)?;
    Ok(())
}

fn chosen(app: &AppHandle, id: &str) {
    let places = Places::default();
    if id == QUIT {
        app.exit(0);
    } else if let Some(name) = id.strip_prefix(RUN) {
        if let Err(error) = worker::request(&places, name) {
            eprintln!("{error:#}");
        }
    } else if let Some(name) = id.strip_prefix(LOG) {
        let _ = std::process::Command::new("/usr/bin/open")
            .args(["-a", "Console"])
            .arg(places.log(name))
            .status();
    }
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for line in disk_lines(disk_overview().as_ref()) {
        menu.append(&label(app, line)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    match worker::entries(&Places::default()) {
        Ok(entries) => {
            for entry in &entries {
                menu.append(&task_menu(app, entry)?)?;
            }
        }
        Err(error) => menu.append(&label(app, format!("Tasks unavailable: {error}"))?)?,
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(
        app,
        QUIT,
        "Quit and Stop Background Tasks",
        true,
        None::<&str>,
    )?)?;
    Ok(menu)
}

fn task_menu(app: &AppHandle, entry: &Entry) -> tauri::Result<Submenu<Wry>> {
    let menu = Submenu::new(app, title(entry, now()), true)?;
    if let Phase::Failed { message, .. } = &entry.phase {
        menu.append(&label(app, message.clone())?)?;
    }
    let action = if entry.task.keep_running {
        "Restart"
    } else {
        "Run Now"
    };
    for (id, text) in [(RUN, action), (LOG, "Show Log")] {
        menu.append(&MenuItem::with_id(
            app,
            format!("{id}{}", entry.name),
            text,
            true,
            None::<&str>,
        )?)?;
    }
    Ok(menu)
}

fn title(entry: &Entry, now: u64) -> String {
    let ago = |at: u64| worker::span(now.saturating_sub(at));
    let state = match &entry.phase {
        Phase::Waiting => "waiting".to_string(),
        Phase::Running { .. } => "running".to_string(),
        Phase::Succeeded { at } => format!("{} ago", ago(*at)),
        Phase::Failed { at, .. } => format!("⚠ failed {} ago", ago(*at)),
    };
    format!("{}: {state}", entry.task.title)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn label(app: &AppHandle, text: String) -> tauri::Result<MenuItem<Wry>> {
    MenuItem::new(app, text, false, None::<&str>)
}

fn disk_lines(overview: Option<&DiskOverview>) -> Vec<String> {
    let Some(overview) = overview else {
        return vec!["Disk usage unavailable".to_string()];
    };
    vec![
        format!("Disk {:.0}% full", overview.usage_percent()),
        format!(
            "{} used of {}",
            format_size(overview.used()),
            format_size(overview.total)
        ),
        format!("{} free", format_size(overview.free)),
    ]
}
