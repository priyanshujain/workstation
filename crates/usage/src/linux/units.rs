use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::{number, read};
use crate::snapshot::{Counters, Group, Snapshot, Transfer};

const ROOT: &str = "/sys/fs/cgroup";
const CONTAINERS: &str = "/var/lib/docker/containers";
const DOCKER_BUILD: &str = ":docker:";
const ENDED_JOBS: u64 = 0;
pub const ENDED_JOBS_NAME: &str = "Ended jobs";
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
    pub disk_grown: BTreeMap<u64, Transfer>,
    pub enclosing: BTreeMap<u64, Counters>,
    pub slices_with_disk: Vec<SliceDisk>,
    pub root_cpu_ns: u64,
}

pub struct SliceDisk {
    pub slice: u64,
    pub ended_jobs: u64,
    pub grown: Transfer,
    pub grown_inside: Transfer,
    pub ended_cpu_ns: u64,
    pub units: Vec<u64>,
}

struct Visited {
    cpu_ns: u64,
    slice_disk: Option<Transfer>,
    ended_cpu_ns: u64,
    units: Vec<u64>,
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
    let mut grown_in_units = 0;
    let mut in_units = 0;
    for child in children(root) {
        let visited = found.visit(&child, known);
        in_units += visited.cpu_ns;
        grown_in_units += inode(&child).map_or(0, |id| grown_cpu(known, id, visited.cpu_ns));
    }
    let kernel_cpu_ns = match known {
        Some(earlier) => {
            let before = earlier.groups.get(&id).map_or(0, |g| g.counters.cpu_ns);
            let grown = found
                .root_cpu_ns
                .saturating_sub(earlier.machine.counters.cpu_ns);
            before + grown.saturating_sub(grown_in_units)
        }
        None => found.root_cpu_ns.saturating_sub(in_units),
    };
    found.groups.insert(
        id,
        Group {
            owner: Some("Linux kernel".into()),
            counters: Counters {
                cpu_ns: kernel_cpu_ns,
                ..Counters::default()
            },
            ..Group::default()
        },
    );
    Ok(found)
}

impl Units {
    fn visit(&mut self, path: &Path, known: Option<&Snapshot>) -> Visited {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (Some(id), Ok(cpu_ns)) = (inode(path), cpu_ns(path)) else {
            return Visited {
                cpu_ns: 0,
                slice_disk: None,
                ended_cpu_ns: 0,
                units: Vec::new(),
            };
        };
        let disk = std::fs::read_to_string(path.join("io.stat"))
            .ok()
            .map(|statistics| moved(&statistics));
        let raw = disk.unwrap_or_default();
        self.enclosing.insert(
            id,
            Counters {
                cpu_ns,
                disk_read: raw.received,
                disk_written: raw.sent,
                ..Counters::default()
            },
        );
        if name.ends_with(".slice") || name.starts_with("user@") {
            return self.enclose(path, id, cpu_ns, disk, &name, known);
        }
        if disk.is_some() {
            self.disk_grown.insert(id, grown_disk(known, id, raw));
        }
        self.unit(path, id, cpu_ns, &name, known);
        Visited {
            cpu_ns,
            slice_disk: None,
            ended_cpu_ns: 0,
            units: vec![id],
        }
    }

    fn enclose(
        &mut self,
        path: &Path,
        id: u64,
        cpu_ns: u64,
        disk: Option<Transfer>,
        name: &str,
        known: Option<&Snapshot>,
    ) -> Visited {
        let mut cpu_inside = 0;
        let mut ended_inside = 0;
        let mut disk_inside = Transfer::default();
        let mut units = Vec::new();
        for child in children(path) {
            let visited = self.visit(&child, known);
            let Some(child) = inode(&child) else {
                continue;
            };
            cpu_inside += grown_cpu(known, child, visited.cpu_ns);
            ended_inside += visited.ended_cpu_ns;
            if let Some(disk) = visited.slice_disk {
                let grown = grown_disk(known, child, disk);
                disk_inside.received += grown.received;
                disk_inside.sent += grown.sent;
            }
            units.extend(visited.units);
        }

        let ended_here = grown_cpu(known, id, cpu_ns).saturating_sub(cpu_inside);
        let own_name = !SHARED_SLICES.contains(&name)
            && !name.starts_with("user-")
            && !name.starts_with("user@");
        let (ended_jobs, owner) = if own_name {
            (id, plain_name(name))
        } else {
            (ENDED_JOBS, ENDED_JOBS_NAME.to_string())
        };
        let before = known
            .and_then(|earlier| earlier.groups.get(&ended_jobs))
            .map(|group| group.counters)
            .unwrap_or_default();
        self.groups
            .entry(ended_jobs)
            .or_insert_with(|| Group {
                owner: Some(owner),
                counters: before,
                ..Group::default()
            })
            .counters
            .cpu_ns += ended_here;
        let ended_cpu_ns = ended_here + ended_inside;
        if let Some(disk) = disk {
            self.slices_with_disk.push(SliceDisk {
                slice: id,
                ended_jobs,
                grown: grown_disk(known, id, disk),
                grown_inside: disk_inside,
                ended_cpu_ns,
                units,
            });
            return Visited {
                cpu_ns,
                slice_disk: Some(disk),
                ended_cpu_ns: 0,
                units: Vec::new(),
            };
        }
        Visited {
            cpu_ns,
            slice_disk: None,
            ended_cpu_ns,
            units,
        }
    }

    fn unit(&mut self, path: &Path, id: u64, cpu_ns: u64, name: &str, known: Option<&Snapshot>) {
        self.groups.insert(
            id,
            Group {
                owner: owner(name, id, known),
                counters: Counters {
                    cpu_ns,
                    ..Counters::default()
                },
                ..Group::default()
            },
        );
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

fn before(known: Option<&Snapshot>, id: u64) -> Option<Counters> {
    let earlier = known?;
    let unit = || Some(earlier.groups.get(&id)?.counters);
    Some(
        earlier
            .enclosing
            .get(&id)
            .copied()
            .or_else(unit)
            .unwrap_or_default(),
    )
}

fn grown_cpu(known: Option<&Snapshot>, id: u64, now: u64) -> u64 {
    before(known, id).map_or(0, |before| now.saturating_sub(before.cpu_ns))
}

fn grown_disk(known: Option<&Snapshot>, id: u64, now: Transfer) -> Transfer {
    before(known, id).map_or_else(Transfer::default, |before| Transfer {
        received: now.received.saturating_sub(before.disk_read),
        sent: now.sent.saturating_sub(before.disk_written),
    })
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
    if name.contains(DOCKER_BUILD) {
        return Some("Docker build".into());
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

pub fn quittable_programs() -> BTreeSet<String> {
    children(&Path::new(ROOT).join("user.slice"))
        .iter()
        .flat_map(|user| children(user))
        .flat_map(|manager| children(&manager.join("app.slice")))
        .filter_map(|unit| owner(unit.file_name()?.to_str()?, 0, None))
        .collect()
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

fn moved(statistics: &str) -> Transfer {
    let sum = |key: &str| {
        statistics
            .split_whitespace()
            .filter_map(|field| field.strip_prefix(key).and_then(number))
            .sum()
    };
    Transfer {
        received: sum("rbytes="),
        sent: sum("wbytes="),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_names_become_app_names() {
        let name = |unit: &str| owner(unit, 1, None);
        assert_eq!(name("nix-daemon.service").as_deref(), Some("nix-daemon"));
        assert_eq!(
            name("system.slice:docker:pq1").as_deref(),
            Some("Docker build")
        );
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
