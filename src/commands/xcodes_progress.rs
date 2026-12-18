use std::io::Write;

const STEP_PERCENT: f32 = 10.0;
const CURSOR_CONTROLS: [&str; 2] = ["\u{1b}[1A", "\u{1b}[K"];

#[derive(Default)]
pub struct Echo {
    line: Vec<u8>,
    after_return: bool,
    shown_step: Option<i32>,
}

impl Echo {
    pub fn feed(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        let mut stdout = std::io::stdout().lock();
        for &byte in bytes {
            match byte {
                b'\r' | b'\n' => {
                    let skip = byte == b'\n' && self.after_return;
                    self.after_return = byte == b'\r';
                    if !skip {
                        self.finish_line(&mut stdout)?;
                    }
                }
                _ => {
                    self.after_return = false;
                    self.line.push(byte);
                }
            }
        }
        let pending = String::from_utf8_lossy(&self.line);
        if looks_like_prompt(&pending) {
            write!(stdout, "{pending}")?;
            self.line.clear();
        }
        stdout.flush()
    }

    fn finish_line(&mut self, stdout: &mut impl Write) -> std::io::Result<()> {
        let mut text = String::from_utf8_lossy(&self.line).into_owned();
        self.line.clear();
        for control in CURSOR_CONTROLS {
            text = text.replace(control, "");
        }
        if text.trim().is_empty() {
            return Ok(());
        }
        if let Some(percent) = progress_percent(&text) {
            let step = (percent / STEP_PERCENT) as i32;
            if self.shown_step == Some(step) {
                return Ok(());
            }
            self.shown_step = Some(step);
        }
        writeln!(stdout, "{text}")
    }
}

pub fn looks_like_prompt(text: &str) -> bool {
    text.ends_with(": ")
        || text.ends_with("? ")
        || (text.ends_with(':') && text.contains("digit code"))
}

fn progress_percent(text: &str) -> Option<f32> {
    let before = text.split_once('%')?.0;
    let digits: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}
