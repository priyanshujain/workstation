use serde::Serialize;
use worker::Places;

use crate::disk_usage::DiskUsage;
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
    let mut items: Vec<Item> = updates.advisories.iter().map(of_advisory).collect();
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

fn of_advisory(advisory: &Advisory) -> Item {
    let severity = advisory
        .severity
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_lowercase();
    let serious = matches!(severity.as_str(), "high" | "critical");
    let title = match &advisory.fixed {
        Some(fixed) => format!("Update {} {} to {fixed}", advisory.name, advisory.installed),
        None => format!(
            "{} {} has a security advisory",
            advisory.name, advisory.installed
        ),
    };
    let severity = format!("{} severity", severity_label(&severity));
    Item {
        urgent: serious,
        title,
        detail: format!("{severity}, {}.", count(advisory.ids.len(), "CVE", "CVEs")),
        action: "Read the advisory, then update",
        kind: if serious { "security" } else { "advisory" },
        url: Some(advisory.url.clone()),
        rank: if serious { 2 } else { 6 },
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
