use omnigent_native::db::{Db, MIGRATIONS};
use tempfile::TempDir;

fn fresh_db() -> (TempDir, Db) {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    (dir, db)
}

#[test]
fn migrations_are_valid() {
    MIGRATIONS.validate().expect("migrations validate");
}

#[test]
fn migrations_apply_once() {
    let dir = TempDir::new().expect("temp dir");
    let first = Db::open_in(dir.path()).expect("first open");
    let version = first.schema_version().expect("version");
    assert!(version >= 1);
    assert_eq!(first.applied_at_open(), version);

    let second = Db::open_in(dir.path()).expect("second open");
    assert_eq!(second.schema_version().expect("version"), version);
    assert_eq!(second.applied_at_open(), 0);
}

#[test]
fn the_database_uses_wal_and_foreign_keys() {
    let (_dir, db) = fresh_db();
    let conn = db.connect().expect("connect");
    let mode: String = conn
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    let keys: i64 = conn
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    assert_eq!(keys, 1);
}

#[test]
fn the_example_note_table_is_gone_after_migrating() {
    let (_dir, db) = fresh_db();
    let conn = db.connect().expect("connect");
    let notes: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name IN ('note', 'note_created_at')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(notes, 0);
}
