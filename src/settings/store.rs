use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::params;

use super::{CopyPreference, SettingKey, Settings, TerminalTheme, ThemeChoice, TranscriptView};
use crate::{db::Db, l10n::Language};

pub fn load(db: &Db) -> Result<Settings> {
    let conn = db.connect()?;
    let mut statement = conn.prepare("SELECT key, value FROM setting")?;
    let mut theme = ThemeChoice::default();
    let mut language = None;
    let mut code_wrap = true;
    let mut terminal_theme = TerminalTheme::default();
    let mut transcript_view = TranscriptView::default();
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (key, value) = row?;
        match key.as_str() {
            "theme" => theme = ThemeChoice::from_code(&value).unwrap_or_default(),
            "language" => language = Language::from_code(&value),
            "code_wrap" => code_wrap = value != "off",
            "terminal_theme" => {
                terminal_theme = TerminalTheme::from_code(&value).unwrap_or_default()
            }
            "transcript_view" => {
                transcript_view = TranscriptView::from_code(&value).unwrap_or_default()
            }
            _ => {}
        }
    }
    Ok(Settings::new(theme, language)
        .with_code_wrap(code_wrap)
        .with_terminal_theme(terminal_theme)
        .with_transcript_view(transcript_view))
}

pub fn save(db: &Db, key: SettingKey, value: &str) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key.code(), value],
    )?;
    Ok(())
}

const COPY_PREFIX: &str = "terminal_clipboard:";

/// Each server's remembered copy preference, by server URL.
pub fn load_copy(db: &Db) -> Result<BTreeMap<String, CopyPreference>> {
    let conn = db.connect()?;
    let mut statement =
        conn.prepare("SELECT key, value FROM setting WHERE substr(key, 1, ?1) = ?2")?;
    let rows = statement.query_map(params![COPY_PREFIX.len() as i64, COPY_PREFIX], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut by_server = BTreeMap::new();
    for row in rows {
        let (key, value) = row?;
        if let (Some(server), Some(preference)) = (
            key.strip_prefix(COPY_PREFIX),
            CopyPreference::from_code(&value),
        ) {
            by_server.insert(server.to_owned(), preference);
        }
    }
    Ok(by_server)
}

/// Remembers `preference` for copying from `server`'s terminals.
pub fn save_copy(db: &Db, server: &str, preference: CopyPreference) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![format!("{COPY_PREFIX}{server}"), preference.code()],
    )?;
    Ok(())
}
