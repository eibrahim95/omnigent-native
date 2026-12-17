mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, SharedString, TestAppContext,
    VisualTestContext, WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::ServerUrl;
use omnigent_native::sessions::read_state::ReadMark;
use omnigent_native::sessions::{LiveUpdates, store};
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use support::FixtureServer;
use tempfile::TempDir;

fn url(raw: &str) -> ServerUrl {
    ServerUrl::parse(raw).expect("server URL")
}

fn mark(session: &str, last_seen: i64, unread: bool) -> ReadMark {
    ReadMark {
        session: session.into(),
        last_seen,
        unread,
    }
}

fn sorted(mut marks: Vec<ReadMark>) -> Vec<ReadMark> {
    marks.sort_by(|a, b| a.session.cmp(&b.session));
    marks
}

#[test]
fn read_marks_survive_reopening_the_database() {
    let dir = TempDir::new().expect("temp dir");
    let server = url("http://127.0.0.1:6981");
    {
        let db = Db::open_in(dir.path()).expect("database opens");
        store::save_read_marks(
            &db,
            &server,
            "local",
            &[mark("a", 100, false), mark("b", 200, true)],
        )
        .expect("save");
        store::save_read_marks(&db, &server, "local", &[mark("a", 150, false)]).expect("save");
    }
    let db = Db::open_in(dir.path()).expect("database reopens");
    let marks = store::read_marks(&db, &server, "local").expect("load");
    assert_eq!(sorted(marks), [mark("a", 150, false), mark("b", 200, true)]);
}

#[test]
fn read_marks_belong_to_one_server_and_viewer() {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let first = url("http://127.0.0.1:6981");
    let second = url("https://omnigent.example.com");
    store::save_read_marks(&db, &first, "alice", &[mark("a", 100, false)]).expect("save");
    store::save_read_marks(&db, &first, "bob", &[mark("a", 300, true)]).expect("save");
    store::save_read_marks(&db, &second, "alice", &[mark("a", 500, false)]).expect("save");

    assert_eq!(
        store::read_marks(&db, &first, "alice").expect("load"),
        [mark("a", 100, false)]
    );
    assert_eq!(
        store::read_marks(&db, &first, "bob").expect("load"),
        [mark("a", 300, true)]
    );
    assert_eq!(
        store::read_marks(&db, &second, "alice").expect("load"),
        [mark("a", 500, false)]
    );
    assert!(
        store::read_marks(&db, &second, "bob")
            .expect("load")
            .is_empty()
    );
}

#[test]
fn only_the_newest_thousand_read_sessions_are_kept_with_every_unread_one() {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let server = url("http://127.0.0.1:6981");
    let mut marks = vec![mark("flagged", 1, true)];
    marks.extend((0..1005).map(|n| mark(&format!("s{n:04}"), 1000 + n, false)));
    store::save_read_marks(&db, &server, "local", &marks).expect("save");

    let kept = store::read_marks(&db, &server, "local").expect("load");
    assert_eq!(kept.len(), 1001);
    assert!(kept.contains(&mark("flagged", 1, true)));
    assert!(kept.contains(&mark("s1004", 2004, false)));
    assert!(kept.contains(&mark("s0005", 1005, false)));
    assert!(!kept.iter().any(|mark| mark.session == "s0004"));
}

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// The list before any client sent this server a read state.
const FIRST_SEEN: &str = "read_state_mine_first_seen.http";
/// The list after the official web UI marked `Read state` unread.
const SERVER_UNREAD: &str = "read_state_mine_server_unread.http";
/// The list after the official web UI marked `Read state` read.
const SERVER_READ: &str = "read_state_mine_server_read.http";
/// The list after the server restarted: no read state, `Read state` updated
/// by a turn, and `Late member` created.
const SERVER_RESTARTED: &str = "read_state_mine_server_restarted.http";

const READ_STATE: &str = "d3e577f812ce453fa791d93c21267757";
const OTHER: &str = "73aa3b718be84f1c827177011096405b";
const LATE_MEMBER: &str = "0339b1409e364d04b818de2107c6feaf";
/// Muted by the viewer in every list fixture.
const MUTE_ME: &str = "6b3bdf580c4e4b60b53394e80812d720";
/// `Read state`'s `updated_at` in [`FIRST_SEEN`].
const READ_STATE_UPDATED: i64 = 1_797_107_184;
/// A read state the server took (`204`) and one it refused (`404`).
const PUT_TAKEN: &str = "read_state_put_unread.http";
const PUT_REFUSED: &str = "read_state_put_no_access.http";
/// 2100-01-01: an update later than any clock running these tests.
const FAR_FUTURE: i64 = 4_102_444_800;

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: gpui_kit::Entity<AppShell>,
}

fn serve(mine: &str) -> FixtureServer {
    let mut routes = vec![
        ("/v1/info".to_owned(), "v1_info_single_user.http"),
        (PROJECTS.to_owned(), "sessions_projects_empty.http"),
        (MINE.to_owned(), mine),
        (
            MINE_PINNED.to_owned(),
            "sessions_mine_pinned_single_user_empty.http",
        ),
        (
            SHARED_PINNED.to_owned(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ];
    let mut sessions: Vec<(String, String)> = Vec::new();
    for id in [READ_STATE, OTHER, MUTE_ME] {
        sessions.extend(support::session_routes(id, "session_snapshot_empty.http"));
        routes.push((read_state_path(id), PUT_TAKEN));
    }
    let mut routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(target, fixture)| (target.as_str(), *fixture))
        .collect();
    routes.extend(sessions.iter().map(|(p, f)| (p.as_str(), f.as_str())));
    FixtureServer::start(&routes)
}

fn read_state_path(id: &str) -> String {
    format!("/v1/sessions/{id}/read-state")
}

/// Opens the app on the local single-user server listing `mine`.
fn enter(mine: &str, cx: &mut TestAppContext) -> Harness {
    enter_with(TempDir::new().expect("temp dir"), serve(mine), cx)
}

/// Opens the app, with its data in `dir`, on `server` as the local user,
/// and lets the list load.
fn enter_with(dir: TempDir, server: FixtureServer, cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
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
                size: size(px(1440.), px(900.)),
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
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    Harness {
        dir,
        _locale: locale,
        server,
        window,
        shell,
    }
}

/// Quits the app and starts it again, with the same data, on the same
/// server now listing `mine`.
fn restart(harness: Harness, mine: &str, cx: &mut TestAppContext) -> Harness {
    let Harness {
        dir,
        _locale: locale,
        server,
        window,
        ..
    } = harness;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    drop(locale);
    server.set_route(MINE, &[mine]);
    enter_with(dir, server, cx)
}

fn is_unread(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .sessions()
            .expect("the list is shown")
            .read(cx)
            .is_unread(id)
    })
}

fn click(harness: &Harness, id: impl Into<SharedString>, cx: &mut TestAppContext) {
    let id = id.into();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(id.clone(), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn open_session(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    click(harness, format!("session-row-{id}"), cx);
}

fn blur(harness: &Harness, cx: &mut TestAppContext) {
    VisualTestContext::from_window(harness.window, cx).deactivate_window();
    cx.run_until_parked();
}

fn focus(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn open_settings(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-alt-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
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

/// Lets the socket's thread and the stub run in real time, and the list
/// take what they report, until `done` holds.
fn settle_live(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.run_until_parked();
        if with_live(harness, cx, LiveUpdates::is_settled).unwrap_or(true) {
            while with_live(harness, cx, LiveUpdates::waiting).unwrap_or(0) > 0 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(1));
                cx.run_until_parked();
            }
            if done(harness, cx) {
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the live updates did not settle");
}

/// Waits until the session-updates socket is open and watching.
fn connected(harness: &Harness, cx: &mut TestAppContext) {
    settle_live(harness, cx, |harness, _| {
        let updates = harness.server.updates();
        updates.open() == 1 && !updates.watches().is_empty()
    });
}

/// The row `id` of the list page `fixture`, as a `changed` frame finishing
/// a turn at `updated_at` with `status`.
fn changed(fixture: &str, id: &str, status: &str, updated_at: i64) -> String {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0")
        .join(fixture);
    let text = std::fs::read_to_string(path).expect("fixture");
    let page: serde_json::Value =
        serde_json::from_str(text.lines().last().expect("a body")).expect("JSON");
    let mut row = page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{fixture} lists {id}"))
        .clone();
    row["status"] = status.into();
    row["updated_at"] = updated_at.into();
    serde_json::json!({"type": "changed", "items": [row]}).to_string()
}

/// Sends a change of `id` finishing at `updated_at` with `status`, and
/// lets the list take it.
fn update(
    harness: &Harness,
    fixture: &str,
    id: &str,
    status: &str,
    updated_at: i64,
    cx: &mut TestAppContext,
) {
    connected(harness, cx);
    harness
        .server
        .updates()
        .send(&changed(fixture, id, status, updated_at));
    for _ in 0..5000 {
        cx.run_until_parked();
        if with_live(harness, cx, LiveUpdates::waiting).unwrap_or(0) > 0 {
            settle_live(harness, cx, |_, _| true);
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the socket reported nothing");
}

#[gpui_kit::test]
fn a_session_first_seen_is_not_unread_for_existing(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
    assert!(!is_unread(&harness, OTHER, cx));
}

#[gpui_kit::test]
fn a_finished_update_newer_than_last_seen_makes_a_session_unread_and_a_running_one_does_not(
    cx: &mut TestAppContext,
) {
    let harness = enter(FIRST_SEEN, cx);
    update(&harness, FIRST_SEEN, OTHER, "running", 1_797_107_300, cx);
    assert!(!is_unread(&harness, OTHER, cx));

    update(&harness, FIRST_SEEN, OTHER, "idle", 1_797_107_301, cx);
    assert!(is_unread(&harness, OTHER, cx));
    assert!(!is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn the_open_session_in_a_focused_window_stays_read_as_updates_arrive(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    update(&harness, FIRST_SEEN, READ_STATE, "idle", FAR_FUTURE, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn the_open_session_in_an_unfocused_window_stays_unread_until_the_window_has_focus_again(
    cx: &mut TestAppContext,
) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    blur(&harness, cx);
    update(&harness, FIRST_SEEN, READ_STATE, "idle", FAR_FUTURE, cx);
    assert!(is_unread(&harness, READ_STATE, cx));

    focus(&harness, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn a_session_left_is_not_marked_by_later_activity_or_focus(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    open_session(&harness, OTHER, cx);
    update(&harness, FIRST_SEEN, READ_STATE, "idle", FAR_FUTURE - 1, cx);
    assert!(is_unread(&harness, READ_STATE, cx));

    open_session(&harness, READ_STATE, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
    blur(&harness, cx);
    update(&harness, FIRST_SEEN, READ_STATE, "idle", FAR_FUTURE, cx);
    open_session(&harness, OTHER, cx);
    focus(&harness, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn the_open_session_behind_settings_is_not_seen_until_settings_closes(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    open_settings(&harness, cx);
    update(&harness, FIRST_SEEN, READ_STATE, "idle", FAR_FUTURE, cx);
    assert!(is_unread(&harness, READ_STATE, cx));

    click(&harness, "settings-back", cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn the_servers_read_state_seeds_a_session_seen_for_the_first_time(cx: &mut TestAppContext) {
    let harness = enter(SERVER_UNREAD, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
    assert!(!is_unread(&harness, OTHER, cx));
    drop(harness);

    let harness = enter(SERVER_READ, cx);
    update(&harness, SERVER_READ, READ_STATE, "idle", 1_797_107_249, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
    update(&harness, SERVER_READ, READ_STATE, "idle", 1_797_107_251, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn a_session_marked_unread_clears_when_opened_in_a_focused_window(cx: &mut TestAppContext) {
    let harness = enter(SERVER_UNREAD, cx);
    open_session(&harness, READ_STATE, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn a_session_marked_unread_opened_in_an_unfocused_window_clears_once_it_has_focus(
    cx: &mut TestAppContext,
) {
    let harness = enter(SERVER_UNREAD, cx);
    blur(&harness, cx);
    open_session(&harness, READ_STATE, cx);
    assert!(is_unread(&harness, READ_STATE, cx));

    focus(&harness, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn what_was_seen_survives_a_restart_of_the_app(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    let harness = restart(harness, SERVER_RESTARTED, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
    assert!(!is_unread(&harness, OTHER, cx));
    assert!(!is_unread(&harness, LATE_MEMBER, cx));
}

#[gpui_kit::test]
fn a_kept_unread_mark_outlasts_a_server_that_forgot_it_or_says_read(cx: &mut TestAppContext) {
    let harness = enter(SERVER_UNREAD, cx);
    let harness = restart(harness, SERVER_RESTARTED, cx);
    assert!(is_unread(&harness, READ_STATE, cx));

    let harness = restart(harness, SERVER_READ, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn a_session_seen_here_stays_read_when_the_server_still_says_unread(cx: &mut TestAppContext) {
    let harness = enter(SERVER_UNREAD, cx);
    open_session(&harness, READ_STATE, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));

    let harness = restart(harness, SERVER_UNREAD, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
}

/// The read states sent for `id`, in order, as the JSON bodies sent.
fn read_states_sent(harness: &Harness, id: &str) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(&read_state_path(id))
        .into_iter()
        .map(|request| {
            assert_eq!(request.method, "PUT");
            serde_json::from_str(&request.body).expect("a JSON body")
        })
        .collect()
}

fn press(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.press(key, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[cfg(target_os = "macos")]
const TOGGLE_UNREAD: &str = "cmd-alt-u";
#[cfg(not(target_os = "macos"))]
const TOGGLE_UNREAD: &str = "ctrl-alt-u";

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

/// The open header menu's items top to bottom, as `(label, enabled)`.
fn header_menu(harness: &Harness, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("transcript-menu")
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .into_iter()
            .map(|item| {
                (
                    item.label().unwrap_or_default().to_owned(),
                    item.disabled() != Some(true),
                )
            })
            .collect()
    })
    .unwrap()
}

fn mark_unread_from_header(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "transcript-actions", cx);
    click(harness, "transcript-menu-mark-unread", cx);
}

#[gpui_kit::test]
fn the_header_menu_offers_mark_as_unread_beside_the_actions_of_later_specs(
    cx: &mut TestAppContext,
) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    click(&harness, "transcript-actions", cx);
    assert_eq!(
        header_menu(&harness, cx),
        [
            ("Open in new window".to_owned(), true),
            ("Pin".to_owned(), false),
            ("Mark as unread".to_owned(), true),
            ("Archive".to_owned(), false),
        ]
    );
    let gaps = cx
        .update_window(harness.window, |_, window, _| {
            let items = window
                .within("transcript-menu")
                .find_all_by_role(gpui_kit::Role::MenuItem);
            items
                .windows(2)
                .map(|pair| {
                    f32::from(pair[1].bounds().origin.y - pair[0].bounds().bottom()).round()
                })
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(gaps, [0., 0., 9.], "the separator sets Archive apart");
}

#[gpui_kit::test]
fn the_header_menu_of_a_muted_session_does_not_offer_mark_as_unread(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, MUTE_ME, cx);
    click(&harness, "transcript-actions", cx);
    let labels: Vec<String> = header_menu(&harness, cx)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert_eq!(labels, ["Open in new window", "Pin", "Archive"]);
}

#[gpui_kit::test]
fn the_open_session_marked_unread_stays_unread_through_activity_and_refocus_until_a_revisit(
    cx: &mut TestAppContext,
) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    mark_unread_from_header(&harness, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
    assert!(
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("transcript-menu").is_none()
        })
        .unwrap(),
        "picking the item closes the menu"
    );

    update(&harness, FIRST_SEEN, READ_STATE, "idle", FAR_FUTURE, cx);
    blur(&harness, cx);
    focus(&harness, cx);
    assert!(is_unread(&harness, READ_STATE, cx));

    open_session(&harness, OTHER, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
    open_session(&harness, READ_STATE, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn marking_unread_sends_the_server_an_integer_last_seen_and_a_boolean_unread(
    cx: &mut TestAppContext,
) {
    let harness = enter(FIRST_SEEN, cx);
    assert!(
        harness
            .server
            .requests()
            .iter()
            .all(|request| !request.path.ends_with("/read-state")),
        "taking in the list sends no read state"
    );
    open_session(&harness, READ_STATE, cx);
    let before = read_states_sent(&harness, READ_STATE).len();
    mark_unread_from_header(&harness, cx);

    let sent = read_states_sent(&harness, READ_STATE);
    assert_eq!(sent.len(), before + 1);
    assert_eq!(
        sent[before],
        serde_json::json!({"last_seen": READ_STATE_UPDATED - 1, "unread": true})
    );
    assert!(sent[before]["last_seen"].is_i64());
}

#[gpui_kit::test]
fn a_read_state_the_server_refuses_changes_nothing_here_and_survives_a_restart(
    cx: &mut TestAppContext,
) {
    let harness = enter(FIRST_SEEN, cx);
    harness
        .server
        .set_route(&read_state_path(READ_STATE), &[PUT_REFUSED]);
    open_session(&harness, READ_STATE, cx);
    mark_unread_from_header(&harness, cx);
    assert_eq!(
        read_states_sent(&harness, READ_STATE).last(),
        Some(&serde_json::json!({"last_seen": READ_STATE_UPDATED - 1, "unread": true}))
    );
    assert!(is_unread(&harness, READ_STATE, cx));
    assert!(toasts(&harness, cx).is_empty());

    let harness = restart(harness, FIRST_SEEN, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
}

#[gpui_kit::test]
fn the_shortcut_marks_the_open_session_unread_then_read(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    press(&harness, TOGGLE_UNREAD, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
    assert_eq!(toasts(&harness, cx), ["Marked as unread"]);

    press(&harness, TOGGLE_UNREAD, cx);
    assert!(!is_unread(&harness, READ_STATE, cx));
    assert!(toasts(&harness, cx).contains(&"Marked as read".to_owned()));
    let last = read_states_sent(&harness, READ_STATE)
        .pop()
        .expect("a read state sent");
    assert_eq!(last["unread"], serde_json::json!(false));
    assert!(last["last_seen"].as_i64().expect("an integer") > READ_STATE_UPDATED);
}

#[gpui_kit::test]
fn the_shortcut_does_not_mark_a_muted_session_unread(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, MUTE_ME, cx);
    let before = read_states_sent(&harness, MUTE_ME).len();
    press(&harness, TOGGLE_UNREAD, cx);
    assert!(!is_unread(&harness, MUTE_ME, cx));
    assert_eq!(
        toasts(&harness, cx),
        ["Unmute the session to mark it as unread."]
    );
    assert_eq!(read_states_sent(&harness, MUTE_ME).len(), before);
}

#[gpui_kit::test]
fn the_shortcut_does_nothing_with_no_session_open(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    press(&harness, TOGGLE_UNREAD, cx);
    assert!(toasts(&harness, cx).is_empty());
    assert!(
        harness
            .server
            .requests()
            .iter()
            .all(|request| !request.path.ends_with("/read-state"))
    );
}

#[gpui_kit::test]
fn the_header_menu_is_worked_from_the_keyboard_over_the_items_that_work(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    click(&harness, "transcript-actions", cx);
    press(&harness, "escape", cx);
    let (closed, trigger_focused) = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            (
                window.try_find("transcript-menu").is_none(),
                window.find("transcript-actions").focused() == Some(true),
            )
        })
        .unwrap();
    assert!(closed && trigger_focused);

    click(&harness, "transcript-actions", cx);
    press(&harness, "down", cx);
    press(&harness, "down", cx);
    let selected = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            ["open-window", "pin", "mark-unread", "archive"].map(|item| {
                window
                    .find(format!("transcript-menu-{item}"))
                    .selected()
                    .unwrap_or(false)
            })
        })
        .unwrap();
    assert_eq!(selected, [false, false, true, false]);
    press(&harness, "enter", cx);
    assert!(is_unread(&harness, READ_STATE, cx));
}

/// The open row menu's items top to bottom, as `(label, enabled)`.
fn row_menu(harness: &Harness, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("session-menu")
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .into_iter()
            .map(|item| {
                (
                    item.label().unwrap_or_default().to_owned(),
                    item.disabled() != Some(true),
                )
            })
            .collect()
    })
    .unwrap()
}

fn row_menu_labels(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Vec<String> {
    click(harness, format!("session-actions-{id}"), cx);
    let labels = row_menu(harness, cx)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    press(harness, "escape", cx);
    labels
}

fn transcript_open(harness: &Harness, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| harness.shell.read(cx).transcript().is_some())
}

#[gpui_kit::test]
fn the_row_menu_offers_mark_as_unread_on_a_read_session_after_its_mute_item(
    cx: &mut TestAppContext,
) {
    let harness = enter(FIRST_SEEN, cx);
    click(&harness, format!("session-actions-{OTHER}"), cx);
    assert_eq!(
        row_menu(&harness, cx),
        [
            ("Open in new window".to_owned(), true),
            ("Mute".to_owned(), true),
            ("Mark as unread".to_owned(), true),
            ("Stop session".to_owned(), true),
            ("Archive".to_owned(), false),
        ]
    );
}

#[gpui_kit::test]
fn mark_as_read_works_from_the_row_without_opening_the_session(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    update(&harness, FIRST_SEEN, OTHER, "idle", 1_797_107_300, cx);
    assert!(is_unread(&harness, OTHER, cx));
    click(&harness, format!("session-actions-{OTHER}"), cx);
    assert_eq!(row_menu(&harness, cx)[2], ("Mark as read".to_owned(), true));
    click(&harness, "session-menu-mark-read", cx);

    assert!(!is_unread(&harness, OTHER, cx));
    assert!(!transcript_open(&harness, cx));
    assert!(toasts(&harness, cx).is_empty());
    let sent = read_states_sent(&harness, OTHER);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["unread"], serde_json::json!(false));
    assert!(sent[0]["last_seen"].as_i64().expect("an integer") >= 1_797_107_300);

    let harness = restart(harness, FIRST_SEEN, cx);
    assert!(!is_unread(&harness, OTHER, cx));
}

#[gpui_kit::test]
fn mark_as_unread_from_the_row_marks_a_session_not_open(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    click(&harness, format!("session-actions-{OTHER}"), cx);
    click(&harness, "session-menu-mark-unread", cx);
    assert!(is_unread(&harness, OTHER, cx));
    assert!(!transcript_open(&harness, cx));
    assert_eq!(
        read_states_sent(&harness, OTHER),
        [serde_json::json!({"last_seen": READ_STATE_UPDATED - 1, "unread": true})]
    );
    assert_eq!(row_menu_labels(&harness, OTHER, cx)[2], "Mark as read");
}

#[gpui_kit::test]
fn a_muted_session_offers_mark_as_read_only_while_unread(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    assert_eq!(
        row_menu_labels(&harness, MUTE_ME, cx),
        ["Open in new window", "Unmute", "Stop session", "Archive"]
    );
    update(&harness, FIRST_SEEN, MUTE_ME, "idle", 1_797_107_300, cx);
    assert_eq!(
        row_menu_labels(&harness, MUTE_ME, cx),
        [
            "Open in new window",
            "Unmute",
            "Mark as read",
            "Stop session",
            "Archive"
        ]
    );
}

#[gpui_kit::test]
fn muting_an_unread_session_leaves_it_unread(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    harness.server.set_route(
        &format!("/v1/sessions/{OTHER}"),
        &["session_mute_patch_muted.http"],
    );
    update(&harness, FIRST_SEEN, OTHER, "idle", 1_797_107_300, cx);
    click(&harness, format!("session-actions-{OTHER}"), cx);
    click(&harness, "session-menu-mute", cx);
    assert!(is_unread(&harness, OTHER, cx));
    assert!(read_states_sent(&harness, OTHER).is_empty());
    assert_eq!(
        row_menu_labels(&harness, OTHER, cx)[1..3],
        ["Unmute", "Mark as read"]
    );
}

/// Whether row `id` shows the unread dot, with the pointer off the list so
/// the row's end is not taken by its buttons.
fn dot_shows(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = SharedString::from(format!("session-unread-{id}"));
    cx.update_window(harness.window, move |_, window, cx| {
        window.pointer_move(gpui_kit::point(px(1000.), px(800.)), None, cx);
        window.render_frame(cx);
        window
            .try_find(id.clone())
            .is_some_and(|found| found.visible())
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_open_row_hides_the_dot_unless_it_was_marked_unread(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    blur(&harness, cx);
    update(&harness, FIRST_SEEN, READ_STATE, "idle", FAR_FUTURE, cx);
    assert!(is_unread(&harness, READ_STATE, cx));
    assert!(!dot_shows(&harness, READ_STATE, cx));
    assert_eq!(
        row_menu_labels(&harness, READ_STATE, cx)[2],
        "Mark as unread"
    );

    click(&harness, format!("session-actions-{READ_STATE}"), cx);
    click(&harness, "session-menu-mark-unread", cx);
    assert!(dot_shows(&harness, READ_STATE, cx));
    assert_eq!(row_menu_labels(&harness, READ_STATE, cx)[2], "Mark as read");
}

/// `updated_at` of the session in `session_snapshot_empty.http`, which
/// every open session of these tests reads.
const SNAPSHOT_UPDATED: i64 = 1_797_068_776;

/// Reads the list again from the server, now listing `mine`.
fn reload(harness: &Harness, mine: &str, cx: &mut TestAppContext) {
    harness.server.set_route(MINE, &[mine]);
    let shell = harness.shell.clone();
    cx.update_window(harness.window, move |_, window, cx| {
        let sessions = shell
            .read(cx)
            .sessions()
            .expect("the list is shown")
            .clone();
        sessions.update(cx, |sessions, cx| sessions.load(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
}

fn held(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(format!("session-row-{id}")).is_some()
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_open_session_the_list_no_longer_holds_is_marked_unread_then_read(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    open_session(&harness, READ_STATE, cx);
    reload(&harness, "sessions_mine_empty.http", cx);
    assert!(transcript_open(&harness, cx));
    assert!(!held(&harness, READ_STATE, cx));

    click(&harness, "transcript-actions", cx);
    assert!(
        header_menu(&harness, cx).contains(&("Mark as unread".to_owned(), true)),
        "the snapshot says the session is not muted"
    );
    click(&harness, "transcript-menu-mark-unread", cx);
    assert_eq!(
        read_states_sent(&harness, READ_STATE).last(),
        Some(&serde_json::json!({"last_seen": SNAPSHOT_UPDATED - 1, "unread": true}))
    );

    press(&harness, TOGGLE_UNREAD, cx);
    assert!(toasts(&harness, cx).contains(&"Marked as read".to_owned()));
    let last = read_states_sent(&harness, READ_STATE)
        .pop()
        .expect("a read state sent");
    assert_eq!(last["unread"], serde_json::json!(false));
}

#[gpui_kit::test]
fn the_open_muted_session_the_list_no_longer_holds_is_not_marked_unread(cx: &mut TestAppContext) {
    let harness = enter(FIRST_SEEN, cx);
    harness
        .server
        .set_session(READ_STATE, &["synthetic_session_snapshot_muted.http"]);
    open_session(&harness, READ_STATE, cx);
    reload(&harness, "sessions_mine_empty.http", cx);
    assert!(!held(&harness, READ_STATE, cx));

    click(&harness, "transcript-actions", cx);
    let labels: Vec<String> = header_menu(&harness, cx)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert_eq!(labels, ["Open in new window", "Pin", "Archive"]);
    press(&harness, "escape", cx);

    let before = read_states_sent(&harness, READ_STATE).len();
    press(&harness, TOGGLE_UNREAD, cx);
    assert_eq!(
        toasts(&harness, cx),
        ["Unmute the session to mark it as unread."]
    );
    assert_eq!(read_states_sent(&harness, READ_STATE).len(), before);
}

/// The stored mark of `session` for the local viewer on `server`, read
/// row by row so an unreadable row elsewhere does not hide it.
fn stored_unread(dir: &TempDir, server: &FixtureServer, session: &str) -> Option<bool> {
    let db = Db::open_in(dir.path()).expect("database opens");
    let conn = db.connect().expect("connect");
    conn.query_row(
        "SELECT unread FROM session_read_state
         WHERE server = ?1 AND viewer = 'local' AND session = ?2",
        [url(server.origin()).as_str(), session],
        |row| row.get(0),
    )
    .ok()
}

#[gpui_kit::test]
fn stored_marks_that_cannot_be_read_are_left_as_they_are_and_read_again(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let server = serve(FIRST_SEEN);
    {
        let db = Db::open_in(dir.path()).expect("database opens");
        let origin = url(server.origin());
        store::save_read_marks(
            &db,
            &origin,
            "local",
            &[mark(READ_STATE, READ_STATE_UPDATED - 1, true)],
        )
        .expect("save");
        db.connect()
            .expect("connect")
            .execute(
                "INSERT INTO session_read_state (server, viewer, session, last_seen, unread)
                 VALUES (?1, 'local', 'garbled', 'not a number', 0)",
                [origin.as_str()],
            )
            .expect("an unreadable row");
    }
    let harness = enter_with(dir, server, cx);
    assert_eq!(
        stored_unread(&harness.dir, &harness.server, READ_STATE),
        Some(true),
        "a list taken in without the stored marks does not write over them"
    );

    {
        let db = Db::open_in(harness.dir.path()).expect("database opens");
        db.connect()
            .expect("connect")
            .execute(
                "DELETE FROM session_read_state WHERE session = 'garbled'",
                [],
            )
            .expect("delete");
    }
    reload(&harness, FIRST_SEEN, cx);
    assert!(
        is_unread(&harness, READ_STATE, cx),
        "the next read of the list takes the stored marks in"
    );
}
