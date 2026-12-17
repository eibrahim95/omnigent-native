use anyhow::Result;
use rusqlite::params;

use super::model::KEPT_VISITS;
use crate::db::Db;
use crate::server::ServerUrl;

/// The sessions opened on `server`, most recently visited first.
pub fn visits(db: &Db, server: &ServerUrl) -> Result<Vec<String>> {
    let conn = db.connect()?;
    let mut statement = conn.prepare(
        "SELECT session_id FROM session_visit WHERE server = ?1
         ORDER BY visited_at DESC, rowid DESC LIMIT ?2",
    )?;
    let rows = statement.query_map(params![server.as_str(), KEPT_VISITS as i64], |row| {
        row.get(0)
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Remembers that the session `id` was opened on `server` at `at` (unix
/// milliseconds), keeping only the most recent visits.
pub fn record_visit(db: &Db, server: &ServerUrl, id: &str, at: i64) -> Result<()> {
    let mut conn = db.connect()?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO session_visit (server, session_id, visited_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (server, session_id) DO UPDATE SET visited_at = excluded.visited_at",
        params![server.as_str(), id, at],
    )?;
    tx.execute(
        "DELETE FROM session_visit WHERE server = ?1 AND session_id NOT IN (
             SELECT session_id FROM session_visit WHERE server = ?1
             ORDER BY visited_at DESC LIMIT ?2)",
        params![server.as_str(), KEPT_VISITS as i64],
    )?;
    tx.commit()?;
    Ok(())
}
