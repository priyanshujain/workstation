use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use console::style;
use updates::{Part, UpdatesReport};

use super::apply::Target;
use super::{advisories, deadline, outdated, vulnerabilities};

pub fn check(flake: &str) -> Result<()> {
    use_login_path();
    let report = std::thread::scope(|scope| {
        let inputs = scope.spawn(|| flake_inputs(flake));
        let packages = scope.spawn(|| outdated::outdated_packages(flake));
        let vulnerabilities = scope.spawn(vulnerabilities::scan);
        let advisories = scope.spawn(|| advisories::check(flake));
        UpdatesReport {
            checked_at: now(),
            inputs: joined(inputs.join()),
            packages: joined(packages.join()),
            vulnerabilities: joined(vulnerabilities.join()),
            advisories: joined(advisories.join()),
        }
    });
    report.save()?;
    summarize(&report);
    Ok(())
}

fn use_login_path() {
    let Some(login) = advisories::login_path() else {
        return;
    };
    let mut path = std::ffi::OsString::from(login);
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    deadline::use_search_path(path);
}

fn flake_inputs(flake: &str) -> Result<(Vec<updates::Input>, Vec<String>)> {
    let mut checked = Vec::new();
    let mut errors = Vec::new();
    for input in outdated::inputs(&Target::flake(flake)?)? {
        match input.latest {
            Ok(latest) => checked.push(updates::Input {
                current: latest == input.locked,
                name: input.name,
                locked: input.locked,
                latest,
            }),
            Err(error) => errors.push(format!("{}: {error:#}", input.name)),
        }
    }
    if checked.is_empty() && !errors.is_empty() {
        anyhow::bail!("{}", errors.join("; "));
    }
    Ok((checked, errors))
}

fn joined<T>(outcome: std::thread::Result<Result<(T, Vec<String>)>>) -> Part<T> {
    outcome
        .unwrap_or_else(|_| Err(anyhow::anyhow!("the check crashed")))
        .into()
}

fn summarize(report: &UpdatesReport) {
    let behind = match &report.inputs {
        Part::Checked { items, .. } => format!(
            "{} of {} inputs behind",
            items.iter().filter(|input| !input.current).count(),
            items.len()
        ),
        Part::Failed { error } => format!("inputs failed: {error}"),
    };
    println!(
        "{behind}; {}; {}; {}",
        count(&report.packages, "outdated packages"),
        count(&report.vulnerabilities, "vulnerable Nix packages"),
        count(&report.advisories, "tools with advisories")
    );
}

fn count<T>(part: &Part<Vec<T>>, what: &str) -> String {
    match part {
        Part::Checked { items, skipped } if skipped.is_empty() => {
            format!("{} {what}", items.len())
        }
        Part::Checked { items, skipped } => {
            format!("{} {what} ({} skipped)", items.len(), skipped.len())
        }
        Part::Failed { error } => format!("{what} failed: {error}"),
    }
}

pub fn show() -> Result<()> {
    let Some(report) = UpdatesReport::load() else {
        println!("No report yet; wsctl updates check writes one");
        return Ok(());
    };
    println!(
        "{}",
        style(format!(
            "Checked {} ago",
            worker::span(now().saturating_sub(report.checked_at))
        ))
        .dim()
    );
    section("Flake inputs", &report.inputs, |input| {
        (!input.current).then(|| {
            format!(
                "{:<20} {} → {}",
                input.name,
                short(&input.locked),
                short(&input.latest)
            )
        })
    });
    section("Packages", &report.packages, |package| {
        Some(format!(
            "{:<20} {} → {}",
            package.name, package.installed, package.latest
        ))
    });
    section("Advisories", &report.advisories, |advisory| {
        let fix = match (&advisory.waiting_on, &advisory.fixed) {
            (Some(source), _) => format!(" (waiting on {source})"),
            (None, Some(fixed)) => format!(" → {fixed}"),
            (None, None) if advisory.fix_unknown => " (fix not confirmed)".into(),
            (None, None) => " (no fix released yet)".into(),
        };
        Some(format!(
            "{:<20} {}{fix}  {}  {}",
            advisory.name,
            advisory.installed,
            advisory.severity.as_deref().unwrap_or("unrated"),
            advisory.ids.join(" ")
        ))
    });
    section("Nix vulnerabilities", &report.vulnerabilities, |found| {
        let score = found
            .severity
            .map(|score| format!("{score:.1}"))
            .unwrap_or_else(|| "-".into());
        Some(format!(
            "{:<20} {:<12} {score:>4}  {}",
            found.package,
            found.version,
            found.ids.join(" ")
        ))
    });
    Ok(())
}

fn section<T>(title: &str, part: &Part<Vec<T>>, line: impl Fn(&T) -> Option<String>) {
    println!();
    println!("{}", style(title).bold());
    match part {
        Part::Failed { error } => println!("{} {}", style("×").red(), style(error).red()),
        Part::Checked { items, skipped } => {
            let lines: Vec<String> = items.iter().filter_map(line).collect();
            if lines.is_empty() {
                println!("{} nothing to do", style("✓").green());
            }
            for text in lines {
                println!("{} {text}", style("!").yellow());
            }
            for reason in skipped {
                println!(
                    "{} {}",
                    style("-").dim(),
                    style(format!("skipped {reason}")).dim()
                );
            }
        }
    }
}

fn short(rev: &str) -> &str {
    &rev[..rev.len().min(7)]
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
