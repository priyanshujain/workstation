use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde::Deserialize;

pub const TASK: &str = "remote-docker";

const LONGEST_WAIT: Duration = Duration::from_secs(2);
const STALLED: &str = "503";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub host: String,
    pub silent_seconds: u64,
    pub problem: String,
}

pub fn health() -> Option<Health> {
    serde_json::from_str(answer()?.split_once("\r\n\r\n")?.1).ok()
}

pub(crate) fn responds() -> bool {
    answer().is_some_and(|answer| answer.split_whitespace().nth(1) != Some(STALLED))
}

fn answer() -> Option<String> {
    let socket = wsctl_core::paths::home().join(".docker/run/docker.sock");
    let mut proxy = UnixStream::connect(socket).ok()?;
    proxy.set_write_timeout(Some(LONGEST_WAIT)).ok()?;
    proxy.set_read_timeout(Some(LONGEST_WAIT)).ok()?;
    proxy
        .write_all(b"GET /workstation/health HTTP/1.0\r\nHost: docker\r\n\r\n")
        .ok()?;
    let mut answer = String::new();
    proxy.read_to_string(&mut answer).ok()?;
    Some(answer)
}
