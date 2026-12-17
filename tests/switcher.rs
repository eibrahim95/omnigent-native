mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Modifiers, Point, SharedString, TestAppContext,
    VisualTestContext, WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use omnigent_native::switcher::store;
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";
const LIST: &str = "synthetic_sessions_mine_switcher.http";

/// "First live item": in project ledger-api, waiting on a request, and the
/// most recently updated.
const A: &str = "9ad6a61dda4e4b05a1486ee1df733596";
/// "Populated transcript", running.
const B: &str = "e47ccd861bde40f4b722586bf3790866";
/// "Empty session".
const C: &str = "3cd0a81fb99248bb84759c3f3ac3507c";
const OTHER_SERVER: &str = "http://other.example.test:6767";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    db: Db,
    url: ServerUrl,
    window: AnyWindowHandle,
}

fn enter(cx: &mut TestAppContext) -> Harness {
    enter_seeded(|_, _| {}, cx)
}

/// Enters the local server listing A, B and C, after `seed` wrote to the
/// data folder.
fn enter_seeded(seed: impl FnOnce(&Db, &ServerUrl), cx: &mut TestAppContext) -> Harness {
    let mut routes: Vec<(String, String)> = vec![
        (PROJECTS.into(), "sessions_projects_empty.http".into()),
        (MINE.into(), LIST.into()),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http".into(),
        ),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http".into(),
        ),
    ];
    routes.extend(support::session_routes(
        B,
        "session_snapshot_populated.http",
    ));
    routes.extend(support::session_routes(C, "session_snapshot_empty.http"));
    routes.extend(support::session_routes(A, "session_snapshot_empty.http"));
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(p, f)| (p.as_str(), f.as_str()))
        .collect();
    let server = FixtureServer::start(&routes);
    for id in [A, B, C] {
        server
            .streams()
            .serve(&format!("/v1/sessions/{id}/stream"), "sse_text_turn.http");
    }
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    seed(&db, &url);
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
        omnigent_native::app::bind_keys(cx);
    });
    let (shell_db, shell_url) = (db.clone(), url.clone());
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1440.), px(900.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = AppShell::new(
                    shell_db,
                    Settings::default(),
                    None,
                    MemoryKeychain::shared(),
                    support::FakeBrowser::shared(),
                    window,
                    cx,
                );
                shell.enter(EnteredServer::new(shell_url, "local"), window, cx);
                shell
            })
        })
    });
    let window = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens")
        .0;
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        server,
        db,
        url,
        window,
    }
}

fn click(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn press(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.press(&key, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn release_ctrl(harness: &Harness, cx: &mut TestAppContext) {
    let mut window = VisualTestContext::from_window(harness.window, cx);
    window.simulate_modifiers_change(Modifiers::none());
    cx.run_until_parked();
}

/// Opens A, then B, then C from the sidebar.
fn visit_a_b_c(harness: &Harness, cx: &mut TestAppContext) {
    for id in [A, B, C] {
        click(harness, &format!("session-row-{id}"), cx);
    }
    assert_eq!(open_session(harness, cx).as_deref(), Some(C));
}

fn open_session(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        [A, B, C]
            .into_iter()
            .find(|id| {
                window
                    .try_find(SharedString::from(format!("session-row-{id}")))
                    .is_some_and(|row| row.selected() == Some(true))
            })
            .map(str::to_owned)
    })
    .unwrap()
}

fn found<T>(
    harness: &Harness,
    id: &str,
    cx: &mut TestAppContext,
    read: impl Fn(&gpui_kit::test::ElementSnapshot) -> T,
) -> Option<T> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .filter(|found| found.visible())
            .map(|found| read(&found))
    })
    .unwrap()
}

fn shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    found(harness, id, cx, |_| ()).is_some()
}

/// Each row's title, with `>` before the highlighted one and `*` after the
/// open session.
fn rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    (0..10)
        .map_while(|at| {
            found(harness, &format!("switcher-row-{at}"), cx, |row| {
                format!(
                    "{}{}{}",
                    if row.selected() == Some(true) {
                        ">"
                    } else {
                        ""
                    },
                    row.label().unwrap_or_default(),
                    if row.description().is_some() { "*" } else { "" },
                )
            })
        })
        .collect()
}

#[gpui_kit::test]
fn ctrl_tab_lists_sessions_by_visit_and_release_opens_the_highlighted_one(cx: &mut TestAppContext) {
    let harness = enter(cx);
    visit_a_b_c(&harness, cx);
    press(&harness, "ctrl-tab", cx);
    assert!(shown(&harness, "switcher", cx));
    assert_eq!(
        rows(&harness, cx),
        ["Empty session*", ">Populated transcript", "First live item"],
        "visit order, not activity"
    );
    assert_eq!(
        found(&harness, "switcher-project-2", cx, |p| p
            .label()
            .map(str::to_owned))
        .flatten()
        .as_deref(),
        Some("ledger-api")
    );
    assert!(shown(&harness, "switcher-status-2", cx), "needs response");
    assert!(shown(&harness, "switcher-status-1", cx), "running");
    assert_eq!(
        found(&harness, "switcher-hint", cx, |_| ()).map(|_| ()),
        Some(())
    );
    press(&harness, "ctrl-tab", cx);
    assert_eq!(
        rows(&harness, cx),
        ["Empty session*", "Populated transcript", ">First live item"]
    );
    assert_eq!(open_session(&harness, cx).as_deref(), Some(C), "not yet");
    release_ctrl(&harness, cx);
    assert!(!shown(&harness, "switcher", cx));
    assert_eq!(open_session(&harness, cx).as_deref(), Some(A));

    press(&harness, "ctrl-tab", cx);
    assert_eq!(
        rows(&harness, cx),
        ["First live item*", ">Empty session", "Populated transcript"],
        "the switch was a visit"
    );
    release_ctrl(&harness, cx);
    assert_eq!(open_session(&harness, cx).as_deref(), Some(C));
}

#[gpui_kit::test]
fn tab_wraps_and_releasing_on_the_open_session_stays(cx: &mut TestAppContext) {
    let harness = enter(cx);
    visit_a_b_c(&harness, cx);
    press(&harness, "ctrl-tab", cx);
    press(&harness, "ctrl-tab", cx);
    press(&harness, "ctrl-tab", cx);
    assert_eq!(
        rows(&harness, cx),
        [">Empty session*", "Populated transcript", "First live item"]
    );
    press(&harness, "ctrl-shift-tab", cx);
    assert_eq!(
        rows(&harness, cx),
        ["Empty session*", "Populated transcript", ">First live item"]
    );
    press(&harness, "ctrl-tab", cx);
    release_ctrl(&harness, cx);
    assert!(!shown(&harness, "switcher", cx));
    assert_eq!(open_session(&harness, cx).as_deref(), Some(C));
}

#[gpui_kit::test]
fn escape_and_focus_loss_cancel_and_a_late_release_does_nothing(cx: &mut TestAppContext) {
    let harness = enter(cx);
    visit_a_b_c(&harness, cx);
    press(&harness, "ctrl-tab", cx);
    press(&harness, "escape", cx);
    assert!(!shown(&harness, "switcher", cx));
    release_ctrl(&harness, cx);
    assert_eq!(open_session(&harness, cx).as_deref(), Some(C));

    cx.update_window(harness.window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    press(&harness, "ctrl-tab", cx);
    assert!(shown(&harness, "switcher", cx));
    VisualTestContext::from_window(harness.window, cx).deactivate_window();
    cx.run_until_parked();
    assert!(!shown(&harness, "switcher", cx));
    release_ctrl(&harness, cx);
    assert_eq!(open_session(&harness, cx).as_deref(), Some(C));

    press(&harness, "ctrl-tab", cx);
    assert_eq!(
        rows(&harness, cx),
        ["Empty session*", ">Populated transcript", "First live item"],
        "cancelling changed no order"
    );
}

#[gpui_kit::test]
fn a_session_archived_during_the_gesture_is_skipped(cx: &mut TestAppContext) {
    let harness = enter(cx);
    visit_a_b_c(&harness, cx);
    press(&harness, "ctrl-tab", cx);
    let mut row = listed_row(B);
    row["archived"] = serde_json::json!(true);
    harness
        .server
        .updates()
        .send(&serde_json::json!({"type": "changed", "items": [row]}).to_string());
    for _ in 0..400 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
        if rows(&harness, cx).len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(rows(&harness, cx), ["Empty session*", ">First live item"]);
    release_ctrl(&harness, cx);
    assert_eq!(open_session(&harness, cx).as_deref(), Some(A));
}

#[gpui_kit::test]
fn one_session_shows_alone_and_none_keeps_it_closed(cx: &mut TestAppContext) {
    let harness = enter(cx);
    press(&harness, "ctrl-tab", cx);
    assert!(!shown(&harness, "switcher", cx), "nothing visited");
    click(&harness, &format!("session-row-{C}"), cx);
    press(&harness, "ctrl-tab", cx);
    assert_eq!(rows(&harness, cx), [">Empty session*"]);
    release_ctrl(&harness, cx);
    assert!(!shown(&harness, "switcher", cx));
    assert_eq!(open_session(&harness, cx).as_deref(), Some(C));
}

#[gpui_kit::test]
fn visits_are_kept_per_server(cx: &mut TestAppContext) {
    let harness = enter_seeded(
        |db, url| {
            let other = ServerUrl::parse(OTHER_SERVER).expect("url");
            store::record_visit(db, &other, A, 30).unwrap();
            store::record_visit(db, url, B, 10).unwrap();
            store::record_visit(db, url, A, 20).unwrap();
        },
        cx,
    );
    press(&harness, "ctrl-tab", cx);
    assert_eq!(
        rows(&harness, cx),
        [">First live item", "Populated transcript"],
        "the visits kept for this server, none open"
    );
    press(&harness, "escape", cx);
    click(&harness, &format!("session-row-{C}"), cx);
    assert_eq!(store::visits(&harness.db, &harness.url).unwrap(), [C, A, B]);
    let other = ServerUrl::parse(OTHER_SERVER).unwrap();
    assert_eq!(store::visits(&harness.db, &other).unwrap(), [A]);
}

#[gpui_kit::test]
fn plain_tab_is_left_alone(cx: &mut TestAppContext) {
    let harness = enter(cx);
    visit_a_b_c(&harness, cx);
    press(&harness, "tab", cx);
    assert!(!shown(&harness, "switcher", cx));
    assert_eq!(open_session(&harness, cx).as_deref(), Some(C));
}

fn listed_row(id: &str) -> serde_json::Value {
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v0.24.0")
            .join(LIST),
    )
    .unwrap();
    let body = raw.split("\n\n").nth(1).expect("a body");
    let list: serde_json::Value = serde_json::from_str(body).unwrap();
    list["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .cloned()
        .expect("the row")
}
