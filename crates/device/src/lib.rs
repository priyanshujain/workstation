#[cfg(target_os = "macos")]
mod app_detail;
#[cfg(target_os = "macos")]
mod app_icon;
#[cfg(target_os = "macos")]
mod app_inventory;
mod app_record;
pub mod attention;
mod backup_sets;
#[cfg(target_os = "macos")]
mod brew_formulae;
mod declaration;
#[cfg(not(target_os = "macos"))]
mod default_types;
#[cfg(not(target_os = "macos"))]
mod desktop_apps;
pub mod disk_clean;
mod disk_kind;
pub mod disk_usage;
#[cfg(target_os = "macos")]
mod display_list;
mod installed_command;
mod mcp_expansion;
mod mcp_probe;
mod mcp_redaction;
pub mod mcp_servers;
pub mod merged_settings;
mod open_tabs;
#[cfg(not(target_os = "macos"))]
mod package_detail;
#[cfg(not(target_os = "macos"))]
mod package_inventory;
mod pending_updates;
mod remembered;
mod remote;
mod remote_docker;
mod request;
pub mod resources;
mod serve;
pub mod system_info;
mod task_log;
mod task_rows;
mod tilde;

pub use installed_command::InstalledCommand;
pub use remote::{Remote, State};
pub use request::{Request, answer};
pub use serve::serve;
pub use task_rows::remote_docker_is_down;
