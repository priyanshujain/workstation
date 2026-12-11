use std::collections::HashSet;

use anyhow::Result;

use super::apply::output;

pub fn collect() -> Result<Vec<String>> {
    let dead = lines(&output("nix-store", &["--gc", "--print-dead"])?);
    let mut stuck = Vec::new();
    loop {
        let kept = closure(&stuck);
        let deletable: Vec<&str> = dead
            .iter()
            .filter(|path| !kept.contains(*path))
            .map(String::as_str)
            .collect();
        if deletable.is_empty() {
            return Ok(stuck);
        }
        let mut args = vec!["--delete"];
        args.extend(deletable);
        let Err(err) = output("nix-store", &args) else {
            return Ok(stuck);
        };
        let failed = format!("{err:#}");
        match undeletable_path(&failed) {
            Some(path) if !stuck.contains(&path) => stuck.push(path),
            _ => return Err(err),
        }
    }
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
