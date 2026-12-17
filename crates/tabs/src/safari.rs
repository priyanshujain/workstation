use std::path::Path;

use agents::process::Table;
use anyhow::{Context, Result, ensure};
use libsql::OpenFlags;

use crate::Tab;
use crate::database::Database;

const OPEN_TABS: &str = "
    WITH shown(window_id, group_id) AS (
        SELECT id, local_tab_group_id FROM windows WHERE date_closed IS NULL
        UNION
        SELECT g.window_id, g.tab_group_id FROM windows_tab_groups g
        JOIN windows w ON w.id = g.window_id WHERE w.date_closed IS NULL
    )
    SELECT dense_rank() OVER (ORDER BY window_id), b.title, b.url
    FROM shown JOIN bookmarks b ON b.parent = shown.group_id
    WHERE b.url != '' AND b.deleted = 0
    ORDER BY window_id, b.order_index";

pub fn read(table: &Table) -> Result<Vec<Tab>> {
    if !table
        .processes
        .values()
        .any(|process| process.name == "Safari")
    {
        return Ok(Vec::new());
    }
    ensure!(
        disk::platform::has_full_disk_access(),
        "needs Full Disk Access, in System Settings > Privacy & Security"
    );
    let home = dirs::home_dir().context("no home folder")?;
    query(&home.join("Library/Containers/com.apple.Safari/Data/Library/Safari/SafariTabs.db"))
}

fn query(path: &Path) -> Result<Vec<Tab>> {
    Database::open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?.query(OPEN_TABS, (), |row| {
        Ok(Tab {
            key: row.get(2)?,
            place: format!("window {}", row.get::<i64>(0)?),
            title: row.get::<Option<String>>(1)?.unwrap_or_default(),
            ..Tab::default()
        })
    })
}
