use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use wsctl_core::pinentry;
use wsctl_core::privilege::{UNATTENDED, unattended};

const PART_LIMIT: usize = 400;

fn main() -> ExitCode {
    match ask() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("wsctl-askpass: {message}");
            ExitCode::FAILURE
        }
    }
}

fn ask() -> Result<(), String> {
    if unattended() {
        return Err(format!(
            "{UNATTENDED} is set, so no password dialog is shown"
        ));
    }
    let sudo = std::os::unix::process::parent_id();
    if !runs_as_sudo(sudo) {
        return Err("only sudo may ask for a password through wsctl-askpass".into());
    }
    if !graphical_session() {
        return Err(
            "no graphical session (WAYLAND_DISPLAY or DISPLAY) to show a password dialog in".into(),
        );
    }
    let command =
        process_field(sudo, "args").ok_or("could not read the command sudo wants to run")?;
    let requester = process_field(sudo, "ppid")
        .and_then(|pid| pid.parse().ok())
        .and_then(|pid| process_field(pid, "args"));
    let pinentry = pinentry::find().ok_or(
        "no pinentry found: set WORKSTATION_PINENTRY or put pinentry-mac, pinentry-qt, pinentry-gnome3 or pinentry on PATH",
    )?;
    let description = describe(&command, requester.as_deref());
    let mut pin = pinentry::ask(&pinentry, "Workstation", &description, "Password:")?;
    let written = write_pin(&pin);
    pinentry::wipe(&mut pin);
    written.map_err(|e| format!("could not hand the password to sudo: {e}"))
}

#[cfg(target_os = "macos")]
fn graphical_session() -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
fn graphical_session() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

fn runs_as_sudo(pid: u32) -> bool {
    let as_root = process_field(pid, "uid").is_some_and(|uid| uid == "0");
    let named_sudo = process_field(pid, "comm")
        .is_some_and(|comm| Path::new(&comm).file_name() == Some(OsStr::new("sudo")));
    as_root && named_sudo
}

fn process_field(pid: u32, field: &str) -> Option<String> {
    let out = Command::new("ps")
        .args(["-o", &format!("{field}="), "-p", &pid.to_string()])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !value.is_empty()).then_some(value)
}

fn describe(command: &str, requester: Option<&str>) -> String {
    let mut description = format!(
        "Workstation needs your password to run as root:%0A{}",
        pinentry::escape_capped(command, PART_LIMIT)
    );
    if let Some(requester) = requester {
        description.push_str("%0Arequested by: ");
        description.push_str(&pinentry::escape_capped(requester, PART_LIMIT));
    }
    description
}

fn write_pin(pin: &[u8]) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(pin)?;
    stdout.write_all(b"\n")?;
    stdout.flush()
}
