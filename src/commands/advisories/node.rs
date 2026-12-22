use std::collections::BTreeMap;

use anyhow::Result;
use semver::{Version, VersionReq};
use serde::Deserialize;

use super::{Finding, severity};

const INDEX: &str =
    "https://raw.githubusercontent.com/nodejs/security-wg/main/vuln/core/index.json";

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    cve: Vec<String>,
    vulnerable: String,
    #[serde(default)]
    patched: String,
    #[serde(rename = "ref", default)]
    reference: Option<String>,
    #[serde(default)]
    severity: Option<String>,
}

pub struct Index(Vec<Entry>);

impl Index {
    pub fn fetch() -> Result<Self> {
        let entries: BTreeMap<String, Entry> = serde_json::from_value(super::get(INDEX)?)?;
        Ok(Self(entries.into_values().collect()))
    }

    pub fn findings(&self, version: &str) -> Vec<Finding> {
        let Ok(installed) = Version::parse(version) else {
            return Vec::new();
        };
        self.0
            .iter()
            .filter(|entry| {
                matches(&entry.vulnerable, &installed) && !matches(&entry.patched, &installed)
            })
            .map(|entry| Finding {
                ids: entry.cve.clone(),
                severity: entry.severity.as_deref().and_then(severity),
                fixed: fixed(&entry.patched, &installed),
                url: entry
                    .reference
                    .clone()
                    .unwrap_or_else(|| "https://nodejs.org/en/blog/vulnerability".into()),
                fix_unknown: false,
                trusts_removed_root: false,
            })
            .collect()
    }
}

fn matches(range: &str, version: &Version) -> bool {
    range
        .split("||")
        .filter_map(requirement)
        .any(|requirement| requirement.matches(version))
}

fn requirement(alternative: &str) -> Option<VersionReq> {
    let mut comparators = Vec::new();
    let mut operator = String::new();
    for token in alternative.split_whitespace() {
        if token.chars().all(|c| "<>=~^".contains(c)) {
            operator = token.to_string();
            continue;
        }
        let token = format!("{operator}{token}");
        operator.clear();
        comparators.push(if token.contains('x') {
            token.replace('x', "*")
        } else if token.starts_with(|c: char| c.is_ascii_digit()) {
            format!("={token}")
        } else {
            token
        });
    }
    if comparators.is_empty() {
        return None;
    }
    VersionReq::parse(&comparators.join(", ")).ok()
}

fn fixed(patched: &str, installed: &Version) -> Option<String> {
    let mut candidates: Vec<Version> = patched
        .split(['|', ' '])
        .map(|word| word.trim_start_matches(['^', '~', '>', '=']))
        .filter_map(|word| Version::parse(word).ok())
        .filter(|version| version > installed)
        .collect();
    candidates.sort();
    candidates
        .iter()
        .find(|version| version.major == installed.major)
        .or(candidates.first())
        .map(Version::to_string)
}
