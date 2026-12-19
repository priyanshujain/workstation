fn main() {
    #[cfg(target_os = "macos")]
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "opening_page",
            "remember_page",
            "show",
            "devices",
            "ask",
            "clean_disk",
            "show_log",
            "open_advisory",
            "open_full_disk_access",
        ]),
    ))
    .expect("failed to prepare the Workstation app")
}
