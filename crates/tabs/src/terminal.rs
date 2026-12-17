use std::collections::HashSet;

use agents::process::Table;
use agents::sessions::{self, Live};
use anyhow::Result;
use share_engine::Pane;

use crate::Tab;

pub fn read(table: &Table) -> Result<Vec<Tab>> {
    let live = sessions::live(table, &agents::config::load()?);
    let panes = share_engine::list_panes()?.unwrap_or_default();
    Ok(join(panes, live))
}

fn join(panes: Vec<Pane>, live: Vec<Live>) -> Vec<Tab> {
    let live = name_by_title(&panes, live);
    let with_agent: HashSet<i32> = live.iter().filter_map(|agent| agent.pid).collect();
    let mut tabs: Vec<Tab> = live
        .into_iter()
        .map(|agent| {
            let pane = panes
                .iter()
                .find(|pane| pane.pid.is_some() && pane.pid == agent.pid);
            agent_tab(agent, pane)
        })
        .collect();
    tabs.extend(
        panes
            .into_iter()
            .filter(|pane| pane.pid.is_none_or(|pid| !with_agent.contains(&pid)))
            .map(|pane| Tab {
                place: place(&pane),
                key: pane.tab.block_id.clone(),
                pane: pane.tab.block_id,
                title: pane.tab.title,
                cwd: pane.cwd,
                program: pane.program,
                session: None,
                flags: String::new(),
            }),
    );
    tabs
}

fn name_by_title(panes: &[Pane], live: Vec<Live>) -> Vec<Live> {
    let (mut placed, mut unplaced): (Vec<Live>, Vec<Live>) =
        live.into_iter().partition(|agent| agent.pid.is_some());
    let mut take = |agent: &mut Live, matches: &dyn Fn(&Live) -> bool| {
        let same_agent = |candidate: &Live| candidate.agent == agent.agent;
        let mut hits = (0..unplaced.len())
            .filter(|index| same_agent(&unplaced[*index]) && matches(&unplaced[*index]));
        if let (Some(index), None) = (hits.next(), hits.next()) {
            let found = unplaced.remove(index);
            agent.id = found.id;
            agent.name = found.name;
        }
    };
    for agent in placed.iter_mut().filter(|agent| agent.id.is_none()) {
        let title = panes
            .iter()
            .find(|pane| pane.pid == agent.pid)
            .map(|pane| pane.tab.title.clone())
            .unwrap_or_default();
        take(agent, &|candidate| {
            !candidate.name.is_empty() && title.contains(&candidate.name)
        });
    }
    let mut nameless: Vec<&mut Live> = placed
        .iter_mut()
        .filter(|agent| agent.id.is_none())
        .collect();
    let agents: Vec<String> = nameless.iter().map(|agent| agent.agent.clone()).collect();
    for agent in &mut nameless {
        if agents.iter().filter(|name| **name == agent.agent).count() == 1 {
            take(agent, &|_| true);
        }
    }
    placed.extend(unplaced);
    placed
}

fn agent_tab(agent: Live, pane: Option<&Pane>) -> Tab {
    let title = match pane {
        _ if !agent.name.is_empty() => agent.name,
        Some(pane) => pane.tab.title.clone(),
        None => String::new(),
    };
    let key = match (&agent.id, agent.pid) {
        (Some(id), _) => format!("{} {id}", agent.agent),
        (None, pid) => format!("{} pid {}", agent.agent, pid.unwrap_or_default()),
    };
    Tab {
        key,
        pane: pane
            .map(|pane| pane.tab.block_id.clone())
            .unwrap_or_default(),
        place: pane.map(place).unwrap_or_default(),
        title,
        cwd: agent
            .cwd
            .map(|cwd| cwd.display().to_string())
            .unwrap_or_default(),
        program: agent.agent,
        session: agent.id,
        flags: agent.flags,
    }
}

fn place(pane: &Pane) -> String {
    let window = &pane.tab.window_label;
    if window.is_empty() || window.starts_with("Window ") {
        return pane.tab.session_label.clone();
    }
    format!("{} / {window}", pane.tab.session_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(pid: i32, title: &str) -> Pane {
        Pane {
            tab: share_engine::Tab {
                session_id: "s".into(),
                session_label: "work".into(),
                window_label: "Window 1".into(),
                block_id: format!("block:{pid}"),
                title: title.into(),
            },
            pid: Some(pid),
            cwd: "/p".into(),
            program: "x".into(),
        }
    }

    fn live(id: Option<&str>, name: &str, pid: Option<i32>) -> Live {
        Live {
            agent: "codex".into(),
            id: id.map(Into::into),
            name: name.into(),
            pid,
            cwd: None,
            flags: String::new(),
        }
    }

    fn session_of(tabs: &[Tab], key: &str) -> Option<String> {
        tabs.iter().find(|tab| tab.key == key)?.session.clone()
    }

    #[test]
    fn sessions_held_by_a_daemon_go_to_the_pane_that_shows_them() {
        let panes = vec![pane(1, "Fix login | p"), pane(2, "p"), pane(3, "zsh")];
        let tabs = join(
            panes,
            vec![
                live(None, "", Some(1)),
                live(None, "", Some(2)),
                live(Some("new"), "", None),
                live(Some("login"), "Fix login", None),
            ],
        );

        assert_eq!(tabs.len(), 3);
        assert_eq!(session_of(&tabs, "codex login").as_deref(), Some("login"));
        assert_eq!(session_of(&tabs, "codex new").as_deref(), Some("new"));
        assert!(tabs.iter().any(|tab| tab.key == "block:3"));
    }

    #[test]
    fn an_ambiguous_session_is_kept_but_not_guessed_into_a_pane() {
        let tabs = join(
            vec![pane(1, "p"), pane(2, "p")],
            vec![
                live(None, "", Some(1)),
                live(None, "", Some(2)),
                live(Some("a"), "", None),
            ],
        );

        let found = tabs.iter().find(|tab| tab.key == "codex a").unwrap();
        assert!(found.place.is_empty());
        assert_eq!(tabs.len(), 3);
    }
}
