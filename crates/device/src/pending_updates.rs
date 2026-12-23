use anyhow::Result;
use updates::{Advisory, Part, Pending, UpdatesReport};

use crate::attention::Item;

const NAMED: usize = 3;
const UNKNOWN_ACTION: &str = "See the Updates page";

pub fn items(report: Result<Option<UpdatesReport>>, now: u64) -> Vec<Item> {
    let unchecked = |detail: String| {
        vec![Item {
            title: "Updates were not checked".into(),
            detail,
            action: "Run Updates now".into(),
            kind: "skipped",
            rank: 4,
            ..updates_item()
        }]
    };
    match report {
        Ok(Some(report)) => of_report(&report, now),
        Ok(None) => unchecked("There is no report yet.".into()),
        Err(error) => unchecked(format!("{error:#}.")),
    }
}

fn of_report(report: &UpdatesReport, now: u64) -> Vec<Item> {
    let mut items: Vec<Item> = report
        .advisories
        .items()
        .iter()
        .filter(|advisory| has_action(advisory))
        .map(of_advisory)
        .collect();
    let age = worker::span(now.saturating_sub(report.pending_checked_at()));
    items.extend(of_pending(&report.pending).into_iter().map(|item| Item {
        detail: format!("{} Checked {age} ago.", item.detail),
        ..item
    }));
    let vulnerable = report.vulnerable_packages();
    if vulnerable > 0 {
        items.push(Item {
            title: match vulnerable {
                1 => "1 Nix package matches known CVEs".into(),
                _ => format!("{vulnerable} Nix packages match known CVEs"),
            },
            detail: "Many are name matches with unrelated projects.".into(),
            action: "Review the list on the Updates page".into(),
            kind: "matches",
            rank: 8,
            ..updates_item()
        });
    }
    let skipped = skipped(report);
    if !skipped.is_empty() {
        items.push(Item {
            title: "Some update checks did not run".into(),
            detail: format!("Not checked: {}.", skipped.join(", ")),
            action: "See which ones on the Updates page".into(),
            kind: "skipped",
            rank: 9,
            ..updates_item()
        });
    }
    items
}

struct Update<'a> {
    name: &'a str,
    versions: Option<String>,
}

fn of_pending(pending: &Pending) -> Vec<Item> {
    let changes = pending.configuration.iter().flat_map(Part::items);
    let mut items: Vec<Item> = changes
        .map(|change| Item {
            title: change.title.clone(),
            detail: change.detail.clone(),
            action: change.action.clone(),
            ..updates_item()
        })
        .collect();
    let inputs = pending.behind().map(|input| {
        let update = Update {
            name: &input.name,
            versions: None,
        };
        (input.action.as_deref(), update)
    });
    let (snapshots, packages): (Vec<_>, Vec<_>) = pending
        .packages
        .items()
        .iter()
        .partition(|package| package.is_snapshot());
    let packages = packages.into_iter().map(|package| {
        let update = Update {
            name: &package.name,
            versions: Some(format!("{} to {}", package.installed, package.latest)),
        };
        (package.action.as_deref(), update)
    });
    let mut by_action: Vec<(&str, Vec<Update>)> = Vec::new();
    for (action, update) in inputs.chain(packages) {
        let action = action.unwrap_or(UNKNOWN_ACTION);
        match by_action.iter_mut().find(|(known, _)| *known == action) {
            Some((_, updates)) => updates.push(update),
            None => by_action.push((action, vec![update])),
        }
    }
    items.extend(
        by_action
            .iter()
            .map(|(action, updates)| of_updates(action, updates)),
    );
    items.extend(snapshots.into_iter().map(|snapshot| Item {
        title: "A newer pacman snapshot is published".into(),
        detail: format!(
            "This machine uses {}, the newest is {}.",
            snapshot.installed, snapshot.latest
        ),
        action: snapshot.action.as_deref().unwrap_or(UNKNOWN_ACTION).into(),
        ..updates_item()
    }));
    items
}

fn of_updates(action: &str, updates: &[Update]) -> Item {
    let names: Vec<&str> = updates.iter().map(|update| update.name).collect();
    let versions: Vec<String> = updates
        .iter()
        .filter_map(|update| Some(format!("{} {}", update.name, update.versions.as_ref()?)))
        .collect();
    let few = updates.len() <= NAMED;
    Item {
        title: match names.as_slice() {
            [name] => format!("Update available: {name}"),
            [rest @ .., last] if few => {
                format!("Updates available: {} and {last}", rest.join(", "))
            }
            _ => format!("{} updates available", names.len()),
        },
        detail: match versions.as_slice() {
            [] if few => "Newer commits are upstream.".into(),
            versions if few => format!("{}.", versions.join(", ")),
            _ => format!("{}.", names.join(", ")),
        },
        action: action.into(),
        ..updates_item()
    }
}

fn skipped(report: &UpdatesReport) -> Vec<String> {
    fn of<T>(part: &Part<Vec<T>>, name: &str) -> Vec<String> {
        match part {
            Part::Checked { skipped, .. } => skipped.clone(),
            Part::Failed { .. } => vec![name.to_string()],
        }
    }
    let pending = &report.pending;
    [
        pending
            .configuration
            .as_ref()
            .map(|part| of(part, "configuration"))
            .unwrap_or_default(),
        of(&pending.inputs, "flake inputs"),
        of(&pending.packages, "packages"),
        of(&report.vulnerabilities, "Nix packages matching CVEs"),
        of(&report.advisories, "security advisories"),
    ]
    .concat()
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
        }
        .into(),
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
        action: String::new(),
        page: "job-updates".into(),
        kind: "update",
        url: None,
        rank: 6,
    }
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
    use updates::{Input, PACMAN_SNAPSHOT, Package};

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

    fn nothing<T>() -> Part<Vec<T>> {
        Part::Checked {
            items: Vec::new(),
            skipped: Vec::new(),
        }
    }

    fn report(advisories: Vec<Advisory>) -> UpdatesReport {
        UpdatesReport {
            checked_at: 0,
            pending: Pending {
                checked_at: None,
                flake: None,
                configuration: None,
                inputs: nothing(),
                packages: nothing(),
            },
            vulnerabilities: nothing(),
            advisories: Part::Checked {
                items: advisories,
                skipped: Vec::new(),
            },
        }
    }

    fn of_advisories(advisories: Vec<Advisory>) -> Vec<Item> {
        items(Ok(Some(report(advisories))), 0)
    }

    #[test]
    fn a_missing_or_unreadable_report_never_reads_as_up_to_date() {
        for report in [Ok(None), Err(anyhow::anyhow!("could not parse it"))] {
            assert_eq!(items(report, 0)[0].title, "Updates were not checked");
        }
    }

    #[test]
    fn each_action_gets_its_own_item_that_names_what_it_moves() {
        let input = |name: &str, action: &str| Input {
            name: name.into(),
            locked: "a".into(),
            latest: "b".into(),
            current: false,
            action: Some(action.into()),
        };
        let mut report = report(Vec::new());
        report.pending.inputs = Part::Checked {
            items: vec![
                input("tool", "Run wsctl apply -u"),
                input("nixpkgs", "Run wsctl upgrade"),
                input("app", "Run wsctl apply -u"),
            ],
            skipped: Vec::new(),
        };
        report.pending.packages = Part::Checked {
            items: vec![Package {
                name: PACMAN_SNAPSHOT.into(),
                installed: "2026-12-21".into(),
                latest: "2026-12-23".into(),
                action: Some("Run wsctl upgrade --snapshot".into()),
                app: None,
            }],
            skipped: Vec::new(),
        };
        let found: Vec<_> = items(Ok(Some(report)), 0)
            .into_iter()
            .map(|item| (item.title, item.action))
            .collect();
        let expected = [
            ("Updates available: tool and app", "Run wsctl apply -u"),
            ("Update available: nixpkgs", "Run wsctl upgrade"),
            (
                "A newer pacman snapshot is published",
                "Run wsctl upgrade --snapshot",
            ),
        ];
        assert_eq!(
            found,
            expected.map(|(title, action)| (title.into(), action.into()))
        );
    }

    #[test]
    fn a_minor_advisory_without_a_fix_is_not_suggested() {
        let items = of_advisories(vec![advisory("medium", None), advisory("low", None)]);
        assert!(items.is_empty());
    }

    #[test]
    fn a_minor_advisory_with_a_fix_is_suggested() {
        let items = of_advisories(vec![advisory("medium", Some("3.14.12"))]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].action, "Read the advisory, then update");
    }

    #[test]
    fn an_unrated_advisory_without_a_fix_stays() {
        let mut unrated = advisory("", None);
        unrated.severity = None;
        assert_eq!(of_advisories(vec![unrated]).len(), 1);
    }

    #[test]
    fn an_advisory_whose_fix_is_unknown_stays_and_does_not_claim_none_exists() {
        let mut unknown = advisory("medium", None);
        unknown.fix_unknown = true;
        let items = of_advisories(vec![unknown]);
        assert_eq!(items.len(), 1);
        assert!(items[0].action.contains("could not be confirmed"));
    }

    #[test]
    fn a_serious_advisory_waiting_on_its_source_stays_without_urgency() {
        let mut waiting = advisory("critical", Some("3.14.12"));
        waiting.waiting_on = Some("nixpkgs to ship 3.14.12".into());
        let items = of_advisories(vec![waiting]);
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
        let items = of_advisories(vec![advisory("high", None)]);
        assert_eq!(items.len(), 1);
        assert!(items[0].urgent);
        assert!(!items[0].action.contains("then update"));
        assert!(items[0].action.contains("no fix is released yet"));
    }
}
