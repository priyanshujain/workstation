use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn record() -> std::io::Result<()> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    std::fs::write(path, now.to_string())
}

pub fn last() -> Option<u64> {
    std::fs::read_to_string(path()).ok()?.trim().parse().ok()
}

fn path() -> PathBuf {
    crate::paths::state("applied")
}
