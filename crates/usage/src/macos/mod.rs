mod coalitions;
mod machine;
mod network;
mod processes;
mod registry;

pub use processes::quittable_programs;

use std::collections::BTreeMap;

use anyhow::Result;

use crate::snapshot::Snapshot;

#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_timebase_info(timebase: *mut Timebase) -> std::ffi::c_int;
}

pub fn snapshot(known: Option<&Snapshot>) -> Result<Snapshot> {
    let clock = machine::clock()?;
    let sockets = network::sockets()
        .inspect_err(|error| {
            if known.is_none_or(|earlier| earlier.sockets.is_some()) {
                eprintln!("usage-collector: no network use per app: {error:#}");
            }
        })
        .ok();
    let interfaces = machine::interfaces()?;
    let processes = processes::processes(known)?;
    let gpu_clients = registry::gpu_clients().unwrap_or_default();
    let groups = coalitions::coalitions()?;
    let machine = machine::machine(interfaces)?;
    Ok(Snapshot {
        boot: machine::boot_session()?,
        wall_seconds: clock.wall_seconds,
        awake_ns: clock.awake_ns,
        elapsed_ns: clock.elapsed_ns,
        input_idle_seconds: registry::input_idle_seconds(),
        machine,
        groups,
        processes,
        sockets,
        gpu_clients,
        last_input: None,
        enclosing: BTreeMap::new(),
        disk_ahead: BTreeMap::new(),
        unmeasured: Vec::new(),
    })
}

pub fn boot_and_awake_ns() -> Result<(String, u64)> {
    Ok((machine::boot_session()?, machine::clock()?.awake_ns))
}

pub fn ticks_to_ns(ticks: u64) -> u64 {
    let mut timebase = Timebase::default();
    // SAFETY: the call only writes the structure it is given.
    unsafe { mach_timebase_info(&mut timebase) };
    (u128::from(ticks) * u128::from(timebase.numer) / u128::from(timebase.denom.max(1))) as u64
}
