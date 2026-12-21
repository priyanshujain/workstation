use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};

use crate::snapshot::Transfer;

const LONGEST_RUN: Duration = Duration::from_secs(10);
const HEADER: &str = ",bytes_in,bytes_out,";

pub fn by_process() -> Result<BTreeMap<u32, Transfer>> {
    let mut nettop = Command::new("/usr/bin/nettop")
        .args(["-P", "-n", "-x", "-L", "1", "-J", "bytes_in,bytes_out"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start nettop")?;
    let mut output = nettop.stdout.take().context("nettop has no output")?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = sender.send(output.read_to_string(&mut text).map(|_| text));
    });
    let text = receiver.recv_timeout(LONGEST_RUN);
    if text.is_err() {
        nettop.kill()?;
    }
    let status = nettop.wait()?;
    let text = text.context("nettop did not finish in time")??;
    ensure!(status.success(), "nettop failed with {status}");
    parse(&text)
}

fn parse(text: &str) -> Result<BTreeMap<u32, Transfer>> {
    let mut lines = text.lines();
    ensure!(
        lines.next() == Some(HEADER),
        "nettop printed columns this version does not know"
    );
    let mut found: BTreeMap<u32, Transfer> = BTreeMap::new();
    for line in lines {
        let fields: Vec<&str> = line.split(',').collect();
        let [name, received, sent, ..] = fields[..] else {
            continue;
        };
        let pid = name.rsplit_once('.').and_then(|(_, pid)| pid.parse().ok());
        if let (Some(pid), Ok(received), Ok(sent)) =
            (pid, received.parse::<u64>(), sent.parse::<u64>())
        {
            let transfer = found.entry(pid).or_default();
            transfer.received += received;
            transfer.sent += sent;
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_belong_to_the_pid_after_the_last_dot() {
        let text = format!("{HEADER}\nWeb Helper.app.42,900,80,\nidle.7,,,\n");
        let found = parse(&text).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[&42].received, 900);
        assert!(parse(",bytes_in,\n").is_err());
    }
}
