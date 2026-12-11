use disk::overview::{DiskOverview, disk_overview};
use disk::util::format_size;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

const TRAY_ID: &str = "workstation";

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(tauri::include_image!("icons/tray.png"))
        .tooltip("Workstation")
        .menu(&menu(app)?)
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

fn menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    for line in disk_lines(disk_overview().as_ref()) {
        menu.append(&MenuItem::new(app, line, false, None::<&str>)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&PredefinedMenuItem::quit(app, Some("Quit Workstation"))?)?;
    Ok(menu)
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
