#[cfg(target_os = "macos")]
mod app_detail;
#[cfg(target_os = "macos")]
mod app_icon;
#[cfg(target_os = "macos")]
mod app_inventory;
pub mod attention;
mod backup_sets;
mod declaration;
#[cfg(not(target_os = "macos"))]
mod desktop_apps;
pub mod disk_clean;
mod disk_kind;
pub mod disk_usage;
#[cfg(target_os = "macos")]
mod display_list;
pub mod merged_settings;
mod open_tabs;
#[cfg(not(target_os = "macos"))]
mod package_detail;
#[cfg(not(target_os = "macos"))]
mod package_inventory;
mod pending_updates;
mod remembered;
mod remote;
mod request;
mod serve;
pub mod system_info;
mod task_log;
mod task_rows;
mod tilde;

pub use remote::{Remote, State};
pub use request::{Request, answer};
pub use serve::serve;
