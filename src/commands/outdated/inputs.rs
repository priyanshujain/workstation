use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use updates::Input;
use updates::lock::{self, Lock, RootInput};

use super::super::deadline;
use super::host::Host;

const NIXPKGS: &str = "https://github.com/NixOS/nixpkgs";
pub const GIT_LIMIT: Duration = Duration::from_secs(60);
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(300);

pub fn check(flake: &str, host: &Result<Host, String>) -> Result<(Vec<Input>, Vec<String>)> {
    let lock = Lock::read(Path::new(flake))?;
    let unpinned: Vec<RootInput> = lock
        .root_inputs()
        .filter(|input| !is_pinned(input))
        .collect();
    let answers: Vec<Result<String>> = std::thread::scope(|scope| {
        let lookups: Vec<_> = unpinned
            .iter()
            .map(|input| scope.spawn(|| upstream(input.original)))
            .collect();
        lookups
            .into_iter()
            .map(|lookup| lookup.join().unwrap_or_else(|_| bail!("the check crashed")))
            .collect()
    });
    let mut checked = Vec::new();
    let mut errors = Vec::new();
    for (input, answer) in unpinned.iter().zip(answers) {
        let hash = input.locked["narHash"].as_str().unwrap_or_default();
        if host.as_ref().is_ok_and(|host| !host.uses(hash)) {
            continue;
        }
        let locked = input.revision();
        match answer {
            Ok(latest) => checked.push(Input {
                name: input.name.to_string(),
                current: latest == locked,
                locked,
                latest,
                action: host.as_ref().ok().map(|host| {
                    if host.tracks(input.name) {
                        "Run wsctl apply -u".into()
                    } else {
                        "Run wsctl upgrade".into()
                    }
                }),
            }),
            Err(error) => errors.push(format!("{}: {error:#}", input.name)),
        }
    }
    if checked.is_empty() && !errors.is_empty() {
        bail!("{}", errors.join("; "));
    }
    Ok((checked, errors))
}

pub fn nixpkgs_channels(flake: &str) -> Result<Vec<String>> {
    Ok(Lock::read(Path::new(flake))?
        .root_inputs()
        .filter(|input| !is_pinned(input))
        .filter(|input| {
            repository(input.original).is_some_and(|url| url.eq_ignore_ascii_case(NIXPKGS))
        })
        .map(|input| reference(input.original).to_string())
        .collect())
}

fn is_pinned(input: &RootInput) -> bool {
    input.original["rev"].is_string() || input.original["narHash"].is_string()
}

fn repository(original: &Value) -> Option<String> {
    let text = |key: &str| original[key].as_str();
    match text("type")? {
        "github" => Some(format!(
            "https://{}/{}/{}",
            text("host").unwrap_or("github.com"),
            text("owner")?,
            text("repo")?
        )),
        "git" => text("url").map(str::to_string),
        _ => None,
    }
}

fn reference(original: &Value) -> &str {
    original["ref"].as_str().unwrap_or("HEAD")
}

fn upstream(original: &Value) -> Result<String> {
    if let Some(url) = repository(original) {
        return head(&url, reference(original));
    }
    match (original["type"].as_str(), original["url"].as_str()) {
        (Some("tarball"), Some(url)) => tarball(url),
        (kind, _) => bail!(
            "wsctl cannot check inputs of type {}",
            kind.unwrap_or("unknown")
        ),
    }
}

fn tarball(url: &str) -> Result<String> {
    let source = format!("tarball+{url}");
    let raw = deadline::output(
        "nix",
        &["flake", "prefetch", "--refresh", "--json", &source],
        DOWNLOAD_LIMIT,
    )?;
    let found: Value = serde_json::from_str(&raw)?;
    let latest = lock::revision(&found["locked"]);
    if latest.is_empty() {
        bail!("nix flake prefetch {source} named no version");
    }
    Ok(latest)
}

pub fn head(url: &str, reference: &str) -> Result<String> {
    let peeled = format!("{reference}^{{}}");
    let mut git = Command::new("git");
    git.args(["ls-remote", url, reference, &peeled])
        .env("GIT_TERMINAL_PROMPT", "0");
    if !custom_ssh() {
        git.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let out = deadline::run(&mut git, GIT_LIMIT)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let reason = stderr.trim().lines().next().unwrap_or_default();
        bail!("git ls-remote {url} failed: {reason}");
    }
    named(&String::from_utf8_lossy(&out.stdout), reference).context("no such ref upstream")
}

fn named(listing: &str, reference: &str) -> Option<String> {
    let refs: Vec<(&str, &str)> = listing
        .lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .map(|(commit, name)| (commit, name.trim()))
        .collect();
    [
        reference.to_string(),
        format!("refs/heads/{reference}"),
        format!("refs/tags/{reference}^{{}}"),
        format!("refs/tags/{reference}"),
    ]
    .iter()
    .find_map(|wanted| refs.iter().find(|(_, name)| name == wanted))
    .map(|(commit, _)| commit.to_string())
}

fn custom_ssh() -> bool {
    std::env::var_os("GIT_SSH_COMMAND").is_some()
        || std::env::var_os("GIT_SSH").is_some()
        || deadline::output("git", &["config", "--get", "core.sshCommand"], GIT_LIMIT)
            .is_ok_and(|command| !command.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_not_confused_with_one_that_ends_in_its_name() {
        let listing = "aaa\trefs/heads/old/main\nbbb\trefs/heads/main\nccc\trefs/tags/main\n";
        assert_eq!(named(listing, "main").as_deref(), Some("bbb"));
        assert_eq!(named(listing, "gone"), None);
        let tag = "aaa\trefs/tags/v1\nbbb\trefs/tags/v1^{}\n";
        assert_eq!(named(tag, "v1").as_deref(), Some("bbb"));
    }
}
