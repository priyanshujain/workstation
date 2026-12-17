use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::config::Task;
use crate::status::Status;

const LARGEST_LOG: u64 = 1 << 20;
const GRACE: Duration = Duration::from_secs(5);

pub fn spawn(task: &Task, log: &Path) -> Result<Child> {
    let output = open_log(log)?;
    let mut command = Command::new(&task.command[0]);
    command
        .args(&task.command[1..])
        .envs(&task.environment)
        .env(wsctl_core::privilege::UNATTENDED, "1")
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        .process_group(0);
    if !task.keep_running {
        // SAFETY: setpriority is async-signal-safe and touches only the new process.
        unsafe { command.pre_exec(lower_priority) };
    }
    command
        .spawn()
        .with_context(|| format!("could not start {}", task.command[0]))
}

#[cfg(target_os = "macos")]
fn lower_priority() -> std::io::Result<()> {
    unsafe { libc::setpriority(libc::PRIO_DARWIN_PROCESS, 0, libc::PRIO_DARWIN_BG) };
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn lower_priority() -> std::io::Result<()> {
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 19) };
    Ok(())
}

fn open_log(path: &Path) -> Result<File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.metadata().is_ok_and(|meta| meta.len() > LARGEST_LOG) {
        std::fs::rename(path, path.with_extension("previous.log"))?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))
}

pub fn last_line(log: &Path) -> Option<String> {
    let mut file = File::open(log).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(4096)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    String::from_utf8_lossy(&tail)
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(200).collect())
}

pub fn stop(child: &mut Child) {
    let group = child.id();
    signal_group(group, libc::SIGTERM);
    let deadline = Instant::now() + GRACE;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    signal_group(group, libc::SIGKILL);
    let _ = child.wait();
}

pub fn stop_orphan(status: &Status) {
    if let Some(pid) = status.pid.filter(|_| alive(status)) {
        signal_group(pid, libc::SIGTERM);
        std::thread::sleep(Duration::from_secs(1));
        signal_group(pid, libc::SIGKILL);
    }
}

pub fn alive(status: &Status) -> bool {
    let (Some(pid), Some(program)) = (status.pid, status.program.as_deref()) else {
        return false;
    };
    Command::new("ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(program))
}

fn signal_group(group: u32, signal: i32) {
    if let Ok(group) = i32::try_from(group)
        && group > 1
    {
        unsafe { libc::kill(-group, signal) };
    }
}
