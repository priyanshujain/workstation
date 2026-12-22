use anyhow::{Context, Result};
use device::resources;
use disk::util::format_size;
use usage::{AppUse, Kind, Period, Recording, RecordingReport, Report, Resource};

use crate::commands::table;

const TOP_APPS: usize = 8;
const GIB: f64 = (1u64 << 30) as f64;

pub fn show(period: Period) -> Result<()> {
    let found = resources::read(period)?;
    if let Some(failure) = &found.failure {
        println!("Collection failed: {}\n", printable(failure));
    }
    if found.latest.is_none() {
        println!("This machine records no usage yet.");
        return Ok(());
    }
    if let Some(problem) = &found.recordings_problem {
        println!("Recordings are unavailable: {}\n", printable(problem));
    }
    let Some(report) = &found.report else {
        println!("Nothing was recorded in this period.");
        return Ok(());
    };
    print_machine(report);
    print_apps(report);
    print_idle(report);
    Ok(())
}

pub fn start(name: &str) -> Result<()> {
    resources::start_recording(name)?;
    println!(
        "Recording \"{}\". Stop it with: wsctl resources stop",
        printable(name.trim())
    );
    Ok(())
}

pub fn stop() -> Result<()> {
    let name = printable(&resources::stop_recording()?);
    println!("Stopped \"{name}\". Its last minute arrives within a minute.");
    println!("Read it with: wsctl resources recordings \"{name}\"");
    Ok(())
}

pub fn recordings(name: Option<&str>) -> Result<()> {
    let recordings = resources::recorded()?;
    let Some(name) = name else {
        if recordings.is_empty() {
            println!("No recordings. Start one with: wsctl resources start <name>");
        }
        for recording in &recordings {
            println!("{:<24} {}", printable(&recording.name), state(recording));
        }
        return Ok(());
    };
    let recording = recordings
        .iter()
        .find(|recording| recording.name == name)
        .with_context(|| format!("there is no recording named \"{name}\""))?;
    println!("{}: {}", printable(name), state(recording));
    match &recording.report {
        Some(report) => print_recording(report),
        None => println!("No samples cover it. Minute samples are kept for 2 days."),
    }
    Ok(())
}

fn state(recording: &Recording) -> String {
    let complete = recording.report.as_ref().is_some_and(|r| r.complete);
    match recording.stop {
        None => "recording now".into(),
        Some(stop) => {
            let taken = length((stop - recording.start).max(0) as f64);
            let waiting = if complete {
                ""
            } else {
                ", last minute not in yet"
            };
            format!("{taken}{waiting}")
        }
    }
}

fn print_machine(report: &Report) {
    println!(
        "Awake {}, idle {}\n",
        length(report.awake_seconds),
        if report.idle_known {
            length(report.idle_seconds)
        } else {
            "not measured".into()
        }
    );
    let rows: Vec<Vec<String>> = report.resources.iter().map(resource_row).collect();
    table::print(
        &[
            "Resource",
            "Capacity",
            "Average",
            "Busy (p95)",
            "Left",
            "Unattributed",
        ],
        &rows,
    );
    if report
        .resources
        .iter()
        .any(|r| r.unattributed.is_some_and(|value| value < 0.0))
    {
        println!("A negative figure means the app figures add up to more than the machine total.");
    }
    let memory = &report.memory;
    println!(
        "\nMemory average (peak): used {} ({}), compressed {} ({}), swap {} ({})\n",
        ram(memory.used),
        ram(memory.used_peak),
        ram(memory.compressed),
        ram(memory.compressed_peak),
        ram(memory.swap),
        ram(memory.swap_peak),
    );
}

fn resource_row(resource: &Resource) -> Vec<String> {
    let kind = resource.kind;
    let shown = |value: Option<f64>| match value {
        Some(value) => quantity(kind, value),
        None => "not measured".into(),
    };
    let busy_time = |value: Option<f64>| match (value, resource.average) {
        (None, Some(_)) => "no active time".into(),
        _ => shown(value),
    };
    let mut average = shown(resource.average);
    if resource.apps_only && resource.average.is_some() {
        average.push_str(" (apps)");
    }
    if resource.partly_measured {
        average.push_str(" (partly)");
    }
    let fixed = resource.capacity.is_some();
    vec![
        title(kind).into(),
        resource
            .capacity
            .map_or_else(|| "no fixed limit".into(), |value| quantity(kind, value)),
        average,
        busy_time(resource.busy),
        if fixed {
            busy_time(resource.left)
        } else {
            "-".into()
        },
        shown(resource.unattributed),
    ]
}

fn print_apps(report: &Report) {
    let mut apps: Vec<&AppUse> = report.apps.iter().collect();
    apps.sort_by(|a, b| b.cpu_seconds.total_cmp(&a.cpu_seconds));
    let cpu: Vec<Vec<String>> = apps
        .iter()
        .take(TOP_APPS)
        .map(|app| {
            vec![
                label(app),
                format!("{:.2}", app.cpu_seconds / 3600.0),
                format!("{:.1}%", app.cpu_share * 100.0),
            ]
        })
        .collect();
    table::print(&["CPU", "Core hours", "Of capacity"], &cpu);
    top(
        report,
        "Memory",
        |app| app.memory as f64,
        |app| format!("{}, peak {}", ram(app.memory), ram(app.memory_peak)),
    );
    top(
        report,
        "GPU",
        |app| app.gpu_seconds,
        |app| format!("{:.0} s, {:.1}%", app.gpu_seconds, app.gpu_share * 100.0),
    );
    top(
        report,
        "Disk",
        |app| (app.disk_read + app.disk_written) as f64,
        |app| {
            format!(
                "{} read, {} written",
                bytes(app.disk_read),
                bytes(app.disk_written)
            )
        },
    );
    top(
        report,
        "Network",
        |app| app.network.unwrap_or_default() as f64,
        |app| app.network.map_or_else(|| "not measured".into(), bytes),
    );
    top(
        report,
        "Energy",
        |app| app.energy_joules.unwrap_or_default(),
        |app| {
            app.energy_joules.map_or_else(
                || "not measured".into(),
                |used| format!("{:.1} Wh", used / 3600.0),
            )
        },
    );
}

fn top(
    report: &Report,
    heading: &str,
    order: impl Fn(&AppUse) -> f64,
    value: impl Fn(&AppUse) -> String,
) {
    let mut apps: Vec<&AppUse> = report.apps.iter().filter(|a| order(a) > 0.0).collect();
    apps.sort_by(|a, b| order(b).total_cmp(&order(a)));
    let rows: Vec<Vec<String>> = apps
        .iter()
        .take(TOP_APPS)
        .map(|app| vec![label(app), value(app)])
        .collect();
    println!();
    if heading == "Energy" && report.apps.iter().all(|app| app.energy_joules.is_none()) {
        println!("Energy per app: not measured on this machine");
    } else if rows.is_empty() {
        println!("{heading}: nothing measured");
    } else {
        table::print(&[heading, "Use"], &rows);
    }
}

fn print_idle(report: &Report) {
    println!();
    if !report.idle_known {
        println!("Idle use: idle time was not measured in this period.");
        return;
    }
    if report.idle_seconds <= 0.0 {
        println!("Idle use: no idle time in this period.");
        return;
    }
    let average: Vec<String> = report
        .resources
        .iter()
        .filter_map(|r| {
            r.idle
                .map(|value| format!("{} {}", title(r.kind), quantity(r.kind, value)))
        })
        .collect();
    println!("Idle average: {}\n", average.join(", "));
    let mut apps: Vec<&AppUse> = report.apps.iter().collect();
    let cores = |app: &AppUse| app.idle.map_or(0.0, |idle| idle.cpu_cores);
    apps.sort_by(|a, b| cores(b).total_cmp(&cores(a)));
    let rows: Vec<Vec<String>> = apps
        .iter()
        .take(TOP_APPS)
        .filter_map(|app| {
            app.idle.map(|idle| {
                vec![
                    label(app),
                    format!("{:.2}", idle.cpu_cores),
                    ram(idle.memory),
                    format!("{}/s", bytes(idle.disk_per_second as i64)),
                ]
            })
        })
        .collect();
    table::print(&["While idle", "Cores", "Memory", "Disk"], &rows);
}

fn gpu(share: Option<f64>) -> String {
    share.map_or_else(
        || "not measured".into(),
        |share| format!("{:.0}%", share * 100.0),
    )
}

fn print_recording(report: &RecordingReport) {
    let peaks = &report.peaks;
    println!(
        "Peaks: CPU {:.2} cores, memory {}, compressed {}, swap {}, GPU {}, disk {}/s, network {}, power {:.1} W",
        peaks.cpu_cores,
        ram(peaks.memory),
        ram(peaks.compressed),
        ram(peaks.swap),
        gpu(peaks.gpu_share),
        bytes(peaks.disk_per_second as i64),
        peaks.network_per_second.map_or_else(
            || "not measured".into(),
            |rate| format!("{}/s", bytes(rate as i64))
        ),
        peaks.watts,
    );
    println!(
        "Left at the peak: CPU {:.2} cores, memory {}, GPU {}\n",
        peaks.cpu_cores_left,
        ram(peaks.memory_left),
        gpu(peaks.gpu_share_left),
    );
    if let Some(from) = report.covers_from {
        println!(
            "Minute samples cover only the last {} of this recording.\n",
            length((report.during.to - from) as f64)
        );
    }
    if !report.has_before {
        println!("No samples from the 10 minutes before, so there is no change to show.\n");
    }
    let mut apps: Vec<_> = report.apps.iter().collect();
    apps.sort_by(|a, b| b.used.cpu_cores.total_cmp(&a.used.cpu_cores));
    let mut by_memory = apps.clone();
    by_memory.sort_by_key(|app| std::cmp::Reverse(app.used.memory_peak));
    apps.truncate(TOP_APPS);
    for app in by_memory.into_iter().take(TOP_APPS) {
        if !apps.iter().any(|shown| std::ptr::eq(*shown, app)) {
            apps.push(app);
        }
    }
    let rows: Vec<Vec<String>> = apps
        .iter()
        .map(|app| {
            vec![
                label(&app.used),
                format!("{:.2}", app.used.cpu_cores),
                app.cpu_cores_change
                    .map_or_else(String::new, |change| format!("{change:+.2}")),
                ram(app.used.memory),
                app.memory_change.map_or_else(String::new, ram_change),
                ram(app.used.memory_peak),
                format!("{:.1}%", app.used.gpu_share * 100.0),
            ]
        })
        .collect();
    table::print(
        &["App", "Cores", "Change", "Memory", "Change", "Peak", "GPU"],
        &rows,
    );
}

fn length(seconds: f64) -> String {
    let seconds = seconds.max(0.0) as u64;
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

fn label(app: &AppUse) -> String {
    match &app.context {
        Some(context) => printable(&format!("{} ({context})", app.name)),
        None => printable(&app.name),
    }
}

fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn title(kind: Kind) -> &'static str {
    match kind {
        Kind::Cpu => "CPU",
        Kind::Memory => "Memory",
        Kind::Gpu => "GPU",
        Kind::Disk => "Disk",
        Kind::Network => "Network",
        Kind::Energy => "Power",
    }
}

fn quantity(kind: Kind, value: f64) -> String {
    match kind {
        Kind::Cpu => format!("{value:.2} cores"),
        Kind::Memory => ram(value as i64),
        Kind::Gpu => format!("{:.0}%", value * 100.0),
        Kind::Disk | Kind::Network => format!("{}/s", signed_size(value as i64)),
        Kind::Energy => format!("{value:.1} W"),
    }
}

fn bytes(amount: i64) -> String {
    format_size(amount.max(0) as u64)
}

fn signed_size(amount: i64) -> String {
    if amount < 0 {
        format!("-{}", format_size(amount.unsigned_abs()))
    } else {
        bytes(amount)
    }
}

fn ram(amount: i64) -> String {
    let size = amount.unsigned_abs() as f64;
    let sign = if amount < 0 { "-" } else { "" };
    let (unit, step) = if size >= GIB {
        ("GB", GIB)
    } else {
        ("MB", GIB / 1024.0)
    };
    format!("{sign}{:.1} {unit}", size / step)
}

fn ram_change(amount: i64) -> String {
    let sign = if amount > 0 { "+" } else { "" };
    format!("{sign}{}", ram(amount))
}
