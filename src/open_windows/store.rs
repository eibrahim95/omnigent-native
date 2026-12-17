//! The windows open when the app last ran, in the `open_window` table.

use anyhow::Result;
use rusqlite::params;

use super::model::{Kind, Placement, Rect, SavedWindow};
use crate::db::Db;
use crate::server::ServerUrl;

/// The saved windows, in the order they opened. A row this app cannot
/// read is skipped.
pub fn load(db: &Db) -> Result<Vec<SavedWindow>> {
    let conn = db.connect()?;
    let mut statement = conn.prepare(
        "SELECT kind, server, session, x, y, width, height, maximized
         FROM open_window ORDER BY position",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            [
                row.get::<_, Option<f64>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<f64>>(5)?,
                row.get::<_, Option<f64>>(6)?,
            ],
            row.get::<_, bool>(7)?,
        ))
    })?;
    let mut windows = Vec::new();
    for row in rows {
        let (kind, server, session, rect, maximized) = row?;
        let Some(kind) = Kind::parse(&kind) else {
            continue;
        };
        let server = match server {
            Some(server) => match ServerUrl::parse(&server) {
                Ok(url) => Some(url),
                Err(_) => continue,
            },
            None => None,
        };
        let placement = match rect {
            [Some(x), Some(y), Some(width), Some(height)] => Some(Placement {
                rect: Rect {
                    x: x as f32,
                    y: y as f32,
                    width: width as f32,
                    height: height as f32,
                },
                maximized,
            }),
            _ => None,
        };
        windows.push(SavedWindow {
            kind,
            server,
            session,
            placement,
        });
    }
    Ok(windows)
}

/// Replaces the saved windows with `windows`.
pub fn save(db: &Db, windows: &[SavedWindow]) -> Result<()> {
    let mut conn = db.connect()?;
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM open_window", [])?;
    for (position, window) in windows.iter().enumerate() {
        let rect = window.placement.map(|placement| placement.rect);
        tx.execute(
            "INSERT INTO open_window (position, kind, server, session, x, y, width, height, maximized)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                position as i64,
                window.kind.as_str(),
                window.server.as_ref().map(ServerUrl::as_str),
                window.session,
                rect.map(|rect| f64::from(rect.x)),
                rect.map(|rect| f64::from(rect.y)),
                rect.map(|rect| f64::from(rect.width)),
                rect.map(|rect| f64::from(rect.height)),
                window.placement.is_some_and(|placement| placement.maximized),
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn saved_windows_come_back_in_order() {
        let dir = TempDir::new().unwrap();
        let db = Db::open_in(dir.path()).unwrap();
        assert!(load(&db).unwrap().is_empty());
        let windows = vec![
            SavedWindow {
                kind: Kind::Main,
                server: Some(ServerUrl::parse("http://localhost:6767").unwrap()),
                session: Some("s1".into()),
                placement: Some(Placement {
                    rect: Rect {
                        x: 10.,
                        y: 20.,
                        width: 1200.,
                        height: 800.,
                    },
                    maximized: true,
                }),
            },
            SavedWindow {
                kind: Kind::Own,
                server: None,
                session: None,
                placement: None,
            },
        ];
        save(&db, &windows).unwrap();
        assert_eq!(load(&db).unwrap(), windows);
        save(&db, &windows[1..]).unwrap();
        assert_eq!(load(&db).unwrap(), windows[1..]);
    }
}
