fn main() {
    #[cfg(target_os = "macos")]
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "requested_task",
            "show",
            "disk_usage",
            "task_rows",
            "run_task",
            "show_log",
            "open_full_disk_access",
        ]),
    ))
    .expect("failed to prepare the Workstation app")
}
