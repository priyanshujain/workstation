use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::Places;

const KEPT_RUNS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub started: u64,
    pub finished: u64,
    pub success: bool,
    pub message: Option<String>,
}

pub fn history(places: &Places, name: &str) -> Vec<Run> {
    let mut runs = read(&places.history(name));
    runs.reverse();
    runs
}

pub fn record(path: &Path, run: Run) -> Result<()> {
    let mut runs = read(path);
    runs.push(run);
    let skipped = runs.len().saturating_sub(KEPT_RUNS);
    let mut lines = String::new();
    for run in &runs[skipped..] {
        lines.push_str(&serde_json::to_string(run)?);
        lines.push('\n');
    }
    let partial = path.with_extension("jsonl.partial");
    std::fs::write(&partial, lines)
        .and_then(|()| std::fs::rename(&partial, path))
        .with_context(|| format!("failed to write {}", path.display()))
}

fn read(path: &Path) -> Vec<Run> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(started: u64) -> Run {
        Run {
            started,
            finished: started + 1,
            success: true,
            message: None,
        }
    }

    #[test]
    fn keeps_only_the_newest_runs_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let places = Places {
            config: dir.path().join("tasks.json"),
            state: dir.path().to_path_buf(),
            logs: dir.path().to_path_buf(),
        };
        for started in 0..60 {
            record(&places.history("backup"), run(started)).unwrap();
        }

        let runs = history(&places, "backup");
        assert_eq!(runs.len(), KEPT_RUNS);
        assert_eq!(runs.first(), Some(&run(59)));
        assert_eq!(runs.last(), Some(&run(10)));
        assert!(history(&places, "unknown").is_empty());
    }

    #[test]
    fn a_corrupt_line_is_skipped_and_dropped_on_the_next_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("disk.history.jsonl");
        let good = serde_json::to_string(&run(1)).unwrap();
        std::fs::write(&path, format!("{good}\n{{\"started\":\n\n")).unwrap();

        assert_eq!(read(&path), [run(1)]);
        record(&path, run(2)).unwrap();
        assert_eq!(read(&path), [run(1), run(2)]);
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 2);
    }
}
