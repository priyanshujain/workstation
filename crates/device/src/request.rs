use std::panic::{AssertUnwindSafe, catch_unwind};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use updates::UpdatesReport;
use worker::Places;

use crate::backup_sets::BackupSets;
use crate::disk_usage::DiskUsage;
use crate::open_tabs::OpenTabs;
use crate::system_info::{self, SystemInfo};
use crate::{attention, disk_clean, disk_kind, task_log, task_rows};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    ActionItems,
    DiskUsage,
    DiskKind { name: String },
    PlanClean { kind: String, paths: Vec<String> },
    Clean { kind: String, paths: Vec<String> },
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
        Request::SystemInfo => json(SystemInfo::read(app_version)),
        Request::AppInventory => json(apps::inventory()),
        Request::AppIcon { path, size } => json(apps::icon(&path, size)?),
        Request::AppDetail { key } => json(apps::detail(&key)?),
        Request::OpenTabs => json(OpenTabs::read()),
        Request::Displays => json(apps::displays()?),
        Request::BackupSets => json(BackupSets::read()),
        Request::UpdatesReport => json(UpdatesReport::load()),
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
    use crate::app_detail::{self, AppDetail};
    use crate::app_icon;
    use crate::app_inventory::AppInventory;
    use crate::display_list::Displays;

    pub fn inventory() -> AppInventory {
        objc2::rc::autoreleasepool(|_| AppInventory::read())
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
    use crate::desktop_apps;
    use crate::package_detail::{self, PackageDetail};
    use crate::package_inventory::PackageInventory;

    const MACOS_ONLY: &str = "only macOS devices report this";

    pub fn inventory() -> PackageInventory {
        PackageInventory::read()
    }

    pub fn icon(path: &str, _size: u32) -> Result<String, String> {
        desktop_apps::data_url(path)
    }

    pub fn detail(key: &str) -> Result<PackageDetail, String> {
        package_detail::read(key)
    }

    pub fn displays() -> Result<(), String> {
        Err(MACOS_ONLY.into())
    }
}
