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
            skipped(&report.inputs, "flake inputs"),
            skipped(&report.packages, "packages"),
            skipped(&report.vulnerabilities, "Nix packages matching CVEs"),
            skipped(&report.advisories, "security advisories"),
        ]
        .concat(),
        advisories: match report.advisories {
            Part::Checked { items, .. } => items,
            Part::Failed { .. } => Vec::new(),
        },
    })
}

fn skipped<T>(part: &Part<T>, name: &str) -> Vec<String> {
    match part {
        Part::Checked { skipped, .. } => skipped.clone(),
        Part::Failed { .. } => vec![name.to_string()],
    }
}

fn count<T>(part: &Part<Vec<T>>, matches: impl Fn(&T) -> bool) -> usize {
    match part {
        Part::Checked { items, .. } => items.iter().filter(|item| matches(item)).count(),
        Part::Failed { .. } => 0,
    }
}
