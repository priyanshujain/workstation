use updates::{Advisory, Part, UpdatesReport};

pub struct PendingUpdates {
    pub advisories: Vec<Advisory>,
    pub vulnerable_packages: usize,
    pub inputs_behind: usize,
    pub packages_outdated: usize,
    pub skipped: Vec<String>,
}

pub fn load() -> Option<PendingUpdates> {
    let report = UpdatesReport::load()?;
    Some(PendingUpdates {
        vulnerable_packages: count(&report.vulnerabilities, |_| true),
        inputs_behind: count(&report.inputs, |input| !input.current),
        packages_outdated: count(&report.packages, |package| {
            package.installed != package.latest
        }),
        skipped: [
            skipped(&report.inputs),
            skipped(&report.packages),
            skipped(&report.vulnerabilities),
            skipped(&report.advisories),
        ]
        .concat(),
        advisories: match report.advisories {
            Part::Checked { items, .. } => items,
            Part::Failed { .. } => Vec::new(),
        },
    })
}

pub fn is_advisory_link(url: &str) -> bool {
    url.starts_with("https://")
        && UpdatesReport::load().is_some_and(|report| match report.advisories {
            Part::Checked { items, .. } => items.iter().any(|advisory| advisory.url == url),
            Part::Failed { .. } => false,
        })
}

fn skipped<T>(part: &Part<T>) -> Vec<String> {
    match part {
        Part::Checked { skipped, .. } => skipped.clone(),
        Part::Failed { .. } => Vec::new(),
    }
}

fn count<T>(part: &Part<Vec<T>>, matches: impl Fn(&T) -> bool) -> usize {
    match part {
        Part::Checked { items, .. } => items.iter().filter(|item| matches(item)).count(),
        Part::Failed { .. } => 0,
    }
}
