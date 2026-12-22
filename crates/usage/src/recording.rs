use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::history::History;
use crate::report::{AppUse, Kind, Report, mean_level, report};
use crate::row::Sample;

const BEFORE_SECONDS: i64 = 600;
const HALF_MINUTE: i64 = 30;
const LONGEST_SAMPLE: i64 = 120;
const ONE_MINUTE: i64 = 60;

#[derive(Debug, Clone)]
pub struct Recordings {
    path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    pub name: String,
    pub start: i64,
    pub stop: Option<i64>,
    pub report: Option<RecordingReport>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecordingReport {
    pub complete: bool,
    pub covers_from: Option<i64>,
    pub has_before: bool,
    pub during: Report,
    pub before: Option<Report>,
    pub peaks: Peaks,
    pub apps: Vec<RecordedApp>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Peaks {
    pub cpu_cores: f64,
    pub memory: i64,
    pub compressed: i64,
    pub swap: i64,
    pub gpu_share: Option<f64>,
    pub disk_per_second: f64,
    pub network_per_second: Option<f64>,
    pub watts: f64,
    pub cpu_cores_left: f64,
    pub memory_left: i64,
    pub gpu_share_left: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecordedApp {
    pub used: AppUse,
    pub cpu_cores_change: Option<f64>,
    pub memory_change: Option<i64>,
    pub gpu_share_change: Option<f64>,
}

impl Recordings {
    pub fn at(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
        }
    }

    pub fn start(&self, name: &str, now: i64) -> Result<()> {
        let name = name.trim();
        ensure!(!name.is_empty(), "a recording needs a name");
        ensure!(
            !name.chars().any(char::is_control),
            "a recording name cannot hold control characters"
        );
        self.change(|recordings| {
            if let Some(running) = recordings.iter().find(|r| r.stop.is_none()) {
                bail!("\"{}\" is still recording, so stop it first", running.name);
            }
            ensure!(
                recordings.iter().all(|r| r.name != name),
                "there is already a recording named \"{name}\""
            );
            recordings.push(Recording {
                name: name.to_string(),
                start: now,
                stop: None,
                report: None,
            });
            Ok(())
        })
    }

    pub fn stop(&self, now: i64) -> Result<String> {
        self.change(|recordings| {
            let running = recordings
                .iter_mut()
                .find(|r| r.stop.is_none())
                .context("nothing is recording")?;
            running.stop = Some(now);
            Ok(running.name.clone())
        })
    }

    pub fn all(&self, history: &History, now: i64) -> Result<Vec<Recording>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        self.change(|recordings| {
            let mut shown = Vec::new();
            for recording in recordings.iter_mut() {
                let mut found = recording.clone();
                if found.report.is_none() {
                    found.report = measure(history, &found, now)?;
                    if found.report.as_ref().is_some_and(|report| report.complete) {
                        recording.report.clone_from(&found.report);
                    }
                }
                shown.push(found);
            }
            shown.reverse();
            Ok(shown)
        })
    }

    fn change<T>(&self, apply: impl FnOnce(&mut Vec<Recording>) -> Result<T>) -> Result<T> {
        let folder = self.path.parent().context("recordings have no folder")?;
        std::fs::create_dir_all(folder)
            .with_context(|| format!("failed to create {}", folder.display()))?;
        let lock = File::create(self.path.with_extension("lock"))?;
        lock.lock()?;
        let mut recordings: Vec<Recording> = match std::fs::read(&self.path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            contents => serde_json::from_slice(&contents?)
                .with_context(|| format!("failed to read {}", self.path.display()))?,
        };
        let before = recordings.clone();
        let result = apply(&mut recordings)?;
        if recordings != before {
            let partial = self.path.with_extension("partial");
            std::fs::write(&partial, serde_json::to_vec(&recordings)?)?;
            std::fs::rename(&partial, &self.path)?;
        }
        Ok(result)
    }
}

fn measure(history: &History, recording: &Recording, now: i64) -> Result<Option<RecordingReport>> {
    let start = recording.start;
    let stop = recording.stop.unwrap_or(now);
    let samples = history.minutes(start - BEFORE_SECONDS - LONGEST_SAMPLE, now)?;
    let Some(mut found) = recorded(&samples, start, stop) else {
        return Ok(None);
    };
    found.complete &= recording.stop.is_some();
    let late_start = found.during.from > start + ONE_MINUTE;
    if late_start && history.minutes(0, start + ONE_MINUTE)?.is_empty() {
        found.covers_from = Some(found.during.from);
    }
    Ok(Some(found))
}

fn recorded(samples: &[Sample], start: i64, stop: i64) -> Option<RecordingReport> {
    let middle = |s: &Sample| {
        let half = (s.machine.awake_seconds / 2.0) as i64;
        if s.machine.start < start {
            s.machine.end - half
        } else {
            s.machine.start + half
        }
    };
    let chosen = |keep: &dyn Fn(&Sample) -> bool| -> Vec<Sample> {
        samples.iter().filter(|s| keep(s)).cloned().collect()
    };
    let mut during = chosen(&|s| middle(s) >= start && middle(s) <= stop);
    let none_inside = during.is_empty();
    if none_inside {
        during = chosen(&|s| s.machine.end > start && s.machine.start < stop);
    }
    let before = chosen(&|s| {
        middle(s) >= start - BEFORE_SECONDS
            && middle(s) < start
            && during
                .iter()
                .all(|taken| taken.machine.end != s.machine.end)
    });
    let last_needed = if none_inside {
        stop
    } else {
        stop - HALF_MINUTE
    };
    let measured = report(&during)?;
    let earlier = report(&before);
    Some(RecordingReport {
        complete: samples.iter().any(|s| s.machine.end >= last_needed),
        covers_from: None,
        has_before: earlier.is_some(),
        peaks: peaks(&during, &measured),
        apps: compared(&measured, earlier.as_ref()),
        during: Report {
            apps: Vec::new(),
            ..measured
        },
        before: earlier.map(|report| Report {
            apps: Vec::new(),
            ..report
        }),
    })
}

fn peaks(samples: &[Sample], measured: &Report) -> Peaks {
    let top = |kind: Kind| {
        samples
            .iter()
            .map(|s| mean_level(s, kind))
            .fold(0.0, f64::max)
    };
    let memory = measured.memory.used_peak;
    let known = |kind: Kind| {
        measured
            .resources
            .iter()
            .any(|r| r.kind == kind && r.average.is_some())
    };
    let gpu_share = known(Kind::Gpu).then(|| top(Kind::Gpu));
    Peaks {
        cpu_cores: top(Kind::Cpu),
        memory,
        compressed: measured.memory.compressed_peak,
        swap: measured.memory.swap_peak,
        gpu_share,
        disk_per_second: top(Kind::Disk),
        network_per_second: known(Kind::Network).then(|| top(Kind::Network)),
        watts: top(Kind::Energy),
        cpu_cores_left: (f64::from(measured.cores) - top(Kind::Cpu)).max(0.0),
        memory_left: (measured.memory.capacity - memory).max(0),
        gpu_share_left: gpu_share.map(|share| (1.0 - share).max(0.0)),
    }
}

fn compared(during: &Report, before: Option<&Report>) -> Vec<RecordedApp> {
    let mut earlier: BTreeMap<(&str, Option<&str>), &AppUse> = before
        .iter()
        .flat_map(|report| &report.apps)
        .map(|app| ((app.name.as_str(), app.context.as_deref()), app))
        .collect();
    let mut apps: Vec<RecordedApp> = during
        .apps
        .iter()
        .map(|app| {
            let was = earlier.remove(&(app.name.as_str(), app.context.as_deref()));
            change(app.clone(), was, before.is_some())
        })
        .collect();
    apps.extend(
        earlier
            .into_values()
            .map(|was| change(gone(was), Some(was), true)),
    );
    apps
}

fn change(used: AppUse, was: Option<&AppUse>, has_before: bool) -> RecordedApp {
    RecordedApp {
        cpu_cores_change: has_before.then(|| used.cpu_cores - was.map_or(0.0, |w| w.cpu_cores)),
        memory_change: has_before.then(|| used.memory - was.map_or(0, |w| w.memory)),
        gpu_share_change: has_before.then(|| used.gpu_share - was.map_or(0.0, |w| w.gpu_share)),
        used,
    }
}

fn gone(was: &AppUse) -> AppUse {
    AppUse {
        name: was.name.clone(),
        context: was.context.clone(),
        cpu_seconds: 0.0,
        cpu_cores: 0.0,
        cpu_share: 0.0,
        gpu_seconds: 0.0,
        gpu_share: 0.0,
        memory: 0,
        memory_peak: 0,
        disk_read: 0,
        disk_written: 0,
        network: was.network.map(|_| 0),
        energy_joules: was.energy_joules.map(|_| 0.0),
        idle: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::{Amounts, AppRow, MachineRow};

    const NOON: i64 = 1_766_404_800;

    fn minute(end: i64, cpu_seconds: i64) -> Sample {
        let used = Amounts {
            cpu_us: cpu_seconds * 1_000_000,
            ..Amounts::default()
        };
        Sample {
            machine: MachineRow {
                start: end - 60,
                end,
                awake_seconds: 60.0,
                used,
                ..MachineRow::default()
            },
            apps: vec![AppRow {
                end,
                app: "Model".into(),
                used,
                ..AppRow::default()
            }],
        }
    }

    #[test]
    fn a_recording_is_kept_only_once_its_last_minute_has_arrived() {
        let folder = tempfile::tempdir().unwrap();
        let history = History::at(folder.path());
        let recordings = Recordings::at(&folder.path().join("recordings.json"));
        for (end, cpu) in [(NOON - 60, 6), (NOON + 60, 60)] {
            history.add_minute(&minute(end, cpu)).unwrap();
        }
        recordings.start("run", NOON).unwrap();
        assert!(recordings.start("second", NOON).is_err());
        recordings.stop(NOON + 120).unwrap();
        let early = recordings.all(&history, NOON + 121).unwrap();
        assert!(!early[0].report.as_ref().unwrap().complete);

        history.add_minute(&minute(NOON + 120, 120)).unwrap();
        let done = recordings.all(&history, NOON + 200).unwrap();
        let report = done[0].report.as_ref().unwrap();
        assert!(report.complete);
        assert_eq!(report.peaks.cpu_cores, 2.0);
        assert!((report.apps[0].cpu_cores_change.unwrap() - 1.4).abs() < 1e-9);

        std::fs::remove_file(folder.path().join("minutes-2025-12-22.jsonl")).unwrap();
        let later = recordings.all(&history, NOON + 10 * 86400).unwrap();
        assert_eq!(later, done);
    }

    fn recording_of(samples: &[i64], start: i64, stop: i64) -> Recording {
        let folder = tempfile::tempdir().unwrap();
        let history = History::at(folder.path());
        for &end in samples {
            history.add_minute(&minute(end, 6)).unwrap();
        }
        let recordings = Recordings::at(&folder.path().join("recordings.json"));
        recordings.start("run", start).unwrap();
        recordings.stop(stop).unwrap();
        recordings
            .all(&history, NOON + 86400 / 4)
            .unwrap()
            .remove(0)
    }

    #[test]
    fn a_mac_that_slept_after_stop_still_finishes_the_recording() {
        let found = recording_of(&[NOON + 60, NOON + 3600], NOON, NOON + 100);
        assert!(found.report.unwrap().complete);
    }

    #[test]
    fn a_very_short_recording_waits_for_its_minute_and_is_not_its_own_before() {
        let early = recording_of(&[NOON + 20], NOON + 5, NOON + 25);
        assert!(!early.report.unwrap().complete);
        let done = recording_of(&[NOON + 20, NOON + 80], NOON + 5, NOON + 25)
            .report
            .unwrap();
        assert!(done.complete && !done.has_before);
    }

    #[test]
    fn a_recording_older_than_the_minutes_says_what_they_cover() {
        let found = recording_of(&[NOON + 600, NOON + 660], NOON, NOON + 660);
        assert_eq!(found.report.unwrap().covers_from, Some(NOON + 540));
    }
}
