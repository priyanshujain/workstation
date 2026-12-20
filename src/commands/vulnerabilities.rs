use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use updates::Vulnerability;

use super::deadline;

#[derive(Deserialize)]
struct Finding {
    pname: String,
    version: String,
    affected_by: Vec<String>,
    #[serde(default)]
    cvssv3_basescore: std::collections::BTreeMap<String, f32>,
    #[serde(default)]
    description: std::collections::BTreeMap<String, String>,
}

const STALE_MARKER: &str = "workstation-stale-nvd:";
const VULNIX_LIMIT: Duration = Duration::from_secs(30 * 60);

pub fn scan() -> Result<(Vec<Vulnerability>, Vec<String>)> {
    let generations = generations();
    if generations.is_empty() {
        bail!("found no active Nix system or home-manager generation");
    }
    let cache = dirs::cache_dir()
        .context("no cache directory")?
        .join("workstation/vulnix");
    let mut vulnix = Command::new("vulnix");
    vulnix
        .args(["--json", "--closure"])
        .arg("--cache-dir")
        .arg(&cache);
    let whitelist = wsctl_core::paths::config("vulnix-whitelist.toml");
    if whitelist.exists() {
        vulnix.arg("--whitelist").arg(&whitelist);
    }
    let out = deadline::run(vulnix.args(&generations), VULNIX_LIMIT)?;
    let findings: Vec<Finding> = serde_json::from_slice(&out.stdout).map_err(|_| {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty());
        anyhow::anyhow!(
            "vulnix failed with {}: {}",
            out.status,
            last.unwrap_or_default().trim()
        )
    })?;
    Ok((
        findings.into_iter().map(vulnerability).collect(),
        stale_notices(&out.stderr),
    ))
}

fn stale_notices(stderr: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stderr)
        .lines()
        .filter_map(|line| line.strip_prefix(STALE_MARKER))
        .map(|notice| notice.trim().to_string())
        .collect()
}

fn vulnerability(finding: Finding) -> Vulnerability {
    let worst = finding
        .cvssv3_basescore
        .iter()
        .max_by(|a, b| a.1.total_cmp(b.1));
    let description = worst
        .and_then(|(id, _)| finding.description.get(id))
        .or_else(|| finding.description.values().next())
        .cloned();
    Vulnerability {
        package: finding.pname,
        version: finding.version,
        severity: worst.map(|(_, score)| *score),
        ids: finding.affected_by,
        description,
    }
}

fn generations() -> Vec<PathBuf> {
    let system = [
        PathBuf::from("/run/current-system"),
        PathBuf::from("/nix/var/nix/profiles/system-manager-profiles/system-manager"),
    ];
    let state = wsctl_core::paths::state_home();
    let user = std::env::var_os("USER").unwrap_or_default();
    let home = [
        state.join("home-manager/gcroots/current-home"),
        state.join("nix/profiles/home-manager"),
        PathBuf::from("/nix/var/nix/profiles/per-user")
            .join(user)
            .join("home-manager"),
    ];
    let mut found: Vec<PathBuf> = system.iter().filter_map(|path| store_path(path)).collect();
    found.extend(home.iter().find_map(|path| store_path(path)));
    found
}

fn store_path(generation: &Path) -> Option<PathBuf> {
    let path = generation.canonicalize().ok()?;
    path.starts_with("/nix/store").then_some(path)
}

#[cfg(test)]
mod tests {
    use super::stale_notices;

    #[test]
    fn a_scan_with_cached_data_reports_why() {
        let stderr = b"noise\nworkstation-stale-nvd: NVD could not be reached (ReadTimeout); scanned with cached data from 2026-12-20 00:42\n";
        assert_eq!(
            stale_notices(stderr),
            vec![
                "NVD could not be reached (ReadTimeout); scanned with cached data from 2026-12-20 00:42"
            ]
        );
    }

    #[test]
    fn a_fresh_scan_reports_nothing() {
        assert!(stale_notices(b"Loading feed\n").is_empty());
    }
}
