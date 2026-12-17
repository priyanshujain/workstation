use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::config::{Agent, Config, Session, Source};
use crate::process::Table;
use crate::running;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub agent: String,
    pub id: Option<String>,
    pub name: String,
    pub pid: Option<i32>,
    pub cwd: Option<PathBuf>,
    pub flags: String,
}

pub fn live(table: &Table, config: &Config) -> Vec<Live> {
    let running = running::agents(table, config);
    let mut found = Vec::new();
    for agent in &config.agents {
        let Some(session) = &agent.session else {
            continue;
        };
        let names = session.names.as_ref().map(names).unwrap_or_default();
        let mut locks = session.lock.as_deref().map(held_locks).unwrap_or_default();
        let processes = running
            .iter()
            .filter(|running| running.process.name == agent.command && !running.process.detached);
        for process in processes {
            let pid = process.process.pid;
            let recorded = session
                .record
                .as_ref()
                .and_then(|source| recorded(source, pid));
            let (id, name) = match recorded {
                Some((id, name)) => (Some(id), name),
                None => {
                    let own = locks.iter().position(|(holder, _)| *holder == pid);
                    let id = own.map(|index| locks.remove(index).1);
                    let name = id.as_ref().and_then(|id| names.get(id)).cloned();
                    (id, name)
                }
            };
            found.push(Live {
                agent: agent.command.clone(),
                id,
                name: name.unwrap_or_default(),
                pid: Some(pid),
                cwd: process.cwd.clone(),
                flags: kept_flags(session, &process.process.args),
            });
        }
        found.extend(locks.into_iter().map(|(_, id)| Live {
            agent: agent.command.clone(),
            name: names.get(&id).cloned().unwrap_or_default(),
            id: Some(id),
            pid: None,
            cwd: None,
            flags: String::new(),
        }));
    }
    found
}

fn kept_flags(session: &Session, args: &str) -> String {
    let kept: Vec<&str> = args
        .split_whitespace()
        .filter(|word| session.keep_flags.iter().any(|flag| flag == word))
        .collect();
    kept.join(" ")
}

pub fn resume_command(config: &Config, agent: &str, id: &str, flags: &str) -> Option<String> {
    let matches = |candidate: &&Agent| candidate.command == agent;
    let session: &Session = config.agents.iter().find(matches)?.session.as_ref()?;
    let mut words: Vec<String> = session
        .resume
        .iter()
        .map(|word| word.replace("{id}", id))
        .collect();
    words.extend((!flags.is_empty()).then(|| flags.to_string()));
    Some(words.join(" "))
}

fn recorded(source: &Source, pid: i32) -> Option<(String, Option<String>)> {
    let path = in_home(&source.file.replace("{pid}", &pid.to_string()));
    fields(source, &std::fs::read_to_string(path).ok()?)
}

fn names(source: &Source) -> HashMap<String, String> {
    std::fs::read_to_string(in_home(&source.file))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| fields(source, line))
        .filter_map(|(id, name)| Some((id, name?)))
        .collect()
}

fn fields(source: &Source, json: &str) -> Option<(String, Option<String>)> {
    let value: Value = serde_json::from_str(json).ok()?;
    let text = |pointer: &str| Some(value.pointer(pointer)?.as_str()?.to_string());
    Some((text(&source.id)?, text(&source.name)))
}

fn held_locks(template: &str) -> Vec<(i32, String)> {
    let path = in_home(template);
    let (Some(folder), Some(file)) = (path.parent(), path.file_name()) else {
        return Vec::new();
    };
    let file = file.to_string_lossy();
    let Some((before, after)) = file.split_once("{id}") else {
        return Vec::new();
    };
    let id = |path: &Path| {
        let name = path.file_name()?.to_str()?;
        let id = name.strip_prefix(before)?.strip_suffix(after)?;
        (!id.is_empty() && !id.starts_with('.')).then(|| id.to_string())
    };
    let locks: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| id(path).is_some())
        .collect();
    holders(&locks)
        .into_iter()
        .filter_map(|(pid, path)| Some((pid, id(&path)?)))
        .collect()
}

fn holders(files: &[PathBuf]) -> Vec<(i32, PathBuf)> {
    if files.is_empty() {
        return Vec::new();
    }
    if cfg!(target_os = "linux") {
        return linux_holders(files);
    }
    let out = Command::new("lsof")
        .args(["-w", "-Fpn", "--"])
        .args(files)
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    parse_lsof(&out)
}

fn parse_lsof(out: &str) -> Vec<(i32, PathBuf)> {
    let mut pid = None;
    let mut found = Vec::new();
    for line in out.lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value.parse().ok();
        } else if let (Some(pid), Some(path)) = (pid, line.strip_prefix('n')) {
            found.push((pid, PathBuf::from(path)));
        }
    }
    found
}

fn linux_holders(files: &[PathBuf]) -> Vec<(i32, PathBuf)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|pid| pid.parse().ok()) else {
            continue;
        };
        let open = std::fs::read_dir(entry.path().join("fd"));
        for fd in open.into_iter().flatten().flatten() {
            if let Ok(target) = std::fs::read_link(fd.path())
                && files.contains(&target)
            {
                found.push((pid, target));
            }
        }
    }
    found
}

fn in_home(path: &str) -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(path)
}
