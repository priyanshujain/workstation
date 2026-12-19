use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::request::Request;

const LONGEST_SILENCE: Duration = Duration::from_secs(90);
const RETRY_AFTER: Duration = Duration::from_secs(20);
const CLOSED: &str = "the connection closed";
const SSH_FAILED: i32 = 255;
const NO_COMMAND: i32 = 127;
const WRONG_USAGE: i32 = 2;

pub struct Remote {
    host: String,
    command: fn(&str) -> Command,
    link: Mutex<Link>,
    sessions: AtomicU64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Connecting,
    Connected,
    Offline(String),
}

enum Link {
    Unused,
    Open(Arc<Connection>),
    Closed { at: Instant, problem: String },
}

struct Connection {
    ssh: Mutex<Child>,
    input: Mutex<Option<ChildStdin>>,
    answered: AtomicBool,
    next: AtomicU64,
    waiting: Mutex<Waiting>,
}

enum Waiting {
    Open(HashMap<u64, mpsc::Sender<Reply>>),
    Closed(Option<String>),
}

enum Reply {
    Progress(String),
    Done(Result<Value, String>),
}

impl Remote {
    pub fn new(host: String) -> Self {
        Self::reached_by(host, ssh)
    }

    pub fn root_here() -> Self {
        Self::reached_by("this machine".into(), |_| {
            let wsctl = std::env::current_exe().unwrap_or_else(|_| "wsctl".into());
            let mut command = disk::elevation::as_root(&wsctl);
            command.arg("serve");
            command
        })
    }

    fn reached_by(host: String, command: fn(&str) -> Command) -> Self {
        Self {
            host,
            command,
            link: Mutex::new(Link::Unused),
            sessions: AtomicU64::new(0),
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn state(&self) -> State {
        let mut link = lock(&self.link);
        settle(&mut link);
        match &*link {
            Link::Unused => State::Connecting,
            Link::Open(connection) if connection.answered.load(Ordering::Relaxed) => {
                State::Connected
            }
            Link::Open(_) => State::Connecting,
            Link::Closed { problem, .. } => State::Offline(problem.clone()),
        }
    }

    pub fn ask(&self, request: &Request, progress: &dyn Fn(String)) -> Result<Value, String> {
        let connection = self.connection()?;
        let answer = connection.ask(request, progress);
        if request.can_repeat() && answer == Err(CLOSED.into()) && connection.ended_cleanly() {
            return self.connection()?.ask(request, progress);
        }
        answer
    }

    pub fn sessions(&self) -> u64 {
        self.sessions.load(Ordering::Relaxed)
    }

    fn connection(&self) -> Result<Arc<Connection>, String> {
        let mut link = lock(&self.link);
        settle(&mut link);
        match &*link {
            Link::Open(connection) => return Ok(connection.clone()),
            Link::Closed { at, problem } if at.elapsed() < RETRY_AFTER => {
                return Err(problem.clone());
            }
            _ => {}
        }
        match Connection::open((self.command)(&self.host), self.host.clone()) {
            Ok(connection) => {
                self.sessions.fetch_add(1, Ordering::Relaxed);
                *link = Link::Open(connection.clone());
                Ok(connection)
            }
            Err(error) => {
                let problem = format!("ssh did not start: {error}");
                *link = Link::Closed {
                    at: Instant::now(),
                    problem: problem.clone(),
                };
                Err(problem)
            }
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.hang_up();
        let _ = lock(&self.ssh).wait();
    }
}

impl Connection {
    fn open(mut command: Command, host: String) -> std::io::Result<Arc<Self>> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().expect("stdin is piped");
        let output = child.stdout.take().expect("stdout is piped");
        let errors = child.stderr.take().expect("stderr is piped");
        let connection = Arc::new(Self {
            ssh: Mutex::new(child),
            input: Mutex::new(Some(input)),
            answered: AtomicBool::new(false),
            next: AtomicU64::new(1),
            waiting: Mutex::new(Waiting::Open(HashMap::new())),
        });
        let last_error = std::thread::spawn(move || last_line(errors));
        let reading = Arc::downgrade(&connection);
        std::thread::spawn(move || {
            for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
                let Some(connection) = reading.upgrade() else {
                    break;
                };
                if let Ok(message) = serde_json::from_slice::<Value>(&line) {
                    connection.deliver(message);
                }
            }
            if let Some(connection) = reading.upgrade() {
                let last_error = last_error.join().unwrap_or_default();
                let problem = ending(&mut lock(&connection.ssh), last_error, &host);
                lock(&connection.waiting).close(problem);
            }
        });
        Ok(connection)
    }

    fn ask(&self, request: &Request, progress: &dyn Fn(String)) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut message = serde_json::to_value(request).map_err(|error| error.to_string())?;
        message["jsonrpc"] = "2.0".into();
        message["id"] = id.into();
        let (reply, replies) = mpsc::channel();
        match &mut *lock(&self.waiting) {
            Waiting::Open(waiting) => waiting.insert(id, reply),
            Waiting::Closed(problem) => return Err(closed(problem)),
        };
        if let Some(input) = &mut *lock(&self.input) {
            let _ = writeln!(input, "{message}");
        }
        loop {
            let reply = if request.takes_long() {
                replies.recv().map_err(|_| closed(&None))?
            } else {
                replies.recv_timeout(LONGEST_SILENCE).map_err(|_| {
                    self.hang_up();
                    "the device stopped answering".to_string()
                })?
            };
            match reply {
                Reply::Progress(text) => progress(text),
                Reply::Done(result) => return result,
            }
        }
    }

    fn ended_cleanly(&self) -> bool {
        matches!(*lock(&self.waiting), Waiting::Closed(None))
    }

    fn hang_up(&self) {
        lock(&self.input).take();
        let _ = lock(&self.ssh).kill();
    }

    fn deliver(&self, mut message: Value) {
        let (id, reply) = if message["method"] == "progress" {
            let text = message["params"]["text"].as_str().unwrap_or_default();
            (
                message["params"]["id"].as_u64(),
                Reply::Progress(text.to_string()),
            )
        } else {
            self.answered.store(true, Ordering::Relaxed);
            let result = match message["error"]["message"].as_str() {
                Some(problem) => Err(problem.to_string()),
                None => Ok(message["result"].take()),
            };
            (message["id"].as_u64(), Reply::Done(result))
        };
        let Some(id) = id else { return };
        if let Waiting::Open(waiting) = &mut *lock(&self.waiting) {
            let finished = matches!(reply, Reply::Done(_));
            if let Some(asker) = waiting.get(&id) {
                let _ = asker.send(reply);
            }
            if finished {
                waiting.remove(&id);
            }
        }
    }
}

impl Waiting {
    fn close(&mut self, problem: Option<String>) {
        let reason = closed(&problem);
        let previous = std::mem::replace(self, Self::Closed(problem));
        if let Self::Open(waiting) = previous {
            for asker in waiting.into_values() {
                let _ = asker.send(Reply::Done(Err(reason.clone())));
            }
        }
    }
}

fn settle(link: &mut Link) {
    let problem = match link {
        Link::Open(connection) => match &*lock(&connection.waiting) {
            Waiting::Closed(problem) => problem.clone(),
            Waiting::Open(_) => return,
        },
        _ => return,
    };
    *link = match problem {
        Some(problem) => Link::Closed {
            at: Instant::now(),
            problem,
        },
        None => Link::Unused,
    };
}

fn closed(problem: &Option<String>) -> String {
    problem.clone().unwrap_or_else(|| CLOSED.into())
}

fn ssh(host: &str) -> Command {
    let mut command = Command::new("ssh");
    command.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=3",
        "--",
        host,
        "wsctl",
        "serve",
    ]);
    command
}

fn ending(child: &mut Child, last_error: String, host: &str) -> Option<String> {
    let code = child.wait().ok().as_ref().and_then(ExitStatus::code);
    Some(match code {
        Some(0) => return None,
        Some(SSH_FAILED) if !last_error.is_empty() => last_error,
        Some(NO_COMMAND) => format!("wsctl is not installed on {host}"),
        Some(WRONG_USAGE) => format!("wsctl on {host} is too old, run wsctl apply there"),
        _ => closed(&None),
    })
}

fn last_line(errors: impl Read) -> String {
    BufReader::new(errors)
        .lines()
        .map_while(Result::ok)
        .filter(|line| !line.trim().is_empty())
        .last()
        .unwrap_or_default()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    fn ask(remote: &Remote) -> Result<Value, String> {
        remote.ask(&Request::TaskRows, &|_| {})
    }

    #[test]
    fn replies_reach_their_own_asker_past_login_noise_and_progress() {
        let remote = Remote::reached_by("there".into(), |_| {
            shell(
                r#"echo "Welcome!"; read first; read second
                echo '{"method":"progress","params":{"id":1,"text":"half"}}'
                echo '{"id":2,"error":{"message":"no"}}'
                echo '{"id":1,"result":"yes"}'; cat >/dev/null"#,
            )
        });
        assert_eq!(remote.state(), State::Connecting);

        let heard = Mutex::new(Vec::new());
        let mut results = std::thread::scope(|scope| {
            let askers = [(); 2].map(|()| {
                scope.spawn(|| remote.ask(&Request::TaskRows, &|text| lock(&heard).push(text)))
            });
            askers.map(|asker| asker.join().unwrap())
        });

        results.sort_by_key(Result::is_err);
        assert_eq!(results, [Ok("yes".into()), Err("no".into())]);
        assert_eq!(*lock(&heard), ["half"]);
        assert_eq!(remote.state(), State::Connected);
    }

    #[test]
    fn a_lost_machine_fails_the_waiting_request_and_is_not_dialled_again_at_once() {
        let remote = Remote::reached_by("there".into(), |_| {
            shell("read line; echo 'ssh: no route' >&2; exit 255")
        });

        assert_eq!(ask(&remote), Err("ssh: no route".into()));
        assert_eq!(remote.state(), State::Offline("ssh: no route".into()));
        assert_eq!(ask(&remote), Err("ssh: no route".into()));
    }

    #[test]
    fn an_idle_exit_is_not_an_outage() {
        let remote = Remote::reached_by("there".into(), |_| {
            shell(r#"read line; echo '{"id":1,"result":"yes"}'"#)
        });
        assert_eq!(ask(&remote), Ok("yes".into()));
        let first = match &*lock(&remote.link) {
            Link::Open(connection) => connection.clone(),
            _ => panic!("the link is open"),
        };
        while matches!(*lock(&first.waiting), Waiting::Open(_)) {
            std::thread::yield_now();
        }

        assert_eq!(ask(&remote), Ok("yes".into()));
    }

    #[test]
    fn a_request_the_old_process_never_read_is_asked_again_but_a_clean_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let once = folder.path().join("once").display().to_string();
        let remote = Remote::reached_by(once, |once| {
            shell(&format!(
                r#"[ -e {once} ] || {{ touch {once}; read line; exit 0; }}
                read line; echo '{{"id":1,"result":"yes"}}'; cat >/dev/null"#
            ))
        });
        assert_eq!(ask(&remote), Ok("yes".into()));
        assert_eq!(remote.sessions(), 2);

        let clean = Request::Clean {
            kind: "Logs".into(),
            paths: Vec::new(),
        };
        let quits = Remote::reached_by("there".into(), |_| shell("read line"));
        assert_eq!(quits.ask(&clean, &|_| {}), Err(CLOSED.into()));
        assert_eq!(quits.sessions(), 1);
    }

    #[test]
    fn an_old_wsctl_says_how_to_fix_it() {
        let remote = Remote::reached_by("there".into(), |_| shell("read line; exit 2"));
        assert_eq!(
            ask(&remote),
            Err("wsctl on there is too old, run wsctl apply there".into())
        );
    }
}
