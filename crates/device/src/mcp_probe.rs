use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"workstation","version":"1"}}}"#;
const POLL: Duration = Duration::from_millis(50);
const DRAIN: Duration = Duration::from_secs(1);
const GRACE: Duration = Duration::from_secs(1);
const PROCESS_LIST_LIMIT: Duration = Duration::from_secs(5);
const LONGEST_REASON: usize = 200;
const SHORTEST_SECRET: usize = 4;
const SHORTEST_SECRET_WORD: usize = 8;
const LARGEST_LINE: u64 = 1 << 20;
const KEPT_LINES: usize = 500;

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[derive(Hash)]
pub struct Server {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Outcome {
    Healthy,
    Failed { reason: String },
    Silent { seconds: u64 },
}

enum Line {
    Out(String),
    Err(String),
    OutClosed,
}

pub fn stop_on_termination() {
    extern "C" fn interrupt(_: libc::c_int) {
        INTERRUPTED.store(true, Ordering::Relaxed);
    }
    let handler = interrupt as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }
}

pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed)
}

pub fn probe(server: &Server, search_path: &OsString, limit: Duration) -> Outcome {
    let (mut child, _stdin, lines) = match start(server, search_path) {
        Ok(started) => started,
        Err(error) => {
            return Outcome::Failed {
                reason: match error.kind() {
                    std::io::ErrorKind::NotFound => {
                        format!("command not found: {}", server.command)
                    }
                    _ => format!("could not start {}: {error}", server.command),
                },
            };
        }
    };
    let outcome = answer(&mut child, &lines, limit);
    stop(&mut child);
    match outcome {
        Outcome::Failed { reason } => Outcome::Failed {
            reason: shortened(&redacted(reason, server)),
        },
        other => other,
    }
}

fn start(
    server: &Server,
    search_path: &OsString,
) -> std::io::Result<(Child, std::io::PipeWriter, Receiver<Line>)> {
    let (stdin, mut request) = std::io::pipe()?;
    writeln!(request, "{INITIALIZE}")?;
    let mut command = Command::new(&server.command);
    command
        .args(&server.args)
        .env("PATH", search_path)
        .envs(&server.env)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    if let Some(home) = dirs::home_dir() {
        command.current_dir(home);
    }
    let mut child = command.spawn()?;
    let (sender, lines) = mpsc::channel();
    read_lines(child.stdout.take(), sender.clone(), Line::Out, true);
    read_lines(child.stderr.take(), sender, Line::Err, false);
    Ok((child, request, lines))
}

fn read_lines(
    stream: Option<impl Read + Send + 'static>,
    sender: Sender<Line>,
    wrap: fn(String) -> Line,
    announce_end: bool,
) {
    let Some(stream) = stream else {
        return;
    };
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut bytes = Vec::new();
        while let Ok(1..) = (&mut reader)
            .take(LARGEST_LINE)
            .read_until(b'\n', &mut bytes)
        {
            let line = String::from_utf8_lossy(&bytes).trim_end().to_string();
            if sender.send(wrap(line)).is_err() {
                return;
            }
            bytes.clear();
        }
        if announce_end {
            let _ = sender.send(Line::OutClosed);
        }
    });
}

fn answer(child: &mut Child, lines: &Receiver<Line>, limit: Duration) -> Outcome {
    let deadline = Instant::now() + limit;
    let mut errors = Vec::new();
    let mut chatter = Vec::new();
    let mut ending: Option<Instant> = None;
    loop {
        match lines.recv_timeout(POLL) {
            Ok(Line::Out(line)) => match response(&line) {
                Some(outcome) => return outcome,
                None => keep(&mut chatter, line),
            },
            Ok(Line::Err(line)) => keep(&mut errors, line),
            Ok(Line::OutClosed) => {
                ending.get_or_insert_with(|| Instant::now() + DRAIN);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(POLL),
        }
        let exited = child.try_wait().ok().flatten();
        if exited.is_some() {
            ending.get_or_insert_with(|| Instant::now() + DRAIN);
        }
        if ending.is_some_and(|at| Instant::now() >= at) {
            let how = match exited.and_then(|status| status.code()) {
                Some(code) => format!("exited with status {code} before it answered"),
                None => "stopped before it answered".into(),
            };
            let reason = useful_line(&errors)
                .or_else(|| useful_line(&chatter))
                .unwrap_or(how);
            return Outcome::Failed { reason };
        }
        if Instant::now() >= deadline || interrupted() {
            return Outcome::Silent {
                seconds: limit.as_secs(),
            };
        }
    }
}

fn keep(lines: &mut Vec<String>, line: String) {
    if lines.len() == KEPT_LINES {
        lines.remove(0);
    }
    lines.push(line);
}

fn response(line: &str) -> Option<Outcome> {
    let message: Value = serde_json::from_str(line).ok()?;
    if message["id"] != 1 {
        return None;
    }
    if message.get("result").is_some() {
        return Some(Outcome::Healthy);
    }
    let error = message.get("error")?;
    Some(Outcome::Failed {
        reason: error["message"]
            .as_str()
            .unwrap_or("answered initialize with an error")
            .to_string(),
    })
}

fn useful_line(lines: &[String]) -> Option<String> {
    let outside_traces = || {
        lines.iter().rev().filter(|line| {
            let text = line.trim();
            !(text.is_empty()
                || line.starts_with(char::is_whitespace)
                || text.starts_with("Node.js v")
                || matches!(text, "^" | "}" | "{"))
        })
    };
    let names_an_error = |line: &&String| {
        line.split_whitespace()
            .next()
            .is_some_and(|word| word.to_lowercase().ends_with("error:"))
    };
    outside_traces()
        .find(names_an_error)
        .or_else(|| outside_traces().find(|line| line.to_lowercase().contains("error")))
        .or_else(|| outside_traces().next())
        .map(|line| line.trim().to_string())
}

fn redacted(reason: String, server: &Server) -> String {
    let values = server
        .env
        .values()
        .map(String::as_str)
        .filter(|value| value.len() >= SHORTEST_SECRET);
    let arguments = server
        .args
        .iter()
        .filter_map(|arg| match arg.split_once('=') {
            Some((_, value)) => Some(value),
            None => (!arg.starts_with('-')).then_some(arg.as_str()),
        });
    let words = server
        .env
        .values()
        .chain(&server.args)
        .flat_map(|text| text.split_whitespace())
        .filter(|word| !word.starts_with('-'))
        .filter(|word| word.len() >= SHORTEST_SECRET_WORD);
    let mut secrets: Vec<&str> = values
        .chain(arguments.filter(|value| value.len() >= SHORTEST_SECRET))
        .chain(words)
        .collect();
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets
        .into_iter()
        .fold(reason, |text, secret| text.replace(secret, "[hidden]"))
}

fn shortened(reason: &str) -> String {
    reason.chars().take(LONGEST_REASON).collect()
}

fn stop(child: &mut Child) {
    let group = child.id() as i32;
    let started = descendants(child.id());
    let signal = |signal: i32| {
        // SAFETY: kill takes plain integers; these processes descend from our own child.
        unsafe {
            libc::kill(-group, signal);
            for pid in &started {
                libc::kill(*pid, signal);
            }
        }
    };
    signal(libc::SIGTERM);
    let deadline = Instant::now() + GRACE;
    while Instant::now() < deadline && !matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
        std::thread::sleep(POLL);
    }
    signal(libc::SIGKILL);
    let _ = child.wait();
}

fn descendants(parent: u32) -> Vec<i32> {
    let Ok(listed) =
        wsctl_core::deadline::output("ps", &["-A", "-o", "pid=,ppid="], PROCESS_LIST_LIMIT)
    else {
        return Vec::new();
    };
    let processes: Vec<(i32, i32)> = listed
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().map(str::parse);
            Some((fields.next()?.ok()?, fields.next()?.ok()?))
        })
        .collect();
    let mut family = vec![parent as i32];
    let mut next = 0;
    while let Some(&known) = family.get(next) {
        family.extend(
            processes
                .iter()
                .filter(|(_, ppid)| *ppid == known)
                .map(|(pid, _)| *pid),
        );
        next += 1;
    }
    family.split_off(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Server {
        Server {
            command: "sh".into(),
            args: vec!["-c".into(), script.into()],
            env: BTreeMap::from([("TOKEN".into(), "s3cret-value".into())]),
        }
    }

    fn run(server: &Server, seconds: u64) -> Outcome {
        let path = std::env::var_os("PATH").unwrap_or_default();
        probe(server, &path, Duration::from_secs(seconds))
    }

    #[test]
    fn a_server_that_answers_initialize_is_healthy() {
        let server = shell(r#"read line; echo '{"jsonrpc":"2.0","id":1,"result":{}}'; sleep 30"#);

        assert_eq!(run(&server, 10), Outcome::Healthy);
    }

    #[test]
    fn a_crash_reports_its_error_without_the_stack_or_the_secrets() {
        let server = shell(
            r#"printf 'throw new Error(\n  ^\nError: bad token %s\n    at main (cli.js:1)\nNode.js v24\n' "$TOKEN" >&2; exit 1"#,
        );

        assert_eq!(
            run(&server, 10),
            Outcome::Failed {
                reason: "Error: bad token [hidden]".into()
            }
        );
    }

    #[test]
    fn a_silent_server_times_out_and_leaves_no_process_behind() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("child");
        let server = shell(&format!("sleep 30 & echo $! > '{}'; wait", file.display()));

        assert_eq!(run(&server, 1), Outcome::Silent { seconds: 1 });

        let pid: i32 = std::fs::read_to_string(file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        // SAFETY: signal 0 only asks whether the process exists.
        assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    }

    #[test]
    fn a_missing_command_says_so() {
        let server = Server {
            command: "/nonexistent/mcp-server".into(),
            args: Vec::new(),
            env: BTreeMap::new(),
        };

        assert_eq!(
            run(&server, 1),
            Outcome::Failed {
                reason: "command not found: /nonexistent/mcp-server".into()
            }
        );
    }
}
