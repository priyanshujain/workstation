#[cfg(target_os = "macos")]
mod app_detail;
#[cfg(target_os = "macos")]
mod app_icon;
#[cfg(target_os = "macos")]
mod app_inventory;
#[cfg(target_os = "macos")]
mod attention;
#[cfg(target_os = "macos")]
mod backup_sets;
#[cfg(target_os = "macos")]
mod commands;
#[cfg(target_os = "macos")]
mod disk_clean;
#[cfg(target_os = "macos")]
mod disk_kind;
#[cfg(target_os = "macos")]
mod disk_usage;
#[cfg(target_os = "macos")]
mod display_list;
#[cfg(target_os = "macos")]
mod merged_settings;
#[cfg(target_os = "macos")]
mod open_tabs;
#[cfg(target_os = "macos")]
mod pending_updates;
#[cfg(target_os = "macos")]
mod remembered;
#[cfg(target_os = "macos")]
mod single_copy;
#[cfg(target_os = "macos")]
mod system_info;
#[cfg(target_os = "macos")]
mod task_rows;
#[cfg(target_os = "macos")]
mod tilde;
#[cfg(target_os = "macos")]
mod tray;
#[cfg(target_os = "macos")]
mod window;

#[cfg(target_os = "macos")]
fn main() {
    let stop = worker::Stop::default();
    let background = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            if let Err(error) = worker::run_until_signalled(&worker::Places::default(), &stop) {
                eprintln!("background tasks failed: {error:#}");
                std::process::exit(1);
            }
            std::process::exit(0);
        })
    };
    let app = tauri::Builder::default()
        .menu(window::shortcuts)
        .on_menu_event(|app, event| window::on_shortcut(app, event.id().as_ref()))
        .on_window_event(|_, event| {
            if let tauri::WindowEvent::Focused(true) = event {
                system_info::SystemInfo::forget();
                merged_settings::forget();
            }
        })
        .manage(window::RequestedPage::default())
        .invoke_handler(tauri::generate_handler![
            commands::opening_page,
            commands::remember_page,
            commands::show,
            commands::disk_usage,
            commands::action_items,
            commands::system_info,
            commands::app_inventory,
            commands::app_icon,
            commands::app_detail,
            commands::disk_kind,
            commands::clean_disk,
            commands::open_tabs,
            commands::displays,
            commands::backup_sets,
            commands::run_history,
            commands::updates_report,
            commands::task_rows,
            commands::run_task,
            commands::show_log,
            commands::open_advisory,
            commands::open_full_disk_access,
        ])
        .setup(|app| {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            single_copy::keep_newest();
            tray::create(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Workstation failed to start");
    let mut background = Some(background);
    app.run(move |app, event| match event {
        tauri::RunEvent::Reopen { .. } => window::open(app),
        tauri::RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        tauri::RunEvent::Exit => {
            stop.stop();
            if let Some(background) = background.take() {
                let _ = background.join();
            }
        }
        _ => {}
    });
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the Workstation app runs on macOS only; use wsctl here");
    std::process::exit(1);
}
