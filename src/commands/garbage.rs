use std::collections::HashSet;
use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use super::apply::output;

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
    let mut child = Command::new("nix")
        .args([
            "--extra-experimental-features",
            "nix-command",
            "store",
            "delete",
            "--stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run nix")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(paths.join("\n").as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "nix store delete failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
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
