use std::io::{BufRead, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::remote::Remote;
use crate::request::{Request, answer};

const UNKNOWN_METHOD: i32 = -32601;
const CHECK_EVERY: Duration = Duration::from_secs(3);
const UNTIL_IDLE: Duration = Duration::from_millis(50);
const LONGEST_IDLE: Duration = Duration::from_secs(15 * 60);
const FAILED: i32 = -32000;

pub fn serve(
    input: impl BufRead + Send + 'static,
    output: impl Write + Send,
    root: Option<Remote>,
    is_replaced: impl Fn() -> bool,
) {
    let (heard, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in input.split(b'\n').map_while(Result::ok) {
            if heard.send(line).is_err() {
                break;
            }
        }
    });
    let busy = AtomicUsize::new(0);
    let output = Mutex::new(output);
    let send = |message: Value| {
        let mut output = output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = writeln!(output, "{message}").and_then(|()| output.flush());
    };
    std::thread::scope(|scope| {
        let mut heard_at = Instant::now();
        let mut checked_at = Instant::now();
        let mut replaced = false;
        loop {
            let is_idle = busy.load(Ordering::Acquire) == 0;
            if !replaced && checked_at.elapsed() >= CHECK_EVERY {
                checked_at = Instant::now();
                replaced = is_replaced();
            }
            if is_idle && (replaced || heard_at.elapsed() >= LONGEST_IDLE) {
                break;
            }
            let pause = if replaced { UNTIL_IDLE } else { CHECK_EVERY };
            let line = match lines.recv_timeout(pause) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            heard_at = Instant::now();
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let id = message["id"].clone();
            let request = match Request::deserialize(message) {
                Ok(request) => request,
                Err(error) => {
                    send(failure(&id, UNKNOWN_METHOD, &error.to_string()));
                    continue;
                }
            };
            busy.fetch_add(1, Ordering::Relaxed);
            let (send, busy, root) = (&send, &busy, &root);
            scope.spawn(move || {
                let progress = |text: String| {
                    send(json!({
                        "jsonrpc": "2.0",
                        "method": "progress",
                        "params": { "id": id, "text": text },
                    }));
                };
                let found = match root {
                    Some(root) if request.reads_as_root() => root.ask(&request, &progress),
                    _ => answer(request, None, &progress),
                };
                send(match found {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                    Err(problem) => failure(&id, FAILED, &problem),
                });
                busy.fetch_sub(1, Ordering::Release);
            });
        }
    });
}

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
