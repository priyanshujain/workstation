use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use console::style;
use serde::Deserialize;

use wsctl_core::{pinentry, privilege};

use super::apply::output;

#[derive(Deserialize)]
struct Config {
    version: String,
    xcodes: String,
    #[serde(rename = "appleId")]
    apple_id: Option<String>,
}

const PROMPT_TAIL: usize = 400;
const CODE_PROMPTS: [&str; 2] = ["digit code", "Select a trusted phone number"];
const RECEIPT: &str = "Contents/_MASReceipt/receipt";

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

enum State {
    Selected,
    Installed,
    AppStore(PathBuf),
    Missing,
}

fn state(config: &Config) -> Result<State> {
    let installed = output(&config.xcodes, &["installed"])?;
    let prefix = format!("{} ", config.version);
    let Some(line) = installed.lines().find(|line| line.starts_with(&prefix)) else {
        return Ok(State::Missing);
    };
    let path = line.rsplit('\t').next().map(PathBuf::from);
    Ok(match path {
        Some(path) if path.join(RECEIPT).exists() => State::AppStore(path),
        _ if line.contains("(Selected)") => State::Selected,
        _ => State::Installed,
    })
}

fn remove_app_store_copy(path: &Path) -> Result<()> {
    let valid = path.extension().is_some_and(|extension| extension == "app")
        && path.starts_with("/Applications")
        && path.join(RECEIPT).exists();
    if !valid {
        bail!("refusing to remove {}", path.display());
    }
    let status = wsctl_core::privilege::sudo()
        .arg("rm")
        .arg("-rf")
        .arg(path)
        .status()
        .context("could not run rm")?;
    if !status.success() {
        bail!("removing {} failed with {status}", path.display());
    }
    Ok(())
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

fn install(config: &Config, mode: &Install) -> Result<()> {
    let mut command = Command::new(&config.xcodes);
    command.args([
        "install",
        &config.version,
        "--experimental-unxip",
        "--empty-trash",
    ]);
    if let Some(entry) = &config.apple_id {
        command
            .env(
                "XCODES_USERNAME",
                rbw(&["get", "--field", "username", entry])?,
            )
            .env("XCODES_PASSWORD", rbw(&["get", entry])?);
    }
    match mode {
        Install::Dialog(pinentry) => {
            command.arg("--no-superuser");
            run_with_dialog(command, pinentry)?;
            select(config)?;
            accept_license()
        }
        _ => {
            command.arg("--select");
            let status = command.status().context("could not run xcodes")?;
            if !status.success() {
                bail!("xcodes install {} failed with {status}", config.version);
            }
            Ok(())
        }
    }
}

fn run_with_dialog(mut command: Command, pinentry: &Path) -> Result<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("could not run xcodes")?;
    let mut input = child.stdin.take().context("xcodes has no stdin")?;
    let mut output = child.stdout.take().context("xcodes has no stdout")?;
    let mut seen = Vec::new();
    let mut byte = [0u8; 1];
    while output.read(&mut byte)? == 1 {
        seen.push(byte[0]);
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(&byte)?;
        stdout.flush()?;
        if !asks_for_code(&seen) {
            continue;
        }
        let tail = String::from_utf8_lossy(&seen[seen.len().saturating_sub(PROMPT_TAIL)..]);
        let description = format!(
            "xcodes needs the Apple ID two-factor code:%0A{}",
            pinentry::escape_capped(&tail, PROMPT_TAIL)
        );
        let mut code = match pinentry::ask(pinentry, "Workstation", &description, "Code:") {
            Ok(code) => code,
            Err(message) => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("could not read the two-factor code: {message}");
            }
        };
        code.push(b'\n');
        let written = input.write_all(&code).and_then(|()| input.flush());
        pinentry::wipe(&mut code);
        written.context("could not hand the code to xcodes")?;
        seen.clear();
    }
    let status = child.wait().context("could not run xcodes")?;
    if !status.success() {
        bail!("xcodes install failed with {status}");
    }
    Ok(())
}

fn asks_for_code(seen: &[u8]) -> bool {
    let text = String::from_utf8_lossy(seen);
    text.ends_with(": ") && CODE_PROMPTS.iter().any(|prompt| text.contains(prompt))
}

fn select(config: &Config) -> Result<()> {
    let version = &config.version;
    let status = privilege::sudo()
        .args([config.xcodes.as_str(), "select", version])
        .status()
        .context("could not run xcodes")?;
    if !status.success() {
        bail!("xcodes select {version} failed with {status}");
    }
    Ok(())
}

fn accept_license() -> Result<()> {
    for argument in ["-license", "-runFirstLaunch"] {
        let mut command = privilege::sudo();
        command.args(["xcodebuild", argument]);
        if argument == "-license" {
            command.arg("accept");
        }
        let status = command.status().context("could not run xcodebuild")?;
        if !status.success() {
            bail!("xcodebuild {argument} failed with {status}");
        }
    }
    Ok(())
}

pub fn ensure(dry_run: bool) -> Result<()> {
    let Some(config) = load()? else {
        return Ok(());
    };
    let version = &config.version;
    match state(&config)? {
        State::Selected => Ok(()),
        State::Installed => {
            println!(
                "{} {}",
                style("→").cyan(),
                style(format!("xcodes select {version}")).bold()
            );
            if dry_run {
                return Ok(());
            }
            select(&config)
        }
        State::AppStore(_) if dry_run => {
            println!(
                "{} Xcode {version} came from the App Store: apply will replace it with xcodes",
                style("!").yellow()
            );
            Ok(())
        }
        State::Missing if dry_run => {
            println!("{} Xcode {version} is not installed", style("!").yellow());
            Ok(())
        }
        State::AppStore(path) => replace(&config, Some(&path)),
        State::Missing => replace(&config, None),
    }
}

fn replace(config: &Config, app_store_copy: Option<&Path>) -> Result<()> {
    let version = &config.version;
    let mode = install_mode(config);
    if let Install::Blocked(reason) = mode {
        println!(
            "{} Xcode {version} needs xcodes: {reason}",
            style("!").yellow()
        );
        return Ok(());
    }
    println!(
        "{} {}",
        style("→").cyan(),
        style(format!("xcodes install {version}")).bold()
    );
    if let Some(path) = app_store_copy {
        remove_app_store_copy(path)?;
    }
    install(config, &mode)
}
