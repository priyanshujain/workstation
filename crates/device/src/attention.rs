use serde::Serialize;
use worker::Places;

use crate::disk_usage::DiskUsage;
use crate::resources::{self, IdleUser};
use updates::Advisory;

use crate::pending_updates::{self, PendingUpdates};
use crate::task_rows::{self, TaskRow};

const LOW_FREE_SHARE: u64 = 10;
const WORTH_CLEANING: u64 = 20_000_000_000;
const OVERDUE_GRACE: u64 = 900;

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub urgent: bool,
    pub title: String,
    detail: String,
    action: &'static str,
    pub page: String,
    kind: &'static str,
    url: Option<String>,
    #[serde(skip)]
    rank: u8,
}

pub fn read(disk: &DiskUsage, now: u64, full_disk_access: Option<bool>) -> Vec<Item> {
    let mut items = match task_rows::read(&Places::default()) {
        Ok(rows) => rows.iter().filter_map(|row| of_job(row, now)).collect(),
        Err(error) => vec![Item {
            urgent: true,
            title: "Jobs are unavailable".into(),
            detail: error.to_string(),
            action: "Check the jobs configuration",
            page: "home".into(),
            kind: "failed",
            url: None,
            rank: 0,
        }],
    };
    items.extend(of_updates(pending_updates::load()));
    items.extend(of_disk(disk));
    items.extend(of_permissions(full_disk_access));
    items.extend(resources::idle_users().into_iter().map(of_idle_user));
    items.sort_by_key(|item| item.rank);
    items
}

fn of_job(row: &TaskRow, now: u64) -> Option<Item> {
    let page = format!("job-{}", row.name);
    if row.is_failed() {
        let (action, kind) = if row.needs_full_disk_access {
            (
                "Give Workstation Full Disk Access, then run it again",
                "permission",
            )
        } else {
            ("Open the log, fix the cause, then run it again", "failed")
        };
        return Some(Item {
            urgent: true,
            title: format!("{} failed", row.title),
            detail: row.status.clone(),
            action,
            page,
            kind,
            url: None,
            rank: 0,
        });
    }
    if row.keeps_running && !row.is_running() {
        return Some(Item {
            urgent: true,
            title: format!("{} is not running", row.title),
            detail: "It should run all the time.".into(),
            action: "Restart it",
            page,
            kind: "failed",
            url: None,
            rank: 1,
        });
    }
    let interval = row.interval?;
    let last = row.since.filter(|_| row.phase == "succeeded")?;
    let late = now.saturating_sub(last) > interval.saturating_mul(2) + OVERDUE_GRACE;
    late.then(|| Item {
        urgent: false,
        title: format!("{} has not run on schedule", row.title),
        detail: row.status.clone(),
        action: "Run it now",
        page,
        kind: "late",
        url: None,
        rank: 5,
    })
}

fn of_updates(updates: Option<PendingUpdates>) -> Vec<Item> {
    let Some(updates) = updates else {
        return Vec::new();
    };
    let mut items: Vec<Item> = updates
        .advisories
        .iter()
        .filter(|advisory| has_action(advisory))
        .map(of_advisory)
        .collect();
    let outdated = updates.inputs_behind + updates.packages_outdated;
    if outdated > 0 {
        items.push(Item {
            title: count(outdated, "update available", "updates available"),
            detail: format!(
                "{} behind, {} outdated.",
                count(updates.inputs_behind, "flake input", "flake inputs"),
                count(updates.packages_outdated, "package", "packages")
            ),
            action: "Update the flake inputs, then apply",
            kind: "update",
            rank: 6,
            ..updates_item()
        });
    }
    if updates.vulnerable_packages > 0 {
        items.push(Item {
            title: format!(
                "{} match known CVEs",
                count(updates.vulnerable_packages, "Nix package", "Nix packages")
            ),
            detail: "Many are name matches with unrelated projects.".into(),
            action: "Review the list on the Updates page",
            kind: "matches",
            rank: 8,
            ..updates_item()
        });
    }
    if !updates.skipped.is_empty() {
        items.push(Item {
            title: "Some update checks did not run".into(),
            detail: format!("Not checked: {}.", updates.skipped.join(", ")),
            action: "See which ones on the Updates page",
            kind: "skipped",
            rank: 9,
            ..updates_item()
        });
    }
    items
}

fn severity_of(advisory: &Advisory) -> String {
    advisory
        .severity
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_lowercase()
}

fn is_serious(severity: &str) -> bool {
    matches!(severity, "high" | "critical")
}

fn has_action(advisory: &Advisory) -> bool {
    let may_be_installable = advisory.fixed.is_some() || advisory.fix_unknown;
    (may_be_installable && advisory.waiting_on.is_none())
        || !matches!(
            severity_of(advisory).as_str(),
            "low" | "medium" | "moderate"
        )
}

fn of_advisory(advisory: &Advisory) -> Item {
    let severity = severity_of(advisory);
    let urgent = is_serious(&severity) && advisory.waiting_on.is_none();
    let title = match &advisory.fixed {
        Some(fixed) if advisory.waiting_on.is_none() => {
            format!("Update {} {} to {fixed}", advisory.name, advisory.installed)
        }
        _ => format!(
            "{} {} has a security advisory",
            advisory.name, advisory.installed
        ),
    };
    let severity = format!("{} severity", severity_label(&severity));
    let cves = count(advisory.ids.len(), "CVE", "CVEs");
    Item {
        urgent,
        title,
        detail: match &advisory.waiting_on {
            Some(source) => format!("{severity}, {cves}. Waiting on {source}."),
            None => format!("{severity}, {cves}."),
        },
        action: if advisory.waiting_on.is_some() {
            "Read the advisory; there is no fix to install yet"
        } else if advisory.fixed.is_some() {
            "Read the advisory, then update"
        } else if advisory.fix_unknown {
            "Read the advisory; a fix could not be confirmed"
        } else {
            "Read the advisory; no fix is released yet"
        },
        kind: if urgent { "security" } else { "advisory" },
        url: Some(advisory.url.clone()),
        rank: if urgent { 2 } else { 6 },
        ..updates_item()
    }
}

fn severity_label(severity: &str) -> String {
    let mut letters = severity.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "Unrated".into(),
    }
}

fn updates_item() -> Item {
    Item {
        urgent: false,
        title: String::new(),
        detail: String::new(),
        action: "",
        page: "job-updates".into(),
        kind: "update",
        url: None,
        rank: 6,
    }
}

fn of_disk(disk: &DiskUsage) -> Vec<Item> {
    let mut items = Vec::new();
    if let Some(space) = &disk.space
        && space.free.bytes.saturating_mul(LOW_FREE_SHARE) < space.total.bytes
    {
        items.push(Item {
            urgent: true,
            title: "Disk is almost full".into(),
            detail: format!("{} free of {}.", space.free.text, space.total.text),
            action: "Review what is safe to clean on the Disk page",
            page: "disk".into(),
            kind: "disk",
            url: None,
            rank: 3,
        });
    }
    if let Some(measurement) = &disk.measurement
        && measurement.safe.bytes >= WORTH_CLEANING
    {
        items.push(Item {
            urgent: false,
            title: format!("{} is safe to clean", measurement.safe.text),
            detail: "Caches and build output that rebuild on their own.".into(),
            action: "Review and clean on the Disk page",
            page: "disk".into(),
            kind: "disk",
            url: None,
            rank: 7,
        });
    }
    items
}

fn of_idle_user(user: IdleUser) -> Item {
    Item {
        urgent: false,
        title: user.title,
        detail: user.detail,
        action: user.cause,
        page: "resources".into(),
        kind: "waste",
        url: None,
        rank: 10,
    }
}

fn of_permissions(full_disk_access: Option<bool>) -> Option<Item> {
    (full_disk_access == Some(false)).then(|| Item {
        urgent: false,
        title: "Full Disk Access is off".into(),
        detail: "Disk measurement and backups skip protected folders.".into(),
        action: "Turn it on for Workstation in Privacy & Security",
        page: "system".into(),
        kind: "permission",
        url: None,
        rank: 4,
    })
}

fn count(amount: usize, one: &str, many: &str) -> String {
    match amount {
        1 => format!("1 {one}"),
        _ => format!("{amount} {many}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advisory(severity: &str, fixed: Option<&str>) -> Advisory {
        Advisory {
            name: "Python".into(),
            installed: "3.14.11".into(),
            ids: vec!["CVE-2026-1".into()],
            severity: Some(severity.into()),
            fixed: fixed.map(String::from),
            fix_unknown: false,
            waiting_on: None,
            url: "https://osv.dev/CVE-2026-1".into(),
        }
    }

    fn pending(advisories: Vec<Advisory>) -> PendingUpdates {
        PendingUpdates {
            advisories,
            vulnerable_packages: 0,
            inputs_behind: 0,
            packages_outdated: 0,
            skipped: Vec::new(),
        }
    }

    #[test]
    fn a_minor_advisory_without_a_fix_is_not_suggested() {
        let items = of_updates(Some(pending(vec![
            advisory("medium", None),
            advisory("low", None),
        ])));
        assert!(items.is_empty());
    }

    #[test]
    fn a_minor_advisory_with_a_fix_is_suggested() {
        let items = of_updates(Some(pending(vec![advisory("medium", Some("3.14.12"))])));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].action, "Read the advisory, then update");
    }

    #[test]
    fn an_unrated_advisory_without_a_fix_stays() {
        let mut unrated = advisory("", None);
        unrated.severity = None;
        assert_eq!(of_updates(Some(pending(vec![unrated]))).len(), 1);
    }

    #[test]
    fn an_advisory_whose_fix_is_unknown_stays_and_does_not_claim_none_exists() {
        let mut unknown = advisory("medium", None);
        unknown.fix_unknown = true;
        let items = of_updates(Some(pending(vec![unknown])));
        assert_eq!(items.len(), 1);
        assert!(items[0].action.contains("could not be confirmed"));
    }

    #[test]
    fn a_serious_advisory_waiting_on_its_source_stays_without_urgency() {
        let mut waiting = advisory("critical", Some("3.14.12"));
        waiting.waiting_on = Some("nixpkgs to ship 3.14.12".into());
        let items = of_updates(Some(pending(vec![waiting])));
        assert_eq!(items.len(), 1);
        assert!(!items[0].urgent);
        assert!(!items[0].title.starts_with("Update"));
        assert!(
            items[0]
                .detail
                .contains("Waiting on nixpkgs to ship 3.14.12")
        );
    }

    #[test]
    fn a_serious_advisory_without_a_fix_stays_and_does_not_say_update() {
        let items = of_updates(Some(pending(vec![advisory("high", None)])));
        assert_eq!(items.len(), 1);
        assert!(items[0].urgent);
        assert!(!items[0].action.contains("then update"));
        assert!(items[0].action.contains("no fix is released yet"));
    }
}
