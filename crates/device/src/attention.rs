use serde::Serialize;
use updates::UpdatesReport;
use worker::Places;

use crate::disk_usage::DiskUsage;
use crate::mcp_servers;
use crate::pending_updates;
use crate::resources::{self, IdleUser};
use crate::task_rows::{self, TaskRow};

const LOW_FREE_SHARE: u64 = 10;
const WORTH_CLEANING: u64 = 20_000_000_000;
const OVERDUE_GRACE: u64 = 900;

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub urgent: bool,
    pub title: String,
    pub detail: String,
    pub action: String,
    pub page: String,
    pub kind: &'static str,
    pub url: Option<String>,
    #[serde(skip)]
    pub rank: u8,
}

pub fn read(disk: &DiskUsage, now: u64, full_disk_access: Option<bool>) -> Vec<Item> {
    let mut items = match task_rows::read(&Places::default()) {
        Ok(rows) => rows.iter().filter_map(|row| of_job(row, now)).collect(),
        Err(error) => vec![Item {
            urgent: true,
            title: "Jobs are unavailable".into(),
            detail: error.to_string(),
            action: "Check the jobs configuration".into(),
            page: "home".into(),
            kind: "failed",
            url: None,
            rank: 0,
        }],
    };
    items.extend(pending_updates::items(UpdatesReport::load(), now));
    items.extend(mcp_servers::items());
    items.extend(of_disk(disk));
    items.extend(of_permissions(full_disk_access));
    items.extend(resources::problem(now).map(of_collection_problem));
    items.extend(resources::idle_users().into_iter().map(of_idle_user));
    items.sort_by_key(|item| item.rank);
    items
}

fn of_job(row: &TaskRow, now: u64) -> Option<Item> {
    let page = format!("job-{}", row.name);
    if let Some(outage) = &row.outage {
        return Some(Item {
            urgent: true,
            title: format!("{} is down", row.title),
            detail: outage.detail.clone(),
            action: outage.action.clone(),
            page,
            kind: "failed",
            url: None,
            rank: 0,
        });
    }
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
            action: action.into(),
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
            action: "Restart it".into(),
            page,
            kind: "failed",
            url: None,
            rank: 1,
        });
    }
    let limit = row.interval?.saturating_mul(2) + OVERDUE_GRACE;
    let (title, detail, action) = match row.phase {
        "succeeded" if now.saturating_sub(row.since?) > limit => (
            format!("{} has not run on schedule", row.title),
            row.status.clone(),
            "Run it now",
        ),
        "waiting" if now.saturating_sub(row.declared?) > limit => (
            format!("{} has never run", row.title),
            "Its schedule is older than two runs.".into(),
            "Run it now",
        ),
        "running" if row.awake_for? > limit => (
            format!("{} may be stuck", row.title),
            format!("{}, longer than two of its intervals.", row.status),
            "Open the log to see what it waits for",
        ),
        _ => return None,
    };
    Some(Item {
        urgent: false,
        title,
        detail,
        action: action.into(),
        page,
        kind: "late",
        url: None,
        rank: 5,
    })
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
            action: "Review what is safe to clean on the Disk page".into(),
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
            action: "Review and clean on the Disk page".into(),
            page: "disk".into(),
            kind: "disk",
            url: None,
            rank: 7,
        });
    }
    items
}

fn of_collection_problem(problem: String) -> Item {
    Item {
        urgent: false,
        title: "Resource use is not recorded".into(),
        detail: problem,
        action: "See the Resources page".into(),
        page: "resources".into(),
        kind: "failed",
        url: None,
        rank: 5,
    }
}

fn of_idle_user(user: IdleUser) -> Item {
    Item {
        urgent: false,
        title: user.title,
        detail: user.detail,
        action: user.cause.into(),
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
        action: "Turn it on for Workstation in Privacy & Security".into(),
        page: "system".into(),
        kind: "permission",
        url: None,
        rank: 4,
    })
}
