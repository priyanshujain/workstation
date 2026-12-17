use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use agents::process::Table;
use anyhow::{Context, Result, ensure};

use crate::{Tab, now};

const SET_TAB_WINDOW: u8 = 0;
const UPDATE_NAVIGATION: u8 = 6;
const SELECT_NAVIGATION: u8 = 7;
const TAB_CLOSED: u8 = 16;
const WINDOW_CLOSED: u8 = 17;
const NAVIGATIONS_PRUNED: u8 = 24;
const HEADER_BYTES: usize = 8;
const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;
const START_SLACK_SECS: u64 = 5;

pub fn read(user_data: &Path, table: &Table) -> Result<Vec<Tab>> {
    let Some(started) = started_at(user_data, table) else {
        return Ok(Vec::new());
    };
    let mut tabs = Vec::new();
    for entry in std::fs::read_dir(user_data)?.flatten() {
        let Some(session) = current_session(&entry.path().join("Sessions"), started) else {
            continue;
        };
        let raw = std::fs::read(&session)
            .with_context(|| format!("failed to read {}", session.display()))?;
        let profile = entry.file_name().to_string_lossy().into_owned();
        tabs.extend(parse(&raw, &profile)?);
    }
    Ok(tabs)
}

fn started_at(user_data: &Path, table: &Table) -> Option<u64> {
    let lock = std::fs::read_link(user_data.join("SingletonLock")).ok()?;
    let pid = lock.to_str()?.rsplit('-').next()?.parse::<i32>().ok()?;
    let process = table.processes.get(&pid)?;
    Some(now().saturating_sub(process.elapsed_secs + START_SLACK_SECS))
}

fn current_session(folder: &Path, started: u64) -> Option<PathBuf> {
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let micros = name.to_str()?.strip_prefix("Session_")?.parse::<u64>();
            Some((micros.ok()?, entry.path()))
        })
        .filter(|(micros, _)| micros / 1_000_000 >= started + SECONDS_FROM_1601_TO_1970)
        .max_by_key(|(micros, _)| *micros)
        .map(|(_, path)| path)
}

#[derive(Default)]
struct OpenTab {
    window: i32,
    selected: Option<i32>,
    pages: BTreeMap<i32, (String, String)>,
}

impl OpenTab {
    fn prune(&mut self, index: i32, count: i32) {
        let pages = std::mem::take(&mut self.pages);
        self.pages = pages
            .into_iter()
            .filter(|(at, _)| *at < index || *at >= index + count)
            .map(|(at, page)| (if at < index { at } else { at - count }, page))
            .collect();
    }

    fn shown(&self) -> Option<&(String, String)> {
        self.selected
            .and_then(|index| self.pages.get(&index))
            .or_else(|| self.pages.values().next_back())
    }
}

fn parse(raw: &[u8], profile: &str) -> Result<Vec<Tab>> {
    ensure!(raw.starts_with(b"SNSS"), "unknown session file format");
    let mut tabs: BTreeMap<i32, OpenTab> = BTreeMap::new();
    let mut rest = raw.get(HEADER_BYTES..).unwrap_or_default();
    while let Some((id, payload, next)) = command(rest) {
        rest = next;
        apply(id, payload, &mut tabs);
    }
    Ok(tabs
        .values()
        .filter_map(|tab| tab.shown())
        .filter(|(url, _)| !url.is_empty())
        .map(|(url, title)| Tab {
            key: url.clone(),
            place: profile.to_string(),
            title: title.clone(),
            ..Tab::default()
        })
        .collect())
}

fn command(raw: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let size = usize::from(u16::from_le_bytes(raw.get(..2)?.try_into().ok()?));
    let body = raw.get(2..2 + size)?;
    let (id, payload) = body.split_first()?;
    Some((*id, payload, &raw[2 + size..]))
}

fn apply(id: u8, payload: &[u8], tabs: &mut BTreeMap<i32, OpenTab>) -> Option<()> {
    let mut fields = Fields(payload);
    match id {
        SET_TAB_WINDOW => {
            let window = fields.int()?;
            tabs.entry(fields.int()?).or_default().window = window;
        }
        UPDATE_NAVIGATION => {
            fields.int()?;
            let tab = tabs.entry(fields.int()?).or_default();
            let index = fields.int()?;
            let url = String::from_utf8_lossy(fields.bytes(1)?).into_owned();
            let title: Vec<u16> = fields
                .bytes(2)
                .unwrap_or_default()
                .as_chunks()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            tab.pages
                .insert(index, (url, String::from_utf16_lossy(&title)));
        }
        SELECT_NAVIGATION => {
            let tab = tabs.entry(fields.int()?).or_default();
            tab.selected = Some(fields.int()?);
        }
        NAVIGATIONS_PRUNED => {
            let tab = tabs.entry(fields.int()?).or_default();
            tab.prune(fields.int()?, fields.int()?);
        }
        TAB_CLOSED => {
            tabs.remove(&fields.int()?);
        }
        WINDOW_CLOSED => {
            let window = fields.int()?;
            tabs.retain(|_, tab| tab.window != window);
        }
        _ => {}
    }
    Some(())
}

struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn int(&mut self) -> Option<i32> {
        let (value, rest) = self.0.split_at_checked(4)?;
        self.0 = rest;
        Some(i32::from_le_bytes(value.try_into().ok()?))
    }

    fn bytes(&mut self, width: usize) -> Option<&'a [u8]> {
        let size = usize::try_from(self.int()?).ok()?.checked_mul(width)?;
        let value = self.0.get(..size)?;
        self.0 = self.0.get(size.next_multiple_of(4)..).unwrap_or_default();
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(values: &[i32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn visit(tab: i32, index: i32, url: &str, title: &str) -> Vec<u8> {
        let mut payload = ints(&[0, tab, index, url.len() as i32]);
        payload.extend(url.as_bytes());
        payload.resize(payload.len().next_multiple_of(4), 0);
        payload.extend(ints(&[title.encode_utf16().count() as i32]));
        payload.extend(title.encode_utf16().flat_map(u16::to_le_bytes));
        payload
    }

    fn file(commands: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut raw = b"SNSS\x03\0\0\0".to_vec();
        for (id, payload) in commands {
            raw.extend((payload.len() as u16 + 1).to_le_bytes());
            raw.push(*id);
            raw.extend(payload);
        }
        raw
    }

    #[test]
    fn keeps_the_shown_page_of_each_open_tab() {
        let mut raw = file(&[
            (SET_TAB_WINDOW, ints(&[1, 10])),
            (SET_TAB_WINDOW, ints(&[1, 11])),
            (SET_TAB_WINDOW, ints(&[2, 12])),
            (UPDATE_NAVIGATION, visit(10, 0, "https://a.test/", "A")),
            (UPDATE_NAVIGATION, visit(10, 1, "https://b.test/x", "Bé")),
            (UPDATE_NAVIGATION, visit(10, 2, "https://c.test/", "C")),
            (SELECT_NAVIGATION, ints(&[10, 2])),
            (NAVIGATIONS_PRUNED, ints(&[10, 0, 1])),
            (SELECT_NAVIGATION, ints(&[10, 0])),
            (UPDATE_NAVIGATION, visit(11, 0, "https://closed.test/", "")),
            (TAB_CLOSED, ints(&[11, 0, 0, 0])),
            (UPDATE_NAVIGATION, visit(12, 0, "https://gone.test/", "")),
            (WINDOW_CLOSED, ints(&[2, 0, 0, 0])),
        ]);
        raw.extend([200, 0, UPDATE_NAVIGATION, 1]);

        let tabs = parse(&raw, "Default").unwrap();

        let shown: Vec<_> = tabs
            .iter()
            .map(|tab| (tab.key.as_str(), tab.title.as_str()))
            .collect();
        assert_eq!(shown, [("https://b.test/x", "Bé")]);
    }
}
