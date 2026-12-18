use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use wsctl_core::pinentry;

use super::xcodes_progress::{Echo, looks_like_prompt};

const POLL_MILLISECONDS: i32 = 1000;
const UNKNOWN_PROMPT_LIMIT: Duration = Duration::from_secs(120);
const RECENT_LIMIT: usize = 4000;
const PROMPT_TAIL: usize = 400;
const CODE_PROMPTS: [&str; 2] = ["digit code", "Select a trusted phone number"];
const STOPPING_OUTPUT: [(&str, &str); 3] = [
    (
        "Apple ID Password",
        "xcodes rejected the Apple ID password from rbw: fix the rbw entry",
    ),
    (
        "Try entering your password again",
        "xcodes rejected the Apple ID password from rbw: fix the rbw entry",
    ),
    (
        "Paste the URL here",
        "this Apple ID signs in through a browser, which xcodes cannot do without a terminal",
    ),
];

struct Terminal {
    master: OwnedFd,
    slave: OwnedFd,
}

fn open_terminal() -> Result<Terminal> {
    let (mut master, mut slave) = (0, 0);
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if opened != 0 {
        bail!("could not open a pseudo terminal for xcodes");
    }
    let terminal = unsafe {
        Terminal {
            master: OwnedFd::from_raw_fd(master),
            slave: OwnedFd::from_raw_fd(slave),
        }
    };
    for fd in [master, slave] {
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            bail!("could not mark the pseudo terminal close-on-exec");
        }
    }
    let mut settings: libc::termios = unsafe { std::mem::zeroed() };
    let echo_off = unsafe {
        libc::tcgetattr(slave, &mut settings) == 0 && {
            settings.c_lflag &= !libc::ECHO;
            libc::tcsetattr(slave, libc::TCSANOW, &settings) == 0
        }
    };
    if !echo_off {
        bail!("could not turn off echo on the pseudo terminal");
    }
    Ok(terminal)
}

fn spawn_on(terminal: &Terminal, mut command: Command) -> Result<Child> {
    command
        .stdin(Stdio::from(terminal.slave.try_clone()?))
        .stdout(Stdio::from(terminal.slave.try_clone()?))
        .stderr(Stdio::from(terminal.slave.try_clone()?));
    // SAFETY: setsid and ioctl are async-signal-safe and touch no shared state.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    command.spawn().context("could not run xcodes")
}

fn readable(fd: i32) -> std::io::Result<bool> {
    let mut watched = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    match unsafe { libc::poll(&mut watched, 1, POLL_MILLISECONDS) } {
        0.. => Ok(watched.revents != 0),
        _ => {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(error)
            }
        }
    }
}

fn stop(child: &mut Child, message: &str) -> Result<()> {
    let _ = child.kill();
    let _ = child.wait();
    bail!("{message}")
}

fn asks_for_code(text: &str) -> bool {
    looks_like_prompt(text) && CODE_PROMPTS.iter().any(|prompt| text.contains(prompt))
}

pub fn run(command: Command, pinentry_program: &Path) -> Result<()> {
    let terminal = open_terminal()?;
    let mut child = spawn_on(&terminal, command)?;
    let Terminal { master, slave } = terminal;
    drop(slave);
    let mut master = File::from(master);
    let mut recent: Vec<u8> = Vec::new();
    let mut echo = Echo::default();
    let mut quiet_since = Instant::now();
    let mut chunk = [0u8; 4096];
    loop {
        let ready = match readable(master.as_raw_fd()) {
            Ok(ready) => ready,
            Err(error) => return stop(&mut child, &format!("could not wait for xcodes: {error}")),
        };
        if !ready {
            let text = String::from_utf8_lossy(&recent);
            if looks_like_prompt(&text) && quiet_since.elapsed() >= UNKNOWN_PROMPT_LIMIT {
                return stop(&mut child, "xcodes waited on a prompt wsctl does not know");
            }
            continue;
        }
        let count = match master.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => count,
        };
        quiet_since = Instant::now();
        if let Err(error) = echo.feed(&chunk[..count]) {
            return stop(
                &mut child,
                &format!("could not show xcodes output: {error}"),
            );
        }
        recent.extend_from_slice(&chunk[..count]);
        if recent.len() > RECENT_LIMIT {
            recent.drain(..recent.len() - RECENT_LIMIT);
        }
        let text = String::from_utf8_lossy(&recent).into_owned();
        if let Some((_, message)) = STOPPING_OUTPUT
            .iter()
            .find(|(needle, _)| text.contains(needle))
        {
            return stop(&mut child, message);
        }
        if !asks_for_code(&text) {
            continue;
        }
        let tail = String::from_utf8_lossy(&recent[recent.len().saturating_sub(PROMPT_TAIL)..])
            .into_owned();
        let description = format!(
            "xcodes needs the Apple ID two-factor code:%0A{}",
            pinentry::escape_capped(&tail, PROMPT_TAIL)
        );
        let mut code = match pinentry::ask(pinentry_program, "Workstation", &description, "Code:") {
            Ok(code) => code,
            Err(message) => {
                return stop(
                    &mut child,
                    &format!("could not read the two-factor code: {message}"),
                );
            }
        };
        code.push(b'\n');
        let written = master.write_all(&code).and_then(|()| master.flush());
        pinentry::wipe(&mut code);
        if let Err(error) = written {
            return stop(
                &mut child,
                &format!("could not hand the code to xcodes: {error}"),
            );
        }
        recent.clear();
    }
    let status = child.wait().context("could not run xcodes")?;
    if !status.success() {
        bail!("xcodes failed with {status}");
    }
    Ok(())
}
