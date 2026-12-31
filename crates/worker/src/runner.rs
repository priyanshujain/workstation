use std::collections::BTreeMap;
use std::fs::File;
use std::process::{Child, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::Places;
use crate::child;
use crate::config::{Config, Task};
use crate::history::{self, Run};
use crate::remote_docker;
use crate::schedule::{self, Watch};
use crate::status::{Status, awake_seconds};

const TICK: Duration = Duration::from_secs(1);
const STABLE_SECS: u64 = 60;
const CHECK_EVERY: Duration = Duration::from_secs(5);
const HUNG_AFTER_CHECKS: u32 = 5;

static SIGNALLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) || SIGNALLED.load(Ordering::Relaxed)
    }
}

extern "C" fn on_signal(_: libc::c_int) {
    SIGNALLED.store(true, Ordering::Relaxed);
}

pub fn run_until_signalled(places: &Places, stop: &Stop) -> Result<()> {
    let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }
    run(places, stop)
}

pub fn run(places: &Places, stop: &Stop) -> Result<()> {
    std::fs::create_dir_all(&places.state)
        .with_context(|| format!("failed to create {}", places.state.display()))?;
    let lock = File::create(places.state.join("lock"))?;
    while lock.try_lock().is_err() {
        if stop.requested() {
            return Ok(());
        }
        std::thread::sleep(TICK);
    }
    let mut worker = Worker {
        places,
        declared: None,
        slots: BTreeMap::new(),
    };
    while !stop.requested() {
        worker.reload();
        worker.tick(now());
        std::thread::sleep(TICK);
    }
    worker.stop_all();
    Ok(())
}

struct Worker<'a> {
    places: &'a Places,
    declared: Option<String>,
    slots: BTreeMap<String, Slot>,
}

struct Slot {
    task: Task,
    status: Status,
    watch: Watch,
    child: Option<Child>,
    failures: u32,
    checked: Instant,
    missed_checks: u32,
}

impl Worker<'_> {
    fn reload(&mut self) {
        let Ok(raw) = std::fs::read_to_string(&self.places.config) else {
            return;
        };
        if self.declared.as_ref() == Some(&raw) {
            return;
        }
        match Config::parse(&raw) {
            Ok(config) => self.adopt(config),
            Err(error) => tracing::error!("{}: {error:#}", self.places.config.display()),
        }
        self.declared = Some(raw);
    }

    fn adopt(&mut self, config: Config) {
        let retired: Vec<String> = self
            .slots
            .iter()
            .filter(|(name, slot)| config.tasks.get(*name) != Some(&slot.task))
            .map(|(name, _)| name.clone())
            .collect();
        for name in retired {
            if let Some(mut slot) = self.slots.remove(&name) {
                slot.halt(self.places, &name);
            }
            if !config.tasks.contains_key(&name) {
                let _ = std::fs::remove_file(self.places.status(&name));
                let _ = std::fs::remove_file(self.places.log(&name));
                let _ = std::fs::remove_file(self.places.history(&name));
            }
        }
        for (name, task) in config.tasks {
            if self.slots.contains_key(&name) {
                continue;
            }
            let mut status = Status::load(&self.places.status(&name));
            child::stop_orphan(&status);
            if status.pid.take().is_some() {
                status.finished = Some(now());
                status.success = Some(false);
                status.message = Some("Workstation stopped while this ran".into());
                record(self.places, &name, &status);
            }
            if task.keep_running {
                status = Status::default();
            }
            self.slots.insert(
                name,
                Slot {
                    watch: Watch::new(&task.watch),
                    task,
                    status,
                    child: None,
                    failures: 0,
                    checked: Instant::now(),
                    missed_checks: 0,
                },
            );
        }
    }

    fn tick(&mut self, now: u64) {
        for (name, slot) in &mut self.slots {
            slot.collect(self.places, name, now);
            let asked = std::fs::remove_file(self.places.request(name)).is_ok();
            if asked && slot.task.keep_running {
                slot.halt(self.places, name);
            }
            if name == remote_docker::TASK && slot.is_hung() {
                slot.end(
                    self.places,
                    name,
                    false,
                    "It did not respond, so Workstation restarted it",
                );
            }
            if slot.child.is_some() {
                continue;
            }
            let changed = slot.watch.fired(now);
            if asked || changed || schedule::due(&slot.task, &slot.status, slot.failures, now) {
                slot.start(self.places, name, now);
            }
        }
    }

    fn stop_all(&mut self) {
        for (name, slot) in &mut self.slots {
            slot.halt(self.places, name);
        }
    }
}

impl Slot {
    fn is_hung(&mut self) -> bool {
        if self.child.is_none() || self.checked.elapsed() < CHECK_EVERY {
            return false;
        }
        self.missed_checks = if remote_docker::responds() {
            0
        } else {
            self.missed_checks + 1
        };
        self.checked = Instant::now();
        self.missed_checks >= HUNG_AFTER_CHECKS
    }

    fn start(&mut self, places: &Places, name: &str, now: u64) {
        self.status = Status {
            started: Some(now),
            program: Some(self.task.command[0].clone()),
            started_awake: awake_seconds(),
            ..Status::default()
        };
        self.checked = Instant::now();
        self.missed_checks = 0;
        match child::spawn(&self.task, &places.log(name)) {
            Ok(child) => {
                self.status.pid = Some(child.id());
                self.child = Some(child);
            }
            Err(error) => {
                self.failures = self.failures.saturating_add(1);
                self.status.finished = Some(now);
                self.status.success = Some(false);
                self.status.message = Some(format!("{error:#}"));
                record(places, name, &self.status);
            }
        }
        self.save(places, name);
    }

    fn collect(&mut self, places: &Places, name: &str, now: u64) {
        let Some(child) = &mut self.child else {
            return;
        };
        let Ok(Some(exit)) = child.try_wait() else {
            return;
        };
        self.child = None;
        self.finish(exit, places, name, now);
    }

    fn finish(&mut self, exit: ExitStatus, places: &Places, name: &str, now: u64) {
        let success = exit.success() && !self.task.keep_running;
        let ran_for = now.saturating_sub(self.status.started.unwrap_or(now));
        self.failures = if success || ran_for >= STABLE_SECS {
            0
        } else {
            self.failures.saturating_add(1)
        };
        self.status.pid = None;
        self.status.finished = Some(now);
        self.status.success = Some(success);
        self.status.message = (!success)
            .then(|| child::last_line(&places.log(name)).unwrap_or_else(|| exit.to_string()));
        record(places, name, &self.status);
        self.save(places, name);
    }

    fn halt(&mut self, places: &Places, name: &str) {
        self.end(places, name, true, "Stopped by Workstation");
    }

    fn end(&mut self, places: &Places, name: &str, success: bool, message: &str) {
        self.collect(places, name, now());
        if let Some(mut running) = self.child.take() {
            child::stop(&mut running);
            self.status.finished = Some(now());
            self.status.success = Some(success);
            self.status.message = Some(message.into());
            record(places, name, &self.status);
            self.status = Status::default();
            self.save(places, name);
        }
    }

    fn save(&self, places: &Places, name: &str) {
        if let Err(error) = self.status.save(&places.status(name)) {
            tracing::error!("{error:#}");
        }
    }
}

fn record(places: &Places, name: &str, status: &Status) {
    let (Some(started), Some(finished), Some(success)) =
        (status.started, status.finished, status.success)
    else {
        return;
    };
    let run = Run {
        started,
        finished,
        success,
        message: status.message.clone(),
    };
    if let Err(error) = history::record(&places.history(name), run) {
        tracing::error!("{error:#}");
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
