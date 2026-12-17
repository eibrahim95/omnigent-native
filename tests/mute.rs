mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, Role, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::{Client, ServerUrl};
use omnigent_native::sessions::{LiveUpdates, MUTE_GRACE};
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use support::FixtureServer;
use tempfile::TempDir;

const INFO: &str = "/v1/info";
const PROJECTS: &str = "/v1/sessions/projects";
const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const INFRA: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=mine&project=infra&expand_families=true";

/// "Tidy scratch notes" and "Summarize today's scratch notes", the design's
/// two unfiled sessions.
const TIDY: &str = "0000000000000000000000000000000f";
const SUMMARIZE: &str = "00000000000000000000000000000010";
/// "Rotate staging TLS certificates", filed in the muted infra project.
const ROTATE: &str = "00000000000000000000000000000005";

const WINDOW: (f32, f32) = (1440., 900.);

fn session(id: &str) -> String {
    format!("/v1/sessions/{id}")
}

/// The design's sessions on a single-user v0.24.0 server, which can mute
/// sessions.
fn design() -> Vec<(String, &'static str)> {
    vec![
        (INFO.into(), "v1_info_single_user.http"),
        (PROJECTS.into(), "synthetic_design_projects.http"),
        (MINE.into(), "synthetic_design_live_mine.http"),
        (MINE_PINNED.into(), "synthetic_design_mine_pinned.http"),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
        (INFRA.into(), "synthetic_design_live_project_infra.http"),
    ]
}

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: gpui_kit::Entity<AppShell>,
}

fn enter(routes: &[(String, &'static str)], cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(target, fixture)| (target.as_str(), *fixture))
        .collect();
    let server = FixtureServer::start(&routes);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
    });
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(WINDOW.0), px(WINDOW.1)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = AppShell::new(
                    db,
                    Settings::default(),
                    None,
                    MemoryKeychain::shared(),
                    support::FakeBrowser::shared(),
                    window,
                    cx,
                );
                shell.enter(EnteredServer::new(url, "local"), window, cx);
                shell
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
        server,
        window,
        shell,
    }
}

fn click(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    press(harness, id, cx);
    cx.run_until_parked();
}

/// Clicks `id` and leaves what the click started unfinished.
fn press(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
}

fn key(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| window.press(&key, cx))
        .unwrap();
    cx.run_until_parked();
}

fn snapshot(
    harness: &Harness,
    id: &str,
    cx: &mut TestAppContext,
) -> Option<gpui_kit::test::ElementSnapshot> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.try_find(SharedString::from(id.clone()))
    })
    .unwrap()
}

fn shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    snapshot(harness, id, cx).is_some_and(|found| found.visible())
}

/// The row menu's items, top to bottom, as `(label, disabled)`.
fn menu_items(harness: &Harness, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        match window.try_find("session-menu") {
            None => Vec::new(),
            Some(_) => window
                .within("session-menu")
                .find_all_by_role(Role::MenuItem)
                .into_iter()
                .filter_map(|found| {
                    let label = found.label()?.to_owned();
                    Some((label, found.disabled() == Some(true)))
                })
                .collect(),
        }
    })
    .unwrap()
}

fn open_menu(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    click(harness, &format!("session-actions-{id}"), cx);
}

/// The text of the toasts on screen.
fn toasts(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| {
                text.path()
                    .iter()
                    .any(|id| format!("{id:?}").contains("session-toast"))
            })
            .map(|text| text.text().to_owned())
            .collect()
    })
    .unwrap()
}

fn patches(harness: &Harness) -> Vec<(String, serde_json::Value)> {
    harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method == "PATCH")
        .map(|request| {
            let body = serde_json::from_str(&request.body).expect("a JSON body");
            (request.path, body)
        })
        .collect()
}

fn mute_body(value: &str) -> serde_json::Value {
    serde_json::json!({"labels": {"omnigent.muted": value}})
}

#[test]
fn info_reads_the_mute_capabilities_and_an_older_server_has_none() {
    let server = FixtureServer::start(&[(INFO, "v1_info_single_user.http")]);
    let info = Client::new(ServerUrl::parse(server.origin()).unwrap())
        .info()
        .expect("info");
    assert!(info.session_mute);
    assert!(info.project_mute);

    let older = FixtureServer::start(&[(INFO, "synthetic_v1_info_without_mute.http")]);
    let info = Client::new(ServerUrl::parse(older.origin()).unwrap())
        .info()
        .expect("info");
    assert!(!info.session_mute);
    assert!(!info.project_mute);
}

#[test]
fn the_client_mutes_with_the_viewers_label_and_reads_back_the_session() {
    let id = "6b3bdf580c4e4b60b53394e80812d720";
    let server = FixtureServer::start(&[(&session(id), "session_mute_patch_muted.http")]);
    let client = Client::new(ServerUrl::parse(server.origin()).unwrap());
    let row = client.set_session_muted(id, true).expect("muted");
    assert_eq!(
        row.labels.get("omnigent.muted").map(String::as_str),
        Some("1")
    );
    server.set_route(&session(id), &["session_mute_patch_unmuted.http"]);
    let row = client.set_session_muted(id, false).expect("unmuted");
    assert_eq!(row.labels.get("omnigent.muted"), None);

    let sent = server.requests_to(&session(id));
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|request| request.method == "PATCH"));
    assert_eq!(
        sent[0].header("content-type"),
        Some("application/json"),
        "{sent:?}"
    );
    let bodies: Vec<serde_json::Value> = sent
        .iter()
        .map(|request| serde_json::from_str(&request.body).unwrap())
        .collect();
    assert_eq!(bodies, [mute_body("1"), mute_body("")]);
}

#[test]
fn the_client_reports_a_session_it_cannot_mute() {
    let id = "0000000000000000000000000000dead";
    let server = FixtureServer::start(&[(&session(id), "session_mute_patch_unknown.http")]);
    let client = Client::new(ServerUrl::parse(server.origin()).unwrap());
    let error = client.set_session_muted(id, true).expect_err("refused");
    assert!(error.is_not_found(), "{error:?}");
}

#[gpui_kit::test]
fn the_row_menu_offers_mute_and_draws_the_other_actions_disabled(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    assert!(!shown(&harness, "session-menu", cx));
    let trigger = snapshot(&harness, &format!("session-actions-{TIDY}"), cx).expect("trigger");
    assert_eq!(trigger.label(), Some("Conversation actions"));
    assert_eq!(trigger.expanded(), Some(false));
    for id in [
        format!("session-pin-{TIDY}"),
        format!("session-archive-{TIDY}"),
    ] {
        assert_eq!(
            snapshot(&harness, &id, cx).expect(&id).disabled(),
            Some(true),
            "{id}"
        );
    }

    open_menu(&harness, TIDY, cx);
    assert_eq!(
        snapshot(&harness, &format!("session-actions-{TIDY}"), cx)
            .unwrap()
            .expanded(),
        Some(true)
    );
    assert_eq!(
        menu_items(&harness, cx),
        [
            ("Open in new window".to_owned(), false),
            ("Mute".to_owned(), false),
            ("Mark as unread".to_owned(), false),
            ("Archive".to_owned(), true),
        ]
    );

    click(&harness, "session-menu-archive", cx);
    assert!(
        shown(&harness, "session-menu", cx),
        "disabled items do nothing"
    );
    assert!(patches(&harness).is_empty());
}

#[gpui_kit::test]
fn a_server_without_session_mute_offers_no_mute(cx: &mut TestAppContext) {
    let mut routes = design();
    routes[0].1 = "synthetic_v1_info_without_mute.http";
    let harness = enter(&routes, cx);
    open_menu(&harness, TIDY, cx);
    assert_eq!(
        menu_items(&harness, cx),
        [
            ("Open in new window".to_owned(), false),
            ("Mark as unread".to_owned(), false),
            ("Archive".to_owned(), true),
        ]
    );
}

#[gpui_kit::test]
fn muting_saves_the_label_and_mutes_only_that_session(cx: &mut TestAppContext) {
    let mut routes = design();
    routes.push((session(TIDY), "session_mute_patch_muted.http"));
    let harness = enter(&routes, cx);
    assert!(!shown(&harness, &format!("session-muted-{TIDY}"), cx));

    open_menu(&harness, TIDY, cx);
    click(&harness, "session-menu-mute", cx);

    assert!(
        !shown(&harness, "session-menu", cx),
        "choosing closes the menu"
    );
    assert_eq!(patches(&harness), [(session(TIDY), mute_body("1"))]);
    assert!(shown(&harness, &format!("session-muted-{TIDY}"), cx));
    assert!(!shown(&harness, &format!("session-muted-{SUMMARIZE}"), cx));
    open_menu(&harness, TIDY, cx);
    assert_eq!(menu_items(&harness, cx)[1], ("Unmute".to_owned(), false));
    key(&harness, "escape", cx);
    open_menu(&harness, SUMMARIZE, cx);
    assert_eq!(menu_items(&harness, cx)[1], ("Mute".to_owned(), false));

    harness
        .server
        .set_route(&session(TIDY), &["session_mute_patch_unmuted.http"]);
    key(&harness, "escape", cx);
    open_menu(&harness, TIDY, cx);
    click(&harness, "session-menu-mute", cx);
    assert_eq!(
        patches(&harness),
        [
            (session(TIDY), mute_body("1")),
            (session(TIDY), mute_body(""))
        ]
    );
    assert!(!shown(&harness, &format!("session-muted-{TIDY}"), cx));
    assert!(toasts(&harness, cx).is_empty());
}

#[gpui_kit::test]
fn a_mute_the_server_refuses_is_undone_and_said(cx: &mut TestAppContext) {
    let mut routes = design();
    routes.push((session(TIDY), "session_mute_patch_unknown.http"));
    let harness = enter(&routes, cx);
    open_menu(&harness, TIDY, cx);
    press(&harness, "session-menu-mute", cx);
    assert!(
        shown(&harness, &format!("session-muted-{TIDY}"), cx),
        "the row shows muted at once"
    );

    cx.run_until_parked();
    assert!(!shown(&harness, &format!("session-muted-{TIDY}"), cx));
    assert_eq!(toasts(&harness, cx), ["Couldn't mute the session."]);
    open_menu(&harness, TIDY, cx);
    assert_eq!(menu_items(&harness, cx)[1], ("Mute".to_owned(), false));
}

#[gpui_kit::test]
fn a_second_toggle_while_the_first_saves_is_refused(cx: &mut TestAppContext) {
    let mut routes = design();
    routes.push((session(TIDY), "session_mute_patch_muted.http"));
    let harness = enter(&routes, cx);
    open_menu(&harness, TIDY, cx);
    press(&harness, "session-menu-mute", cx);
    press(&harness, &format!("session-actions-{TIDY}"), cx);
    press(&harness, "session-menu-mute", cx);
    assert_eq!(
        toasts(&harness, cx),
        ["Still saving. Try again in a moment."]
    );

    cx.run_until_parked();
    assert_eq!(patches(&harness), [(session(TIDY), mute_body("1"))]);
    assert!(shown(&harness, &format!("session-muted-{TIDY}"), cx));
}

#[gpui_kit::test]
fn a_session_muted_with_its_project_says_so_and_cannot_be_unmuted_here(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    click(&harness, "project-infra", cx);
    assert!(shown(&harness, &format!("session-muted-{ROTATE}"), cx));
    open_menu(&harness, ROTATE, cx);
    assert_eq!(
        menu_items(&harness, cx)[1],
        ("Muted with project".to_owned(), true)
    );
    click(&harness, "session-menu-mute", cx);
    assert!(patches(&harness).is_empty());
}

#[gpui_kit::test]
fn the_row_menu_works_from_the_keyboard(cx: &mut TestAppContext) {
    let mut routes = design();
    routes.push((session(TIDY), "session_mute_patch_muted.http"));
    let harness = enter(&routes, cx);
    let trigger = format!("session-actions-{TIDY}");
    click(&harness, &format!("session-row-{TIDY}"), cx);
    // Opening the session puts the keyboard in its composer; the open row
    // takes it back when clicked again.
    click(&harness, &format!("session-row-{TIDY}"), cx);
    key(&harness, "tab", cx);
    assert_eq!(
        snapshot(&harness, &trigger, cx).unwrap().focused(),
        Some(true)
    );

    key(&harness, "enter", cx);
    assert!(shown(&harness, "session-menu", cx));
    assert_eq!(
        snapshot(&harness, "session-menu-mute", cx)
            .unwrap()
            .selected(),
        Some(false),
        "the menu opens with nothing highlighted, as the design shows it"
    );
    key(&harness, "escape", cx);
    assert!(!shown(&harness, "session-menu", cx));
    assert_eq!(
        snapshot(&harness, &trigger, cx).unwrap().focused(),
        Some(true)
    );

    key(&harness, "enter", cx);
    key(&harness, "down", cx);
    key(&harness, "down", cx);
    assert_eq!(
        snapshot(&harness, "session-menu-mute", cx)
            .unwrap()
            .selected(),
        Some(true),
        "the arrows walk the enabled items"
    );
    key(&harness, "enter", cx);
    assert!(!shown(&harness, "session-menu", cx));
    assert_eq!(patches(&harness), [(session(TIDY), mute_body("1"))]);
}

fn with_live<R>(
    harness: &Harness,
    cx: &mut TestAppContext,
    read: impl FnOnce(&LiveUpdates) -> R,
) -> Option<R> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .sessions()
            .and_then(|sessions| sessions.read(cx).live().map(read))
    })
}

fn waiting(harness: &Harness, cx: &mut TestAppContext) -> usize {
    with_live(harness, cx, LiveUpdates::waiting).unwrap_or(0)
}

/// Waits in real time, the fake clock still, for the socket's thread to
/// settle, then lets the list take what it reported.
fn settle_live(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..5000 {
        cx.run_until_parked();
        while waiting(harness, cx) > 0 {
            cx.executor().advance_clock(Duration::from_millis(1));
            cx.run_until_parked();
        }
        if with_live(harness, cx, LiveUpdates::is_settled).unwrap_or(true) && done(harness, cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the live updates did not settle");
}

fn now(cx: &TestAppContext) -> Instant {
    cx.executor().now()
}

/// The design's row of "Tidy scratch notes" in a `changed` frame, as the
/// list read it: not muted.
fn tidy_changed() -> String {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0/synthetic_design_live_mine.http");
    let text = std::fs::read_to_string(path).expect("fixture");
    let page: serde_json::Value =
        serde_json::from_str(text.lines().last().expect("a body")).expect("JSON");
    let row = page["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == TIDY)
        .expect("Tidy scratch notes")
        .clone();
    serde_json::json!({"type": "changed", "items": [row]}).to_string()
}

#[gpui_kit::test]
fn a_stale_row_does_not_undo_a_mute_until_the_server_is_asked_again(cx: &mut TestAppContext) {
    let mut routes = design();
    routes.push((session(TIDY), "session_mute_patch_muted.http"));
    let harness = enter(&routes, cx);
    settle_live(&harness, cx, |harness, _| {
        harness.server.updates().open() == 1 && !harness.server.updates().watches().is_empty()
    });
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();
    open_menu(&harness, TIDY, cx);
    click(&harness, "session-menu-mute", cx);
    let saved = now(cx);

    harness.server.updates().send(&tidy_changed());
    for _ in 0..5000 {
        cx.run_until_parked();
        if waiting(&harness, cx) > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    settle_live(&harness, cx, |_, _| true);
    assert!(
        shown(&harness, &format!("session-muted-{TIDY}"), cx),
        "a row read during the save's grace keeps the saved mute"
    );

    cx.executor()
        .advance_clock(saved + MUTE_GRACE - now(cx) - Duration::from_millis(1));
    cx.run_until_parked();
    assert!(
        shown(&harness, &format!("session-muted-{TIDY}"), cx),
        "the list read every minute during the grace keeps the saved mute too"
    );
    let reads = harness.server.requests_to(MINE).len();
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(
        harness.server.requests_to(MINE).len(),
        reads + 1,
        "the list is read again once the grace ends"
    );
    assert!(!shown(&harness, &format!("session-muted-{TIDY}"), cx));
}
