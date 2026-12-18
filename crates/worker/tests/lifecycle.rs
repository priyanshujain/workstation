use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::json;
use worker::{Phase, Places, Stop, entries, request, run};

struct Machine {
    dir: tempfile::TempDir,
    places: Places,
}

impl Machine {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let places = Places {
            config: dir.path().join("tasks.json"),
            state: dir.path().join("state"),
            logs: dir.path().join("logs"),
        };
        Self { dir, places }
    }

    fn declare(&self, tasks: serde_json::Value) {
        let next = self.dir.path().join("next.json");
        std::fs::write(&next, json!({ "tasks": tasks }).to_string()).unwrap();
        std::fs::rename(next, &self.places.config).unwrap();
    }

    fn file(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }

    fn while_running(&self, check: impl FnOnce()) {
        let stop = Stop::default();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| run(&self.places, &stop).unwrap());
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(check));
            stop.stop();
            worker.join().unwrap();
            if let Err(panic) = outcome {
                std::panic::resume_unwind(panic);
            }
        });
    }

    fn phase(&self, name: &str) -> Phase {
        entries(&self.places)
            .unwrap()
            .into_iter()
            .find(|entry| entry.name == name)
            .unwrap()
            .phase
    }
}

fn shell(script: &str) -> serde_json::Value {
    json!(["/bin/sh", "-c", script])
}

fn lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

fn eventually(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !condition() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn running(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn a_failing_task_reports_its_error_while_the_others_keep_working() {
    let machine = Machine::new();
    let count = machine.file("count");
    machine.declare(json!({
        "backup": { "title": "Backup", "interval": 86400,
            "command": shell("echo connecting; echo 'bucket unreachable' >&2; exit 3") },
        "disk": { "title": "Disk", "interval": 86400,
            "command": shell(&format!("echo ran >> {}", count.display())) },
    }));

    machine.while_running(|| {
        eventually("both ran", || {
            matches!(machine.phase("disk"), Phase::Succeeded { .. })
                && matches!(machine.phase("backup"), Phase::Failed { .. })
        });
        let Phase::Failed { message, .. } = machine.phase("backup") else {
            unreachable!()
        };
        assert_eq!(message, "bucket unreachable");

        request(&machine.places, "disk").unwrap();
        eventually("run now", || lines(&count).len() == 2);
    });

    machine.while_running(|| std::thread::sleep(Duration::from_secs(2)));
    assert_eq!(lines(&count).len(), 2, "a restart reran a task not yet due");
}

#[test]
fn a_service_is_restarted_when_it_dies_and_taken_down_with_its_children() {
    let machine = Machine::new();
    let pids = machine.file("pids");
    let helper = machine.file("helper");
    machine.declare(json!({
        "clipboard": { "title": "Clipboard", "keepRunning": true,
            "command": shell(&format!(
                "echo $$ >> {}; sleep 600 & echo $! > {}; wait", pids.display(), helper.display())) },
    }));

    machine.while_running(|| {
        eventually("started", || lines(&helper).len() == 1);
        let first = lines(&pids)[0].clone();
        Command::new("kill").args(["-9", &first]).status().unwrap();
        eventually("restarted", || lines(&pids).len() == 2);
        eventually("shown as running", || {
            matches!(machine.phase("clipboard"), Phase::Running { .. })
        });
        eventually("second helper started", || {
            lines(&helper).first().is_some_and(|pid| running(pid))
        });
    });

    let second = lines(&pids).last().unwrap().clone();
    let last_helper = lines(&helper)[0].clone();
    eventually("service gone", || !running(&second));
    eventually("its child gone", || !running(&last_helper));
}

#[test]
fn a_new_declaration_restarts_only_what_changed() {
    let machine = Machine::new();
    let (kept, changed) = (machine.file("kept"), machine.file("changed"));
    let service = |path: &Path, version: &str| {
        json!({ "title": "t", "keepRunning": true,
            "command": shell(&format!("echo {version} >> {}; exec sleep 600", path.display())) })
    };
    machine.declare(json!({ "kept": service(&kept, "one"), "changed": service(&changed, "one") }));

    machine.while_running(|| {
        eventually("both up", || {
            lines(&kept).len() == 1 && lines(&changed).len() == 1
        });
        machine
            .declare(json!({ "kept": service(&kept, "one"), "changed": service(&changed, "two") }));
        eventually("changed restarted", || lines(&changed) == ["one", "two"]);
        let halted = worker::history(&machine.places, "changed");
        assert_eq!(halted.len(), 1);
        assert!(
            halted[0].success,
            "a run Workstation stopped is not a failure"
        );
        assert_eq!(lines(&kept), ["one"]);

        machine.declare(json!({ "kept": service(&kept, "one") }));
        eventually("removed task leaves nothing", || {
            !machine.file("state/changed.json").exists()
                && !machine.file("logs/changed.log").exists()
                && !machine.file("state/changed.history.jsonl").exists()
        });
    });
}
