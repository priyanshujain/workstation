use std::path::PathBuf;
use std::time::SystemTime;

use crate::config::Task;
use crate::status::Status;

const RETRY_SECS: u64 = 600;
const LONGEST_RESTART_SECS: u64 = 60;
const SETTLE_SECS: u64 = 2;

pub fn due(task: &Task, status: &Status, failures: u32, now: u64) -> bool {
    let Some(started) = status.started else {
        return true;
    };
    let since_start = now.checked_sub(started).unwrap_or(u64::MAX);
    let since_end = now
        .checked_sub(status.finished.unwrap_or(started))
        .unwrap_or(u64::MAX);
    if task.keep_running {
        return since_end >= restart_delay(failures);
    }
    let Some(interval) = task.interval else {
        return false;
    };
    since_start >= interval || (status.failed() && since_end >= RETRY_SECS.min(interval))
}

fn restart_delay(failures: u32) -> u64 {
    1u64.checked_shl(failures)
        .unwrap_or(LONGEST_RESTART_SECS)
        .min(LONGEST_RESTART_SECS)
}

pub struct Watch {
    paths: Vec<PathBuf>,
    seen: Vec<Option<SystemTime>>,
    changed_at: Option<u64>,
}

impl Watch {
    pub fn new(paths: &[PathBuf]) -> Self {
        Self {
            seen: modified(paths),
            paths: paths.to_vec(),
            changed_at: (!paths.is_empty()).then_some(0),
        }
    }

    pub fn fired(&mut self, now: u64) -> bool {
        let seen = modified(&self.paths);
        if seen != self.seen {
            self.seen = seen;
            self.changed_at = Some(now);
        }
        if self
            .changed_at
            .is_some_and(|at| now.saturating_sub(at) >= SETTLE_SECS)
        {
            self.changed_at = None;
            return true;
        }
        false
    }
}

fn modified(paths: &[PathBuf]) -> Vec<Option<SystemTime>> {
    paths
        .iter()
        .map(|path| path.metadata().and_then(|meta| meta.modified()).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(interval: Option<u64>, keep_running: bool) -> Task {
        Task {
            title: "t".into(),
            description: None,
            command: vec!["true".into()],
            environment: Default::default(),
            interval,
            watch: Vec::new(),
            keep_running,
        }
    }

    fn ran(started: u64, finished: u64, success: bool) -> Status {
        Status {
            started: Some(started),
            finished: Some(finished),
            success: Some(success),
            ..Status::default()
        }
    }

    #[test]
    fn a_daily_task_missed_during_sleep_runs_on_wake_and_a_failure_retries_sooner() {
        let daily = task(Some(86_400), false);

        assert!(due(&daily, &Status::default(), 0, 1_000));
        assert!(!due(&daily, &ran(1_000, 1_100, true), 0, 80_000));
        assert!(due(&daily, &ran(1_000, 1_100, true), 0, 200_000));
        assert!(!due(&daily, &ran(1_000, 1_100, false), 1, 1_500));
        assert!(due(&daily, &ran(1_000, 1_100, false), 1, 1_700));
    }

    #[test]
    fn a_clock_set_back_does_not_freeze_the_schedule() {
        assert!(due(
            &task(Some(60), false),
            &ran(9_000, 9_001, true),
            0,
            1_000
        ));
    }

    #[test]
    fn a_service_that_keeps_crashing_backs_off_but_never_gives_up() {
        let service = task(None, true);

        assert!(due(&service, &ran(100, 100, false), 0, 101));
        assert!(!due(&service, &ran(100, 100, false), 4, 110));
        assert!(due(&service, &ran(100, 100, false), 4, 116));
        assert!(due(&service, &ran(100, 100, false), 500, 160));
    }

    #[test]
    fn a_burst_of_changes_fires_once_after_it_settles() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("displays.plist");
        let mut watch = Watch::new(std::slice::from_ref(&file));
        assert!(watch.fired(10));
        assert!(!watch.fired(20));

        std::fs::write(&file, "a").unwrap();
        assert!(!watch.fired(30));
        std::fs::remove_file(&file).unwrap();
        assert!(!watch.fired(31));
        assert!(!watch.fired(32));
        assert!(watch.fired(33));
        assert!(!watch.fired(60));
    }
}
