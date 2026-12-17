use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, Result};
use libsql::{OpenFlags, Row, params};

use crate::Tab;
use crate::database::Database;

const KEEP_SECS: i64 = 90 * 86_400;
const CLOSED: &str = "
    SELECT key, place, title, cwd, program, session, pane, flags, app, max(last_seen) AS seen
    FROM tabs
    GROUP BY app, key
    HAVING seen >= ?1 AND seen < (SELECT at FROM reads WHERE reads.app = tabs.app)
    AND (session IS NOT NULL OR pane = '' OR NOT EXISTS (
        SELECT 1 FROM tabs later
        WHERE later.pane = tabs.pane AND later.last_seen > tabs.last_seen
    ))
    ORDER BY seen DESC, app, id";
const SHUTDOWN_SECS: i64 = 180;
const LOST: &str = "
    SELECT key, place, title, cwd, program, session, pane, flags, app, max(last_seen) AS seen
    FROM tabs
    WHERE app = ?1 AND session IS NOT NULL AND pane != '' AND last_seen < ?2
    AND last_seen >= ?3 + (SELECT max(last_seen) FROM tabs WHERE app = ?1 AND last_seen < ?2)
    AND NOT EXISTS (
        SELECT 1 FROM tabs later
        WHERE later.app = ?1 AND later.key = tabs.key AND later.last_seen >= ?2
    )
    GROUP BY pane
    ORDER BY id";
const ADD_FLAGS: &str = "ALTER TABLE tabs ADD COLUMN flags TEXT NOT NULL DEFAULT ''";
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS reads (app TEXT PRIMARY KEY, at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS resumed (server TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS tabs (
        id INTEGER PRIMARY KEY,
        app TEXT NOT NULL,
        key TEXT NOT NULL,
        place TEXT NOT NULL,
        title TEXT NOT NULL,
        cwd TEXT NOT NULL,
        program TEXT NOT NULL,
        session TEXT,
        pane TEXT NOT NULL,
        first_seen INTEGER NOT NULL,
        last_seen INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS tabs_seen ON tabs (app, last_seen, key);";

pub struct Closed {
    pub app: String,
    pub tab: Tab,
    pub last_seen: u64,
}

pub struct Store(Database);

impl Store {
    pub fn open() -> Result<Self> {
        Self::at(&wsctl_core::paths::state("tabs.sqlite"))
    }

    fn at(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("failed to open {}", path.display()))?;
        let db = Database::open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.run(SCHEMA)?;
        let has_flags = "SELECT 1 FROM pragma_table_info('tabs') WHERE name = 'flags'";
        if db.query(has_flags, (), |_| Ok(()))?.is_empty() {
            db.run(ADD_FLAGS)?;
        }
        Ok(Self(db))
    }

    pub fn record(&self, app: &str, tabs: &[Tab], now: u64) -> Result<()> {
        let at = i64::try_from(now)?;
        self.0.transaction(|| {
            let before = self
                .0
                .query("SELECT at FROM reads WHERE app = ?1", [app], |row| {
                    row.get::<i64>(0)
                })?
                .first()
                .copied();
            for tab in tabs {
                self.see(app, tab, at, before.unwrap_or(at))?;
            }
            self.0.execute(
                "INSERT INTO reads VALUES (?1, ?2) ON CONFLICT (app) DO UPDATE SET at = ?2",
                params![app, at],
            )?;
            self.0
                .execute("DELETE FROM tabs WHERE last_seen < ?1", [at - KEEP_SECS])?;
            Ok(())
        })
    }

    fn see(&self, app: &str, tab: &Tab, now: i64, before: i64) -> Result<()> {
        let extended = self.0.execute(
            "UPDATE tabs SET place = ?3, title = ?4, cwd = ?5, program = ?6, session = ?7,
             pane = ?8, flags = ?9, last_seen = ?10
             WHERE app = ?1 AND key = ?2 AND last_seen IN (?10, ?11)",
            params![
                app,
                tab.key.as_str(),
                tab.place.as_str(),
                tab.title.as_str(),
                tab.cwd.as_str(),
                tab.program.as_str(),
                tab.session.as_deref(),
                tab.pane.as_str(),
                tab.flags.as_str(),
                now,
                before
            ],
        )?;
        if extended > 0 {
            return Ok(());
        }
        self.0.execute(
            "INSERT INTO tabs
             (app, key, place, title, cwd, program, session, pane, flags, first_seen, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![
                app,
                tab.key.as_str(),
                tab.place.as_str(),
                tab.title.as_str(),
                tab.cwd.as_str(),
                tab.program.as_str(),
                tab.session.as_deref(),
                tab.pane.as_str(),
                tab.flags.as_str(),
                now
            ],
        )?;
        Ok(())
    }

    pub fn closed_since(&self, since: u64) -> Result<Vec<Closed>> {
        self.0.query(CLOSED, [i64::try_from(since)?], closed)
    }

    pub fn lost_before(&self, app: &str, restart: u64) -> Result<Vec<Closed>> {
        let values = params![app, i64::try_from(restart)?, -SHUTDOWN_SECS];
        self.0.query(LOST, values, closed)
    }

    pub fn was_resumed(&self, server: &str) -> Result<bool> {
        let found = self
            .0
            .query("SELECT 1 FROM resumed WHERE server = ?1", [server], |_| {
                Ok(())
            })?;
        Ok(!found.is_empty())
    }

    pub fn mark_resumed(&self, server: &str) -> Result<()> {
        self.0
            .execute("INSERT OR IGNORE INTO resumed VALUES (?1)", [server])?;
        Ok(())
    }
}

fn closed(row: &Row) -> libsql::Result<Closed> {
    Ok(Closed {
        tab: Tab {
            key: row.get(0)?,
            place: row.get(1)?,
            title: row.get(2)?,
            cwd: row.get(3)?,
            program: row.get(4)?,
            session: row.get(5)?,
            pane: row.get(6)?,
            flags: row.get(7)?,
        },
        app: row.get(8)?,
        last_seen: row.get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(keys: &[&str]) -> Vec<Tab> {
        keys.iter()
            .map(|key| Tab {
                key: key.to_string(),
                ..Tab::default()
            })
            .collect()
    }

    fn closed(store: &Store, since: u64) -> Vec<(String, u64)> {
        store
            .closed_since(since)
            .unwrap()
            .into_iter()
            .map(|closed| (closed.tab.key, closed.last_seen))
            .collect()
    }

    #[test]
    fn tabs_lost_in_a_restart_stay_listed_until_reopened() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::at(&folder.path().join("tabs.sqlite")).unwrap();
        store.record("Rex", &tabs(&["a", "b", "b"]), 100).unwrap();
        store.record("Rex", &tabs(&["a", "b"]), 160).unwrap();
        assert_eq!(closed(&store, 0), []);

        store.record("Rex", &[], 5_000).unwrap();
        assert_eq!(closed(&store, 0), [("a".into(), 160), ("b".into(), 160)]);

        store.record("Rex", &tabs(&["a"]), 5_060).unwrap();
        assert_eq!(closed(&store, 0), [("b".into(), 160)]);
        assert_eq!(closed(&store, 200), []);
    }

    #[test]
    fn a_shell_that_started_an_agent_is_not_listed_as_closed() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::at(&folder.path().join("tabs.sqlite")).unwrap();
        let shell = Tab {
            key: "block".into(),
            pane: "block".into(),
            ..Tab::default()
        };
        let agent = Tab {
            key: "agent id".into(),
            session: Some("id".into()),
            ..shell.clone()
        };
        store
            .record("Rex", std::slice::from_ref(&shell), 100)
            .unwrap();
        store.record("Rex", &[agent], 160).unwrap();
        assert_eq!(closed(&store, 0), []);

        store.record("Rex", &[shell], 220).unwrap();
        assert_eq!(closed(&store, 0), [("agent id".into(), 160)]);
    }

    #[test]
    fn only_agents_cut_off_by_the_restart_are_lost() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::at(&folder.path().join("tabs.sqlite")).unwrap();
        let agent = |id: &str, pane: &str| Tab {
            key: format!("claude {id}"),
            pane: pane.into(),
            session: Some(id.into()),
            ..Tab::default()
        };
        let record = |tabs: &[Tab], at| store.record("Rex", tabs, at).unwrap();
        let lost = |restart| -> Vec<String> {
            let found = store.lost_before("Rex", restart).unwrap();
            found.into_iter().map(|lost| lost.tab.key).collect()
        };
        record(&[agent("quit", "p1"), agent("a", "p2")], 1_000);
        record(
            &[agent("a", "p2"), agent("old", "p3"), agent("b", "p4")],
            5_000,
        );
        record(&[agent("new", "p3"), agent("b", "p4")], 5_060);
        record(&[], 5_120);
        assert_eq!(lost(6_000), ["claude a", "claude b", "claude new"]);

        record(&[agent("b", "p4")], 6_060);
        record(&[], 6_120);
        assert_eq!(lost(6_000), ["claude a", "claude new"]);
    }

    #[test]
    fn an_app_that_cannot_be_read_does_not_count_as_closed() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::at(&folder.path().join("tabs.sqlite")).unwrap();
        store.record("Safari", &tabs(&["page"]), 100).unwrap();
        store.record("Rex", &tabs(&["a"]), 9_000).unwrap();

        assert_eq!(closed(&store, 0), []);
    }
}
