#[cfg(target_os = "macos")]
mod tray;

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
        .setup(|app| {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            tray::create(app.handle())?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Workstation failed to start");
    let mut background = Some(background);
    app.run(move |_, event| {
        if let tauri::RunEvent::Exit = event {
            stop.stop();
            if let Some(background) = background.take() {
                let _ = background.join();
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the Workstation app runs on macOS only; use wsctl here");
    std::process::exit(1);
}
