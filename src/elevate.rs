use std::io::IsTerminal;
use std::os::unix::process::CommandExt;

use disk::elevation::{self, assignments, is_root};

pub fn rerun_as_root() {
    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if is_root() || !interactive {
        return;
    }
    let sudo = |args: &[&str]| {
        wsctl_core::privilege::sudo()
            .args(args)
            .status()
            .is_ok_and(|status| status.success())
    };
    let authorised = sudo(&[
        "-p",
        "Password to also measure root-owned folders: ",
        "true",
    ]) && sudo(&["-n", "true"]);
    if !authorised {
        eprintln!("Continuing without root: root-owned folders stay unmeasured.");
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let error = wsctl_core::privilege::sudo()
        .args(["-n", "--", "/usr/bin/env"])
        .args(assignments(|name| std::env::var_os(name)))
        .arg(exe)
        .args(std::env::args_os().skip(1))
        .exec();
    eprintln!("Continuing without root: {error}");
}

pub fn rerun_as_root_without_password() {
    if !elevation::without_password() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    match elevation::as_root(&exe)
        .args(std::env::args_os().skip(1))
        .status()
    {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => eprintln!("Continuing without root: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn the_users_home_and_path_reach_the_root_run_and_nothing_else_does() {
        let env = |name: &str| match name {
            "HOME" => Some(OsString::from("/home/u")),
            "PATH" => Some(OsString::from("/home/u/bin:/usr/bin")),
            "SSH_AUTH_SOCK" => Some(OsString::from("/tmp/agent")),
            _ => None,
        };

        assert_eq!(
            assignments(env),
            vec![
                OsString::from("HOME=/home/u"),
                OsString::from(format!("{}=/home/u/bin:/usr/bin", disk::owners::USER_PATH)),
            ]
        );
    }
}
