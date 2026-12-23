use std::ffi::OsString;
use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

const POLL: Duration = Duration::from_millis(50);
const DRAIN: Duration = Duration::from_secs(2);
const LARGEST_OUTPUT: usize = 64 << 20;

static FINISH_BY: OnceLock<Instant> = OnceLock::new();
static SEARCH_PATH: OnceLock<OsString> = OnceLock::new();

pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

enum Chunk {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    Closed,
}

pub fn use_search_path(path: OsString) {
    let _ = SEARCH_PATH.set(path);
}

pub fn search_path() -> OsString {
    SEARCH_PATH
        .get()
        .cloned()
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default()
}

pub fn finish_all_within(limit: Duration) {
    let _ = FINISH_BY.set(Instant::now() + limit);
}

pub fn left(limit: Duration) -> Duration {
    FINISH_BY.get().map_or(limit, |end| {
        limit.min(end.saturating_duration_since(Instant::now()))
    })
}

pub fn run(command: &mut Command, limit: Duration) -> Result<Finished> {
    let limit = left(limit);
    let program = command.get_program().to_string_lossy().into_owned();
    if let Some(path) = SEARCH_PATH.get() {
        command.env("PATH", path);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {program}"))?;
    let (sender, chunks) = mpsc::channel();
    read_into(child.stdout.take(), sender.clone(), Chunk::Stdout);
    read_into(child.stderr.take(), sender, Chunk::Stderr);

    let mut finished = Finished {
        status: ExitStatus::default(),
        stdout: Vec::new(),
        stderr: Vec::new(),
    };
    let mut open = 2;
    let deadline = Instant::now() + limit;
    finished.status = loop {
        collect(&chunks, &mut finished, &mut open, POLL);
        if finished.stdout.len() + finished.stderr.len() > LARGEST_OUTPUT {
            stop(&mut child);
            bail!("{program} printed more than {} MB", LARGEST_OUTPUT >> 20);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() > deadline => {
                stop(&mut child);
                bail!("{program} did not finish within {}s", limit.as_secs());
            }
            Ok(None) => {}
            Err(error) => {
                stop(&mut child);
                return Err(error).with_context(|| format!("lost track of {program}"));
            }
        }
    };
    let drained_by = Instant::now() + DRAIN;
    while open > 0
        && Instant::now() < drained_by
        && finished.stdout.len() + finished.stderr.len() <= LARGEST_OUTPUT
    {
        collect(&chunks, &mut finished, &mut open, POLL);
    }
    Ok(finished)
}

pub fn head_status(url: &str) -> Result<u16> {
    let mut command = Command::new("curl");
    command
        .args(["--disable", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--head", "--silent", "--show-error", "--location"])
        .args(["--max-time", "60", "--output", "/dev/null"])
        .args(["--write-out", "%{http_code}"])
        .arg(url);
    let out = run(&mut command, Duration::from_secs(90))?;
    if !out.status.success() {
        bail!("{url}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .with_context(|| format!("{url} sent no status"))
}

pub fn output(program: &str, args: &[&str], limit: Duration) -> Result<String> {
    let out = run(Command::new(program).args(args), limit)?;
    if !out.status.success() {
        bail!(
            "{program} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read_into(
    stream: Option<impl Read + Send + 'static>,
    sender: Sender<Chunk>,
    wrap: fn(Vec<u8>) -> Chunk,
) {
    let Some(mut stream) = stream else {
        let _ = sender.send(Chunk::Closed);
        return;
    };
    std::thread::spawn(move || {
        let mut buffer = [0; 8192];
        while let Ok(read @ 1..) = stream.read(&mut buffer) {
            if sender.send(wrap(buffer[..read].to_vec())).is_err() {
                return;
            }
        }
        let _ = sender.send(Chunk::Closed);
    });
}

fn collect(chunks: &Receiver<Chunk>, finished: &mut Finished, open: &mut u8, wait: Duration) {
    let until = Instant::now() + wait;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match chunks.recv_timeout(left) {
            Ok(Chunk::Stdout(bytes)) => finished.stdout.extend(bytes),
            Ok(Chunk::Stderr(bytes)) => finished.stderr.extend(bytes),
            Ok(Chunk::Closed) => *open = open.saturating_sub(1),
            Err(RecvTimeoutError::Timeout) => return,
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::sleep(left);
                return;
            }
        }
        if finished.stdout.len() + finished.stderr.len() > LARGEST_OUTPUT {
            return;
        }
    }
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}
