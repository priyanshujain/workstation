use std::path::PathBuf;

use serde::Serialize;

use crate::disk_usage::Amount;
use crate::merged_settings::MergedSettings;

const PACKAGE: &str = "package:";
const NEEDS_A_LOOK: [&str; 3] = ["undeclared", "missing", "unchecked"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub apps: Vec<Listed>,
    pub packages: Vec<Listed>,
    pub default_apps: Vec<DefaultApp>,
    pub replaced: Vec<Replacement>,
    pub merges: Vec<MergedSettings>,
    pub problems: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppRef {
    pub key: String,
    pub name: String,
    pub icon: Option<PathBuf>,
    pub path: Option<PathBuf>,
    pub bundle_id: Option<String>,
}

#[derive(Serialize)]
pub struct Listed {
    #[serde(flatten)]
    pub app: AppRef,
    pub source: &'static str,
    pub detail: Option<String>,
}

#[derive(Serialize)]
pub struct DefaultApp {
    pub app: AppRef,
    pub types: usize,
    pub schemes: usize,
}

#[derive(Serialize)]
pub struct Replacement {
    pub from: AppRef,
    pub to: AppRef,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDetail {
    pub app: AppRef,
    pub extensions: Vec<Handled>,
    pub content_types: Vec<Handled>,
    pub schemes: Vec<Handled>,
    pub replaces: Vec<AppRef>,
    pub replaced_by: Option<AppRef>,
    #[serde(flatten)]
    pub origin: Origin,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub description: Option<String>,
    pub version: Option<String>,
    pub size: Option<Amount>,
    pub last_used: Option<i64>,
    pub package: Option<String>,
    pub store_path: Option<String>,
    pub installed: Option<u64>,
    pub reason: Option<String>,
    pub required_by: Option<String>,
    pub licence: Option<String>,
    pub website: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Handled {
    pub key: String,
    pub description: Option<String>,
    pub state: &'static str,
    pub opens_in: Option<String>,
}

impl AppRef {
    pub fn installed(
        name: String,
        path: PathBuf,
        icon: Option<PathBuf>,
        id: Option<String>,
    ) -> Self {
        Self {
            key: path.display().to_string(),
            name,
            icon,
            path: Some(path),
            bundle_id: id,
        }
    }

    pub fn not_installed(id: &str) -> Self {
        let name = id.rsplit('.').find(|part| !part.is_empty());
        Self {
            key: id.to_string(),
            name: name.unwrap_or(id).to_string(),
            icon: None,
            path: None,
            bundle_id: Some(id.to_string()),
        }
    }

    pub fn package(name: &str) -> Self {
        Self {
            key: format!("{PACKAGE}{name}"),
            name: name.to_string(),
            icon: None,
            path: None,
            bundle_id: None,
        }
    }
}

impl Listed {
    pub fn package(name: &str, source: &'static str, detail: &str) -> Self {
        Self {
            app: AppRef::package(name),
            source,
            detail: Some(detail.to_string()),
        }
    }
}

impl AppDetail {
    pub fn of_package(name: &str, origin: Origin) -> Self {
        Self {
            app: AppRef::package(name),
            extensions: Vec::new(),
            content_types: Vec::new(),
            schemes: Vec::new(),
            replaces: Vec::new(),
            replaced_by: None,
            origin,
        }
    }
}

pub fn package_named(key: &str) -> Option<&str> {
    key.strip_prefix(PACKAGE)
}

pub fn in_order(mut packages: Vec<Listed>) -> Vec<Listed> {
    packages.sort_by_key(|package| {
        (
            !NEEDS_A_LOOK.contains(&package.source),
            package.app.name.to_lowercase(),
        )
    });
    packages
}

pub fn by_types(mut apps: Vec<DefaultApp>) -> Vec<DefaultApp> {
    apps.sort_by_key(|group| std::cmp::Reverse(group.types + group.schemes));
    apps
}
