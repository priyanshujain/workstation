use super::Machine;

pub fn read() -> Machine {
    let release = file("/etc/os-release").unwrap_or_default();
    let release =
        |key: &str| field(&release, key, '=').map(|value| value.trim_matches('"').to_string());
    Machine {
        system: release("NAME").unwrap_or_else(|| "Linux".into()),
        version: release("VERSION_ID"),
        build: None,
        kernel: file("/proc/sys/kernel/osrelease"),
        model: file("/sys/class/dmi/id/product_name"),
        model_identifier: None,
        chip: file("/proc/cpuinfo").and_then(|info| field(&info, "model name", ':')),
        memory: file("/proc/meminfo")
            .and_then(|info| field(&info, "MemTotal", ':'))
            .and_then(|size| size.trim_end_matches("kB").trim().parse::<u64>().ok())
            .map(|kilobytes| kilobytes * 1024),
        booted: file("/proc/stat")
            .and_then(|stat| field(&stat, "btime", ' '))
            .and_then(|at| at.parse().ok()),
        hostname: hostname(),
    }
}

pub fn hostname() -> Option<String> {
    file("/proc/sys/kernel/hostname")
}

fn file(path: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn field(text: &str, key: &str, separator: char) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split_once(separator))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim().to_string())
}
