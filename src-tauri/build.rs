fn main() {
    #[cfg(target_os = "macos")]
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "opening_page",
            "remember_page",
            "show",
            "disk_usage",
            "action_items",
            "system_info",
            "app_inventory",
            "app_icon",
            "app_detail",
            "disk_kind",
            "clean_disk",
            "open_tabs",
            "displays",
            "backup_sets",
            "run_history",
            "updates_report",
            "task_rows",
            "run_task",
            "show_log",
            "open_advisory",
            "open_full_disk_access",
        ]),
    ))
    .expect("failed to prepare the Workstation app")
}
