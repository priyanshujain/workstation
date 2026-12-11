use std::collections::HashSet;

use anyhow::Result;

use super::apply::output;

const DELETE_BATCH: usize = 500;

pub fn collect() -> Result<Vec<String>> {
    let mut stuck = Vec::new();
    loop {
        let kept = closure(&stuck);
        let deletable: Vec<String> = lines(&output("nix-store", &["--gc", "--print-dead"])?)
            .into_iter()
            .filter(|path| !kept.contains(path))
            .collect();
        if deletable.is_empty() {
            return Ok(stuck);
        }
        let Err(err) = delete(&deletable) else {
            return Ok(stuck);
        };
        let failed = format!("{err:#}");
        match undeletable_path(&failed) {
            Some(path) if !stuck.contains(&path) => stuck.push(path),
            _ => return Err(err),
        }
    }
}

fn delete(paths: &[String]) -> Result<()> {
    for batch in paths.chunks(DELETE_BATCH) {
        let mut args = vec!["--delete"];
        args.extend(batch.iter().map(String::as_str));
        output("nix-store", &args)?;
    }
    Ok(())
}

fn undeletable_path(error: &str) -> Option<String> {
    let rest = error.split("While deleting store path \"").nth(1)?;
    Some(rest.split('"').next()?.to_string())
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

fn closure(paths: &[String]) -> HashSet<String> {
    let mut kept: HashSet<String> = paths.iter().cloned().collect();
    for path in paths {
        if let Ok(requisites) = output("nix-store", &["--query", "--requisites", path]) {
            kept.extend(lines(&requisites));
        }
    }
    kept
}
