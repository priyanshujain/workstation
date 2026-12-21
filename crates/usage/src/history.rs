use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime};

use crate::combine::combine;
use crate::interval::fold_small;
use crate::row::{AppRow, Row, Sample};

const HOUR: i64 = 3600;
const MINUTES_IN_HOUR: i64 = 60;
const MINUTES_KEPT: Duration = Duration::days(2);
const HOURS_KEPT: Duration = Duration::days(90);

#[derive(Debug, Clone)]
pub struct History {
    directory: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub at: i64,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Series {
    Minutes,
    Hours,
}

pub fn system_directory() -> PathBuf {
    if cfg!(target_os = "macos") {
        "/Library/Application Support/workstation/usage".into()
    } else {
        "/var/lib/workstation/usage".into()
    }
}

impl History {
    pub fn system() -> Self {
        Self::at(&system_directory())
    }

    pub fn at(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
        }
    }

    pub fn minutes(&self, from: i64, to: i64) -> Result<Vec<Sample>> {
        self.read(Series::Minutes, from, to)
    }

    pub fn hours(&self, from: i64, to: i64) -> Result<Vec<Sample>> {
        self.read(Series::Hours, from, to)
    }

    pub fn latest(&self) -> Result<Option<Sample>> {
        let Some((_, path)) = self.files(Series::Minutes)?.pop() else {
            return Ok(None);
        };
        Ok(samples(&path, i64::MIN)?.pop())
    }

    pub fn failure(&self) -> Option<Failure> {
        serde_json::from_slice(&std::fs::read(self.failure_path()).ok()?).ok()
    }

    pub fn record_failure(&self, message: &str) -> Result<()> {
        let failure = Failure {
            at: OffsetDateTime::now_utc().unix_timestamp(),
            message: message.to_string(),
        };
        std::fs::create_dir_all(&self.directory)?;
        Ok(std::fs::write(
            self.failure_path(),
            serde_json::to_vec(&failure)?,
        )?)
    }

    pub(crate) fn clear_failure(&self) -> Result<()> {
        match std::fs::remove_file(self.failure_path()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    pub(crate) fn state_path(&self) -> PathBuf {
        self.directory.join("last-sample.json.gz")
    }

    pub(crate) fn lock(&self) -> Result<Option<File>> {
        std::fs::create_dir_all(&self.directory)
            .with_context(|| format!("failed to create {}", self.directory.display()))?;
        let path = self.directory.join("collector.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .with_context(|| format!("failed to open {}", path.display()))?;
        // SAFETY: the descriptor belongs to `file`, which outlives the call.
        let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        Ok(locked.then_some(file))
    }

    pub(crate) fn add_minute(&self, sample: &Sample) -> Result<()> {
        self.append(Series::Minutes, sample.machine.end, &[sample])
    }

    pub(crate) fn combine_hours_before(&self, now: i64) -> Result<()> {
        let current_hour = now.div_euclid(HOUR);
        let oldest = now - MINUTES_KEPT.whole_seconds();
        let from = self
            .hours(oldest, now)?
            .iter()
            .map(|sample| sample.machine.end)
            .max()
            .unwrap_or(oldest);
        let minutes = self.minutes(from, now)?;
        let hour_of = |sample: &Sample| (sample.machine.end - 1).div_euclid(HOUR);
        let mut hours: Vec<i64> = minutes.iter().map(hour_of).collect();
        hours.sort_unstable();
        hours.dedup();
        for hour in hours {
            let end = (hour + 1) * HOUR;
            if hour >= current_hour {
                continue;
            }
            let combined: Vec<Sample> = [true, false]
                .into_iter()
                .filter_map(|idle| {
                    let chosen: Vec<Sample> = minutes
                        .iter()
                        .filter(|sample| hour_of(sample) == hour && sample.machine.idle == idle)
                        .cloned()
                        .collect();
                    combine(&chosen).map(|sample| spanning(sample, end - HOUR, end))
                })
                .collect();
            self.append(Series::Hours, end, &combined.iter().collect::<Vec<_>>())?;
        }
        Ok(())
    }

    pub(crate) fn delete_expired(&self, now: i64) -> Result<()> {
        let today = day(now)?;
        for (series, kept) in [(Series::Minutes, MINUTES_KEPT), (Series::Hours, HOURS_KEPT)] {
            for (date, path) in self.files(series)? {
                if date < today - kept {
                    std::fs::remove_file(&path)
                        .with_context(|| format!("failed to delete {}", path.display()))?;
                }
            }
        }
        Ok(())
    }

    fn failure_path(&self) -> PathBuf {
        self.directory.join("failure.json")
    }

    fn read(&self, series: Series, from: i64, to: i64) -> Result<Vec<Sample>> {
        let (first, last) = (day(from)?, day(to)?);
        let mut found = Vec::new();
        for (date, path) in self.files(series)? {
            if date >= first && date <= last {
                found.extend(
                    samples(&path, from)?
                        .into_iter()
                        .filter(|sample| sample.machine.end <= to),
                );
            }
        }
        Ok(found)
    }

    fn files(&self, series: Series) -> Result<Vec<(Date, PathBuf)>> {
        let entries = match std::fs::read_dir(&self.directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => {
                entries.with_context(|| format!("failed to read {}", self.directory.display()))?
            }
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && let Some(date) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| series.date(name))
            {
                files.push((date, entry.path()));
            }
        }
        files.sort();
        Ok(files)
    }

    fn append(&self, series: Series, at: i64, batch: &[&Sample]) -> Result<()> {
        let mut lines = Vec::new();
        for sample in batch {
            for app in &sample.apps {
                serde_json::to_writer(&mut lines, &Row::App(app.clone()))?;
                lines.push(b'\n');
            }
            serde_json::to_writer(&mut lines, &Row::Machine(Box::new(sample.machine.clone())))?;
            lines.push(b'\n');
        }
        let path = self.directory.join(series.file_name(day(at)?)?);
        append_lines(&path, lines).with_context(|| format!("failed to write {}", path.display()))
    }
}

impl Series {
    fn prefix(self) -> &'static str {
        match self {
            Self::Minutes => "minutes-",
            Self::Hours => "hours-",
        }
    }

    fn file_name(self, date: Date) -> Result<String> {
        let date = date.format(format_description!("[year]-[month]-[day]"))?;
        Ok(format!("{}{date}.jsonl", self.prefix()))
    }

    fn date(self, name: &str) -> Option<Date> {
        let date = name.strip_prefix(self.prefix())?.strip_suffix(".jsonl")?;
        Date::parse(date, format_description!("[year]-[month]-[day]")).ok()
    }
}

fn append_lines(path: &Path, mut lines: Vec<u8>) -> Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    if file.seek(SeekFrom::End(0))? > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        if last != *b"\n" {
            lines.insert(0, b'\n');
        }
    }
    Ok(file.write_all(&lines)?)
}

fn samples(path: &Path, after: i64) -> Result<Vec<Sample>> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut complete = Vec::new();
    let mut apps: Vec<AppRow> = Vec::new();
    for line in BufReader::new(file).split(b'\n') {
        let line = line?;
        if end_of(&line).is_some_and(|end| end <= after) {
            continue;
        }
        match serde_json::from_slice(&line) {
            Ok(Row::App(app)) => {
                if apps.last().is_some_and(|last| last.end != app.end) {
                    apps.clear();
                }
                apps.push(app);
            }
            Ok(Row::Machine(machine)) => {
                let apps = std::mem::take(&mut apps);
                if apps.iter().all(|app| app.end == machine.end) {
                    complete.push(Sample {
                        machine: *machine,
                        apps,
                    });
                }
            }
            Err(_) => apps.clear(),
        }
    }
    Ok(complete)
}

fn end_of(line: &[u8]) -> Option<i64> {
    let start = line.len().min(64);
    let text = std::str::from_utf8(&line[..start]).ok()?;
    let digits = text.split_once("\"end\":")?.1;
    let length = digits.find(|c: char| !c.is_ascii_digit())?;
    digits[..length].parse().ok()
}

fn spanning(mut sample: Sample, start: i64, end: i64) -> Sample {
    sample.machine.start = start;
    sample.machine.end = end;
    for app in &mut sample.apps {
        app.end = end;
    }
    sample.apps = fold_small(sample.apps, end, MINUTES_IN_HOUR);
    sample
}

fn day(at: i64) -> Result<Date> {
    Ok(OffsetDateTime::from_unix_timestamp(at)?.date())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::{Amounts, MachineRow};

    const NOON: i64 = 1_766_404_800;

    fn sample(end: i64, idle: bool, cpu_us: i64) -> Sample {
        Sample {
            machine: MachineRow {
                start: end - 60,
                end,
                awake_seconds: 60.0,
                idle,
                ..MachineRow::default()
            },
            apps: vec![AppRow {
                end,
                app: "Editor".into(),
                part: crate::row::Part::Small,
                used: Amounts {
                    cpu_us,
                    ..Amounts::default()
                },
                memory: 100,
                memory_peak: cpu_us,
                ..AppRow::default()
            }],
        }
    }

    fn history() -> (tempfile::TempDir, History) {
        let directory = tempfile::tempdir().unwrap();
        let history = History::at(directory.path());
        (directory, history)
    }

    #[test]
    fn an_interrupted_write_loses_only_its_own_sample() {
        let (directory, history) = history();
        history.add_minute(&sample(NOON, false, 1)).unwrap();
        let path = directory.path().join("minutes-2025-12-22.jsonl");
        let whole = std::fs::read_to_string(&path).unwrap();
        let app_line = whole.lines().next().unwrap();
        std::fs::write(&path, format!("{whole}{app_line}\n{{\"row\":\"mach")).unwrap();
        history.add_minute(&sample(NOON + 60, false, 2)).unwrap();

        let read = history.minutes(NOON - 1, NOON + 60).unwrap();
        assert_eq!(read, [sample(NOON, false, 1), sample(NOON + 60, false, 2)]);
    }

    #[test]
    fn a_finished_hour_is_combined_once_with_idle_time_apart() {
        let (_directory, history) = history();
        for (minute, idle) in [(1, false), (2, false), (3, true)] {
            let end = NOON + minute * 60;
            history.add_minute(&sample(end, idle, minute)).unwrap();
        }
        history.combine_hours_before(NOON + 200).unwrap();
        assert!(history.hours(NOON, NOON + HOUR).unwrap().is_empty());

        history.combine_hours_before(NOON + HOUR).unwrap();
        history.combine_hours_before(NOON + HOUR + 60).unwrap();
        let hours = history.hours(NOON, NOON + HOUR).unwrap();
        let summary: Vec<_> = hours
            .iter()
            .map(|hour| {
                let app = &hour.apps[0];
                (
                    hour.machine.idle,
                    app.used.cpu_us,
                    app.memory,
                    app.memory_peak,
                )
            })
            .collect();
        assert_eq!(summary, [(true, 3, 100, 3), (false, 3, 100, 2)]);
        assert!(hours.iter().all(|hour| hour.apps.len() == 1));
        assert_eq!(hours[1].machine.awake_seconds, 120.0);
    }

    #[test]
    fn retention_deletes_only_old_files_the_collector_named() {
        let (directory, history) = history();
        let names = [
            ("minutes-2025-12-19.jsonl", false),
            ("minutes-2025-12-20.jsonl", true),
            ("hours-2025-09-22.jsonl", false),
            ("hours-2025-09-23.jsonl", true),
            ("minutes-2025-12-19.jsonl.backup", true),
            ("minutes-old.jsonl", true),
            ("notes.txt", true),
        ];
        for (name, _) in names {
            std::fs::write(directory.path().join(name), "").unwrap();
        }
        history.delete_expired(NOON).unwrap();
        for (name, kept) in names {
            assert_eq!(directory.path().join(name).exists(), kept, "{name}");
        }
    }
}
