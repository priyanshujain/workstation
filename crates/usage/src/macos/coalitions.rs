use std::collections::BTreeMap;
use std::ffi::{CStr, c_int, c_void};

use anyhow::{Context, Result, ensure};

use super::ticks_to_ns;
use crate::snapshot::{Counters, Group};

const LIST_SINGLE_TYPE: c_int = 2;
const RESOURCE_TYPE: c_int = 0;
const QOS_CLASSES: u64 = 7;
const KERNEL_LAYOUT_BYTES: usize = 400;
const ROUNDING_TICKS: u64 = 1_000_000;
const MOST_COALITIONS: usize = 16384;

type List = unsafe extern "C" fn(c_int, c_int, *mut c_void, c_int) -> c_int;
type ResourceUsage = unsafe extern "C" fn(u64, *mut c_void, usize) -> c_int;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Listed {
    id: u64,
    kind: u32,
    tasks: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Usage {
    tasks_started: u64,
    tasks_exited: u64,
    time_nonempty: u64,
    cpu_time_without_billed_work: u64,
    interrupt_wakeups: u64,
    platform_idle_wakeups: u64,
    bytes_read: u64,
    bytes_written: u64,
    gpu_time_ns: u64,
    cpu_time_billed_to_me: u64,
    cpu_time_billed_to_others: u64,
    energy_nj: u64,
    logical_writes: [u64; 8],
    energy_billed_to_me: u64,
    energy_billed_to_others: u64,
    cpu_performance_time: u64,
    qos_classes: u64,
    cpu_time_by_qos: [u64; 7],
    instructions: u64,
    cycles: u64,
    metadata_writes: u64,
    persistent_writes: u64,
    performance_instructions: u64,
    performance_cycles: u64,
    conclave_memory: u64,
    neural_time: u64,
    neural_energy_nj: u64,
    footprint: u64,
    gpu_energy_nj: u64,
}

pub fn coalitions() -> Result<BTreeMap<u64, Group>> {
    // SAFETY: both signatures match the libSystem functions of the same name.
    let (list, usage) = unsafe {
        (
            std::mem::transmute::<*mut c_void, List>(symbol(c"proc_listcoalitions")?),
            std::mem::transmute::<*mut c_void, ResourceUsage>(symbol(
                c"coalition_info_resource_usage",
            )?),
        )
    };

    let mut listed = vec![Listed::default(); MOST_COALITIONS];
    let size = std::mem::size_of_val(listed.as_slice()) as c_int;
    // SAFETY: the buffer is valid for `size` bytes.
    let written = unsafe {
        list(
            LIST_SINGLE_TYPE,
            RESOURCE_TYPE,
            listed.as_mut_ptr().cast(),
            size,
        )
    };
    ensure!(
        written > 0 && written < size,
        "macOS returned no usable coalition list: {}",
        std::io::Error::last_os_error()
    );
    listed.truncate(written as usize / size_of::<Listed>());

    let mut layout_checked = false;
    let mut groups = BTreeMap::new();
    for coalition in &listed {
        let mut used = Usage::default();
        // SAFETY: the kernel writes at most the size it is given.
        let result = unsafe { usage(coalition.id, (&raw mut used).cast(), size_of::<Usage>()) };
        if result != 0 {
            continue;
        }
        if !layout_checked {
            layout_checked = check_layout_size(usage, coalition.id)?;
        }
        used.check()
            .with_context(|| format!("coalition {}", coalition.id))?;
        groups.insert(
            coalition.id,
            Group {
                owner: None,
                counters: Counters {
                    cpu_ns: ticks_to_ns(used.cpu_time()),
                    cpu_performance_ns: ticks_to_ns(used.cpu_performance_time.min(used.cpu_time())),
                    disk_read: used.bytes_read,
                    disk_written: used.bytes_written,
                    energy_nj: used.energy_nj + used.neural_energy_nj,
                },
                gpu_ns: used.gpu_time_ns,
                gpu_energy_nj: used.gpu_energy_nj,
            },
        );
    }
    ensure!(
        layout_checked && groups.len() * 2 > listed.len(),
        "macOS reported use for only {} of {} coalitions",
        groups.len(),
        listed.len()
    );
    Ok(groups)
}

fn check_layout_size(usage: ResourceUsage, id: u64) -> Result<bool> {
    const UNTOUCHED: u8 = 0xA5;
    let mut buffer = [UNTOUCHED; 4096];
    // SAFETY: the kernel writes at most the size it is given.
    if unsafe { usage(id, buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return Ok(false);
    }
    let written = buffer
        .iter()
        .rposition(|byte| *byte != UNTOUCHED)
        .map_or(0, |last| last + 1);
    ensure!(
        written == KERNEL_LAYOUT_BYTES,
        "macOS now reports {written} bytes for a coalition instead of {KERNEL_LAYOUT_BYTES}, so its fields may have moved and nothing was stored"
    );
    Ok(true)
}

impl Usage {
    fn cpu_time(&self) -> u64 {
        self.cpu_time_by_qos.iter().sum()
    }

    fn check(&self) -> Result<()> {
        ensure!(
            self.qos_classes == QOS_CLASSES
                && self.tasks_exited <= self.tasks_started
                && self.cpu_performance_time
                    <= self.cpu_time() + self.cpu_time() / 20 + ROUNDING_TICKS
                && self.performance_instructions <= self.instructions
                && self.performance_cycles <= self.cycles,
            "the coalition counters do not have the expected layout, so nothing was stored. A macOS update may have changed them"
        );
        Ok(())
    }
}

fn symbol(name: &CStr) -> Result<*mut c_void> {
    // SAFETY: `name` is a valid C string.
    let address = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    ensure!(
        !address.is_null(),
        "this macOS version has no {}, so app totals cannot be read",
        name.to_string_lossy()
    );
    Ok(address)
}
