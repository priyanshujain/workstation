use anyhow::{Result, bail};
use console::style;

use super::apply::{Target, output, run_apply, switch, sync};
use super::pins::Pins;

pub fn run(target: &Target, inputs: &[String], snapshot: bool, dry_run: bool) -> Result<()> {
    if snapshot {
        move_snapshot(target, dry_run)?;
        if dry_run {
            return run_apply(target, true);
        }
        switch(target)?;
        super::updates::refresh(target);
        return Ok(());
    }
    sync(target, Some(Pins::Upstream), inputs, dry_run)
}

fn move_snapshot(target: &Target, dry_run: bool) -> Result<()> {
    let attr = format!(
        "{}#systemConfigs.{}.options.pacman.snapshot.definitionsWithLocations",
        target.flake, target.host
    );
    let files: Vec<String> = serde_json::from_str(&output(
        "nix",
        &["eval", "--json", &attr, "--apply", "map (d: d.file)"],
    )?)?;
    let local: Vec<String> = files
        .iter()
        .map(|f| super::why::local(f, target))
        .filter(|f| !f.starts_with("/nix/store/"))
        .collect();
    let [path] = local.as_slice() else {
        bail!(
            "pacman.snapshot is not set in {}; declare it in the host config first",
            target.flake
        );
    };
    let raw = std::fs::read_to_string(path)?;
    let published = super::snapshot::newest_published()?;
    let pinned = raw
        .lines()
        .find_map(pinned_date)
        .map(str::to_string)
        .unwrap_or_default();
    let latest = super::snapshot::newer_of(&pinned, published);
    let mut changed = 0;
    let updated: Vec<String> = raw
        .lines()
        .map(|line| {
            let Some(start) = line.find("pacman.snapshot") else {
                return line.to_string();
            };
            let Some(open) = line[start..].find('"').map(|i| start + i + 1) else {
                return line.to_string();
            };
            let Some(close) = line[open..].find('"').map(|i| open + i) else {
                return line.to_string();
            };
            changed += 1;
            format!("{}{latest}{}", &line[..open], &line[close..])
        })
        .collect();
    if changed != 1 {
        bail!("expected one `pacman.snapshot = \"...\"` line in {path}, found {changed}");
    }
    let mut out = updated.join("\n");
    if raw.ends_with('\n') {
        out.push('\n');
    }
    if dry_run {
        println!(
            "{} would set pacman.snapshot = \"{latest}\" in {path}",
            style("-").dim()
        );
        println!("  the preview below uses the current pin");
        return Ok(());
    }
    std::fs::write(path, out)?;
    println!(
        "{} pacman.snapshot = \"{latest}\" in {path}",
        style("✓").green()
    );
    Ok(())
}

fn pinned_date(line: &str) -> Option<&str> {
    let start = line.find("pacman.snapshot")?;
    let open = line[start..].find('"').map(|i| start + i + 1)?;
    let close = line[open..].find('"').map(|i| open + i)?;
    Some(&line[open..close])
}
