use anyhow::{Context, Result};
use backup::{Backup, Outcome, config_path};
use wsctl_core::privilege::confirm;

fn load() -> Result<Backup> {
    Backup::load()?.with_context(|| {
        format!(
            "no backup declared: set services.workstation.backup, which writes {}",
            config_path().display()
        )
    })
}

pub fn run() -> Result<()> {
    load()?.run(|name, outcome| match outcome {
        Ok(Outcome::BackedUp) => println!("{name}: backed up"),
        Ok(Outcome::Received) => println!("{name}: up to date with the backup"),
        Ok(Outcome::NotInstalled) => println!("{name}: not on this machine, skipped"),
        Err(error) => println!("{name}: {error:#}"),
    })
}

pub fn list() -> Result<()> {
    let backup = load()?;
    println!("stored in {}", backup.destination);
    for (name, set) in &backup.sets {
        let direction = if set.receive_only {
            "  (restore only)"
        } else {
            ""
        };
        println!("{name:<24} {}{direction}", set.path);
    }
    let versions = backup.versions()?;
    if versions.is_empty() {
        println!("no replaced versions yet");
    } else {
        println!("replaced versions:");
        for version in versions {
            println!("  {version}");
        }
    }
    Ok(())
}

pub fn restore(name: &str, version: Option<&str>, yes: bool) -> Result<()> {
    let backup = load()?;
    if !confirm(yes, &format!("overwrite local {name} files?"))? {
        return Ok(());
    }
    let path = backup.restore(name, version)?;
    println!("restored {name} to {}", path.display());
    Ok(())
}
