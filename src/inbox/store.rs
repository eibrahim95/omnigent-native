//! The Inbox tab last chosen on this device (`omnigent:inbox-filter`,
//! `lib/inboxFilterPreferences.ts`).

use anyhow::Result;
use rusqlite::{OptionalExtension as _, params};

use super::model::Filter;
use crate::db::Db;

const KEY: &str = "inbox_filter";

pub fn filter(db: &Db) -> Result<Filter> {
    let conn = db.connect()?;
    let code: Option<String> = conn
        .query_row(
            "SELECT value FROM setting WHERE key = ?1",
            params![KEY],
            |row| row.get(0),
        )
        .optional()?;
    Ok(code
        .as_deref()
        .and_then(Filter::from_code)
        .unwrap_or_default())
}

pub fn set_filter(db: &Db, filter: Filter) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![KEY, filter.code()],
    )?;
    Ok(())
}
