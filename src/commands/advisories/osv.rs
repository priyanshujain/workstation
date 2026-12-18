use std::cmp::Ordering;

use anyhow::Result;
use serde::Deserialize;
use serde_json::json;

use super::{Finding, compare_versions, severity};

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
}

#[derive(Deserialize)]
struct Specific {
    severity: Option<String>,
    url: Option<String>,
}

pub fn query(ecosystem: &str, name: &str, version: &str) -> Result<Vec<Finding>> {
    let mut found = Vec::new();
    let mut page: Option<String> = None;
    loop {
        let mut body =
            json!({ "package": { "name": name, "ecosystem": ecosystem }, "version": version });
        if let Some(token) = &page {
            body["page_token"] = json!(token);
        }
        let response: Response = serde_json::from_value(super::post(QUERY, &body)?)?;
        found.extend(
            response
                .vulns
                .into_iter()
                .map(|vulnerability| finding(vulnerability, version)),
        );
        match response.next_page_token.filter(|token| !token.is_empty()) {
            Some(token) => page = Some(token),
            None => return Ok(found),
        }
    }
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
