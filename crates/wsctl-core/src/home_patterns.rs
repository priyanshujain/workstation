use std::path::{Component, Path};
use std::process::Command;

use anyhow::{Result, bail};

pub fn stays_inside(pattern: &str) -> bool {
    let path = Path::new(pattern);
    !path.is_absolute()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub fn expand(root: &Path, patterns: &[String]) -> Result<Vec<String>> {
    let out = Command::new("bash")
        .args([
            "-c",
            r#"cd "$1" && shift && IFS= && shopt -s nullglob && for p in "$@"; do for f in $p; do [ -f "$f" ] && printf '%s\0' "$f"; done; done; true"#,
            "expand",
        ])
        .arg(root)
        .args(patterns)
        .output()?;
    if !out.status.success() {
        bail!("could not expand {}", patterns.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect())
}
