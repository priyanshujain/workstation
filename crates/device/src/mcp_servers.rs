use std::collections::BTreeMap;
use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::attention::Item;
pub use crate::mcp_probe::Outcome;
use crate::mcp_probe::{self, Server};

const ANSWER_LIMIT: Duration = Duration::from_secs(30);
const PAGE: &str = "job-mcp";

#[derive(Debug, Serialize, Deserialize)]
pub struct Checked {
    pub name: String,
    definition: u64,
    pub outcome: Outcome,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Report {
    pub servers: Vec<Checked>,
}

pub fn check(search_path: OsString) -> Result<Report> {
    mcp_probe::stop_on_termination();
    let configured = configured()?;
    let servers = std::thread::scope(|scope| {
        let probes: Vec<_> = configured
            .iter()
            .map(|(name, server)| {
                let search_path = &search_path;
                scope.spawn(move || Checked {
                    name: name.clone(),
                    definition: fingerprint(server),
                    outcome: mcp_probe::probe(server, search_path, ANSWER_LIMIT),
                })
            })
            .collect();
        probes
            .into_iter()
            .filter_map(|probe| probe.join().ok())
            .collect()
    });
    ensure!(
        !mcp_probe::interrupted(),
        "stopped before every server was checked"
    );
    let report = Report { servers };
    save(&report)?;
    Ok(report)
}

pub fn items() -> Vec<Item> {
    match configured().and_then(|configured| Ok((configured, load()?))) {
        Ok((configured, report)) => of_report(&configured, &report),
        Err(error) => vec![unchecked(format!("{error:#}."))],
    }
}

fn of_report(configured: &BTreeMap<String, Server>, report: &Report) -> Vec<Item> {
    let mut items = Vec::new();
    let mut missing = Vec::new();
    for (name, server) in configured {
        let definition = fingerprint(server);
        let checked = report
            .servers
            .iter()
            .find(|checked| checked.name == *name && checked.definition == definition);
        match checked.map(|checked| &checked.outcome) {
            None => missing.push(name.as_str()),
            Some(Outcome::Healthy) => {}
            Some(Outcome::Failed { reason }) => items.push(broken(
                format!("MCP server {name} cannot start"),
                reason.clone(),
            )),
            Some(Outcome::Silent { seconds }) => items.push(broken(
                format!("MCP server {name} did not answer"),
                format!("No reply to initialize within {seconds}s."),
            )),
        }
    }
    if !missing.is_empty() {
        items.push(unchecked(format!("Not checked: {}.", missing.join(", "))));
    }
    items
}

fn broken(title: String, detail: String) -> Item {
    Item {
        urgent: true,
        title,
        detail,
        action: "Fix the cause, then run MCP servers again".into(),
        page: PAGE.into(),
        kind: "failed",
        url: None,
        rank: 1,
    }
}

fn unchecked(detail: String) -> Item {
    Item {
        urgent: false,
        title: "MCP servers were not checked".into(),
        detail,
        action: "Run MCP servers now".into(),
        page: PAGE.into(),
        kind: "skipped",
        url: None,
        rank: 4,
    }
}

fn configured() -> Result<BTreeMap<String, Server>> {
    let path = dirs::home_dir()
        .context("there is no home folder")?
        .join(".claude.json");
    let raw = match std::fs::read(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        raw => raw.with_context(|| format!("could not read {}", path.display()))?,
    };
    let config: Value = serde_json::from_slice(&raw)
        .with_context(|| format!("could not parse {}", path.display()))?;
    Ok(stdio_servers(&config))
}

fn stdio_servers(config: &Value) -> BTreeMap<String, Server> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    config["mcpServers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, entry)| matches!(entry["type"].as_str(), None | Some("stdio")))
        .filter_map(|(name, entry)| {
            let server = Server {
                command: entry["command"].as_str()?.to_string(),
                args: entry["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(text)
                    .collect(),
                env: entry["env"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(key, value)| (key.clone(), text(value)))
                    .collect(),
            };
            Some((name.clone(), server))
        })
        .collect()
}

fn fingerprint(server: &Server) -> u64 {
    let mut hasher = DefaultHasher::new();
    server.hash(&mut hasher);
    hasher.finish()
}

fn path() -> PathBuf {
    wsctl_core::paths::state("mcp.json")
}

fn load() -> Result<Report> {
    let path = path();
    let raw = match std::fs::read(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Report::default()),
        raw => raw.with_context(|| format!("could not read {}", path.display()))?,
    };
    serde_json::from_slice(&raw).with_context(|| format!("could not parse {}", path.display()))
}

fn save(report: &Report) -> Result<()> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("partial");
    std::fs::write(&partial, serde_json::to_vec_pretty(report)?)
        .and_then(|()| std::fs::rename(&partial, &path))
        .with_context(|| format!("could not write {}", path.display()))
}
