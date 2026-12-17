#[cfg(target_os = "macos")]
mod commands;
#[cfg(target_os = "macos")]
mod disk_usage;
#[cfg(target_os = "macos")]
mod single_copy;
#[cfg(target_os = "macos")]
mod task_rows;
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
        .on_menu_event(|_, event| window::on_shortcut(event.id().as_ref()))
        .manage(window::RequestedTask::default())
        .invoke_handler(tauri::generate_handler![
            commands::requested_task,
            commands::show,
            commands::disk_usage,
            commands::task_rows,
            commands::run_task,
            commands::show_log,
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
    app.run(move |_, event| match event {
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
