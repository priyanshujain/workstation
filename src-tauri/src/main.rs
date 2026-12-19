#[cfg(target_os = "macos")]
mod commands;
#[cfg(target_os = "macos")]
mod confirm_clean;
#[cfg(target_os = "macos")]
mod fleet;
#[cfg(target_os = "macos")]
mod single_copy;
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
                device::system_info::SystemInfo::forget();
                device::merged_settings::forget();
            }
        })
        .manage(window::RequestedPage::default())
        .invoke_handler(tauri::generate_handler![
            commands::opening_page,
            commands::remember_page,
            commands::show,
            commands::devices,
            commands::ask,
            commands::clean_disk,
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
