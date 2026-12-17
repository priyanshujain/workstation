use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use worker::{Phase, Places, Stop};

pub fn list() -> Result<()> {
    let entries = worker::entries(&Places::default())?;
    if entries.is_empty() {
        println!("no background tasks declared");
    }
    for entry in entries {
        println!(
            "{:<18} {:<20} {}",
            entry.name,
            entry.task.title,
            describe(&entry.phase)
        );
    }
    Ok(())
}

pub fn run(name: &str) -> Result<()> {
    let places = Places::default();
    worker::request(&places, name)?;
    println!(
        "asked Workstation to run {name}; its log is {}",
        places.log(name).display()
    );
    Ok(())
}

pub fn work() -> Result<()> {
    worker::run_until_signalled(&Places::default(), &Stop::default())
}

fn describe(phase: &Phase) -> String {
    match phase {
        Phase::Waiting => "not run yet".into(),
        Phase::Running { since } => format!("running for {}", since_text(*since)),
        Phase::Succeeded { at } => format!("done {} ago", since_text(*at)),
        Phase::Failed { at, message } => format!("failed {} ago: {message}", since_text(*at)),
    }
}

fn since_text(at: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    worker::span(now.saturating_sub(at))
}
