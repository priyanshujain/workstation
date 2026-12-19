use std::path::PathBuf;

use serde::Serialize;
use tabs::{Closed, Store, Tab};

const RECENT_DAYS: u64 = 7;
const RECENT_LIMIT: usize = 40;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTabs {
    apps: Vec<AppTabs>,
    agents: Vec<String>,
    closed: Vec<ClosedTab>,
    problem: Option<String>,
    closed_problem: Option<String>,
}

#[derive(Serialize)]
struct AppTabs {
    app: String,
    bundle: Option<PathBuf>,
    tabs: Vec<TabLine>,
    problem: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TabLine {
    title: String,
    program: String,
    place: String,
    resume: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClosedTab {
    app: String,
    closed_at: u64,
    #[serde(flatten)]
    tab: TabLine,
}

impl OpenTabs {
    pub fn read() -> Self {
        let agents = agents::config::load().unwrap_or_default();
        let line = |tab: &Tab| TabLine {
            title: if tab.title.is_empty() {
                tab.key.clone()
            } else {
                tab.title.clone()
            },
            place: tab.place.clone(),
            program: tab.program.clone(),
            resume: tabs::resume_command(&agents, tab),
        };
        let (apps, problem) = match tabs::read_all() {
            Ok(readings) => (
                readings
                    .into_iter()
                    .map(|reading| match reading.tabs {
                        Ok(tabs) => AppTabs {
                            bundle: bundle_of(&reading.app),
                            app: reading.app,
                            tabs: tabs.iter().map(line).collect(),
                            problem: None,
                        },
                        Err(error) => AppTabs {
                            bundle: bundle_of(&reading.app),
                            app: reading.app,
                            tabs: Vec::new(),
                            problem: Some(format!("{error:#}")),
                        },
                    })
                    .collect(),
                None,
            ),
            Err(error) => (Vec::new(), Some(format!("{error:#}"))),
        };
        let (closed, closed_problem) = match recently_closed() {
            Ok(closed) => (closed, None),
            Err(error) => (Vec::new(), Some(format!("{error:#}"))),
        };
        Self {
            agents: agents
                .agents
                .iter()
                .map(|agent| agent.command.clone())
                .collect(),
            apps,
            closed: closed
                .into_iter()
                .map(|closed| ClosedTab {
                    tab: line(&closed.tab),
                    app: closed.app,
                    closed_at: closed.last_seen,
                })
                .collect(),
            problem,
            closed_problem,
        }
    }
}

#[cfg(target_os = "macos")]
fn bundle_of(app: &str) -> Option<PathBuf> {
    let prefix = format!("{app} ");
    apps::bundle::search_dirs()
        .iter()
        .flat_map(|folder| std::fs::read_dir(folder).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_stem().is_some_and(|stem| {
                let stem = stem.to_string_lossy();
                stem == app || stem.starts_with(&prefix)
            }) && path.extension().is_some_and(|extension| extension == "app")
        })
        .min_by_key(|path| path.as_os_str().len())
}

#[cfg(not(target_os = "macos"))]
fn bundle_of(app: &str) -> Option<PathBuf> {
    crate::desktop_apps::icon_named(app)
}

fn recently_closed() -> anyhow::Result<Vec<Closed>> {
    if !wsctl_core::paths::state("tabs.sqlite").exists() {
        return Ok(Vec::new());
    }
    let since = tabs::now().saturating_sub(RECENT_DAYS * 86_400);
    let mut closed = Store::open()?.closed_since(since)?;
    closed.sort_by_key(|closed| std::cmp::Reverse(closed.last_seen));
    closed.truncate(RECENT_LIMIT);
    Ok(closed)
}
