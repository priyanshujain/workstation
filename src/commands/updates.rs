use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use console::style;
use updates::{Part, Pending, UpdatesReport};

use super::apply::Target;
use super::{advisories, deadline, outdated, vulnerabilities};

const REFRESH_LIMIT: Duration = Duration::from_secs(120);

pub fn check(flake: &str) -> Result<()> {
    use_login_path();
    let target = &Target::parse(flake)?;
    let checked_at = now();
    let mut report = std::thread::scope(|scope| {
        let vulnerabilities = scope.spawn(vulnerabilities::scan);
        let advisories = scope.spawn(|| advisories::check(&target.flake));
        UpdatesReport {
            checked_at,
            pending: outdated::check(target),
            vulnerabilities: outdated::joined(vulnerabilities),
            advisories: outdated::joined(advisories),
        }
    });
    if let Ok(Some(saved)) = UpdatesReport::load()
        && saved.pending.checked_at > report.pending.checked_at
    {
        report.pending = saved.pending;
    }
    report.save()?;
    summarize(&report);
    Ok(())
}

pub fn refresh(target: &Target) {
    if let Err(error) = refresh_pending(target) {
        println!("  updates not refreshed: {error:#}");
    }
}

fn refresh_pending(target: &Target) -> Result<()> {
    if UpdatesReport::load()?.is_none() {
        return Ok(());
    }
    println!("{} {}", style("→").cyan(), style("updates").bold());
    deadline::finish_all_within(REFRESH_LIMIT);
    let pending = outdated::check(target);
    if let Part::Failed { error } = &pending.inputs {
        bail!("{error}");
    }
    let Some(mut report) = UpdatesReport::load()? else {
        return Ok(());
    };
    report.pending = pending;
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

fn summarize(report: &UpdatesReport) {
    let pending = &report.pending;
    println!(
        "{}; {}; {}; {}",
        count(&pending.inputs, pending.behind().count(), "inputs behind"),
        count(
            &pending.packages,
            pending.packages.items().len(),
            "packages with updates"
        ),
        count(
            &report.vulnerabilities,
            report.vulnerable_packages(),
            "vulnerable Nix packages"
        ),
        count(
            &report.advisories,
            report.advisories.items().len(),
            "tools with advisories"
        )
    );
    if let Some(Part::Checked { items, .. }) = &pending.configuration {
        items.iter().for_each(|change| println!("{}", change.title));
    }
}

fn count<T>(part: &Part<Vec<T>>, amount: usize, what: &str) -> String {
    match part {
        Part::Checked { skipped, .. } if skipped.is_empty() => format!("{amount} {what}"),
        Part::Checked { skipped, .. } => {
            format!("{amount} {what} ({} skipped)", skipped.len())
        }
        Part::Failed { error } => format!("{what} failed: {error}"),
    }
}

pub fn show() -> Result<()> {
    let Some(report) = UpdatesReport::load()? else {
        println!("No report yet; wsctl updates check writes one");
        return Ok(());
    };
    print_age("Checked", report.pending_checked_at());
    print_pending(&report.pending);
    if report.pending_checked_at() != report.checked_at {
        println!();
        print_age("Advisories and vulnerabilities checked", report.checked_at);
    }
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

pub fn print_pending(pending: &Pending) {
    if let Some(configuration) = &pending.configuration {
        section("Configuration", configuration, |change| {
            Some(format!(
                "{}. {}{}",
                change.title,
                change.detail,
                advice(Some(&change.action))
            ))
        });
    }
    section("Flake inputs", &pending.inputs, |input| {
        (!input.current).then(|| {
            format!(
                "{:<20} {} → {}{}",
                input.name,
                short(&input.locked),
                short(&input.latest),
                advice(input.action.as_deref())
            )
        })
    });
    section("Packages", &pending.packages, |package| {
        Some(format!(
            "{:<20} {} → {}{}",
            package.name,
            package.installed,
            package.latest,
            advice(package.action.as_deref())
        ))
    });
}

fn advice(action: Option<&str>) -> String {
    action
        .map(|action| format!("  {}", style(action).dim()))
        .unwrap_or_default()
}

fn print_age(what: &str, at: u64) {
    let age = worker::span(now().saturating_sub(at));
    println!("{}", style(format!("{what} {age} ago")).dim());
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

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
