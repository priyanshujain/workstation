use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::app_record::AppRef;

const SYSTEM_SHARE: &str = "/usr/share";
const HOME_SHARE: &str = "nix/profiles/home-manager/home-path/share";
const THEMES: [&str; 3] = ["hicolor", "Adwaita", "AdwaitaLegacy"];
const GENERIC_ICON: &str = "application-x-executable";
const WANTED_PIXELS: u32 = 128;
const LARGEST_ICON: u64 = 4 << 20;

#[derive(Clone)]
pub struct DesktopApp {
    pub name: String,
    pub icon: Option<PathBuf>,
    pub comment: Option<String>,
    pub file: PathBuf,
    pub package: Option<String>,
}

impl DesktopApp {
    pub fn to_ref(&self) -> AppRef {
        AppRef::installed(
            self.name.clone(),
            self.file.clone(),
            self.icon.clone(),
            Some(self.id()),
        )
    }

    pub fn id(&self) -> String {
        self.file
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

pub fn installed() -> Vec<DesktopApp> {
    let mut apps = installed_in(&home_share());
    let mut system = installed_in(Path::new(SYSTEM_SHARE));
    let owners = owners(&system);
    for app in &mut system {
        app.package = owners.get(&app.file).cloned();
    }
    let known: Vec<String> = apps.iter().map(DesktopApp::id).collect();
    apps.extend(system.into_iter().filter(|app| !known.contains(&app.id())));
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

pub fn icon_named(name: &str) -> Option<PathBuf> {
    let name = name.to_lowercase();
    installed()
        .into_iter()
        .filter(|app| app.name.to_lowercase().split(' ').next() == Some(&name))
        .find_map(|app| app.icon)
}

fn owners(apps: &[DesktopApp]) -> BTreeMap<PathBuf, String> {
    if apps.is_empty() {
        return BTreeMap::new();
    }
    let output = Command::new("pacman")
        .arg("-Qo")
        .args(apps.iter().map(|app| &app.file))
        .env("LC_ALL", "C")
        .output();
    let listing = output.map(|output| output.stdout).unwrap_or_default();
    String::from_utf8_lossy(&listing)
        .lines()
        .filter_map(owner)
        .map(|(file, package)| (file.into(), package.to_string()))
        .collect()
}

pub fn data_url(path: &str) -> Result<String, String> {
    let icon = Path::new(path);
    let plain = icon
        .components()
        .all(|part| !matches!(part, Component::ParentDir | Component::CurDir));
    let shares = [home_share(), SYSTEM_SHARE.into()];
    let known = shares
        .iter()
        .flat_map(|share| [share.join("icons"), share.join("pixmaps")])
        .any(|folder| icon.starts_with(folder))
        || shares
            .iter()
            .flat_map(|share| installed_in(share))
            .any(|app| app.icon.as_deref() == Some(icon));
    let kind = match icon.extension().and_then(|extension| extension.to_str()) {
        Some("svg") => "svg+xml",
        Some("png") => "png",
        _ => return Err(format!("{path} is not an icon")),
    };
    let small = icon.metadata().is_ok_and(|meta| meta.len() <= LARGEST_ICON);
    if !(plain && known && small) {
        return Err(format!("{path} is not an app icon"));
    }
    let bytes = std::fs::read(icon).map_err(|error| error.to_string())?;
    Ok(format!(
        "data:image/{kind};base64,{}",
        STANDARD.encode(bytes)
    ))
}

fn home_share() -> PathBuf {
    wsctl_core::paths::state_home().join(HOME_SHARE)
}

fn owner(line: &str) -> Option<(&str, &str)> {
    let (file, package) = line.split_once(" is owned by ")?;
    Some((file, package.split_whitespace().next()?))
}

fn installed_in(share: &Path) -> Vec<DesktopApp> {
    children(&share.join("applications"))
        .into_iter()
        .filter_map(|file| {
            let entry = std::fs::read_to_string(&file).ok()?;
            let entry = shown_entry(&entry)?;
            Some(DesktopApp {
                name: entry.name,
                icon: entry
                    .icon
                    .and_then(|icon| icon_file(share, &icon))
                    .or_else(|| icon_file(Path::new(SYSTEM_SHARE), GENERIC_ICON)),
                comment: entry.comment,
                file,
                package: None,
            })
        })
        .collect()
}

struct Entry {
    name: String,
    icon: Option<String>,
    comment: Option<String>,
}

fn shown_entry(entry: &str) -> Option<Entry> {
    let section = entry.split("[Desktop Entry]").nth(1)?;
    let value = |key: &str| {
        section
            .lines()
            .take_while(|line| !line.starts_with('['))
            .filter_map(|line| line.split_once('='))
            .find(|(name, _)| name.trim() == key)
            .map(|(_, value)| value.trim().to_string())
    };
    if value("NoDisplay").as_deref() == Some("true") {
        return None;
    }
    Some(Entry {
        name: value("Name")?,
        icon: value("Icon"),
        comment: value("Comment"),
    })
}

fn icon_file(share: &Path, icon: &str) -> Option<PathBuf> {
    if icon.starts_with('/') {
        return Some(PathBuf::from(icon)).filter(|path| path.is_file());
    }
    let named = |folder: &Path| {
        ["svg", "png"]
            .map(|extension| folder.join(format!("{icon}.{extension}")))
            .into_iter()
            .find(|file| file.is_file())
    };
    THEMES
        .iter()
        .find_map(|theme| {
            children(&share.join("icons").join(theme))
                .into_iter()
                .filter_map(|size| Some((distance(&size)?, size)))
                .flat_map(|(distance, size)| {
                    children(&size)
                        .into_iter()
                        .map(move |context| (distance, context))
                })
                .filter_map(|(distance, context)| Some((distance, named(&context)?)))
                .min()
                .map(|(_, file)| file)
        })
        .or_else(|| named(&share.join("pixmaps")))
}

fn distance(folder: &Path) -> Option<u32> {
    let name = folder.file_name()?.to_str()?;
    if name == "scalable" {
        return Some(0);
    }
    let pixels: u32 = name.split('x').next()?.parse().ok()?;
    Some(if pixels >= WANTED_PIXELS {
        pixels - WANTED_PIXELS + 1
    } else {
        10_000 - pixels
    })
}

fn children(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sharpest_small_icon_wins_and_hidden_entries_have_none() {
        let share = tempfile::tempdir().unwrap();
        for size in ["16x16", "128x128", "1024x1024"] {
            let folder = share.path().join("icons/hicolor").join(size).join("apps");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("zed.png"), "").unwrap();
        }

        let found = icon_file(share.path(), "zed").unwrap();

        assert!(found.ends_with("128x128/apps/zed.png"), "{found:?}");
        assert!(shown_entry("[Desktop Entry]\nName=Portal\nNoDisplay=true\n").is_none());
        let zed =
            shown_entry("[Desktop Entry]\nName=Zed\nIcon=zed\n[Desktop Action x]\nComment=New\n")
                .unwrap();
        assert_eq!(
            (zed.name.as_str(), zed.icon.as_deref()),
            ("Zed", Some("zed"))
        );
        assert_eq!(zed.comment, None);
    }
}
