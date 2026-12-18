use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use serde::Serialize;

use crate::remembered::Remembered;

const SYSTEM_PROFILE: &str = "/nix/var/nix/profiles/system";

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    macos: Option<String>,
    build: Option<String>,
    model: Option<String>,
    model_identifier: Option<String>,
    chip: Option<String>,
    memory: Option<u64>,
    booted: Option<u64>,
    hostname: Option<String>,
    app_version: String,
    wsctl_version: Option<String>,
    full_disk_access: bool,
    configuration: Configuration,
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
    pub fn read(app_version: String) -> Self {
        LATEST.get_or(|| Self::measure(app_version))
    }

    pub fn forget() {
        LATEST.forget();
    }

    fn measure(app_version: String) -> Self {
        Self {
            macos: text("kern.osproductversion"),
            build: text("kern.osversion"),
            model: marketing_name(),
            model_identifier: text("hw.model"),
            chip: text("machdep.cpu.brand_string"),
            memory: number("hw.memsize"),
            booted: booted(),
            hostname: text("kern.hostname").map(|name| name.trim_end_matches(".local").to_string()),
            app_version,
            wsctl_version: wsctl_version(),
            full_disk_access: disk::platform::has_full_disk_access(),
            configuration: Configuration::read(),
        }
    }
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
            applied: applied(),
        }
    }
}

fn sysctl(name: &str) -> Option<Vec<u8>> {
    let name = CString::new(name).ok()?;
    let mut size = 0;
    // SAFETY: a null buffer asks sysctl only for the size of the value.
    let found = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if found != 0 || size == 0 {
        return None;
    }
    let mut value = vec![0u8; size];
    // SAFETY: the buffer holds the size sysctl reported.
    let read = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    value.truncate(size);
    (read == 0).then_some(value)
}

fn text(name: &str) -> Option<String> {
    let value = sysctl(name)?;
    let text = String::from_utf8_lossy(&value);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn number(name: &str) -> Option<u64> {
    Some(u64::from_ne_bytes(sysctl(name)?.get(..8)?.try_into().ok()?))
}

fn booted() -> Option<u64> {
    let value = sysctl("kern.boottime")?;
    i64::from_ne_bytes(value.get(..8)?.try_into().ok()?)
        .try_into()
        .ok()
}

fn marketing_name() -> Option<String> {
    let listing = output(Command::new("/usr/sbin/ioreg").args([
        "-p",
        "IODeviceTree",
        "-r",
        "-n",
        "product",
        "-d",
        "1",
    ]))?;
    let line = listing
        .lines()
        .find(|line| line.contains("\"product-name\""))?;
    let name = line.split_once("<\"")?.1.split_once("\">")?.0;
    Some(name.trim_end_matches('\0').to_string())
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

fn applied() -> Option<u64> {
    let user = std::env::var("USER").unwrap_or_default();
    [
        PathBuf::from(SYSTEM_PROFILE),
        wsctl_core::paths::state_home().join("nix/profiles/home-manager"),
        PathBuf::from(format!(
            "/nix/var/nix/profiles/per-user/{user}/home-manager"
        )),
    ]
    .iter()
    .find_map(|profile| std::fs::symlink_metadata(profile).ok()?.modified().ok())
    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
    .map(|elapsed| elapsed.as_secs())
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
