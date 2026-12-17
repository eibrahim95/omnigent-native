use anyhow::Result;
use rusqlite::params;

use crate::db::Db;
use crate::server::ServerUrl;

/// Records who signed in to an entered server and whether the refresh grant
/// is now in the keychain. No password or token is written.
pub fn remember(db: &Db, url: &ServerUrl, username: &str, grant_in_keychain: bool) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "UPDATE server SET username = ?2, grant_in_keychain = ?3 WHERE url = ?1",
        params![url.as_str(), username, grant_in_keychain],
    )?;
    Ok(())
}

/// The grant for `url` is no longer used, whether or not the keychain let
/// it be removed. The username stays to prefill the next sign-in.
pub fn forget_grant(db: &Db, url: &ServerUrl) -> Result<()> {
    set_grant_in_keychain(db, url, false)
}

/// Records whether the keychain holds the grant in use for `url`, after a
/// rotated grant was or was not stored.
pub fn set_grant_in_keychain(db: &Db, url: &ServerUrl, grant_in_keychain: bool) -> Result<()> {
    let conn = db.connect()?;
    conn.execute(
        "UPDATE server SET grant_in_keychain = ?2 WHERE url = ?1",
        params![url.as_str(), grant_in_keychain],
    )?;
    Ok(())
}
