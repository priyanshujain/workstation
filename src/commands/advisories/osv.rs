use std::cmp::Ordering;

use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Finding, compare_versions, java_roots, severity};

const QUERY: &str = "https://api.osv.dev/v1/query";

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    vulns: Vec<Vulnerability>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Vulnerability {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    affected: Vec<Affected>,
    #[serde(default)]
    database_specific: Option<Specific>,
}

#[derive(Deserialize)]
struct Affected {
    #[serde(default)]
    ranges: Vec<Range>,
}

#[derive(Deserialize)]
struct Range {
    #[serde(default)]
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    introduced: Option<String>,
    fixed: Option<String>,
    last_affected: Option<String>,
}

#[derive(Deserialize)]
struct Specific {
    severity: Option<String>,
    url: Option<String>,
}

pub fn query(ecosystem: &str, name: &str, version: &str) -> Result<Vec<Finding>> {
    let request =
        json!({ "package": { "name": name, "ecosystem": ecosystem }, "version": version });
    Ok(fetch(request)?
        .into_iter()
        .map(|vulnerability| finding(vulnerability, version))
        .collect())
}

pub fn java(version: &str, trusts_removed_roots: bool) -> Result<Vec<Finding>> {
    let request = json!({ "package": { "name": "java", "ecosystem": "Bitnami" } });
    let version = java_version(version);
    Ok(fetch(request)?
        .into_iter()
        .map(with_java_versions)
        .filter_map(|vulnerability| {
            if is_affected(&vulnerability, &version) {
                return Some(finding(vulnerability, &version));
            }
            let removes_roots = vulnerability
                .aliases
                .iter()
                .any(|id| id == java_roots::REMOVAL_CVE);
            (trusts_removed_roots && removes_roots).then(|| Finding {
                fix_unknown: true,
                trusts_removed_root: true,
                ..finding(vulnerability, &version)
            })
        })
        .collect())
}

fn fetch(mut request: Value) -> Result<Vec<Vulnerability>> {
    let mut found = Vec::new();
    loop {
        let response: Response = serde_json::from_value(super::post(QUERY, &request)?)?;
        found.extend(response.vulns);
        match response.next_page_token.filter(|token| !token.is_empty()) {
            Some(token) => request["page_token"] = json!(token),
            None => return Ok(found),
        }
    }
}

fn java_version(version: &str) -> String {
    let dotted = version.replace(['-', '_'], ".");
    let java_8 = dotted
        .strip_prefix("1.8.0.")
        .or_else(|| dotted.strip_prefix("1.8."));
    match java_8 {
        Some(update) => format!("8.0.{update}"),
        None => dotted,
    }
}

fn with_java_versions(mut vulnerability: Vulnerability) -> Vulnerability {
    let events = vulnerability
        .affected
        .iter_mut()
        .flat_map(|affected| &mut affected.ranges)
        .flat_map(|range| &mut range.events);
    for event in events {
        for version in [&mut event.introduced, &mut event.last_affected]
            .into_iter()
            .flatten()
        {
            *version = java_version(bitnami_build(version).unwrap_or(version));
        }
        if let Some(fixed) = &mut event.fixed {
            *fixed = match bitnami_build(fixed) {
                Some(release) => format!("{}.1", java_version(release)),
                None => java_version(fixed),
            };
        }
    }
    vulnerability
}

fn bitnami_build(version: &str) -> Option<&str> {
    let (rest, _revision) = version.rsplit_once('-')?;
    let (release, _build) = rest.rsplit_once('-')?;
    Some(release)
}

fn is_affected(vulnerability: &Vulnerability, version: &str) -> bool {
    vulnerability
        .affected
        .iter()
        .flat_map(|affected| &affected.ranges)
        .any(|range| in_range(&range.events, version))
}

fn in_range(events: &[Event], version: &str) -> bool {
    let mut inside = false;
    for event in events {
        if let Some(introduced) = &event.introduced {
            inside = compare_versions(version, introduced) != Ordering::Less;
        }
        let ended = match (&event.fixed, &event.last_affected) {
            (Some(fixed), _) => Some(compare_versions(version, fixed) == Ordering::Less),
            (_, Some(last)) => Some(compare_versions(version, last) != Ordering::Greater),
            _ => None,
        };
        if let Some(before_end) = ended {
            if inside && before_end {
                return true;
            }
            inside = false;
        }
    }
    inside
}

fn finding(vulnerability: Vulnerability, version: &str) -> Finding {
    let cves: Vec<String> = vulnerability
        .aliases
        .iter()
        .filter(|alias| alias.starts_with("CVE-"))
        .cloned()
        .collect();
    let specific = vulnerability.database_specific.as_ref();
    Finding {
        fixed: vulnerability
            .affected
            .iter()
            .flat_map(|affected| &affected.ranges)
            .find_map(|range| fixed(&range.events, version)),
        severity: specific
            .and_then(|s| s.severity.as_deref())
            .and_then(severity),
        url: specific
            .and_then(|s| s.url.clone())
            .unwrap_or_else(|| format!("https://osv.dev/vulnerability/{}", vulnerability.id)),
        ids: if cves.is_empty() {
            vec![vulnerability.id]
        } else {
            cves
        },
        fix_unknown: false,
        trusts_removed_root: false,
    }
}

fn fixed(events: &[Event], version: &str) -> Option<String> {
    let mut inside = false;
    for event in events {
        if let Some(introduced) = &event.introduced {
            inside = introduced == "0" || compare_versions(version, introduced) != Ordering::Less;
        }
        if let Some(fixed) = &event.fixed {
            if inside && compare_versions(version, fixed) == Ordering::Less {
                return Some(upstream(fixed));
            }
            inside = false;
        }
    }
    None
}

fn upstream(version: &str) -> String {
    match version.rsplit_once('-') {
        Some((release, build)) if build.chars().all(|c| c.is_ascii_digit()) => release.to_string(),
        _ => version.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitnami_build_number_is_not_a_java_patch_release() {
        let vulnerability: Vulnerability = serde_json::from_value(json!({
            "id": "BIT-java-2026-114820",
            "affected": [{ "ranges": [
                { "events": [
                    { "introduced": "21.0.0" }, { "fixed": "21.0.13-1115-0" },
                    { "introduced": "21.0.13-25-0" }, { "fixed": "21.0.13-35-0" }
                ] },
                { "events": [
                    { "introduced": "21.0.13-11-0" }, { "last_affected": "21.0.13-11-0" }
                ] }
            ] }]
        }))
        .unwrap();
        let vulnerability = with_java_versions(vulnerability);
        assert!(is_affected(&vulnerability, "21.0.13"));
        assert!(is_affected(&vulnerability, "21.0.13.0.2"));
        assert!(!is_affected(&vulnerability, "21.0.13.1"));
        assert_eq!(java_version("1.8.0_513"), java_version("1.8.513"));
        assert_eq!(
            finding(vulnerability, "21.0.13").fixed.as_deref(),
            Some("21.0.13.1")
        );
    }
}
