use super::units::ENDED_JOBS_NAME;
use crate::row::{AppRow, Part, Sample};

const WORKING_CORES: f64 = 0.05;
const AGENTS: [&str; 5] = ["agy", "amp", "claude", "codex", "pi"];
const BUILDS: [&str; 29] = [
    "Docker build",
    "bazel",
    "buildkit",
    "buildkitd",
    "bun",
    "cargo",
    "clang",
    "cmake",
    "docker",
    "gcc",
    "go",
    "gradle",
    "java",
    "just",
    "make",
    "maven",
    "meson",
    "ninja",
    "nix",
    "node",
    "npm",
    "pnpm",
    "rustc",
    "tsc",
    "turbo",
    "uv",
    "vite",
    "webpack",
    "yarn",
];

pub fn works_unattended(sample: &Sample) -> bool {
    let awake = sample.machine.awake_seconds;
    sample
        .apps
        .iter()
        .filter(|row| is_work(row))
        .any(|row| row.used.cpu_us as f64 / 1e6 > awake * WORKING_CORES)
}

fn is_work(row: &AppRow) -> bool {
    let name = row.tool.as_deref().unwrap_or(&row.app);
    row.part == Part::FinishedCommands
        || row.app == ENDED_JOBS_NAME
        || AGENTS.contains(&name)
        || BUILDS.contains(&name)
        || name
            .split(['-', '_', '.', ' '])
            .any(|word| BUILDS.contains(&word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::{Amounts, MachineRow};

    fn working(app: &str, tool: Option<&str>, cpu_seconds: i64) -> bool {
        works_unattended(&Sample {
            machine: MachineRow {
                awake_seconds: 60.0,
                ..MachineRow::default()
            },
            apps: vec![AppRow {
                app: app.into(),
                tool: tool.map(str::to_string),
                used: Amounts {
                    cpu_us: cpu_seconds * 1_000_000,
                    ..Amounts::default()
                },
                ..AppRow::default()
            }],
        })
    }

    #[test]
    fn a_busy_agent_or_build_counts_as_work_and_a_waiting_one_does_not() {
        assert!(working("rex", Some("claude"), 4));
        assert!(!working("rex", Some("claude"), 2));
        assert!(working("okc-gradle-daemon", None, 30));
        assert!(!working("postgres", None, 30));
        assert!(working("Docker build", None, 30));
        assert!(working("Container buildx_buildkit_default", None, 30));
        assert!(!working("Container bertopia-build-cache", None, 30));
    }
}
