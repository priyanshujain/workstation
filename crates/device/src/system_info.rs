use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use serde::Serialize;
use updates::UpdatesReport;

use crate::remembered::Remembered;

#[cfg(target_os = "linux")]
#[path = "machine_linux.rs"]
mod machine;
#[cfg(target_os = "macos")]
#[path = "machine_macos.rs"]
mod machine;

const SYSTEM_PROFILES: [&str; 2] = [
    "/nix/var/nix/profiles/system",
    "/nix/var/nix/profiles/system-manager-profiles/system-manager",
];

pub use machine::hostname;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    #[serde(flatten)]
    machine: Machine,
    app_version: Option<String>,
    wsctl_version: Option<String>,
    full_disk_access: Option<bool>,
    configuration: Configuration,
    updates_checked: Option<u64>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Machine {
    system: String,
    version: Option<String>,
    build: Option<String>,
    kernel: Option<String>,
    model: Option<String>,
    model_identifier: Option<String>,
    chip: Option<String>,
    memory: Option<u64>,
    booted: Option<u64>,
    hostname: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Configuration {
    path: String,
    found: bool,
    commit: Option<String>,
    subject: Option<String>,
    committed: Option<u64>,
    dirty: Option<bool>,
    applied: Option<u64>,
}

static LATEST: Remembered<SystemInfo> = Remembered::for_a_while(Duration::from_secs(60));

impl SystemInfo {
    pub fn read(app_version: Option<&str>) -> Self {
        LATEST.get_or(|| Self::measure(app_version))
    }

    pub fn forget() {
        LATEST.forget();
    }

    fn measure(app_version: Option<&str>) -> Self {
        Self {
            machine: machine::read(),
            app_version: app_version.map(str::to_string),
            wsctl_version: match app_version {
                Some(_) => wsctl_version(),
                None => Some(env!("CARGO_PKG_VERSION").into()),
            },
            full_disk_access: if cfg!(target_os = "linux") {
                Some(disk::elevation::without_password())
            } else {
                full_disk_access(app_version)
            },
            configuration: Configuration::read(),
            updates_checked: UpdatesReport::load()
                .ok()
                .flatten()
                .map(|report| report.pending_checked_at()),
        }
    }
}

pub fn full_disk_access(app_version: Option<&str>) -> Option<bool> {
    (cfg!(target_os = "macos") && app_version.is_some()).then(disk::platform::has_full_disk_access)
}

impl Configuration {
    fn read() -> Self {
        let link = wsctl_core::paths::config_home().join("home-manager");
        let path = std::fs::canonicalize(&link).unwrap_or(link);
        let found = path.join("flake.nix").exists();
        let git = found.then(git).flatten();
        let last = git.as_deref().and_then(|git| last_commit(git, &path));
        let (commit, subject, committed) = match last {
            Some((commit, subject, committed)) => (Some(commit), Some(subject), committed),
            None => (None, None, None),
        };
        Self {
            dirty: git.as_deref().and_then(|git| dirty(git, &path)),
            path: path.display().to_string(),
            found,
            commit,
            subject,
            committed,
            applied: wsctl_core::applied::last().or_else(newest_profile),
        }
    }
}

fn wsctl_version() -> Option<String> {
    let wsctl = std::env::current_exe().ok()?.with_file_name("wsctl");
    let version = output(Command::new(wsctl).arg("--version"))?;
    Some(
        version
            .trim()
            .trim_start_matches("wsctl")
            .trim()
            .to_string(),
    )
}

fn newest_profile() -> Option<u64> {
    let user = std::env::var("USER").unwrap_or_default();
    [
        PathBuf::from(SYSTEM_PROFILES[0]),
        PathBuf::from(SYSTEM_PROFILES[1]),
        wsctl_core::paths::state_home().join("nix/profiles/home-manager"),
        PathBuf::from(format!(
            "/nix/var/nix/profiles/per-user/{user}/home-manager"
        )),
    ]
    .iter()
    .filter(|profile| !never_activated(profile))
    .filter_map(|profile| std::fs::symlink_metadata(profile).ok()?.modified().ok())
    .max()
    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
    .map(|elapsed| elapsed.as_secs())
}

fn never_activated(profile: &Path) -> bool {
    let running = Path::new("/run/current-system");
    cfg!(target_os = "macos")
        && profile == Path::new(SYSTEM_PROFILES[0])
        && running.canonicalize().ok() != profile.canonicalize().ok()
}

fn git() -> Option<PathBuf> {
    let user = std::env::var("USER").unwrap_or_default();
    let home = dirs::home_dir()?;
    let from_nix = [
        PathBuf::from(format!("/etc/profiles/per-user/{user}/bin/git")),
        home.join(".nix-profile/bin/git"),
        PathBuf::from("/run/current-system/sw/bin/git"),
    ];
    from_nix
        .into_iter()
        .find(|git| git.exists())
        .or_else(developer_git)
}

#[cfg(target_os = "linux")]
fn developer_git() -> Option<PathBuf> {
    let git = PathBuf::from("/usr/bin/git");
    git.exists().then_some(git)
}

#[cfg(target_os = "macos")]
fn developer_git() -> Option<PathBuf> {
    let developer = output(Command::new("/usr/bin/xcode-select").arg("-p"))?;
    Path::new(developer.trim())
        .is_dir()
        .then(|| PathBuf::from("/usr/bin/git"))
}

fn last_commit(git: &Path, repository: &Path) -> Option<(String, String, Option<u64>)> {
    let line = output(Command::new(git).arg("-C").arg(repository).args([
        "log",
        "-1",
        "--format=%h%x00%ct%x00%s",
    ]))?;
    let mut parts = line.trim_end().splitn(3, '\0');
    let commit = parts.next()?.to_string();
    let committed = parts.next()?.parse().ok();
    Some((
        commit,
        parts.next().unwrap_or_default().to_string(),
        committed,
    ))
}

fn dirty(git: &Path, repository: &Path) -> Option<bool> {
    let changes = output(Command::new(git).arg("-C").arg(repository).args([
        "--no-optional-locks",
        "status",
        "--porcelain",
    ]))?;
    Some(!changes.trim().is_empty())
}

fn output(command: &mut Command) -> Option<String> {
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}
