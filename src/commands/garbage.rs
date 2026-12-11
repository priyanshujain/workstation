use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;

use super::apply::output;

pub fn collect() -> Result<Vec<String>> {
    let dead = lines(&output("nix-store", &["--gc", "--print-dead"])?);
    let protected: Vec<String> = dead
        .iter()
        .filter(|path| holds_protected_app(path))
        .cloned()
        .collect();
    let kept = closure(&protected)?;
    let deletable: Vec<&str> = dead
        .iter()
        .filter(|path| !kept.contains(*path))
        .map(String::as_str)
        .collect();
    if !deletable.is_empty() {
        let mut args = vec!["--delete"];
        args.extend(deletable);
        output("nix-store", &args)?;
    }
    Ok(protected)
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

fn closure(paths: &[String]) -> Result<HashSet<String>> {
    if paths.is_empty() {
        return Ok(HashSet::new());
    }
    let mut args = vec!["--query", "--requisites"];
    args.extend(paths.iter().map(String::as_str));
    Ok(lines(&output("nix-store", &args)?).into_iter().collect())
}

fn holds_protected_app(store_path: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(Path::new(store_path).join("Applications")) else {
        return false;
    };
    entries
        .flatten()
        .any(|entry| has_launch_marker(&entry.path()))
}

fn has_launch_marker(app: &Path) -> bool {
    output("xattr", &[&app.to_string_lossy()])
        .is_ok_and(|names| names.lines().any(|name| name == "com.apple.macl"))
}
