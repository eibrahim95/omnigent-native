mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, ScrollDelta, SharedString,
    TestAppContext, WindowBounds, WindowOptions, point, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::store as server_store;
use omnigent_native::db::Db;
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use support::{FixtureServer, closed_origin};
use tempfile::TempDir;

fn url(raw: &str) -> ServerUrl {
    ServerUrl::parse(raw).expect("server URL")
}

fn listed(db: &Db) -> Vec<(String, Option<String>)> {
    server_store::saved(db)
        .expect("saved servers load")
        .into_iter()
        .map(|saved| {
            (
                saved.url().as_str().to_owned(),
                saved.server_name().map(str::to_owned),
            )
        })
        .collect()
}

/// Every stored column of every row: url, connected_at, server_name,
/// username and grant_in_keychain.
type Row = (String, String, Option<String>, Option<String>, bool);

fn rows(db: &Db) -> Vec<Row> {
    let conn = db.connect().expect("connect");
    let mut statement = conn
        .prepare(
            "SELECT url, connected_at, server_name, username, grant_in_keychain
             FROM server ORDER BY url",
        )
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .expect("query")
        .map(|row| row.expect("row"))
        .collect()
}

#[test]
fn a_local_and_a_remote_server_are_both_saved_most_recent_first() {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let local = url("http://localhost:6767");
    let remote = url("https://omnigent.northwind.dev");
    server_store::save_entered(&db, &local).expect("save local");
    server_store::save_entered(&db, &remote).expect("save remote");
    server_store::remember_name(&db, &remote, Some("Northwind team server")).expect("name");

    assert_eq!(
        listed(&db),
        [
            (
                "https://omnigent.northwind.dev/".to_owned(),
                Some("Northwind team server".to_owned())
            ),
            ("http://localhost:6767/".to_owned(), None),
        ]
    );

    server_store::save_entered(&db, &local).expect("enter local again");
    assert_eq!(listed(&db)[0].0, "http://localhost:6767/");
    assert_eq!(listed(&db).len(), 2);
}

#[test]
fn the_saved_list_survives_reopening_the_database() {
    let dir = TempDir::new().expect("temp dir");
    {
        let db = Db::open_in(dir.path()).expect("database opens");
        server_store::save_entered(&db, &url("http://localhost:6767")).expect("save");
        let remote = url("https://lab.northwind.dev:6767");
        server_store::save_entered(&db, &remote).expect("save");
        server_store::remember_name(&db, &remote, Some("Lab")).expect("name");
    }
    let db = Db::open_in(dir.path()).expect("database reopens");
    assert_eq!(
        listed(&db),
        [
            (
                "https://lab.northwind.dev:6767/".to_owned(),
                Some("Lab".to_owned())
            ),
            ("http://localhost:6767/".to_owned(), None),
        ]
    );
    let current = server_store::current(&db).expect("load").expect("current");
    assert_eq!(current.server_name(), Some("Lab"));
}

#[test]
fn at_most_five_are_listed_and_no_row_is_deleted() {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    for port in 1..=7 {
        server_store::save_entered(&db, &url(&format!("http://localhost:{port}"))).expect("save");
    }
    let shown: Vec<_> = listed(&db).into_iter().map(|(url, _)| url).collect();
    assert_eq!(
        shown,
        [7, 6, 5, 4, 3].map(|port| format!("http://localhost:{port}/"))
    );
    assert_eq!(rows(&db).len(), 7);
}

#[test]
fn a_name_is_cleaned_and_a_missing_name_clears_the_stored_one() {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let remote = url("https://omnigent.northwind.dev");
    server_store::save_entered(&db, &remote).expect("save");
    server_store::remember_name(
        &db,
        &remote,
        Some("  Northwind\u{200b}   team  server\u{7} "),
    )
    .expect("name");
    assert_eq!(listed(&db)[0].1.as_deref(), Some("Northwind team server"));

    server_store::remember_name(&db, &remote, Some(&"x".repeat(80))).expect("long name");
    assert_eq!(listed(&db)[0].1.as_deref(), Some("x".repeat(64).as_str()));

    server_store::remember_name(&db, &remote, Some(" \u{7} ")).expect("blank name");
    assert_eq!(listed(&db)[0].1, None);
}

const SINGLE_USER: &[(&str, &str)] = &[
    (
        "/.well-known/omnigent.json",
        "well_known_header_single_user.http",
    ),
    ("/v1/info", "v1_info_single_user.http"),
    ("/v1/me", "v1_me_single_user.http"),
];

const NAMED_SINGLE_USER: &[(&str, &str)] = &[
    (
        "/.well-known/omnigent.json",
        "synthetic_well_known_named.http",
    ),
    ("/v1/info", "v1_info_single_user.http"),
    ("/v1/me", "v1_me_single_user.http"),
];

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

/// Launches on a database where `saved` were entered in order, the last
/// one most recently.
fn launch_with_saved(saved: &[&str], cx: &mut TestAppContext) -> Harness {
    launch_with_saved_at(saved, (1440., 900.), cx)
}

fn launch_with_saved_at(
    saved: &[&str],
    window_size: (f32, f32),
    cx: &mut TestAppContext,
) -> Harness {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    for raw in saved {
        server_store::save_entered(&db, &url(raw)).expect("save");
        std::thread::sleep(Duration::from_millis(2));
    }
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let current = server_store::current(&db).expect("saved server loads");
    cx.update(|cx| {
        gpui_kit::init(cx);
        omnigent_native::l10n::ENGLISH.apply(cx);
    });
    let shell_db = db.clone();
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(window_size.0), px(window_size.1)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                AppShell::new(
                    shell_db,
                    Settings::default(),
                    current,
                    MemoryKeychain::shared(),
                    support::FakeBrowser::shared(),
                    window,
                    cx,
                )
            })
        })
    });
    let (window, shell) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        db,
        window,
        shell,
    }
}

fn entered_url(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .entered_server()
            .map(|server| server.url().as_str().to_owned())
    })
}

fn connect(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("connect", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn switch_to(harness: &Harness, raw: &str, cx: &mut TestAppContext) {
    let target = url(raw);
    cx.update_window(harness.window, |_, window, cx| {
        harness
            .shell
            .update(cx, |shell, cx| shell.switch_to(target, window, cx));
    })
    .unwrap();
}

fn row(raw: &str) -> SharedString {
    SharedString::from(format!("recent-server:{}", url(raw)))
}

fn copy_button(raw: &str) -> SharedString {
    SharedString::from(format!("copy-recent-server:{}", url(raw)))
}

/// The form, its error line and each recent row's label.
fn connect_form(
    harness: &Harness,
    cx: &mut TestAppContext,
) -> (String, Option<String>, Vec<String>) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let field = window
            .find("server-url")
            .value()
            .unwrap_or_default()
            .to_owned();
        let error = window
            .try_find("connect-error")
            .and_then(|error| error.label().map(str::to_owned));
        let rows = window
            .try_find("recent-servers")
            .map(|_| {
                let mut rows: Vec<_> = gpui_kit::base::test_support::snapshots(window)
                    .into_iter()
                    .filter(|snapshot| {
                        snapshot
                            .path()
                            .last()
                            .is_some_and(|id| id.to_string().starts_with("recent-server:"))
                    })
                    .collect();
                rows.sort_by(|a, b| {
                    f32::from(a.bounds().origin.y).total_cmp(&f32::from(b.bounds().origin.y))
                });
                rows.into_iter()
                    .filter_map(|snapshot| snapshot.label().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        (field, error, rows)
    })
    .unwrap()
}

#[gpui_kit::test]
fn switching_enters_the_other_server_and_keeps_both_saved(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let remote = FixtureServer::start(NAMED_SINGLE_USER);
    let harness = launch_with_saved(&[remote.origin(), local.origin()], cx);
    connect(&harness, cx);
    let local_url = format!("{}/", local.origin());
    let remote_url = format!("{}/", remote.origin());
    assert_eq!(entered_url(&harness, cx), Some(local_url.clone()));

    switch_to(&harness, remote.origin(), cx);
    assert_eq!(entered_url(&harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(remote_url.as_str()));
        assert_eq!(window.find("connect").label(), Some("Connecting…"));
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(entered_url(&harness, cx), Some(remote_url.clone()));
    let named = cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .entered_server()
            .and_then(|server| server.server_name().map(str::to_owned))
    });
    assert_eq!(named.as_deref(), Some("Northwind team server"));
    assert_eq!(
        listed(&harness.db),
        [
            (remote_url.clone(), Some("Northwind team server".to_owned())),
            (local_url.clone(), None),
        ]
    );

    switch_to(&harness, local.origin(), cx);
    cx.run_until_parked();
    assert_eq!(entered_url(&harness, cx), Some(local_url.clone()));
    assert_eq!(listed(&harness.db)[0].0, local_url);
    assert_eq!(listed(&harness.db).len(), 2);
}

#[track_caller]
fn assert_failed_switch(target: &str, error: &str, harness: &Harness, cx: &mut TestAppContext) {
    let before = rows(&harness.db);
    switch_to(harness, target, cx);
    cx.run_until_parked();
    assert_eq!(entered_url(harness, cx), None);
    let (field, shown, _) = connect_form(harness, cx);
    assert_eq!(field, url(target).as_str());
    assert_eq!(shown.as_deref(), Some(error));
    assert_eq!(rows(&harness.db), before);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("Connect"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_switch_to_an_unreachable_server_shows_the_error_and_changes_nothing(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let unreachable = closed_origin();
    let harness = launch_with_saved(&[unreachable.as_str(), local.origin()], cx);
    connect(&harness, cx);
    assert!(entered_url(&harness, cx).is_some());
    assert_failed_switch(
        &unreachable,
        "Connection refused. Check that the server is running.",
        &harness,
        cx,
    );
}

#[gpui_kit::test]
fn a_switch_to_a_502_shows_the_error_and_changes_nothing(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let gateway = FixtureServer::start(&[(
        "/.well-known/omnigent.json",
        "synthetic_502_bad_gateway.http",
    )]);
    let harness = launch_with_saved(&[gateway.origin(), local.origin()], cx);
    connect(&harness, cx);
    assert!(entered_url(&harness, cx).is_some());
    assert_failed_switch(gateway.origin(), "502 Bad Gateway", &harness, cx);
}

#[gpui_kit::test]
fn a_failed_switch_to_a_server_never_saved_saves_nothing(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_with_saved(&[local.origin()], cx);
    connect(&harness, cx);
    let unreachable = closed_origin();
    assert_failed_switch(
        &unreachable,
        "Connection refused. Check that the server is running.",
        &harness,
        cx,
    );
    assert_eq!(rows(&harness.db).len(), 1);
}

#[gpui_kit::test]
fn the_connect_form_lists_recent_servers_with_their_names(cx: &mut TestAppContext) {
    let remote = FixtureServer::start(NAMED_SINGLE_USER);
    let lab = FixtureServer::start(&[(
        "/.well-known/omnigent.json",
        "synthetic_502_bad_gateway.http",
    )]);
    let harness = launch_with_saved(&[lab.origin(), remote.origin()], cx);
    let (_, _, labels) = connect_form(&harness, cx);
    assert_eq!(
        labels,
        [
            format!("Connect to recent server {}", remote.authority()),
            format!("Connect to recent server {}", lab.authority()),
        ]
    );
    connect(&harness, cx);
    switch_to(&harness, lab.origin(), cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("cancel-connection", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let (_, _, labels) = connect_form(&harness, cx);
    assert_eq!(
        labels[0],
        format!(
            "Connect to recent server Northwind team server ({})",
            remote.authority()
        )
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let title = window.find("recent-servers");
        assert_eq!(title.label(), Some("Recent servers"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_recent_row_fills_the_field_and_connects_and_rows_wait_while_connecting(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let unreachable = closed_origin();
    let harness = launch_with_saved(&[local.origin(), unreachable.as_str()], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!window.find(row(local.origin())).disabled().unwrap_or(false));
        window.click(row(local.origin()), cx);
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("Connecting…"));
        assert_eq!(window.find(row(local.origin())).disabled(), Some(true));
        assert_eq!(window.find(row(&unreachable)).disabled(), Some(true));
        assert!(
            !window
                .find(copy_button(local.origin()))
                .disabled()
                .unwrap_or(false)
        );
        window.click(row(&unreachable), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let local_url = format!("{}/", local.origin());
    assert_eq!(entered_url(&harness, cx), Some(local_url.clone()));
    assert_eq!(listed(&harness.db)[0].0, local_url);
}

#[gpui_kit::test]
fn the_copy_button_copies_the_url_and_shows_copied_for_a_moment(cx: &mut TestAppContext) {
    let harness = launch_with_saved(&["https://lab.northwind.dev:6767"], cx);
    let lab = "https://lab.northwind.dev:6767";
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let copy = window.find(copy_button(lab));
        assert_eq!(
            copy.label(),
            Some("Copy recent server URL lab.northwind.dev:6767")
        );
        assert_eq!(copy.description(), Some("Copy URL"));
        window.click(copy_button(lab), cx);
        window.render_frame(cx);
        let copy = window.find(copy_button(lab));
        assert_eq!(
            copy.label(),
            Some("Copied recent server URL lab.northwind.dev:6767")
        );
        assert_eq!(copy.description(), Some("Copied"));
    })
    .unwrap();
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("https://lab.northwind.dev:6767/"));
    cx.executor().advance_clock(Duration::from_millis(1500));
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(copy_button(lab)).description(),
            Some("Copy URL")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_connect_page_scrolls_to_its_last_recent_server_in_a_small_window(cx: &mut TestAppContext) {
    let saved = [
        "https://192.168.1.20:6767",
        "https://lab.northwind.dev:6767",
        "https://omnigent.northwind.dev",
        "http://localhost:6767",
    ];
    let harness = launch_with_saved_at(&saved, (720., 480.), cx);
    let bottom = |cx: &mut TestAppContext| {
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            f32::from(window.find(row(saved[0])).bounds().bottom())
        })
        .unwrap()
    };
    assert!(bottom(cx) > 480., "the last row starts out of view");
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.scroll(
            "recent-servers",
            ScrollDelta::Pixels(point(px(0.), px(-400.))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert!(bottom(cx) <= 480. - 48., "the last row clears the footer");
}
