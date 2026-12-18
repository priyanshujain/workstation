use std::ffi::{OsStr, OsString};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use console::style;
use serde::Deserialize;

use wsctl_core::{pinentry, privilege};

use super::apply::output;
use super::xcodes_session;

const RECEIPT: &str = "Contents/_MASReceipt/receipt";
const DEFAULT_DIRECTORY: &str = "/Applications";

#[derive(Deserialize)]
struct Config {
    version: String,
    xcodes: String,
    #[serde(rename = "appleId")]
    apple_id: Option<String>,
}

fn config_path() -> PathBuf {
    wsctl_core::paths::config("xcode.json")
}

fn load() -> Result<Option<Config>> {
    let path = config_path();
    if !path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path)?;
    let config = serde_json::from_str(&raw)
        .with_context(|| format!("could not parse {}", path.display()))?;
    Ok(Some(config))
}

fn applications_directory() -> PathBuf {
    std::env::var_os("XCODES_DIRECTORY")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from(DEFAULT_DIRECTORY), PathBuf::from)
}

struct Entry {
    path: PathBuf,
    pinned: bool,
    selected: bool,
}

impl Entry {
    fn is_app_store(&self) -> bool {
        self.path.join(RECEIPT).exists()
    }
}

fn entries(config: &Config) -> Result<Vec<Entry>> {
    let installed = output(&config.xcodes, &["installed"])?;
    let prefix = format!("{} ", config.version);
    Ok(installed
        .lines()
        .filter_map(|line| {
            let (_, path) = line.rsplit_once('\t')?;
            Some(Entry {
                path: PathBuf::from(path),
                pinned: line.starts_with(&prefix),
                selected: line.contains("(Selected)"),
            })
        })
        .collect())
}

fn xcodes_copy(entries: &[Entry]) -> Option<&Entry> {
    entries
        .iter()
        .find(|entry| entry.pinned && !entry.is_app_store())
}

fn remove_app_store_copy(path: &Path) -> Result<()> {
    let valid = path.extension().is_some_and(|extension| extension == "app")
        && path
            .parent()
            .is_some_and(|parent| parent == applications_directory())
        && path.join(RECEIPT).exists();
    if !valid {
        bail!("refusing to remove {}", path.display());
    }
    let mut command = privilege::sudo();
    command.args(["rm", "-rf"]).arg(path);
    run(command, "rm")
}

fn run(mut command: Command, name: &str) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("could not run {name}"))?;
    if !status.success() {
        bail!("{name} failed with {status}");
    }
    Ok(())
}

fn as_root(program: impl AsRef<OsStr>, arguments: &[&str]) -> Result<()> {
    let mut command = privilege::sudo();
    command.arg(program.as_ref()).args(arguments);
    run(command, &program.as_ref().to_string_lossy())
}

fn rbw(args: &[&str]) -> Result<String> {
    Ok(output("rbw", args)?.trim().to_string())
}

enum Install {
    Terminal,
    Dialog(PathBuf),
    Blocked(&'static str),
}

fn install_mode(config: &Config) -> Install {
    if std::io::stdin().is_terminal() {
        Install::Terminal
    } else if privilege::unattended() {
        Install::Blocked("an unattended run cannot show the Apple ID two-factor dialog")
    } else if config.apple_id.is_none() {
        Install::Blocked("xcode.appleId is not set, so xcodes cannot sign in without a terminal")
    } else if let Some(pinentry) = pinentry::find() {
        Install::Dialog(pinentry)
    } else {
        Install::Blocked("no pinentry found for the Apple ID two-factor dialog")
    }
}

fn xcodes(config: &Config, mode: &Install, arguments: &[OsString]) -> Result<()> {
    let mut command = Command::new(&config.xcodes);
    command.args(arguments);
    if let Some(entry) = &config.apple_id {
        command
            .env(
                "XCODES_USERNAME",
                rbw(&["get", "--field", "username", entry])?,
            )
            .env("XCODES_PASSWORD", rbw(&["get", entry])?);
    }
    match mode {
        Install::Dialog(pinentry) => xcodes_session::run(command, pinentry),
        _ => run(command, "xcodes"),
    }
}

struct Downloads(PathBuf);

impl Downloads {
    fn create() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("wsctl-xcode-{}", std::process::id()));
        std::fs::create_dir(&path)
            .with_context(|| format!("could not create {}", path.display()))?;
        Ok(Self(path))
    }

    fn archive(&self) -> Result<PathBuf> {
        std::fs::read_dir(&self.0)?
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|extension| extension == "xip"))
            .context("xcodes downloaded no .xip archive")
    }
}

impl Drop for Downloads {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn arguments<const COUNT: usize>(values: [&str; COUNT]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn install(config: &Config, mode: &Install, beside_app_store_copy: bool) -> Result<()> {
    let version = config.version.as_str();
    let mut install = arguments([
        "install",
        version,
        "--experimental-unxip",
        "--empty-trash",
        "--no-superuser",
    ]);
    if !beside_app_store_copy {
        return xcodes(config, mode, &install);
    }
    let downloads = Downloads::create()?;
    let mut download = arguments(["download", version, "--directory"]);
    download.push(downloads.0.clone().into());
    xcodes(config, mode, &download)?;
    install.extend(arguments(["--path"]));
    install.push(downloads.archive()?.into());
    xcodes(config, mode, &install)
}

fn prepare(app: &Path) -> Result<()> {
    let xcodebuild = app.join("Contents/Developer/usr/bin/xcodebuild");
    as_root("/usr/sbin/DevToolsSecurity", &["-enable"])?;
    as_root(
        "/usr/sbin/dseditgroup",
        &["-o", "edit", "-t", "group", "-a", "staff", "_developer"],
    )?;
    as_root(&xcodebuild, &["-license", "accept"])?;
    as_root(&xcodebuild, &["-runFirstLaunch"])?;
    touch_install_check(app)
}

fn touch_install_check(app: &Path) -> Result<()> {
    let cache = output("/usr/bin/getconf", &["DARWIN_USER_CACHE_DIR"])?;
    let system_build = output("/usr/bin/sw_vers", &["-buildVersion"])?;
    let version_file = app.join("Contents/version.plist");
    let tools_build = output(
        "/usr/libexec/PlistBuddy",
        &[
            "-c",
            "Print :ProductBuildVersion",
            &version_file.to_string_lossy(),
        ],
    )?;
    let check = format!(
        "{}com.apple.dt.Xcode.InstallCheckCache_{}_{}",
        cache.trim(),
        system_build.trim(),
        tools_build.trim()
    );
    std::fs::File::create(&check).with_context(|| format!("could not create {check}"))?;
    Ok(())
}

fn select(config: &Config, app: &Path) -> Result<()> {
    prepare(app)?;
    let mut command = privilege::sudo();
    command
        .arg(&config.xcodes)
        .arg("select")
        .arg(app)
        .stdin(Stdio::null());
    run(command, "xcodes select")
}

fn note(message: String) {
    println!("{} {message}", style("!").yellow());
}

fn step(message: String) {
    println!("{} {}", style("→").cyan(), style(message).bold());
}

fn plan(config: &Config, entries: &[Entry]) {
    let version = &config.version;
    match xcodes_copy(entries) {
        None if entries.iter().any(|entry| entry.pinned) => {
            note(format!(
                "Xcode {version} came from the App Store: apply will replace it with xcodes"
            ));
        }
        None => note(format!("Xcode {version} is not installed")),
        Some(copy) if !copy.selected => step(format!("xcodes select {version}")),
        Some(_) => {}
    }
    for entry in entries
        .iter()
        .filter(|entry| entry.is_app_store() && !entry.pinned)
    {
        note(format!(
            "{} came from the App Store: apply will remove it",
            entry.path.display()
        ));
    }
}

pub fn ensure(dry_run: bool) -> Result<()> {
    let Some(config) = load()? else {
        return Ok(());
    };
    let version = &config.version;
    let mut found = entries(&config)?;
    if dry_run {
        plan(&config, &found);
        return Ok(());
    }
    if xcodes_copy(&found).is_none() {
        let mode = install_mode(&config);
        if let Install::Blocked(reason) = mode {
            note(format!("Xcode {version} needs xcodes: {reason}"));
            return Ok(());
        }
        let beside_app_store_copy = found.iter().any(|entry| entry.pinned);
        if beside_app_store_copy {
            step(format!(
                "xcodes download {version}, then install it beside the App Store copy"
            ));
        } else {
            step(format!("xcodes install {version}"));
        }
        install(&config, &mode, beside_app_store_copy)?;
        found = entries(&config)?;
    }
    let copy = xcodes_copy(&found).context("xcodes did not install the pinned Xcode")?;
    if !copy.selected {
        step(format!("xcodes select {version}"));
        select(&config, &copy.path)?;
        found = entries(&config)?;
    }
    if !xcodes_copy(&found).is_some_and(|copy| copy.selected) {
        bail!("the xcodes copy of Xcode {version} is not selected, so the App Store copies stay");
    }
    for entry in found.iter().filter(|entry| entry.is_app_store()) {
        step(format!("remove App Store Xcode {}", entry.path.display()));
        remove_app_store_copy(&entry.path)?;
    }
    Ok(())
}
