use std::collections::{HashMap, HashSet};
use std::time::Duration;

use agents::process::Table;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use share_engine::{Pane, Server};

use crate::{Closed, Store, TERMINAL, config, now, resume_command};

const CLEAR_LINE: char = '\u{15}';
const SHELLS_READY_SECS: u64 = 20;
const SHELL_START: Duration = Duration::from_secs(2);
const LONGEST_LABEL: usize = 128;

pub struct Resumed {
    pub lost: Closed,
    pub in_new_tab: bool,
}

pub fn resume_rex(store: &Store) -> Result<Vec<Resumed>> {
    let Some(server) = share_engine::server()? else {
        return Ok(Vec::new());
    };
    let table = Table::snapshot();
    let started = now().saturating_sub(age(&table, &server));
    let panes = share_engine::list_panes()?.unwrap_or_default();
    let agents = agents::config::load()?;
    let running = agents::sessions::live(&table, &agents)
        .into_iter()
        .filter_map(|live| live.id)
        .collect();
    let lost = store.lost_before(TERMINAL, started)?;
    store.mark_resumed(&server.instance_id)?;
    let mut sessions: HashMap<String, String> = panes
        .iter()
        .map(|pane| {
            let tab = &pane.tab;
            (tab.session_label.clone(), tab.session_id.clone())
        })
        .collect();
    let mut done = Vec::new();
    for (lost, pane) in match_panes(lost, &panes, &running, &shells()) {
        let Some(command) = resume_command(&agents, &lost.tab) else {
            continue;
        };
        match pane {
            Some(pane) => type_command(&pane.tab.session_id, &pane.tab.block_id, &command)?,
            None => {
                let (session_id, block_id) = open_tab(&lost, &mut sessions)?;
                std::thread::sleep(SHELL_START);
                type_command(&session_id, &block_id, &command)?;
            }
        }
        done.push(Resumed {
            in_new_tab: pane.is_none(),
            lost,
        });
    }
    Ok(done)
}

fn match_panes<'a>(
    lost: Vec<Closed>,
    panes: &'a [Pane],
    running: &HashSet<String>,
    shells: &HashSet<String>,
) -> Vec<(Closed, Option<&'a Pane>)> {
    lost.into_iter()
        .filter(|lost| {
            let id = lost.tab.session.as_ref();
            id.is_some_and(|id| !running.contains(id))
        })
        .map(|lost| {
            let pane = panes
                .iter()
                .find(|pane| pane.tab.block_id == lost.tab.pane && shells.contains(&pane.program));
            (lost, pane)
        })
        .collect()
}

fn open_tab(lost: &Closed, sessions: &mut HashMap<String, String>) -> Result<(String, String)> {
    let place = &lost.tab.place;
    let label = place
        .split_once(" / ")
        .map_or(place.as_str(), |(label, _)| label);
    let window = json!({
        "window_label": lost.tab.title.chars().take(LONGEST_LABEL).collect::<String>(),
        "layout": {"block": {"flavor": "com.superlogical.terminal.shell", "label": "shell"}},
    });
    if let Some(session_id) = sessions.get(label) {
        let mut request = window;
        request["session_id"] = json!(session_id);
        request["focus"] = json!(false);
        let reply = share_engine::rex_call(session_id, "session.new_window", request)?;
        return Ok((session_id.clone(), first_block(&reply)?));
    }
    let request = json!({"label": label, "initial_windows": [window]});
    let reply = share_engine::rex_server_call("session.create", request)?;
    let session_id = reply["session_id"]
        .as_str()
        .context("Rex returned no session")?
        .to_string();
    let block_id = first_block(&reply["initial_windows"][0])?;
    sessions.insert(label.to_string(), session_id.clone());
    Ok((session_id, block_id))
}

fn first_block(window: &Value) -> Result<String> {
    let block = window["block_ids"][0].as_str();
    Ok(block.context("Rex returned no pane")?.to_string())
}

pub fn resume_rex_after_restart(store: &Store) -> Result<Vec<Resumed>> {
    if !config::load()?.rex.resume {
        return Ok(Vec::new());
    }
    let Some(server) = share_engine::server()? else {
        return Ok(Vec::new());
    };
    if store.was_resumed(&server.instance_id)?
        || age(&Table::snapshot(), &server) < SHELLS_READY_SECS
    {
        return Ok(Vec::new());
    }
    resume_rex(store)
}

fn age(table: &Table, server: &Server) -> u64 {
    table
        .processes
        .get(&server.pid)
        .map_or(0, |process| process.elapsed_secs)
}

fn type_command(session_id: &str, block_id: &str, command: &str) -> Result<()> {
    share_engine::rex_call(
        session_id,
        "com.superlogical.terminal.write",
        json!({
            "session_id": session_id,
            "block_id": block_id,
            "args": {"data": format!("{CLEAR_LINE}{command}\r")},
        }),
    )?;
    Ok(())
}

fn shells() -> HashSet<String> {
    std::fs::read_to_string("/etc/shells")
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with('/'))
        .filter_map(|line| Some(line.rsplit('/').next()?.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tab;

    fn pane(block_id: &str, program: &str) -> Pane {
        Pane {
            tab: share_engine::Tab {
                session_id: "s".into(),
                session_label: "work".into(),
                window_label: String::new(),
                block_id: block_id.into(),
                title: String::new(),
            },
            pid: Some(1),
            cwd: "/".into(),
            program: program.into(),
        }
    }

    fn lost(id: &str, pane: &str) -> Closed {
        Closed {
            app: TERMINAL.into(),
            tab: Tab {
                key: id.into(),
                pane: pane.into(),
                session: Some(id.into()),
                ..Tab::default()
            },
            last_seen: 1,
        }
    }

    #[test]
    fn reuses_the_old_pane_only_when_it_sits_at_a_shell() {
        let panes = [
            pane("p1", "zsh"),
            pane("p2", "vim"),
            pane("p3", "zsh"),
            pane("p5", "zsh"),
        ];
        let found = match_panes(
            vec![
                lost("back", "p1"),
                lost("busy", "p2"),
                lost("already", "p3"),
                lost("gone", "p4"),
            ],
            &panes,
            &HashSet::from(["already".to_string()]),
            &HashSet::from(["zsh".to_string()]),
        );

        let targets: Vec<_> = found
            .iter()
            .map(|(lost, pane)| {
                let pane = pane.map(|pane| pane.tab.block_id.as_str());
                (lost.tab.key.as_str(), pane)
            })
            .collect();
        assert_eq!(
            targets,
            [("back", Some("p1")), ("busy", None), ("gone", None)]
        );
    }
}
