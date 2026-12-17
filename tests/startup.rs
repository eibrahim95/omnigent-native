use std::process::Command;

use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_omnigent_native");

#[test]
fn version_prints_the_package_and_version() {
    let output = Command::new(BIN)
        .arg("--version")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("runs");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        format!("omnigent_native {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn migrate_creates_the_database_in_a_fresh_folder() {
    let dir = TempDir::new().expect("temp dir");
    let data = dir.path().join("fresh");
    let run = || {
        Command::new(BIN)
            .arg("migrate")
            .env("APP_DATA_DIR", &data)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .expect("runs")
    };
    let first = run();
    assert!(first.status.success(), "{first:?}");
    assert!(data.join("omnigent_native.sqlite3").is_file());
    let first_out = String::from_utf8_lossy(&first.stdout).into_owned();
    assert!(first_out.contains("applied 16 migrations"), "{first_out}");

    let second = run();
    let second_out = String::from_utf8_lossy(&second.stdout).into_owned();
    assert!(
        second_out.contains("schema version 16 (applied 0 migrations)"),
        "{second_out}"
    );
}

#[test]
fn an_unusable_data_folder_fails_and_names_it() {
    let dir = TempDir::new().expect("temp dir");
    let blocker = dir.path().join("not-a-folder");
    std::fs::write(&blocker, b"file").expect("write");
    let data = blocker.join("data");
    let output = Command::new(BIN)
        .arg("migrate")
        .env("APP_DATA_DIR", &data)
        .output()
        .expect("runs");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(&data.display().to_string()), "{stderr}");
}
