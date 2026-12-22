use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Finding, compare_versions, severity};

const API: &str = "https://services.nvd.nist.gov/rest/json/cves/2.0";
const FRESH_SECS: u64 = 24 * 60 * 60;
const PAUSE: Duration = Duration::from_secs(7);

#[derive(Default)]
pub struct Client {
    last_request: Option<Instant>,
}

#[derive(Serialize, Deserialize)]
struct Cached {
    fetched: u64,
    findings: Vec<Finding>,
}

impl Client {
    pub fn findings(&mut self, vendor: &str, product: &str, version: &str) -> Result<Vec<Finding>> {
        if ![vendor, product, version]
            .iter()
            .all(|word| is_cpe_word(word))
        {
            bail!("{vendor} {product} {version} cannot be named in a CPE");
        }
        let key = format!("{vendor}:{product}:{version}");
        let now = now();
        let mut cache = load();
        if let Some(hit) = cache.get(&key)
            && now.saturating_sub(hit.fetched) < FRESH_SECS
        {
            return Ok(hit.findings.clone());
        }
        let mut findings = Vec::new();
        let mut start = 0;
        loop {
            self.pause();
            let url = format!(
                "{API}?virtualMatchString=cpe:2.3:a:{vendor}:{product}:{version}&startIndex={start}"
            );
            let page = super::get(&url)?;
            findings.extend(parse(&page, vendor, product, version));
            let total = page["totalResults"].as_u64().unwrap_or(0);
            let shown = page["resultsPerPage"].as_u64().unwrap_or(0);
            if shown == 0 || start + shown >= total {
                break;
            }
            start += shown;
        }
        cache.retain(|_, cached| now.saturating_sub(cached.fetched) < FRESH_SECS);
        cache.insert(
            key,
            Cached {
                fetched: now,
                findings: findings.clone(),
            },
        );
        save(&cache);
        Ok(findings)
    }

    fn pause(&mut self) {
        if let Some(last) = self.last_request {
            std::thread::sleep(PAUSE.saturating_sub(last.elapsed()));
        }
        self.last_request = Some(Instant::now());
    }
}

fn is_cpe_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn parse(response: &Value, vendor: &str, product: &str, version: &str) -> Vec<Finding> {
    let Some(vulnerabilities) = response["vulnerabilities"].as_array() else {
        return Vec::new();
    };
    vulnerabilities
        .iter()
        .map(|entry| &entry["cve"])
        .filter_map(|cve| {
            let id = cve["id"].as_str()?;
            let fixed = cve["configurations"]
                .as_array()?
                .iter()
                .flat_map(|configuration| configuration["nodes"].as_array().into_iter().flatten())
                .flat_map(|node| node["cpeMatch"].as_array().into_iter().flatten())
                .filter(|criterion| criterion["vulnerable"].as_bool() == Some(true))
                .find_map(|criterion| affects(criterion, vendor, product, version))?;
            Some(Finding {
                ids: vec![id.to_string()],
                severity: base_severity(&cve["metrics"]),
                fixed,
                url: format!("https://nvd.nist.gov/vuln/detail/{id}"),
                fix_unknown: false,
                trusts_removed_root: false,
            })
        })
        .collect()
}

fn affects(
    criterion: &Value,
    vendor: &str,
    product: &str,
    version: &str,
) -> Option<Option<String>> {
    let parts: Vec<&str> = criterion["criteria"].as_str()?.split(':').collect();
    let (&criterion_vendor, &criterion_product, &criterion_version, &update, &target) = (
        parts.get(3)?,
        parts.get(4)?,
        parts.get(5)?,
        parts.get(6)?,
        parts.get(10)?,
    );
    if criterion_vendor != vendor || criterion_product != product || !is_any(target) {
        return None;
    }
    if !is_any(criterion_version) {
        let exact =
            compare_versions(version, criterion_version) == Ordering::Equal && is_any(update);
        return exact.then_some(None);
    }
    let bound = |name: &str| criterion[name].as_str();
    let (start_in, start_ex, end_in, end_ex) = (
        bound("versionStartIncluding"),
        bound("versionStartExcluding"),
        bound("versionEndIncluding"),
        bound("versionEndExcluding"),
    );
    let order = |other: &str| compare_versions(version, other);
    let inside = start_in.is_none_or(|v| order(v) != Ordering::Less)
        && start_ex.is_none_or(|v| order(v) == Ordering::Greater)
        && end_in.is_none_or(|v| order(v) != Ordering::Greater)
        && end_ex.is_none_or(|v| order(v) == Ordering::Less);
    inside.then(|| end_ex.map(String::from))
}

fn is_any(field: &str) -> bool {
    matches!(field, "*" | "-")
}

fn base_severity(metrics: &Value) -> Option<String> {
    ["cvssMetricV40", "cvssMetricV31", "cvssMetricV30"]
        .iter()
        .find_map(|name| metrics[name][0]["cvssData"]["baseSeverity"].as_str())
        .or_else(|| metrics["cvssMetricV2"][0]["baseSeverity"].as_str())
        .and_then(severity)
}

fn cache_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|dir| dir.join("workstation/nvd.json"))
}

fn load() -> BTreeMap<String, Cached> {
    cache_path()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn save(cache: &BTreeMap<String, Cached>) {
    let Some(path) = cache_path() else {
        return;
    };
    let partial = path.with_extension(format!("json.{}.partial", std::process::id()));
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&partial, serde_json::to_vec(cache).unwrap_or_default()))
        .and_then(|()| std::fs::rename(&partial, &path));
    if let Err(error) = written {
        tracing::warn!("could not cache NVD answers in {}: {error}", path.display());
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
