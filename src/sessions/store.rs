use std::collections::HashSet;

use anyhow::Result;
use rusqlite::{OptionalExtension as _, params};

use super::model::{Display, Shown};
use super::read_state::{KEPT_READ_SESSIONS, ReadMark};
use crate::db::Db;
use crate::server::ServerUrl;

/// The project folders the viewer left open on `server`. A folder starts
/// closed, as in the official app (`omnigent:project-folder-collapse`).
pub fn open_folders(db: &Db, server: &ServerUrl) -> Result<HashSet<String>> {
    let conn = db.connect()?;
    let mut statement =
        conn.prepare("SELECT project FROM project_folder WHERE server = ?1 AND open = 1")?;
    let rows = statement.query_map(params![server.as_str()], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Remembers whether the folder of `project` is open on `server`.
pub fn set_folder_open(db: &Db, server: &ServerUrl, project: &str, open: bool) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO project_folder (server, project, open) VALUES (?1, ?2, ?3)
         ON CONFLICT (server, project) DO UPDATE SET open = excluded.open",
        params![server.as_str(), project, open],
    )?;
    Ok(())
}

/// The Display choice the viewer made on `server`, or the default
/// (`omnigent:session-filter`, kept per origin as the official app does).
pub fn display(db: &Db, server: &ServerUrl) -> Result<Display> {
    let conn = db.connect()?;
    let code: Option<String> = conn
        .query_row(
            "SELECT display FROM session_display WHERE server = ?1",
            params![server.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(code
        .as_deref()
        .and_then(Display::from_code)
        .unwrap_or_default())
}

/// Remembers the Display choice made on `server`.
pub fn set_display(db: &Db, server: &ServerUrl, display: Display) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO session_display (server, display) VALUES (?1, ?2)
         ON CONFLICT (server) DO UPDATE SET display = excluded.display",
        params![server.as_str(), display.code()],
    )?;
    Ok(())
}

/// The row details the viewer turned on under Show on `server`, or none
/// (`omnigent:sidebar-view`, kept per origin as the official app does).
pub fn shown(db: &Db, server: &ServerUrl) -> Result<Shown> {
    let conn = db.connect()?;
    let codes: Option<String> = conn
        .query_row(
            "SELECT fields FROM session_show WHERE server = ?1",
            params![server.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(codes.as_deref().map(Shown::from_codes).unwrap_or_default())
}

/// Remembers the row details turned on under Show on `server`.
pub fn set_shown(db: &Db, server: &ServerUrl, shown: &Shown) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO session_show (server, fields) VALUES (?1, ?2)
         ON CONFLICT (server) DO UPDATE SET fields = excluded.fields",
        params![server.as_str(), shown.codes()],
    )?;
    Ok(())
}

/// What `viewer` last saw of each session on `server`, and which sessions
/// they marked unread.
pub fn read_marks(db: &Db, server: &ServerUrl, viewer: &str) -> Result<Vec<ReadMark>> {
    let conn = db.connect()?;
    let mut statement = conn.prepare(
        "SELECT session, last_seen, unread FROM session_read_state
         WHERE server = ?1 AND viewer = ?2",
    )?;
    let rows = statement.query_map(params![server.as_str(), viewer], |row| {
        Ok(ReadMark {
            session: row.get(0)?,
            last_seen: row.get(1)?,
            unread: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Remembers `marks` for `viewer` on `server`, in order. Of the sessions
/// not marked unread, only the [`KEPT_READ_SESSIONS`] seen last stay, as
/// the official app keeps its newest baselines (`useUnseenConversations.ts:75-88`).
pub fn save_read_marks(
    db: &Db,
    server: &ServerUrl,
    viewer: &str,
    marks: &[ReadMark],
) -> Result<()> {
    let mut conn = db.connect()?;
    let tx = conn.transaction()?;
    {
        let mut upsert = tx.prepare(
            "INSERT INTO session_read_state (server, viewer, session, last_seen, unread)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (server, viewer, session)
             DO UPDATE SET last_seen = excluded.last_seen, unread = excluded.unread",
        )?;
        for mark in marks {
            upsert.execute(params![
                server.as_str(),
                viewer,
                mark.session,
                mark.last_seen,
                mark.unread
            ])?;
        }
    }
    tx.execute(
        "DELETE FROM session_read_state
         WHERE server = ?1 AND viewer = ?2 AND unread = 0 AND session NOT IN (
             SELECT session FROM session_read_state
             WHERE server = ?1 AND viewer = ?2 AND unread = 0
             ORDER BY last_seen DESC LIMIT ?3
         )",
        params![server.as_str(), viewer, KEPT_READ_SESSIONS as i64],
    )?;
    tx.commit()?;
    Ok(())
}
