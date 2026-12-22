use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use console::style;
use serde_json::Value;

use super::apply::Target;
use super::deadline;

const NIXPKGS: &str = "https://github.com/NixOS/nixpkgs";
const GIT_LIMIT: Duration = Duration::from_secs(60);
const PACKAGES_LIMIT: Duration = Duration::from_secs(300);

struct Pin {
    name: String,
    url: String,
    reference: String,
    locked: String,
}

pub struct Input {
    pub name: String,
    pub reference: String,
    pub locked: String,
    pub latest: Result<String>,
}

pub use os::outdated_packages;

pub fn run(target: &Target) -> Result<()> {
    print_inputs(&inputs(&target.flake)?);
    os::packages(target)
}

fn lock(flake: &str) -> Result<Value> {
    let path = Path::new(flake).join("flake.lock");
    let raw = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "could not read {}; outdated needs a local flake",
            path.display()
        )
    })?;
    Ok(serde_json::from_str(&raw)?)
}

fn direct_inputs(lock: &Value) -> Vec<Pin> {
    let nodes = &lock["nodes"];
    let root = lock["root"].as_str().unwrap_or("root");
    let Some(inputs) = nodes[root]["inputs"].as_object() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (name, node) in inputs {
        let Some(node) = node.as_str() else {
            continue;
        };
        let original = &nodes[node]["original"];
        let locked = &nodes[node]["locked"];
        if original["rev"].is_string() {
            continue;
        }
        let url = match original["type"].as_str() {
            Some("github") => format!(
                "https://github.com/{}/{}",
                original["owner"].as_str().unwrap_or_default(),
                original["repo"].as_str().unwrap_or_default()
            ),
            Some("git") => original["url"].as_str().unwrap_or_default().to_string(),
            _ => continue,
        };
        found.push(Pin {
            name: name.clone(),
            url,
            reference: original["ref"].as_str().unwrap_or("HEAD").to_string(),
            locked: locked["rev"].as_str().unwrap_or_default().to_string(),
        });
    }
    found
}

fn head(pin: &Pin, custom_ssh: bool) -> Result<String> {
    let peeled_ref = format!("{}^{{}}", pin.reference);
    let mut git = Command::new("git");
    git.args(["ls-remote", &pin.url, &pin.reference, &peeled_ref])
        .env("GIT_TERMINAL_PROMPT", "0");
    if !custom_ssh {
        git.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let out = deadline::run(&mut git, GIT_LIMIT)?;
    if !out.status.success() {
        bail!(
            "git ls-remote {} failed: {}",
            pin.url,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<(&str, &str)> = raw
        .lines()
        .filter_map(|l| l.split_once(char::is_whitespace))
        .map(|(sha, r)| (sha, r.trim()))
        .collect();
    let peeled = lines.iter().find(|(_, r)| r.ends_with("^{}"));
    peeled
        .or_else(|| lines.first())
        .map(|(sha, _)| sha.to_string())
        .context("no such ref upstream")
}

fn custom_ssh() -> bool {
    std::env::var_os("GIT_SSH_COMMAND").is_some()
        || std::env::var_os("GIT_SSH").is_some()
        || deadline::output("git", &["config", "--get", "core.sshCommand"], GIT_LIMIT)
            .is_ok_and(|command| !command.trim().is_empty())
}

pub fn inputs(flake: &str) -> Result<Vec<Input>> {
    let pins = direct_inputs(&lock(flake)?);
    let custom_ssh = custom_ssh();
    Ok(std::thread::scope(|s| {
        let handles: Vec<_> = pins
            .into_iter()
            .map(|pin| {
                s.spawn(move || Input {
                    latest: head(&pin, custom_ssh),
                    name: pin.name,
                    reference: pin.reference,
                    locked: pin.locked,
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    }))
}

pub fn nixpkgs_channels(flake: &str) -> Result<Vec<String>> {
    Ok(direct_inputs(&lock(flake)?)
        .into_iter()
        .filter(|pin| pin.url.eq_ignore_ascii_case(NIXPKGS))
        .map(|pin| pin.reference)
        .collect())
}

fn print_inputs(inputs: &[Input]) {
    println!("{}", style("Flake inputs").bold());
    let mut behind = 0;
    for input in inputs {
        match &input.latest {
            Ok(head) if *head == input.locked => {
                println!(
                    "{} {:<20} {}",
                    style("✓").green(),
                    input.name,
                    style(&input.reference).dim()
                );
            }
            Ok(head) => {
                behind += 1;
                println!(
                    "{} {:<20} {} {} → {}",
                    style("!").yellow(),
                    input.name,
                    style(&input.reference).dim(),
                    &input.locked[..input.locked.len().min(7)],
                    &head[..head.len().min(7)]
                );
            }
            Err(e) => println!(
                "{} {:<20} {}",
                style("×").red(),
                input.name,
                style(format!("{e:#}")).red()
            ),
        }
    }
    println!(
        "    {}",
        style(format!(
            "{behind} behind upstream; wsctl apply or wsctl upgrade moves them"
        ))
        .dim()
    );
    println!();
}

#[cfg(target_os = "linux")]
mod os {
    use anyhow::Result;
    use console::style;

    use super::{PACKAGES_LIMIT, Target, deadline};

    enum Pacman {
        Snapshot {
            date: String,
            latest: Result<String, String>,
        },
        Mirrors(Vec<String>),
    }

    fn pacman(target: &Target) -> Result<Pacman> {
        let attr = format!(
            "{}#systemConfigs.{}.config.pacman.snapshot",
            target.flake, target.host
        );
        let snapshot: Option<String> = serde_json::from_str(&deadline::output(
            "nix",
            &["eval", "--json", &attr],
            PACKAGES_LIMIT,
        )?)?;
        if let Some(date) = snapshot {
            let latest = super::super::snapshot::newest_published()
                .map(|published| super::super::snapshot::newer_of(&date, published))
                .map_err(|error| format!("{error:#}"));
            return Ok(Pacman::Snapshot { date, latest });
        }
        let out = deadline::run(
            &mut std::process::Command::new("checkupdates"),
            PACKAGES_LIMIT,
        )?;
        let raw = String::from_utf8_lossy(&out.stdout);
        Ok(Pacman::Mirrors(raw.lines().map(String::from).collect()))
    }

    pub fn outdated_packages(flake: &str) -> Result<(Vec<updates::Package>, Vec<String>)> {
        let lines = match pacman(&Target::parse(flake)?)? {
            Pacman::Snapshot {
                latest: Err(error), ..
            } => {
                let note = format!("pacman.snapshot: newest snapshot not checked: {error}");
                return Ok((Vec::new(), vec![note]));
            }
            Pacman::Snapshot {
                date,
                latest: Ok(latest),
            } if date == latest => {
                return Ok(Default::default());
            }
            Pacman::Snapshot {
                date,
                latest: Ok(latest),
            } => {
                let package = updates::Package {
                    name: "pacman.snapshot".into(),
                    installed: date,
                    latest,
                };
                return Ok((vec![package], Vec::new()));
            }
            Pacman::Mirrors(lines) => lines,
        };
        let mut packages = Vec::new();
        let mut skipped = Vec::new();
        for line in lines {
            let mut words = line.split_whitespace();
            match (words.next(), words.next(), words.nth(1)) {
                (Some(name), Some(installed), Some(latest)) => packages.push(updates::Package {
                    name: name.to_string(),
                    installed: installed.to_string(),
                    latest: latest.to_string(),
                }),
                _ => skipped.push(format!("{line}: not a checkupdates line")),
            }
        }
        Ok((packages, skipped))
    }

    pub fn packages(target: &Target) -> Result<()> {
        println!("{}", style("pacman").bold());
        let pending = match pacman(target)? {
            Pacman::Snapshot {
                date,
                latest: Err(error),
            } => {
                println!(
                    "{} pinned to the Arch Linux Archive of {date}, newest snapshot not checked: {error}",
                    style("-").dim()
                );
                return Ok(());
            }
            Pacman::Snapshot {
                date,
                latest: Ok(latest),
            } if date == latest => {
                println!(
                    "{} pinned to the Arch Linux Archive of {date}, the newest published",
                    style("✓").green()
                );
                return Ok(());
            }
            Pacman::Snapshot {
                date,
                latest: Ok(latest),
            } => {
                println!(
                    "{} pinned to the Arch Linux Archive of {date}, {latest} is published",
                    style("!").yellow()
                );
                println!(
                    "    {}",
                    style("wsctl upgrade --snapshot moves it to the newest published snapshot")
                        .dim()
                );
                return Ok(());
            }
            Pacman::Mirrors(lines) => lines,
        };
        if pending.is_empty() {
            println!("{} up to date with the mirrors", style("✓").green());
        } else {
            println!(
                "{} {} updates on the mirrors, not pinned (pacman.snapshot is unset)",
                style("!").yellow(),
                pending.len()
            );
            for line in &pending {
                println!("    {}", style(line).yellow());
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod os {
    use anyhow::Result;
    use console::style;

    use super::{PACKAGES_LIMIT, Target, deadline};

    fn homebrew() -> Result<String> {
        deadline::output("brew", &["outdated", "--verbose"], PACKAGES_LIMIT)
    }

    pub fn outdated_packages(_flake: &str) -> Result<(Vec<updates::Package>, Vec<String>)> {
        let mut packages = Vec::new();
        let mut skipped = Vec::new();
        for line in homebrew()?.lines() {
            match parse(line) {
                Some(package) => packages.push(package),
                None => skipped.push(format!("{line}: not a brew outdated line")),
            }
        }
        Ok((packages, skipped))
    }

    fn parse(line: &str) -> Option<updates::Package> {
        let (name, rest) = line.split_once(" (")?;
        let (installed, rest) = rest.split_once(") ")?;
        let latest = rest.split_whitespace().nth(1)?;
        Some(updates::Package {
            name: name.to_string(),
            installed: installed.to_string(),
            latest: latest.to_string(),
        })
    }

    pub fn packages(_target: &Target) -> Result<()> {
        println!("{}", style("Homebrew").bold());
        let raw = homebrew()?;
        if raw.trim().is_empty() {
            println!("{} nothing outdated", style("✓").green());
        } else {
            for line in raw.lines() {
                println!("{} {}", style("!").yellow(), line);
            }
        }
        Ok(())
    }
}
