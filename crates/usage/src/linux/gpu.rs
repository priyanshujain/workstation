use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};

use super::number;
use super::processes::file;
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
    let mut id = None;
    let mut busy_ns = 0;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key == "drm-client-id" {
            id = number(value);
        } else if key.starts_with("drm-engine-") {
            busy_ns += value
                .trim()
                .strip_suffix(" ns")
                .and_then(number)
                .unwrap_or(0);
        }
    }
    Some((id?, busy_ns))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_times_are_added_and_engine_counts_are_not() {
        let text = "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t10\ndrm-engine-render:\t700 ns\ndrm-engine-video:\t50 ns\ndrm-engine-capacity-video:\t2\n";
        assert_eq!(parse(text), Some((10, 750)));
        assert_eq!(parse("pos:\t0\n"), None);
    }
}
