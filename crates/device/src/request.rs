use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use updates::UpdatesReport;
use usage::Period;
use worker::Places;

use crate::backup_sets::BackupSets;
use crate::disk_usage::DiskUsage;
use crate::open_tabs::OpenTabs;
use crate::system_info::{self, SystemInfo};
use crate::{attention, disk_clean, disk_kind, resources, task_log, task_rows};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    ActionItems,
    DiskUsage,
    DiskKind { name: String },
    PlanClean { kind: String, paths: Vec<String> },
    Clean { kind: String, paths: Vec<String> },
    Resources { period: Period },
    StartRecording { name: String },
    StopRecording,
    SystemInfo,
    AppInventory,
    AppIcon { path: String, size: u32 },
    AppDetail { key: String },
    OpenTabs,
    Displays,
    BackupSets,
    UpdatesReport,
    TaskRows,
    RunTask { name: String },
    RunHistory { name: String },
    TaskLog { name: String },
}

impl Request {
    pub fn deletes(&self) -> bool {
        matches!(self, Self::Clean { .. })
    }

    pub fn can_repeat(&self) -> bool {
        !matches!(
            self,
            Self::Clean { .. }
                | Self::RunTask { .. }
                | Self::StartRecording { .. }
                | Self::StopRecording
        )
    }

    pub fn reads_as_root(&self) -> bool {
        matches!(
            self,
            Self::DiskKind { .. } | Self::PlanClean { .. } | Self::Clean { .. }
        )
    }

    pub fn takes_long(&self) -> bool {
        self.deletes() || matches!(self, Self::PlanClean { .. })
    }
}

pub fn answer(
    request: Request,
    app_version: Option<&str>,
    progress: &dyn Fn(String),
) -> Result<Value, String> {
    catch_unwind(AssertUnwindSafe(|| respond(request, app_version, progress)))
        .unwrap_or_else(|_| Err("Workstation failed while it read this".into()))
}

fn respond(
    request: Request,
    app_version: Option<&str>,
    progress: &dyn Fn(String),
) -> Result<Value, String> {
    match request {
        Request::ActionItems => json(attention::read(
            &DiskUsage::read(),
            task_rows::now(),
            system_info::full_disk_access(app_version),
        )),
        Request::DiskUsage => json(DiskUsage::read()),
        Request::DiskKind { name } => json(disk_kind::read(&name)?),
        Request::PlanClean { kind, paths } => json(disk_clean::plan(&kind, paths, progress)?),
        Request::Clean { kind, paths } => json(disk_clean::clean(&kind, paths, progress)?),
        Request::Resources { period } => {
            json(resources::read(period).map_err(|error| format!("{error:#}"))?)
        }
        Request::StartRecording { name } => {
            json(resources::start_recording(&name).map_err(|error| format!("{error:#}"))?)
        }
        Request::StopRecording => {
            json(resources::stop_recording().map_err(|error| format!("{error:#}"))?)
        }
        Request::SystemInfo => json(SystemInfo::read(app_version)),
        Request::AppInventory => json(apps::inventory()),
        Request::AppIcon { path, size } => json(apps::icon(&path, size)?),
        Request::AppDetail { key } => json(apps::detail(&key)?),
        Request::OpenTabs => json(OpenTabs::read()),
        Request::Displays => json(apps::displays()?),
        Request::BackupSets => json(BackupSets::read()),
        Request::UpdatesReport => {
            json(UpdatesReport::load().map_err(|error| format!("{error:#}"))?)
        }
        Request::TaskRows => {
            json(task_rows::read(&Places::default()).map_err(|error| format!("{error:#}"))?)
        }
        Request::RunTask { name } => {
            json(worker::request(&Places::default(), &name).map_err(|error| format!("{error:#}"))?)
        }
        Request::RunHistory { name } => {
            let places = Places::default();
            task_log::known(&places, &name)?;
            json(worker::history(&places, &name))
        }
        Request::TaskLog { name } => json(task_log::read(&name)?),
    }
}

fn json(value: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

#[cfg(target_os = "macos")]
mod apps {
    use crate::app_record::{AppDetail, Inventory};
    use crate::display_list::Displays;
    use crate::{app_detail, app_icon, app_inventory};

    pub fn inventory() -> Inventory {
        objc2::rc::autoreleasepool(|_| app_inventory::read())
    }

    pub fn icon(path: &str, size: u32) -> Result<String, String> {
        app_icon::data_url(path, size)
    }

    pub fn detail(key: &str) -> Result<AppDetail, String> {
        app_detail::read(key)
    }

    pub fn displays() -> Result<Displays, String> {
        Ok(Displays::read())
    }
}

#[cfg(not(target_os = "macos"))]
mod apps {
    use crate::app_record::{AppDetail, Inventory};
    use crate::{desktop_apps, package_detail, package_inventory};

    const MACOS_ONLY: &str = "only macOS devices report this";

    pub fn inventory() -> Inventory {
        package_inventory::read()
    }

    pub fn icon(path: &str, _size: u32) -> Result<String, String> {
        desktop_apps::data_url(path)
    }

    pub fn detail(key: &str) -> Result<AppDetail, String> {
        package_detail::read(key)
    }

    pub fn displays() -> Result<(), String> {
        Err(MACOS_ONLY.into())
    }
}
