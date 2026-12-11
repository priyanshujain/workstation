#[cfg(target_os = "macos")]
mod tray;

#[cfg(target_os = "macos")]
fn main() {
    tauri::Builder::default()
        .setup(|app| {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            tray::create(app.handle())?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Workstation failed to start");
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Workstation runs on macOS only");
    std::process::exit(1);
}
