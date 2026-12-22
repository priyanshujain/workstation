use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use anyhow::{Context, Result};

use super::number;
use super::processes::file;
use crate::row::Unmeasured;
use crate::snapshot::{GpuClient, Group, Process, Snapshot};

const DEVICES: &str = "/sys/kernel/debug/dri";
const COMMAND_WIDTH: usize = 20;

pub fn clients() -> Result<BTreeMap<u64, GpuClient>> {
    let mut pids: BTreeSet<u32> = BTreeSet::new();
    let mut lists = 0;
    let devices = std::fs::read_dir(DEVICES).with_context(|| format!("cannot read {DEVICES}"))?;
    for device in devices.flatten() {
        let Ok(list) = std::fs::read_to_string(device.path().join("clients")) else {
            continue;
        };
        lists += 1;
        pids.extend(list.lines().skip(1).filter_map(holder));
    }
    anyhow::ensure!(lists > 0, "there is no graphics device in {DEVICES}");
    let mut found = BTreeMap::new();
    for pid in pids {
        let Ok(handles) = std::fs::read_dir(file(pid, "fd")) else {
            continue;
        };
        for handle in handles.flatten() {
            let opens_device = std::fs::read_link(handle.path())
                .is_ok_and(|target| target.starts_with(Path::new("/dev/dri")));
            if opens_device
                && let Ok(text) =
                    std::fs::read_to_string(file(pid, "fdinfo").join(handle.file_name()))
                && let Some((id, busy_ns)) = parse(&text)
            {
                found.insert(id, GpuClient { pid, busy_ns });
            }
        }
    }
    Ok(found)
}

fn holder(line: &str) -> Option<u32> {
    let columns = line.get(COMMAND_WIDTH..)?;
    columns.split_whitespace().next()?.parse().ok()
}

pub fn with_missed(
    mut clients: BTreeMap<u64, GpuClient>,
    processes: &BTreeMap<u32, Process>,
    known: Option<&Snapshot>,
) -> BTreeMap<u64, GpuClient> {
    let Some(known) = known else {
        return clients;
    };
    for (id, client) in &known.gpu_clients {
        let alive = known
            .processes
            .get(&client.pid)
            .zip(processes.get(&client.pid))
            .is_some_and(|(before, now)| before.started_ns == now.started_ns);
        if alive {
            clients.entry(*id).or_insert(*client);
        }
    }
    clients
}

pub fn credit(
    groups: &mut BTreeMap<u64, Group>,
    clients: &BTreeMap<u64, GpuClient>,
    processes: &BTreeMap<u32, Process>,
    known: Option<&Snapshot>,
) {
    let Some(known) = known else {
        return;
    };
    for (id, group) in groups.iter_mut() {
        group.gpu_ns = known.groups.get(id).map_or(0, |earlier| earlier.gpu_ns);
    }
    if known.unmeasured.contains(&Unmeasured::Gpu) {
        return;
    }
    for (id, client) in clients {
        let before = known.gpu_clients.get(id).map_or(0, |c| c.busy_ns);
        if let Some(process) = processes.get(&client.pid)
            && let Some(group) = groups.get_mut(&process.group)
        {
            group.gpu_ns += client.busy_ns.saturating_sub(before);
        }
    }
}

fn parse(text: &str) -> Option<(u64, u64)> {
    let mut client = None;
    let mut card = "";
    let mut busy_ns = 0;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if key == "drm-client-id" {
            client = number(value);
        } else if key == "drm-pdev" {
            card = value;
        } else if key.starts_with("drm-engine-") {
            busy_ns += value.strip_suffix(" ns").and_then(number).unwrap_or(0);
        }
    }
    let mut id = DefaultHasher::new();
    (card, client?).hash(&mut id);
    Some((id.finish(), busy_ns))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_times_are_added_and_cards_are_kept_apart() {
        let on = |card: &str| {
            parse(&format!("pos:\t0\ndrm-pdev:\t{card}\ndrm-client-id:\t10\ndrm-engine-render:\t700 ns\ndrm-engine-video:\t50 ns\ndrm-engine-capacity-video:\t2\n")).unwrap()
        };
        assert_eq!(on("0000:00:02.0").1, 750);
        assert_ne!(on("0000:00:02.0").0, on("0000:03:00.0").0);
        assert_eq!(parse("pos:\t0\n"), None);
    }

    #[test]
    fn a_client_missed_once_does_not_count_its_lifetime_again() {
        let client = GpuClient {
            pid: 5,
            busy_ns: 900,
        };
        let mut known = Snapshot::default();
        known.processes.insert(5, Process::default());
        known.gpu_clients.insert(1, client);
        let alive = known.processes.clone();
        assert_eq!(
            with_missed(BTreeMap::new(), &alive, Some(&known)),
            [(1, client)].into()
        );
        assert!(with_missed(BTreeMap::new(), &BTreeMap::new(), Some(&known)).is_empty());
    }
}
