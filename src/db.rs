use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use directories::ProjectDirs;
use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};

use crate::{APP_ID, PKG};

const MIGRATION_LIST: &[M<'static>] = &[
    M::up(include_str!("../migrations/0001_notes.sql")),
    M::up(include_str!("../migrations/0002_settings.sql")),
    M::up(include_str!("../migrations/0003_servers.sql")),
    M::up(include_str!("../migrations/0004_drop_notes.sql")),
    M::up(include_str!("../migrations/0005_server_sign_in.sql")),
    M::up(include_str!("../migrations/0006_project_folders.sql")),
    M::up(include_str!("../migrations/0007_session_display.sql")),
    M::up(include_str!("../migrations/0008_server_name.sql")),
    M::up(include_str!("../migrations/0009_session_read_state.sql")),
    M::up(include_str!("../migrations/0010_new_session.sql")),
    M::up(include_str!("../migrations/0011_session_show.sql")),
    M::up(include_str!("../migrations/0012_session_visit.sql")),
    M::up(include_str!("../migrations/0013_new_session_model.sql")),
    M::up(include_str!("../migrations/0014_open_windows.sql")),
    M::up(include_str!("../migrations/0015_new_session_effort.sql")),
    M::up(include_str!("../migrations/0016_new_session_agent_sdk.sql")),
];

pub const MIGRATIONS: Migrations<'static> = Migrations::from_slice(MIGRATION_LIST);

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("APP_DATA_DIR").filter(|dir| !dir.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    ProjectDirs::from_path(PathBuf::from(APP_ID))
        .map(|dirs| dirs.data_dir().to_path_buf())
        .ok_or_else(|| anyhow!("no home folder to keep data in; set APP_DATA_DIR"))
}

#[derive(Clone, Debug)]
pub struct Db {
    path: PathBuf,
    applied_at_open: usize,
    one_window: bool,
}

impl Db {
    pub fn open_default() -> Result<Self> {
        Self::open_in(&data_dir()?)
    }

    pub fn open_in(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("cannot create the data folder {}", dir.display()))?;
        let mut db = Self {
            path: dir.join(format!("{PKG}.sqlite3")),
            applied_at_open: 0,
            one_window: false,
        };
        let before = db.schema_version()?;
        let mut conn = db.connect()?;
        MIGRATIONS
            .to_latest(&mut conn)
            .with_context(|| format!("cannot migrate {}", db.path.display()))?;
        db.applied_at_open = db.schema_version()? - before;
        Ok(db)
    }

    /// The same data folder for a window that connects for itself alone
    /// (New Window on Different Server…): a server it enters is recorded,
    /// so its sign-in can be kept, but never becomes the one the app
    /// connects to at launch (`main.js:5050-5079`).
    pub fn for_one_window(&self) -> Self {
        Self {
            one_window: true,
            ..self.clone()
        }
    }

    /// Whether this is [`for_one_window`](Self::for_one_window)'s handle.
    pub fn is_one_window(&self) -> bool {
        self.one_window
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn applied_at_open(&self) -> usize {
        self.applied_at_open
    }

    pub fn connect(&self) -> Result<Connection> {
        let conn = Connection::open(&self.path)
            .with_context(|| format!("cannot open {}", self.path.display()))?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(conn)
    }

    pub fn schema_version(&self) -> Result<usize> {
        let conn = self.connect()?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        Ok(usize::try_from(version)?)
    }
}
