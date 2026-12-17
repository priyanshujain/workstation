use std::collections::HashSet;

use agents::process::Table;
use anyhow::Result;
use serde_json::json;
use share_engine::{Pane, Server};

use crate::{Closed, Store, TERMINAL, config, now, resume_command};

const CLEAR_LINE: char = '\u{15}';
const SHELLS_READY_SECS: u64 = 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Resumed,
    PaneGone,
    PaneBusy(String),
}

pub fn resume(store: &Store) -> Result<Vec<(Closed, Outcome)>> {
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
    let mut done = Vec::new();
    for (lost, target) in match_panes(lost, &panes, &running, &shells()) {
        let Some(command) = resume_command(&agents, &lost.tab) else {
            continue;
        };
        let outcome = match target {
            Ok(pane) => {
                type_command(pane, &command)?;
                Outcome::Resumed
            }
            Err(outcome) => outcome,
        };
        done.push((lost, outcome));
    }
    Ok(done)
}

fn match_panes<'a>(
    lost: Vec<Closed>,
    panes: &'a [Pane],
    running: &HashSet<String>,
    shells: &HashSet<String>,
) -> Vec<(Closed, std::result::Result<&'a Pane, Outcome>)> {
    lost.into_iter()
        .filter(|lost| {
            let id = lost.tab.session.as_ref();
            id.is_some_and(|id| !running.contains(id))
        })
        .map(|lost| {
            let pane = panes.iter().find(|pane| pane.tab.block_id == lost.tab.pane);
            let target = match pane {
                None => Err(Outcome::PaneGone),
                Some(pane) if shells.contains(&pane.program) => Ok(pane),
                Some(pane) => Err(Outcome::PaneBusy(pane.program.clone())),
            };
            (lost, target)
        })
        .collect()
}

pub fn resume_after_restart(store: &Store) -> Result<Vec<(Closed, Outcome)>> {
    if !config::load()?.resume {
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
    resume(store)
}

fn age(table: &Table, server: &Server) -> u64 {
    table
        .processes
        .get(&server.pid)
        .map_or(0, |process| process.elapsed_secs)
}

fn type_command(pane: &Pane, command: &str) -> Result<()> {
    share_engine::rex_call(
        &pane.tab.session_id,
        "com.superlogical.terminal.write",
        json!({
            "session_id": pane.tab.session_id,
            "block_id": pane.tab.block_id,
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
    fn types_only_into_the_old_pane_and_only_at_a_shell() {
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
            .map(|(lost, target)| {
                let pane = target.as_ref().map(|pane| pane.tab.block_id.as_str());
                (lost.tab.key.as_str(), pane)
            })
            .collect();
        let busy = Outcome::PaneBusy("vim".into());
        assert_eq!(
            targets,
            [
                ("back", Ok("p1")),
                ("busy", Err(&busy)),
                ("gone", Err(&Outcome::PaneGone)),
            ]
        );
    }
}
