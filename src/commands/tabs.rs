use std::path::Path;

use agents::config::Config;
use anyhow::{Result, bail};
use console::style;
use tabs::{Closed, Outcome, Reading, Store, TERMINAL, Tab};

use super::agents::shown;

pub fn record() -> Result<()> {
    let failed = save(&tabs::read_all()?)?;
    report(&tabs::resume_after_restart(&Store::open()?)?)?;
    if !failed.is_empty() {
        bail!("{}", failed.join("; "));
    }
    Ok(())
}

pub fn resume() -> Result<()> {
    let outcomes = tabs::resume(&Store::open()?)?;
    if outcomes.is_empty() {
        println!("no agents to resume");
    }
    report(&outcomes)
}

fn report(outcomes: &[(Closed, Outcome)]) -> Result<()> {
    let config = agents::config::load()?;
    for (lost, outcome) in outcomes {
        let name = format!("{} {}", lost.tab.program, lost.tab.title);
        let command = tabs::resume_command(&config, &lost.tab).unwrap_or_default();
        match outcome {
            Outcome::Resumed => println!("resumed {name}"),
            Outcome::PaneGone => println!("{name}: its pane is gone, run: {command}"),
            Outcome::PaneBusy(program) => {
                println!("{name}: its pane runs {program}, run: {command}");
            }
        }
    }
    Ok(())
}

pub fn open(urls: bool) -> Result<()> {
    let readings = tabs::read_all()?;
    let failed = save(&readings)?;
    let config = agents::config::load()?;
    for reading in &readings {
        if let Ok(tabs) = &reading.tabs {
            print(
                &config,
                &reading.app,
                &tabs.iter().collect::<Vec<_>>(),
                urls,
            );
        }
    }
    for problem in failed {
        println!("{}", style(problem).yellow());
    }
    Ok(())
}

pub fn closed(days: u64, urls: bool) -> Result<()> {
    let now = tabs::now();
    let closed = Store::open()?.closed_since(now.saturating_sub(days * 86_400))?;
    if closed.is_empty() {
        println!("nothing closed in the last {days} days");
    }
    let config = agents::config::load()?;
    for together in closed.chunk_by(|a, b| a.last_seen == b.last_seen) {
        let ago = worker::span(now.saturating_sub(together[0].last_seen));
        println!("{}", style(format!("closed {ago} ago")).bold());
        for of_app in together.chunk_by(|a, b| a.app == b.app) {
            let tabs: Vec<&Tab> = of_app.iter().map(|closed| &closed.tab).collect();
            print(&config, &of_app[0].app, &tabs, urls);
        }
    }
    Ok(())
}

fn save(readings: &[Reading]) -> Result<Vec<String>> {
    let store = Store::open()?;
    let now = tabs::now();
    let mut failed = Vec::new();
    for reading in readings {
        match &reading.tabs {
            Ok(tabs) => store.record(&reading.app, tabs, now)?,
            Err(error) => failed.push(format!("{} not recorded: {error:#}", reading.app)),
        }
    }
    Ok(failed)
}

fn print(config: &Config, app: &str, tabs: &[&Tab], urls: bool) {
    if app != TERMINAL && !urls {
        println!("{app}: {} tabs, --urls lists them", tabs.len());
        return;
    }
    println!("{app}: {} tabs", tabs.len());
    for tab in tabs {
        if app == TERMINAL {
            print_terminal(config, tab);
        } else {
            println!("  {}  {}", tab.key, style(&tab.title).dim());
        }
    }
}

fn print_terminal(config: &Config, tab: &Tab) {
    let place = style(&tab.place).dim();
    println!("  {:<8} {}  {place}", tab.program, tab.title);
    match tabs::resume_command(config, tab) {
        Some(resume) => println!("           {resume}"),
        None => println!("           {}", shown(Some(Path::new(&tab.cwd)))),
    }
}
