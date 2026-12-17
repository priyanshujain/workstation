use std::path::{Path, PathBuf};

use backup::{Backup, Outcome};
use serde_json::json;

fn rclone() -> Option<PathBuf> {
    let found = std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join("rclone"))
        .find(|path| path.is_file());
    assert!(
        found.is_some() || std::env::var_os("CI").is_none(),
        "CI must have rclone"
    );
    found
}

struct Machine {
    dir: tempfile::TempDir,
    backup: Backup,
}

fn machine(rclone: &Path, bucket: &Path, receive_only: bool) -> Machine {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("backup.json");
    let declared = json!({
        "rclone": rclone,
        "destination": bucket,
        "sets": { "fonts": {
            "path": dir.path().join("Fonts"),
            "filters": ["+ Gotham*", "- *"],
            "receiveOnly": receive_only,
        } },
    });
    std::fs::write(&config, declared.to_string()).unwrap();
    let backup = Backup::load_from(&config, dir.path().join("state/restored.json")).unwrap();
    Machine { dir, backup }
}

impl Machine {
    fn font(&self, name: &str) -> PathBuf {
        self.dir.path().join("Fonts").join(name)
    }

    fn write(&self, name: &str, content: &str) {
        std::fs::create_dir_all(self.dir.path().join("Fonts")).unwrap();
        std::fs::write(self.font(name), content).unwrap();
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.font(name)).ok()
    }

    fn run(&self) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        self.backup
            .run(|_, outcome| outcomes.push(outcome.as_ref().unwrap().clone()))
            .unwrap();
        outcomes
    }
}

#[test]
fn a_damaged_file_can_be_recovered_and_a_new_machine_starts_from_the_backup() {
    let Some(rclone) = rclone() else { return };
    let bucket = tempfile::tempdir().unwrap();
    let mac = machine(&rclone, bucket.path(), false);

    mac.write("Gotham.ttf", "good");
    mac.write("Licensed.ttf", "not declared");
    assert_eq!(mac.run(), [Outcome::BackedUp]);
    assert!(!bucket.path().join("fonts/Licensed.ttf").exists());
    assert!(mac.backup.versions().unwrap().is_empty());

    mac.write("Gotham.ttf", "damaged!");
    mac.run();
    let versions = mac.backup.versions().unwrap();
    assert_eq!(versions.len(), 1);
    mac.backup.restore("fonts", Some(&versions[0])).unwrap();
    assert_eq!(mac.read("Gotham.ttf").as_deref(), Some("good"));

    let replacement = machine(&rclone, bucket.path(), false);
    replacement.write("Gotham.ttf", "fresh default");
    std::fs::remove_file(replacement.font("Gotham.ttf")).unwrap();
    replacement.run();
    assert_eq!(replacement.read("Gotham.ttf").as_deref(), Some("damaged!"));
}

#[test]
fn deleting_a_file_locally_neither_removes_the_backup_nor_brings_the_file_back() {
    let Some(rclone) = rclone() else { return };
    let bucket = tempfile::tempdir().unwrap();
    let mac = machine(&rclone, bucket.path(), false);
    mac.write("Gotham.ttf", "good");
    mac.run();

    std::fs::remove_file(mac.font("Gotham.ttf")).unwrap();
    mac.run();

    assert!(bucket.path().join("fonts/Gotham.ttf").exists());
    assert_eq!(mac.read("Gotham.ttf"), None);
}

#[test]
fn a_receiving_machine_follows_the_backup_and_never_writes_to_it() {
    let Some(rclone) = rclone() else { return };
    let bucket = tempfile::tempdir().unwrap();
    let mac = machine(&rclone, bucket.path(), false);
    let linux = machine(&rclone, bucket.path(), true);
    mac.write("Gotham.ttf", "one");
    mac.run();
    linux.write("GothamLocal.ttf", "only here");
    assert_eq!(linux.run(), [Outcome::Received]);
    assert_eq!(linux.read("Gotham.ttf").as_deref(), Some("one"));
    assert!(!bucket.path().join("fonts/GothamLocal.ttf").exists());

    mac.write("GothamBold.ttf", "new");
    mac.run();
    linux.run();
    assert_eq!(linux.read("GothamBold.ttf").as_deref(), Some("new"));
}

#[test]
fn an_unreachable_destination_is_an_error_and_is_not_taken_for_an_empty_backup() {
    let Some(rclone) = rclone() else { return };
    let mac = machine(&rclone, Path::new("missing-remote:bucket"), false);
    mac.write("Gotham.ttf", "good");

    assert!(mac.backup.run(|_, _| {}).is_err());
    assert!(!mac.dir.path().join("state/restored.json").exists());
}
