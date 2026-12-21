use std::collections::BTreeMap;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};

use crate::snapshot::{Socket, Transfer};

const COLUMNS_AFTER_PROCESS: usize = 8;
const GENERATION_FROM_END: usize = 6;
const EXPECTED_END: [&str; 13] = [
    "rxbytes",
    "txbytes",
    "rhiwat",
    "shiwat",
    "process:pid",
    "state",
    "options",
    "gencnt",
    "flags",
    "flags1",
    "usecnt",
    "rtncnt",
    "fltrs",
];
const LOOPBACK: [&str; 3] = ["127.", "::1.", "localhost."];

pub fn sockets() -> Result<BTreeMap<u64, Socket>> {
    let output = Command::new("/usr/sbin/netstat")
        .arg("-anvb")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("cannot start netstat")?;
    ensure!(
        output.status.success(),
        "netstat failed with {}",
        output.status
    );
    parse(&String::from_utf8_lossy(&output.stdout))
}

fn parse(text: &str) -> Result<BTreeMap<u64, Socket>> {
    ensure!(
        text.lines().any(|header| {
            let columns: Vec<&str> = header.split_whitespace().collect();
            columns.first() == Some(&"Proto") && columns.ends_with(&EXPECTED_END)
        }),
        "netstat printed columns this version does not know"
    );
    Ok(text
        .lines()
        .filter(|line| line.starts_with("tcp") || line.starts_with("udp"))
        .filter_map(socket)
        .collect())
}

fn socket(line: &str) -> Option<(u64, Socket)> {
    let columns: Vec<&str> = line.split_whitespace().collect();
    let bytes_at = if columns.first()?.starts_with("tcp") {
        6
    } else {
        5
    };
    let process_end = columns.len().checked_sub(COLUMNS_AFTER_PROCESS)?;
    let process = columns.get(bytes_at + 4..process_end)?.join(" ");
    let pid = process.rsplit_once(':')?.1.parse().ok()?;
    let generation = columns[columns.len() - GENERATION_FROM_END];
    let local_only = columns[3..5]
        .iter()
        .any(|address| LOOPBACK.iter().any(|prefix| address.starts_with(prefix)));
    if local_only {
        return None;
    }
    let socket = Socket {
        pid,
        bytes: Transfer {
            received: columns.get(bytes_at)?.parse().ok()?,
            sent: columns.get(bytes_at + 1)?.parse().ok()?,
        },
    };
    Some((u64::from_str_radix(generation, 16).ok()?, socket))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "Active Internet connections (including servers)\nProto Recv-Q Send-Q  Local Address          Foreign Address        (state)          rxbytes      txbytes  rhiwat  shiwat          process:pid    state  options           gencnt    flags   flags1 usecnt rtncnt fltrs\n";

    #[test]
    fn each_socket_keeps_its_bytes_pid_and_generation() {
        let text = format!(
            "{HEADER}kctl 0 0 1 2 com.apple.x\ntcp4 0 0 10.0.0.2.5000 1.2.3.4.443 ESTABLISHED 900 80 131072 131072 Brave Browser He:42 00102 00000008 00000000000000ff 00080083 04000900 2 0 000000\nudp4 0 0 *.5353 *.* 258 99 786896 9216 adb:7 00100 00000204 0000000000000010 00000001 04000800 1 0 000002\ntcp4 0 0 127.0.0.1.80 127.0.0.1.5001 ESTABLISHED 5 5 1 1 web:9 00102 00000008 0000000000000011 00080083 04000900 2 0 000000\n"
        );
        let found = parse(&text).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!((found[&255].pid, found[&255].bytes.received), (42, 900));
        assert_eq!((found[&16].pid, found[&16].bytes.sent), (7, 99));
        assert!(parse("Active\nProto Recv-Q\n").is_err());
    }
}
