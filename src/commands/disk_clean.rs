use std::path::PathBuf;

use anyhow::{Result, bail};
use console::style;
use disk::candidates::{Candidate, choose, discover, refusal, total_label};
use disk::cleanup::{CleanAction, Size, Target};
use disk::liveness::Liveness;
use disk::util::format_size;
use wsctl_core::privilege::confirm;

use super::table::{self, size_label};

pub fn run(names: &[String], dry_run: bool, yes: bool) -> Result<()> {
    let closed = disk::platform::closed_paths();
    let candidates = discover(&closed);
    if names.is_empty() {
        return list(candidates, &closed);
    }
    let chosen = choose(candidates, names, &closed)?;
    clean(chosen, &closed, dry_run, yes)
}

fn measured(items: Vec<Candidate>, closed: &[PathBuf]) -> Vec<Candidate> {
    eprintln!("Measuring {} item(s)...", items.len());
    disk::candidates::measured(items, closed)
}

fn list(items: Vec<Candidate>, closed: &[PathBuf]) -> Result<()> {
    if items.is_empty() {
        println!("Nothing to clean.");
        return Ok(());
    }
    let (empty, mut items): (Vec<Candidate>, Vec<Candidate>) = measured(items, closed)
        .into_iter()
        .partition(|item| item.target.size().total() == Some(0));
    items.sort_by_key(|item| std::cmp::Reverse(item.target.size().bytes()));
    print_table(&items, &Liveness::snapshot());
    println!();
    if !empty.is_empty() {
        println!("{} empty candidates not shown.", empty.len());
    }
    println!("Clean with: wsctl disk clean <id or path inside one>... --dry-run, then --yes");
    Ok(())
}

fn clean(items: Vec<Candidate>, closed: &[PathBuf], dry_run: bool, yes: bool) -> Result<()> {
    let mut items = measured(items, closed);
    items.sort_by_key(|item| std::cmp::Reverse(item.target.size().bytes()));
    let live = Liveness::snapshot();
    print_table(&items, &live);
    println!();

    let (ready, refused): (Vec<&Candidate>, Vec<&Candidate>) = items
        .iter()
        .partition(|item| refusal(&item.target, &live).is_none());
    if ready.is_empty() {
        bail!("nothing cleaned: every item named is refused");
    }
    let sizes: Vec<Size> = ready.iter().map(|item| item.target.size()).collect();
    let question = format!("Clean {} item(s), {}?", ready.len(), total_label(&sizes));
    if dry_run {
        println!("Dry run: {question} Nothing changed.");
        return outcome(0, &refused);
    }
    if !confirm(yes, &question)? {
        println!("Cancelled, nothing changed.");
        return Ok(());
    }

    let failed = ready.iter().filter(|item| !clean_one(item)).count();
    outcome(failed, &refused)
}

fn outcome(failed: usize, refused: &[&Candidate]) -> Result<()> {
    let mut problems = Vec::new();
    if failed > 0 {
        problems.push(format!("{failed} item(s) failed"));
    }
    if !refused.is_empty() {
        let ids: Vec<&str> = refused.iter().map(|item| item.id.as_str()).collect();
        problems.push(format!("refused: {}", ids.join(", ")));
    }
    if problems.is_empty() {
        return Ok(());
    }
    bail!("{}", problems.join("; "))
}

fn clean_one(item: &Candidate) -> bool {
    let target = &item.target;
    let outcome = if target.needs_root() {
        target.clean_as_root()
    } else {
        target.clean_or_sudo()
    };
    match outcome {
        Ok(bytes) => {
            let freed = match target.action() {
                CleanAction::RunCommand(_, _) => "unknown".to_string(),
                _ => format_size(bytes),
            };
            println!("{} {}  freed {freed}", style("cleaned").green(), item.id);
            true
        }
        Err(reason) => {
            println!("{} {}: {reason}", style("failed").red(), item.id);
            false
        }
    }
}

fn status(target: &Target, live: &Liveness) -> String {
    if let Some(reason) = refusal(target, live) {
        return format!("refused: {reason}");
    }
    let protected = target.size().denials().protected;
    let mut notes = vec!["ready".to_string()];
    if target.needs_root() {
        notes.push("uses sudo".to_string());
    }
    if protected > 0 {
        notes.push(format!("{protected} unreadable, need Full Disk Access"));
    }
    notes.join(", ")
}

fn action_label(action: &CleanAction) -> &'static str {
    match action {
        CleanAction::RemoveContents(_) => "empty",
        CleanAction::RemoveDir(_) => "delete",
        CleanAction::RemoveFile(_) => "delete file",
        CleanAction::RunCommand(_, _) => "run",
        CleanAction::RemoveIdleChildren { .. } => "delete idle",
    }
}

fn where_label(target: &Target) -> String {
    match target.action() {
        CleanAction::RunCommand(command, args) => std::iter::once(command)
            .chain(args)
            .cloned()
            .collect::<Vec<_>>()
            .join(" "),
        _ => target.description.clone(),
    }
}

fn print_table(items: &[Candidate], live: &Liveness) {
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|item| {
            vec![
                item.id.clone(),
                action_label(item.target.action()).to_string(),
                size_label(item.target.size()),
                item.comes_back.to_string(),
                status(&item.target, live),
                where_label(&item.target),
            ]
        })
        .collect();
    table::print(
        &["ID", "ACTION", "SIZE", "COMES BACK", "STATUS", "PATH"],
        &rows,
    );
}
