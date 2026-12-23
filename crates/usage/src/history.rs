use std::fs::{File, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime};

use crate::combine::combine;
use crate::interval::fold_small;
use crate::row::{AppRow, Row, Sample};
use crate::snapshot::Snapshot;

const OWNER_ONLY: u32 = 0o600;
const LONGEST_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(100);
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

#[derive(Serialize, Deserialize)]
struct Collection {
    boot: String,
    awake_ns: u64,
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

fn collector_declared_at() -> Option<i64> {
    let (folder, unit) = if cfg!(target_os = "macos") {
        ("/Library/LaunchDaemons", "workstation-usage.plist")
    } else {
        ("/etc/systemd/system", "usage-collector.timer")
    };
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().ends_with(unit))
        .and_then(|entry| {
            std::fs::symlink_metadata(entry.path())
                .ok()?
                .modified()
                .ok()
        })
        .map(|time| OffsetDateTime::from(time).unix_timestamp())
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

    pub(crate) fn record_collection(&self, snapshot: &Snapshot) -> Result<()> {
        let collection = Collection {
            boot: snapshot.boot.clone(),
            awake_ns: snapshot.awake_ns,
        };
        Ok(std::fs::write(
            self.collection_path(),
            serde_json::to_vec(&collection)?,
        )?)
    }

    fn awake_since_collection(&self) -> Result<std::time::Duration> {
        let (boot, awake_ns) = crate::boot_and_awake_ns()?;
        let last: Option<Collection> = std::fs::read(self.collection_path())
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok());
        let collected_ns = last
            .filter(|last| last.boot == boot)
            .map(|last| last.awake_ns);
        Ok(std::time::Duration::from_nanos(
            awake_ns.saturating_sub(collected_ns.unwrap_or(0)),
        ))
    }

    pub fn stopped_for(&self, limit: std::time::Duration) -> Result<bool> {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let long_ago = |at: i64| now - at > limit.as_secs() as i64;
        let Some(declared) = collector_declared_at() else {
            return Ok(false);
        };
        Ok(long_ago(declared)
            && self.awake_since_collection()? > limit
            && self
                .latest()?
                .is_none_or(|sample| long_ago(sample.machine.end)))
    }

    fn collection_path(&self) -> PathBuf {
        self.directory.join("collected.json")
    }

    pub(crate) fn state_path(&self) -> PathBuf {
        self.directory.join("last-sample.bin")
    }

    pub(crate) fn lock(&self) -> Result<File> {
        std::fs::create_dir_all(&self.directory)
            .with_context(|| format!("failed to create {}", self.directory.display()))?;
        let path = self.directory.join("collector.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(OWNER_ONLY)
            .open(&path)
            .with_context(|| format!("failed to open {}", path.display()))?;
        file.set_permissions(Permissions::from_mode(OWNER_ONLY))?;
        let started = Instant::now();
        // SAFETY: the descriptor belongs to `file`, which outlives the call.
        while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            ensure!(
                started.elapsed() < LONGEST_LOCK_WAIT,
                "another process holds {}, so nothing was stored",
                path.display()
            );
            std::thread::sleep(LOCK_RETRY);
        }
        Ok(file)
    }

    pub(crate) fn add_minute(&self, sample: &Sample) -> Result<()> {
        let path = self
            .directory
            .join(Series::Minutes.file_name(day(sample.machine.end)?)?);
        append_lines(&path, lines(std::slice::from_ref(sample))?)
            .with_context(|| format!("failed to write {}", path.display()))
    }

    pub(crate) fn combine_hours_before(&self, now: i64) -> Result<()> {
        let current_hour = now.div_euclid(HOUR);
        let from = self.newest_hour(now)?.unwrap_or(0);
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
            self.add_hour(end, &combined)?;
        }
        Ok(())
    }

    fn newest_hour(&self, now: i64) -> Result<Option<i64>> {
        for (_, path) in self.files(Series::Hours)?.iter().rev() {
            let newest = samples(path, 0)?
                .iter()
                .map(|sample| sample.machine.end)
                .filter(|end| *end <= now)
                .max();
            if newest.is_some() {
                return Ok(newest);
            }
        }
        Ok(None)
    }

    fn add_hour(&self, end: i64, by_idle_state: &[Sample]) -> Result<()> {
        let path = self.directory.join(Series::Hours.file_name(day(end)?)?);
        replace_with_added(&path, &lines(by_idle_state)?)
            .with_context(|| format!("failed to write {}", path.display()))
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

fn lines(batch: &[Sample]) -> Result<Vec<u8>> {
    let mut lines = Vec::new();
    for sample in batch {
        for app in &sample.apps {
            serde_json::to_writer(&mut lines, &Row::App(app.clone()))?;
            lines.push(b'\n');
        }
        serde_json::to_writer(&mut lines, &Row::Machine(Box::new(sample.machine.clone())))?;
        lines.push(b'\n');
    }
    Ok(lines)
}

fn replace_with_added(path: &Path, lines: &[u8]) -> Result<()> {
    let mut contents = match std::fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        contents => contents?,
    };
    if contents.last().is_some_and(|last| *last != b'\n') {
        contents.push(b'\n');
    }
    contents.extend_from_slice(lines);
    let partial = path.with_extension("partial");
    let mut file = File::create(&partial)?;
    file.write_all(&contents)?;
    file.sync_all()?;
    Ok(std::fs::rename(&partial, path)?)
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
    fn minutes_from_before_a_long_break_reach_the_hours_before_deletion() {
        let (_directory, history) = history();
        history.add_minute(&sample(NOON - HOUR, false, 1)).unwrap();
        history.combine_hours_before(NOON).unwrap();
        history.add_minute(&sample(NOON, false, 7)).unwrap();

        let back = NOON + 10 * 24 * HOUR;
        history.combine_hours_before(back).unwrap();
        history.delete_expired(back).unwrap();
        assert!(history.minutes(0, back).unwrap().is_empty());
        let cpu: Vec<i64> = history
            .hours(0, back)
            .unwrap()
            .iter()
            .map(|hour| hour.apps[0].used.cpu_us)
            .collect();
        assert_eq!(cpu, [1, 7]);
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
