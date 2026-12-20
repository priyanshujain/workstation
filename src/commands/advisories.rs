mod inventory;
mod node;
mod nvd;
mod osv;

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use updates::Advisory;

use super::deadline;
pub use inventory::login_path;
use inventory::{Installed, Product};

const CURL_LIMIT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Finding {
    ids: Vec<String>,
    severity: Option<String>,
    fixed: Option<String>,
    url: String,
}

pub fn check() -> Result<(Vec<Advisory>, Vec<String>)> {
    let (installed, mut skipped) = inventory::find();
    let mut sources = Sources::default();
    let mut advisories = Vec::new();
    let mut failed = 0;
    for item in &installed {
        match sources.findings(item) {
            Ok(findings) => advisories.extend(advisory(item, findings)),
            Err(error) => {
                failed += 1;
                skipped.push(format!("{} {}: {error:#}", item.name(), item.version));
            }
        }
    }
    skipped.append(&mut sources.notes);
    if failed > 0 && failed == installed.len() {
        bail!("{}", skipped.join("; "));
    }
    Ok((advisories, skipped))
}

#[derive(Default)]
struct Sources {
    node: Option<node::Index>,
    nvd: nvd::Client,
    python_releases: BTreeMap<String, bool>,
    notes: Vec<String>,
}

impl Sources {
    fn findings(&mut self, item: &Installed) -> Result<Vec<Finding>> {
        let version = &item.version;
        match &item.product {
            Product::Node => {
                if self.node.is_none() {
                    self.node = Some(node::Index::fetch()?);
                }
                Ok(self
                    .node
                    .as_ref()
                    .map_or_else(Vec::new, |index| index.findings(version)))
            }
            Product::Go => {
                let mut found = osv::query("Go", "stdlib", version)?;
                found.extend(osv::query("Go", "toolchain", version)?);
                Ok(found)
            }
            Product::Python => {
                let findings = osv::query("Bitnami", "python", version)?;
                Ok(self.keep_released_python(findings))
            }
            Product::Ruby => osv::query("Bitnami", "ruby", version),
            Product::Java => osv::java(version),
            Product::Rust => self.nvd.findings("rust-lang", "rust", version),
        }
    }
}

impl Sources {
    fn keep_released_python(&mut self, findings: Vec<Finding>) -> Vec<Finding> {
        let releases = &mut self.python_releases;
        let notes = &mut self.notes;
        keep_released(findings, notes, |fix| {
            if let Some(known) = releases.get(fix) {
                return Ok(*known);
            }
            let released = python_released(fix)?;
            releases.insert(fix.to_string(), released);
            Ok(released)
        })
    }
}

fn keep_released(
    findings: Vec<Finding>,
    notes: &mut Vec<String>,
    mut released: impl FnMut(&str) -> Result<bool>,
) -> Vec<Finding> {
    findings
        .into_iter()
        .map(|mut finding| {
            if let Some(fix) = finding.fixed.clone() {
                match released(&fix) {
                    Ok(true) => {}
                    Ok(false) => finding.fixed = None,
                    Err(error) => {
                        let note = format!("Python {fix} release lookup failed: {error:#}");
                        if !notes.contains(&note) {
                            notes.push(note);
                        }
                        finding.fixed = None;
                    }
                }
            }
            finding
        })
        .collect()
}

fn python_released(version: &str) -> Result<bool> {
    let url = format!("https://www.python.org/ftp/python/{version}/Python-{version}.tar.xz");
    let mut command = Command::new("curl");
    command
        .args(["--disable", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--head", "--silent", "--show-error", "--location"])
        .args(["--max-time", "60", "--output", "/dev/null"])
        .args(["--write-out", "%{http_code}"])
        .arg(&url);
    let out = deadline::run(&mut command, CURL_LIMIT)?;
    if !out.status.success() {
        bail!("{url}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    match String::from_utf8_lossy(&out.stdout).trim() {
        "200" => Ok(true),
        "404" => Ok(false),
        other => bail!("{url} answered {other}"),
    }
}

fn advisory(item: &Installed, findings: Vec<Finding>) -> Option<Advisory> {
    let worst = findings
        .iter()
        .max_by_key(|finding| severity_rank(finding.severity.as_deref()))?;
    let mut ids: Vec<String> = findings.iter().flat_map(|f| f.ids.clone()).collect();
    ids.sort();
    ids.dedup();
    Some(Advisory {
        name: item.name(),
        installed: item.version.clone(),
        ids,
        severity: worst.severity.clone(),
        fixed: update_to(
            &item.version,
            findings.iter().filter_map(|f| f.fixed.as_deref()),
        ),
        url: worst.url.clone(),
    })
}

fn update_to<'a>(installed: &str, fixes: impl Iterator<Item = &'a str>) -> Option<String> {
    let newer: Vec<&str> = fixes
        .filter(|fix| compare_versions(fix, installed) == Ordering::Greater)
        .collect();
    let on_line = |depth: usize| -> Option<&str> {
        let line = release_line(installed, depth);
        newer
            .iter()
            .copied()
            .filter(|fix| release_line(fix, depth) == line)
            .max_by(|a, b| compare_versions(a, b))
    };
    on_line(2)
        .or_else(|| on_line(1))
        .or_else(|| newer.iter().copied().min_by(|a, b| compare_versions(a, b)))
        .map(String::from)
}

fn release_line(version: &str, depth: usize) -> Vec<&str> {
    version.split('.').take(depth).collect()
}

fn severity_rank(severity: Option<&str>) -> u8 {
    match severity {
        Some("critical") => 4,
        Some("high") => 3,
        Some("medium" | "moderate") => 2,
        Some("low") => 1,
        _ => 0,
    }
}

fn severity(label: &str) -> Option<String> {
    let label = label.to_lowercase();
    (severity_rank(Some(&label)) > 0).then_some(label)
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (a_release, a_pre) = split_prerelease(a);
    let (b_release, b_pre) = split_prerelease(b);
    compare_parts(a_release, b_release).then_with(|| match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => compare_parts(a, b),
    })
}

fn split_prerelease(version: &str) -> (&str, Option<&str>) {
    match version.split_once('-') {
        Some((release, pre)) => (release, Some(pre)),
        None => (version, None),
    }
}

fn compare_parts(a: &str, b: &str) -> Ordering {
    let parts = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .map(String::from)
            .collect()
    };
    let (a, b) = (parts(a), parts(b));
    for (x, y) in a.iter().zip(&b) {
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

fn get(url: &str) -> Result<Value> {
    curl(&[url])
}

fn post(url: &str, body: &Value) -> Result<Value> {
    let body = serde_json::to_string(body)?;
    curl(&[
        "--header",
        "Content-Type: application/json",
        "--data-binary",
        &body,
        url,
    ])
}

fn curl(args: &[&str]) -> Result<Value> {
    let mut command = Command::new("curl");
    command
        .args(["--disable", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--max-time", "60"])
        .args(args);
    let out = deadline::run(&mut command, CURL_LIMIT)?;
    let url = args.last().copied().unwrap_or_default();
    if !out.status.success() {
        bail!("{url}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    serde_json::from_slice(&out.stdout).with_context(|| format!("{url} sent no JSON"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_not_by_text() {
        assert_eq!(compare_versions("1.100.0", "1.99.1"), Ordering::Greater);
        assert_eq!(compare_versions("26.08.2", "26.8.2"), Ordering::Equal);
        assert_eq!(compare_versions("3.13", "3.13.1"), Ordering::Less);
        assert_eq!(compare_versions("1.2.0-rc1", "1.2.0"), Ordering::Less);
        assert_eq!(compare_versions("1.2.0-rc1", "1.1.9"), Ordering::Greater);
        assert_eq!(compare_versions("1.22.0-0", "1.22.0"), Ordering::Less);
        assert_eq!(compare_versions("1.22.0-0", "1.21.13"), Ordering::Greater);
    }

    fn finding(fixed: Option<&str>) -> Finding {
        Finding {
            ids: vec!["CVE-1".into()],
            severity: None,
            fixed: fixed.map(String::from),
            url: String::new(),
        }
    }

    #[test]
    fn an_unreleased_fix_is_dropped_and_a_released_one_kept() {
        let mut notes = Vec::new();
        let kept = keep_released(
            vec![
                finding(Some("3.16.0")),
                finding(Some("3.15.3")),
                finding(None),
            ],
            &mut notes,
            |fix| Ok(fix == "3.15.3"),
        );
        let fixes: Vec<_> = kept.iter().map(|f| f.fixed.as_deref()).collect();
        assert_eq!(fixes, [None, Some("3.15.3"), None]);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_failed_release_lookup_is_noted_and_guesses_no_fix() {
        let mut notes = Vec::new();
        let kept = keep_released(
            vec![finding(Some("3.15.3")), finding(Some("3.15.3"))],
            &mut notes,
            |_| bail!("timed out"),
        );
        assert!(kept.iter().all(|f| f.fixed.is_none()));
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("3.15.3"));
    }

    #[test]
    fn the_fix_stays_on_the_installed_release_line() {
        let fixes = ["3.16.0", "3.13.16", "3.13.18", "3.14.8"];
        assert_eq!(
            update_to("3.13.15", fixes.into_iter()).as_deref(),
            Some("3.13.18")
        );
        assert_eq!(
            update_to("24.21.0", ["24.22.1", "26.12.1"].into_iter()).as_deref(),
            Some("24.22.1")
        );
        assert_eq!(
            update_to("21.0.11", ["27.0.1", "25.0.5"].into_iter()).as_deref(),
            Some("25.0.5")
        );
    }
}
