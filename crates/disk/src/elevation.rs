use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

const KEPT: [&str; 10] = [
    "HOME",
    "TMPDIR",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "HOMEBREW_PREFIX",
    "TERM",
    "TERM_PROGRAM",
    "COLORTERM",
    "LANG",
];

pub fn is_root() -> bool {
    // SAFETY: geteuid cannot fail and reads no memory we pass in.
    unsafe { libc::geteuid() == 0 }
}

/// Linux only: on macOS a root walk from a background job can still raise a permission dialog.
pub fn without_password() -> bool {
    cfg!(target_os = "linux")
        && !is_root()
        && Command::new("sudo")
            .args(["-n", "true"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
}

pub fn as_root(program: &Path) -> Command {
    let mut command = Command::new("sudo");
    command
        .args(["-n", "--", "/usr/bin/env"])
        .args(assignments(|name| std::env::var_os(name)));
    if let Some(path) = std::env::var_os("PATH") {
        command.arg(assignment("PATH", path));
    }
    command.arg(program);
    command
}

pub fn assignments(var: impl Fn(&str) -> Option<OsString>) -> Vec<OsString> {
    let path = var("PATH").map(|path| assignment(crate::owners::USER_PATH, path));
    KEPT.iter()
        .filter_map(|name| Some(assignment(name, var(name)?)))
        .chain(path)
        .collect()
}

fn assignment(name: &str, value: OsString) -> OsString {
    let mut assignment = OsString::from(name);
    assignment.push("=");
    assignment.push(value);
    assignment
}
