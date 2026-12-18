use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const PINENTRIES: [&str; 4] = ["pinentry-mac", "pinentry-qt", "pinentry-gnome3", "pinentry"];
const MAX_LINE: usize = 1024;

pub fn find() -> Option<PathBuf> {
    if let Some(explicit) =
        std::env::var_os("WORKSTATION_PINENTRY").filter(|value| !value.is_empty())
    {
        return Some(PathBuf::from(explicit));
    }
    if let Some(packaged) = option_env!("WORKSTATION_PINENTRY_DEFAULT") {
        return Some(PathBuf::from(packaged));
    }
    let path = std::env::var_os("PATH")?;
    PINENTRIES.iter().find_map(|name| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

pub fn ask(
    pinentry: &Path,
    title: &str,
    description: &str,
    prompt: &str,
) -> Result<Vec<u8>, String> {
    let mut child = Command::new(pinentry)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", pinentry.display()))?;
    let result = converse(&mut child, title, description, prompt);
    let _ = child.wait();
    result
}

fn converse(
    child: &mut Child,
    title: &str,
    description: &str,
    prompt: &str,
) -> Result<Vec<u8>, String> {
    let mut session = Session {
        input: child.stdin.take().ok_or("pinentry has no stdin")?,
        output: child.stdout.take().ok_or("pinentry has no stdout")?,
    };
    session.expect_ok()?;
    session.request(&format!("SETTITLE {title}"))?;
    session.request(&format!("SETDESC {description}"))?;
    session.request(&format!("SETPROMPT {prompt}"))?;
    let pin = session.get_pin();
    let _ = session.send("BYE");
    pin
}

struct Session {
    input: ChildStdin,
    output: ChildStdout,
}

impl Session {
    fn send(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.input, "{line}")
            .and_then(|()| self.input.flush())
            .map_err(|e| format!("pinentry stopped listening: {e}"))
    }

    fn request(&mut self, line: &str) -> Result<(), String> {
        self.send(line)?;
        self.expect_ok()
    }

    fn expect_ok(&mut self) -> Result<(), String> {
        let mut data = Vec::new();
        let outcome = self.reply(&mut data);
        wipe(&mut data);
        outcome
    }

    fn get_pin(&mut self) -> Result<Vec<u8>, String> {
        self.send("GETPIN")?;
        let mut pin = Vec::with_capacity(MAX_LINE);
        match self.reply(&mut pin) {
            Ok(()) => Ok(pin),
            Err(e) => {
                wipe(&mut pin);
                Err(e)
            }
        }
    }

    fn reply(&mut self, data: &mut Vec<u8>) -> Result<(), String> {
        let mut line = Vec::with_capacity(MAX_LINE);
        let outcome = loop {
            line.clear();
            if let Err(e) = self.read_line(&mut line) {
                break Err(e);
            }
            if line == b"OK" || line.starts_with(b"OK ") {
                break Ok(());
            }
            if line.starts_with(b"ERR") {
                break Err(format!(
                    "pinentry refused: {}",
                    String::from_utf8_lossy(&line)
                ));
            }
            if let Some(escaped) = line.strip_prefix(b"D ") {
                unescape_into(escaped, data);
            }
        };
        wipe(&mut line);
        outcome
    }

    fn read_line(&mut self, line: &mut Vec<u8>) -> Result<(), String> {
        let mut byte = [0u8; 1];
        loop {
            match self.output.read(&mut byte) {
                Ok(0) => return Err("pinentry closed the connection".into()),
                Ok(_) if byte[0] == b'\n' => return Ok(()),
                Ok(_) if line.len() < MAX_LINE => line.push(byte[0]),
                Ok(_) => return Err("pinentry sent a line that is too long".into()),
                Err(e) => return Err(format!("could not read from pinentry: {e}")),
            }
        }
    }
}

pub fn escape_capped(text: &str, limit: usize) -> String {
    let full: String = text.chars().map(escape).collect();
    if full.len() <= limit {
        return full;
    }
    let mut capped = String::with_capacity(limit);
    for unit in text.chars().map(escape) {
        if capped.len() + unit.len() + "...".len() > limit {
            break;
        }
        capped.push_str(&unit);
    }
    capped.push_str("...");
    capped
}

fn escape(c: char) -> String {
    match c {
        c if c == '%' || (c as u32) < 0x20 => format!("%{:02X}", c as u32),
        c => c.to_string(),
    }
}

fn unescape_into(escaped: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < escaped.len() {
        let decoded = (escaped[i] == b'%')
            .then(|| escaped.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match decoded {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(escaped[i]);
                i += 1;
            }
        }
    }
}

pub fn wipe(buffer: &mut Vec<u8>) {
    buffer.fill(0);
    std::hint::black_box(&buffer);
    buffer.clear();
}
