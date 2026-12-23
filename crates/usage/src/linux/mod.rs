mod disk;
mod gpu;
mod machine;
mod network;
mod processes;
mod units;
mod work;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};

use crate::row::Unmeasured;
use crate::snapshot::Snapshot;

pub use units::quittable_programs;
pub use work::works_unattended;

fn boot_session() -> Result<String> {
    let id = read(Path::new("/proc/sys/kernel/random/boot_id"))?;
    Ok(id.trim().to_string())
}

pub fn boot_and_awake_ns() -> Result<(String, u64)> {
    Ok((boot_session()?, machine::clock()?.awake_ns))
}

pub fn snapshot(known: Option<&Snapshot>) -> Result<Snapshot> {
    let boot = boot_session()?;
    let known = known.filter(|earlier| earlier.boot == boot);
    let clock = machine::clock()?;
    let found = units::units(known)?;
    let mut processes = processes::processes(&found, known);
    let mut groups = found.groups;
    let by_processes = disk::credit(&mut groups, &mut processes, &found.disk_grown, known);
    let disk_ahead = disk::credit_slices(
        &mut groups,
        &found.slices_with_disk,
        &found.disk_grown,
        &by_processes,
        known,
    );

    let sockets = network::sockets(&found.members)
        .inspect_err(|error| report_once(known, "network", &error.to_string()))
        .ok();
    let gpu = gpu::clients();
    let mut unmeasured = vec![Unmeasured::AppEnergy, Unmeasured::AppCoreSplit];
    let gpu_clients = match gpu {
        Ok(clients) => gpu::with_missed(clients, &processes, known),
        Err(error) => {
            report_once(known, "GPU", &format!("{error:#}"));
            unmeasured.push(Unmeasured::Gpu);
            BTreeMap::new()
        }
    };
    gpu::credit(&mut groups, &gpu_clients, &processes, known);

    let last_input = machine::last_input(&clock, known);
    Ok(Snapshot {
        boot,
        wall_seconds: clock.wall_seconds,
        awake_ns: clock.awake_ns,
        elapsed_ns: clock.elapsed_ns,
        input_idle_seconds: Some((clock.wall_seconds - last_input).max(0).unsigned_abs()),
        machine: machine::machine(found.root_cpu_ns, known)?,
        groups,
        processes,
        sockets,
        gpu_clients,
        last_input: Some(last_input),
        enclosing: found.enclosing,
        disk_ahead,
        unmeasured,
    })
}

fn report_once(known: Option<&Snapshot>, what: &str, error: &str) {
    let already = known.is_some_and(|earlier| match what {
        "network" => earlier.sockets.is_none(),
        _ => earlier.unmeasured.contains(&Unmeasured::Gpu),
    });
    if !already {
        eprintln!("usage-collector: no {what} use per app: {error}");
    }
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
}

fn number(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}
