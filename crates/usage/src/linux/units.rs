use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::{number, read};
use crate::snapshot::{Counters, Group, Snapshot};

const ROOT: &str = "/sys/fs/cgroup";
const CONTAINERS: &str = "/var/lib/docker/containers";
const ENDED_JOBS: u64 = 0;
const SHARED_SLICES: [&str; 6] = [
    "system.slice",
    "user.slice",
    "app.slice",
    "session.slice",
    "background.slice",
    "machine.slice",
];

#[derive(Default)]
pub struct Units {
    pub groups: BTreeMap<u64, Group>,
    pub members: BTreeMap<u32, Membership>,
    pub without_disk: BTreeSet<u64>,
    pub enclosing_cpu_ns: BTreeMap<u64, u64>,
    pub root_cpu_ns: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct Membership {
    pub unit: u64,
    pub cgroup: u64,
}

pub fn units(known: Option<&Snapshot>) -> Result<Units> {
    let mut found = Units::default();
    let root = Path::new(ROOT);
    let id = inode(root).context("this machine has no unified cgroup hierarchy")?;
    found.root_cpu_ns = cpu_ns(root)?;
    let mut in_units = 0;
    for child in children(root) {
        in_units += found.visit(&child, known);
    }
    found.groups.insert(
        id,
        Group {
            owner: Some("Linux kernel".into()),
            counters: Counters {
                cpu_ns: found.root_cpu_ns.saturating_sub(in_units),
                ..Counters::default()
            },
            ..Group::default()
        },
    );
    Ok(found)
}

impl Units {
    fn visit(&mut self, path: &Path, known: Option<&Snapshot>) -> u64 {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (Some(id), Ok(cpu_ns)) = (inode(path), cpu_ns(path)) else {
            return 0;
        };
        if name.ends_with(".slice") || name.starts_with("user@") {
            self.enclose(path, id, cpu_ns, &name, known);
        } else {
            self.unit(path, id, cpu_ns, &name, known);
        }
        cpu_ns
    }

    fn enclose(&mut self, path: &Path, id: u64, cpu_ns: u64, name: &str, known: Option<&Snapshot>) {
        let grown = |id: u64, now: u64| match known {
            Some(earlier) => now.saturating_sub(cpu_before(earlier, id)),
            None => 0,
        };
        let mut grown_inside = 0;
        for child in children(path) {
            let now = self.visit(&child, known);
            grown_inside += inode(&child).map_or(0, |id| grown(id, now));
        }
        let ended_ns = grown(id, cpu_ns).saturating_sub(grown_inside);
        self.enclosing_cpu_ns.insert(id, cpu_ns);

        let own_name = !SHARED_SLICES.contains(&name)
            && !name.starts_with("user-")
            && !name.starts_with("user@");
        let (group, owner) = if own_name {
            (id, plain_name(name))
        } else {
            (ENDED_JOBS, "Ended jobs".to_string())
        };
        let before = known
            .and_then(|earlier| earlier.groups.get(&group))
            .map_or(0, |group| group.counters.cpu_ns);
        self.groups
            .entry(group)
            .or_insert_with(|| Group {
                owner: Some(owner),
                counters: Counters {
                    cpu_ns: before,
                    ..Counters::default()
                },
                ..Group::default()
            })
            .counters
            .cpu_ns += ended_ns;
    }

    fn unit(&mut self, path: &Path, id: u64, cpu_ns: u64, name: &str, known: Option<&Snapshot>) {
        let mut group = Group {
            owner: owner(name, id, known),
            counters: Counters {
                cpu_ns,
                ..Counters::default()
            },
            ..Group::default()
        };
        match std::fs::read_to_string(path.join("io.stat")) {
            Ok(statistics) => {
                (group.counters.disk_read, group.counters.disk_written) = moved(&statistics);
            }
            Err(_) => {
                self.without_disk.insert(id);
            }
        }
        self.groups.insert(id, group);
        self.join(path, id);
    }

    fn join(&mut self, path: &Path, unit: u64) {
        let Some(cgroup) = inode(path) else {
            return;
        };
        let listed = std::fs::read_to_string(path.join("cgroup.procs")).unwrap_or_default();
        for pid in listed.lines().filter_map(|line| line.parse().ok()) {
            self.members.insert(pid, Membership { unit, cgroup });
        }
        for child in children(path) {
            self.join(&child, unit);
        }
    }
}

fn cpu_before(earlier: &Snapshot, id: u64) -> u64 {
    let unit = || Some(earlier.groups.get(&id)?.counters.cpu_ns);
    earlier
        .enclosing_cpu_ns
        .get(&id)
        .copied()
        .or_else(unit)
        .unwrap_or(0)
}

fn owner(name: &str, id: u64, known: Option<&Snapshot>) -> Option<String> {
    let known = known
        .and_then(|earlier| earlier.groups.get(&id))
        .and_then(|group| group.owner.clone());
    if known.is_some() {
        return known;
    }
    if let Some(container) = name
        .strip_prefix("docker-")
        .and_then(|name| name.strip_suffix(".scope"))
    {
        return Some(container_name(container).unwrap_or_else(|| "Container".into()));
    }
    if name.starts_with("session-") {
        return Some("Login sessions".into());
    }
    if name.starts_with("dbus-:") {
        return None;
    }
    Some(launched_app(name).unwrap_or_else(|| plain_name(name)))
}

fn launched_app(name: &str) -> Option<String> {
    let launched = name.strip_prefix("app-")?.strip_suffix(".scope")?;
    let (launched, _) = launched.rsplit_once('-')?;
    let parts: Vec<&str> = launched.split('-').collect();
    let app = match parts[..] {
        [_launcher, app] => app,
        _ => parts.first()?,
    };
    Some(app.replace("\\x2d", "-"))
}

fn container_name(id: &str) -> Option<String> {
    let path = PathBuf::from(CONTAINERS).join(id).join("config.v2.json");
    let settings: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let name = settings.get("Name")?.as_str()?.trim_start_matches('/');
    Some(format!("Container {name}"))
}

fn plain_name(unit: &str) -> String {
    let name = unit.rsplit_once('.').map_or(unit, |(name, _)| name);
    let name = name.split_once('@').map_or(name, |(name, _)| name);
    name.replace("\\x2d", "-")
}

fn children(path: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn inode(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|found| found.ino())
}

fn cpu_ns(path: &Path) -> Result<u64> {
    let statistics = read(&path.join("cpu.stat"))?;
    statistics
        .lines()
        .find_map(|line| line.strip_prefix("usage_usec "))
        .and_then(number)
        .map(|usec| usec * 1000)
        .context("cpu.stat has no usage_usec")
}

fn moved(statistics: &str) -> (u64, u64) {
    let sum = |key: &str| {
        statistics
            .split_whitespace()
            .filter_map(|field| field.strip_prefix(key).and_then(number))
            .sum()
    };
    (sum("rbytes="), sum("wbytes="))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_names_become_app_names() {
        let name = |unit: &str| owner(unit, 1, None);
        assert_eq!(name("nix-daemon.service").as_deref(), Some("nix-daemon"));
        assert_eq!(name("getty@tty1.service").as_deref(), Some("getty"));
        let app = |scope: &str| name(scope).unwrap();
        assert_eq!(app("app-niri-brave\\x2dorigin-3050.scope"), "brave-origin");
        assert_eq!(
            app("app-org.chromium.Chromium-3060.scope"),
            "org.chromium.Chromium"
        );
        assert_eq!(app("app-ghostty-surface-transient-3449.scope"), "ghostty");
        assert_eq!(plain_name("usage\\x2dcollector.slice"), "usage-collector");
    }
}
