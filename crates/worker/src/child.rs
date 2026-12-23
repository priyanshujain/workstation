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
    let child = command
        .spawn()
        .with_context(|| format!("could not start {}", task.command[0]))?;
    if !task.keep_running {
        lower_priority(child.id());
    }
    Ok(child)
}

fn lower_priority(pid: u32) {
    #[cfg(target_os = "macos")]
    let (kind, priority) = (libc::PRIO_DARWIN_PROCESS, libc::PRIO_DARWIN_BG);
    #[cfg(not(target_os = "macos"))]
    let (kind, priority) = (libc::PRIO_PROCESS, 19);
    // SAFETY: setpriority takes plain integers and touches only that process.
    unsafe { libc::setpriority(kind, pid, priority) };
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
    command_line(pid).is_some_and(|command| command.contains(program))
}

pub fn gone(status: &Status) -> bool {
    if status.started.is_none() || alive(status) {
        return false;
    }
    let Some(pid) = status.pid else {
        return true;
    };
    if command_line(pid).is_some_and(|command| !command.is_empty()) {
        return true;
    }
    // SAFETY: signal 0 only asks whether the process exists.
    i32::try_from(pid).map_or(true, |pid| unsafe { libc::kill(pid, 0) } != 0)
}

#[cfg(target_os = "macos")]
fn command_line(pid: u32) -> Option<String> {
    let mut query = [
        libc::CTL_KERN,
        libc::KERN_PROCARGS2,
        i32::try_from(pid).ok()?,
    ];
    let mut read = |buffer: *mut libc::c_void, size: &mut usize| {
        // SAFETY: the kernel writes at most `size` bytes to the buffer.
        unsafe { libc::sysctl(query.as_mut_ptr(), 3, buffer, size, std::ptr::null_mut(), 0) == 0 }
    };
    let mut size = 0;
    read(std::ptr::null_mut(), &mut size).then_some(())?;
    let mut raw = vec![0; size];
    read(raw.as_mut_ptr().cast(), &mut size).then_some(())?;
    raw.truncate(size);

    let (count, strings) = raw.split_first_chunk()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let path_end = strings.iter().position(|byte| *byte == 0)?;
    let arguments = &strings[path_end..];
    let arguments = &arguments[arguments.iter().position(|byte| *byte != 0)?..];
    let arguments: Vec<_> = arguments.split(|byte| *byte == 0).take(count).collect();
    Some(String::from_utf8_lossy(&arguments.join(&b' ')).into_owned())
}

#[cfg(not(target_os = "macos"))]
fn command_line(pid: u32) -> Option<String> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(String::from_utf8_lossy(&raw).replace('\0', " "))
}

fn signal_group(group: u32, signal: i32) {
    if let Ok(group) = i32::try_from(group)
        && group > 1
    {
        unsafe { libc::kill(-group, signal) };
    }
}
