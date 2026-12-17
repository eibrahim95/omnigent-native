//! What New session remembers on this device, per server: the workspaces
//! confirmed on each host (`omnigent:recent-workspaces`) and the host and
//! agent picked last (`omnigent:last-host`, the official agent choice),
//! and each harness's model or Smart Routing pick and effort
//! (`omnigent:last-mode-by-harness`, `lib/modePreferences.ts:21`).

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{OptionalExtension as _, params};

use super::model::RECENTS_PER_HOST;
use super::setup::{HarnessSetting, ModelPick};
use crate::db::Db;
use crate::server::ServerUrl;
use crate::sessions::read_state::unix_now;

/// The workspaces confirmed on `host`, newest first.
pub fn recents(db: &Db, server: &ServerUrl, host: &str) -> Result<Vec<String>> {
    let conn = db.connect()?;
    let mut statement = conn.prepare(
        "SELECT path FROM recent_workspace WHERE server = ?1 AND host = ?2
         ORDER BY used_at DESC, rowid DESC LIMIT ?3",
    )?;
    let rows = statement.query_map(
        params![server.as_str(), host, RECENTS_PER_HOST as i64],
        |row| row.get(0),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Puts `path` first among the workspaces of `host`, keeping the
/// [`RECENTS_PER_HOST`] newest (`useRecentWorkspaces.ts:46-60`).
pub fn add_recent(db: &Db, server: &ServerUrl, host: &str, path: &str) -> Result<()> {
    let mut conn = db.connect()?;
    let tx = conn.transaction()?;
    let newest: Option<i64> = tx
        .query_row(
            "SELECT MAX(used_at) FROM recent_workspace WHERE server = ?1 AND host = ?2",
            params![server.as_str(), host],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let used_at = unix_now().max(newest.map_or(0, |newest| newest + 1));
    tx.execute(
        "INSERT INTO recent_workspace (server, host, path, used_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (server, host, path) DO UPDATE SET used_at = excluded.used_at",
        params![server.as_str(), host, path, used_at],
    )?;
    tx.execute(
        "DELETE FROM recent_workspace WHERE server = ?1 AND host = ?2 AND path NOT IN (
             SELECT path FROM recent_workspace WHERE server = ?1 AND host = ?2
             ORDER BY used_at DESC LIMIT ?3
         )",
        params![server.as_str(), host, RECENTS_PER_HOST as i64],
    )?;
    tx.commit()?;
    Ok(())
}

/// The host and agent picked last on `server`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastChoice {
    pub host: Option<String>,
    pub agent: Option<String>,
}

pub fn last_choice(db: &Db, server: &ServerUrl) -> Result<LastChoice> {
    let conn = db.connect()?;
    Ok(conn
        .query_row(
            "SELECT host, agent FROM new_session_choice WHERE server = ?1",
            params![server.as_str()],
            |row| {
                Ok(LastChoice {
                    host: row.get(0)?,
                    agent: row.get(1)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

pub fn set_last_host(db: &Db, server: &ServerUrl, host: &str) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO new_session_choice (server, host) VALUES (?1, ?2)
         ON CONFLICT (server) DO UPDATE SET host = excluded.host",
        params![server.as_str(), host],
    )?;
    Ok(())
}

pub fn set_last_agent(db: &Db, server: &ServerUrl, agent: &str) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO new_session_choice (server, agent) VALUES (?1, ?2)
         ON CONFLICT (server) DO UPDATE SET agent = excluded.agent",
        params![server.as_str(), agent],
    )?;
    Ok(())
}

/// The model and Smart Routing picked last for `harness` on `server`.
pub fn harness_setting(db: &Db, server: &ServerUrl, harness: &str) -> Result<HarnessSetting> {
    let conn = db.connect()?;
    let stored = conn
        .query_row(
            "SELECT model, routing, effort FROM new_session_model WHERE server = ?1 AND harness = ?2",
            params![server.as_str(), harness],
            setting,
        )
        .optional()?;
    Ok(stored.unwrap_or_default())
}

/// Every harness's remembered setting on `server`, by harness.
pub fn harness_settings(db: &Db, server: &ServerUrl) -> Result<HashMap<String, HarnessSetting>> {
    let conn = db.connect()?;
    let mut statement = conn.prepare(
        "SELECT model, routing, effort, harness FROM new_session_model WHERE server = ?1",
    )?;
    let rows = statement.query_map(params![server.as_str()], |row| {
        Ok((row.get::<_, String>(3)?, setting(row)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn setting(row: &rusqlite::Row) -> rusqlite::Result<HarnessSetting> {
    let (model, routing, effort): (Option<String>, bool, Option<String>) =
        (row.get(0)?, row.get(1)?, row.get(2)?);
    Ok(HarnessSetting {
        pick: ModelPick::from_stored(model, routing),
        effort: effort.unwrap_or_default(),
    })
}

pub fn set_harness_setting(
    db: &Db,
    server: &ServerUrl,
    harness: &str,
    setting: &HarnessSetting,
) -> Result<()> {
    let (model, routing) = match &setting.pick {
        ModelPick::Default => (None, false),
        ModelPick::Model(id) => (Some(id.as_str()), false),
        ModelPick::Routing => (None, true),
    };
    let effort = (!setting.effort.is_empty()).then_some(setting.effort.as_str());
    let conn = db.connect()?;
    conn.execute(
        "INSERT INTO new_session_model (server, harness, model, routing, effort)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (server, harness) DO UPDATE
         SET model = excluded.model, routing = excluded.routing, effort = excluded.effort",
        params![server.as_str(), harness, model, routing, effort],
    )?;
    Ok(())
}

/// The Agent SDK picked last for each bundle agent on `server`, by agent
/// (`omnigent:last-harness-by-agent`, `lib/harnessPreferences.ts:12`).
pub fn agent_sdks(db: &Db, server: &ServerUrl) -> Result<HashMap<String, String>> {
    let conn = db.connect()?;
    let mut statement =
        conn.prepare("SELECT agent, harness FROM new_session_agent_sdk WHERE server = ?1")?;
    let rows = statement.query_map(params![server.as_str()], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Remembers `harness` as `agent`'s Agent SDK, or forgets the pick when
/// `None`, so the agent runs its own.
pub fn set_agent_sdk(
    db: &Db,
    server: &ServerUrl,
    agent: &str,
    harness: Option<&str>,
) -> Result<()> {
    let conn = db.connect()?;
    match harness {
        Some(harness) => conn.execute(
            "INSERT INTO new_session_agent_sdk (server, agent, harness) VALUES (?1, ?2, ?3)
             ON CONFLICT (server, agent) DO UPDATE SET harness = excluded.harness",
            params![server.as_str(), agent, harness],
        )?,
        None => conn.execute(
            "DELETE FROM new_session_agent_sdk WHERE server = ?1 AND agent = ?2",
            params![server.as_str(), agent],
        )?,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> ServerUrl {
        ServerUrl::parse("http://127.0.0.1:7160").expect("a server url")
    }

    #[test]
    fn recents_keep_the_newest_eight_per_host() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let db = Db::open_in(dir.path()).expect("database opens");
        let server = server();
        for index in 0..10 {
            add_recent(&db, &server, "a", &format!("/w/{index}")).expect("stored");
        }
        add_recent(&db, &server, "a", "/w/3").expect("stored");
        add_recent(&db, &server, "b", "/other").expect("stored");
        let kept = recents(&db, &server, "a").expect("read");
        assert_eq!(
            kept,
            [
                "/w/3", "/w/9", "/w/8", "/w/7", "/w/6", "/w/5", "/w/4", "/w/2"
            ]
        );
        assert_eq!(recents(&db, &server, "b").expect("read"), ["/other"]);
    }

    #[test]
    fn the_last_host_and_agent_are_kept_apart() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let db = Db::open_in(dir.path()).expect("database opens");
        let server = server();
        assert_eq!(
            last_choice(&db, &server).expect("read"),
            LastChoice::default()
        );
        set_last_agent(&db, &server, "polly-id").expect("stored");
        set_last_host(&db, &server, "laptop").expect("stored");
        assert_eq!(
            last_choice(&db, &server).expect("read"),
            LastChoice {
                host: Some("laptop".into()),
                agent: Some("polly-id".into()),
            }
        );
    }

    #[test]
    fn a_harness_setting_is_kept_per_server_and_harness() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let db = Db::open_in(dir.path()).expect("database opens");
        let (one, two) = (
            server(),
            ServerUrl::parse("http://127.0.0.1:7170").expect("a server url"),
        );
        let opus = HarnessSetting {
            pick: ModelPick::Model("opus".into()),
            effort: "high".into(),
        };
        let routed = HarnessSetting {
            pick: ModelPick::Routing,
            effort: String::new(),
        };
        set_harness_setting(&db, &one, "claude-native", &opus).expect("stored");
        set_harness_setting(&db, &one, "codex-native", &routed).expect("stored");
        assert_eq!(
            harness_setting(&db, &one, "claude-native").expect("read"),
            opus
        );
        assert_eq!(
            harness_setting(&db, &one, "codex-native").expect("read"),
            routed
        );
        assert_eq!(
            harness_setting(&db, &two, "claude-native").expect("read"),
            HarnessSetting::default()
        );
        assert_eq!(harness_settings(&db, &one).expect("read").len(), 2);
        assert!(harness_settings(&db, &two).expect("read").is_empty());
        set_harness_setting(&db, &one, "claude-native", &HarnessSetting::default())
            .expect("stored");
        assert_eq!(
            harness_setting(&db, &one, "claude-native").expect("read"),
            HarnessSetting::default()
        );
    }

    #[test]
    fn an_agent_sdk_is_remembered_per_agent_and_forgotten_on_its_own() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let db = Db::open_in(dir.path()).expect("database opens");
        let server = server();
        set_agent_sdk(&db, &server, "polly", Some("codex")).expect("saved");
        set_agent_sdk(&db, &server, "debby", Some("pi")).expect("saved");
        set_agent_sdk(&db, &server, "polly", Some("cursor")).expect("replaced");
        let sdks = agent_sdks(&db, &server).expect("read");
        assert_eq!(sdks.get("polly").map(String::as_str), Some("cursor"));
        assert_eq!(sdks.get("debby").map(String::as_str), Some("pi"));
        set_agent_sdk(&db, &server, "polly", None).expect("forgotten");
        let sdks = agent_sdks(&db, &server).expect("read");
        assert!(!sdks.contains_key("polly"));
        let other = ServerUrl::parse("http://127.0.0.1:7161").expect("a server url");
        assert!(agent_sdks(&db, &other).expect("read").is_empty());
    }
}
