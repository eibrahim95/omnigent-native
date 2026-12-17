use anyhow::Result;
use rusqlite::{OptionalExtension as _, Row, params};

use super::{SavedServer, clean_server_name};
use crate::db::Db;
use crate::server::ServerUrl;

/// How many saved servers the lists show, most recent first, as the
/// official app keeps (`MAX_RECENT_SERVERS`). Older rows stay stored.
pub const SHOWN_SERVERS: usize = 5;

const COLUMNS: &str = "url, username, grant_in_keychain, server_name";

fn saved_server(row: &Row<'_>) -> rusqlite::Result<Option<SavedServer>> {
    let url: String = row.get(0)?;
    let Ok(url) = ServerUrl::parse(&url) else {
        return Ok(None);
    };
    Ok(Some(
        SavedServer::new(url)
            .with_account(row.get(1)?, row.get(2)?)
            .with_server_name(row.get(3)?),
    ))
}

/// The most recently entered server, if any.
pub fn current(db: &Db) -> Result<Option<SavedServer>> {
    Ok(saved(db)?.into_iter().next())
}

/// The [`SHOWN_SERVERS`] most recently entered servers, most recent first.
pub fn saved(db: &Db) -> Result<Vec<SavedServer>> {
    let conn = db.connect()?;
    let mut statement = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM server ORDER BY connected_at DESC, rowid DESC LIMIT ?1"
    ))?;
    let rows = statement.query_map(params![SHOWN_SERVERS as i64], saved_server)?;
    let mut servers = Vec::new();
    for row in rows {
        servers.extend(row?);
    }
    Ok(servers)
}

/// The saved server at `url`, if any.
pub fn find(db: &Db, url: &ServerUrl) -> Result<Option<SavedServer>> {
    let conn = db.connect()?;
    let found = conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM server WHERE url = ?1"),
            params![url.as_str()],
            saved_server,
        )
        .optional()?;
    Ok(found.flatten())
}

/// Records a server the app has just entered as the current one. Through
/// a [`Db::for_one_window`] handle, a server not saved yet is added as the
/// oldest, and a saved one keeps its place.
pub fn save_entered(db: &Db, url: &ServerUrl) -> Result<SavedServer> {
    let conn = db.connect()?;
    if db.is_one_window() {
        conn.execute(
            "INSERT INTO server (url, connected_at) VALUES (?1, '')
             ON CONFLICT (url) DO NOTHING",
            params![url.as_str()],
        )?;
        return Ok(SavedServer::new(url.clone()));
    }
    conn.execute(
        "INSERT INTO server (url, connected_at)
         VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
         ON CONFLICT (url) DO UPDATE SET connected_at = excluded.connected_at",
        params![url.as_str()],
    )?;
    Ok(SavedServer::new(url.clone()))
}

/// Records the name an entered server's manifest gives it, cleaned, or
/// clears it when the manifest names none.
pub fn remember_name(db: &Db, url: &ServerUrl, name: Option<&str>) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "UPDATE server SET server_name = ?2 WHERE url = ?1",
        params![url.as_str(), name.and_then(clean_server_name)],
    )?;
    Ok(())
}
