mod support;

use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::ServerUrl;
use omnigent_native::server::wire::SessionStatus;
use omnigent_native::sessions::LiveUpdates;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use omnigent_native::unread_badge::{self, RecordingBadge};
use serde_json::{Value, json};
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// The list after `Approval row slow` finished a turn, with idle, failed,
/// unread and muted rows beside it.
const SETTLED: &str = "attention_mine_approval_resolved_slow.http";
/// The list with two sessions parked on an approval, one of them muted.
const PARKED: &str = "attention_mine_parked.http";
/// The socket's frames while `Approval row slow` ran a turn that asked for
/// one approval: 0 snapshot; 1 running; 2 running with the approval
/// pending; 3 running once it was answered; 4 idle.
const TURN: &str = "ws_attention_approval_slow.jsonl";

const APPROVAL: &str = "ec37d8d142da45b094d7c362fa64b7fb";

/// `Unread idle`, unread and neither muted nor waiting.
const UNREAD_IDLE: &str = "0aa7ca5e82b149dfa9b4af4d7a030605";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Window {
    server: Arc<FixtureServer>,
    handle: AnyWindowHandle,
    shell: Entity<AppShell>,
}

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    windows: Vec<Window>,
    badge: Arc<RecordingBadge>,
}

fn items_path(id: &str) -> String {
    format!("/v1/sessions/{id}/items?limit=12&order=desc")
}

/// A local single-user server listing `mine`, answering `items` for the
/// newest items of `Approval row slow` when given.
fn server(mine: &str, items: Option<&str>) -> Arc<FixtureServer> {
    let mut routes = vec![
        ("/v1/info".to_owned(), "v1_info_single_user.http"),
        (PROJECTS.to_owned(), "attention_projects.http"),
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
    if let Some(items) = items {
        routes.push((items_path(APPROVAL), items));
    }
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), *fixture))
        .collect();
    Arc::new(FixtureServer::start(&routes))
}

/// The app with `identity` set or not (a desktop that refuses
/// notifications), and no window yet.
fn start(identity: bool, cx: &mut TestAppContext) -> Harness {
    let badge = RecordingBadge::shared();
    let shared: unread_badge::SharedBadge = badge.clone();
    let dir = TempDir::new().expect("temp dir");
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
        if identity {
            cx.set_app_identity(omnigent_native::APP_ID, "Omnigent");
        }
        unread_badge::init(shared, cx);
    });
    Harness {
        _dir: dir,
        _locale: locale,
        windows: Vec::new(),
        badge,
    }
}

/// Opens a window entered on `server`, lets its list load and its socket
/// take the captured snapshot.
fn open(harness: &mut Harness, server: Arc<FixtureServer>, cx: &mut TestAppContext) -> usize {
    let sharing = harness
        .windows
        .iter()
        .filter(|window| Arc::ptr_eq(&window.server, &server))
        .count();
    let db = Db::open_in(harness._dir.path()).expect("database opens");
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
    let (handle, shell) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    cx.update_window(handle, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    harness.windows.push(Window {
        server,
        handle,
        shell,
    });
    let at = harness.windows.len() - 1;
    settle(harness, cx, |harness, _| {
        let updates = harness.windows[at].server.updates();
        updates.open() == sharing + 1 && updates.watches().len() > sharing
    });
    if sharing == 0 {
        send(harness, at, &support::ws_frames(TURN)[0], cx);
    }
    at
}

fn with_live<R>(
    window: &Window,
    cx: &mut TestAppContext,
    read: impl FnOnce(&LiveUpdates) -> R,
) -> Option<R> {
    cx.update(|cx| {
        window
            .shell
            .read(cx)
            .sessions()
            .and_then(|sessions| sessions.read(cx).live().map(read))
    })
}

/// Lets every window's socket thread run in real time, and its list take
/// what it reports, until `done` holds.
fn settle(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.run_until_parked();
        let settled = harness
            .windows
            .iter()
            .all(|window| with_live(window, cx, LiveUpdates::is_settled).unwrap_or(true));
        if settled {
            for window in &harness.windows {
                while with_live(window, cx, LiveUpdates::waiting).unwrap_or(0) > 0 {
                    cx.executor().advance_clock(Duration::from_millis(1));
                    cx.run_until_parked();
                }
            }
            if done(harness, cx) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the live updates did not settle");
}

/// Row `id`'s status and pending count as window `at` holds it.
fn row_state(
    harness: &Harness,
    at: usize,
    id: &str,
    cx: &mut TestAppContext,
) -> Option<(Option<SessionStatus>, u32)> {
    cx.update(|cx| {
        harness.windows[at]
            .shell
            .read(cx)
            .sessions()
            .and_then(|sessions| sessions.read(cx).inbox_candidates())
            .and_then(|candidates| candidates.into_iter().find(|c| c.row.id == id))
            .map(|c| (c.row.status, c.row.pending_elicitations_count.unwrap_or(0)))
    })
}

/// Sends `frame` to window `at`, and lets every row it carries arrive.
fn send(harness: &Harness, at: usize, frame: &str, cx: &mut TestAppContext) {
    let parsed: Value = serde_json::from_str(frame).expect("frame");
    let expected: Vec<(String, String, u64)> = parsed["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            (
                row["id"].as_str().unwrap_or_default().to_owned(),
                row["status"].as_str().unwrap_or_default().to_owned(),
                row["pending_elicitations_count"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    let server = harness.windows[at].server.clone();
    server.updates().send_all(frame);
    let windows: Vec<usize> = (0..harness.windows.len())
        .filter(|other| Arc::ptr_eq(&harness.windows[*other].server, &server))
        .collect();
    settle(harness, cx, |harness, cx| {
        windows.iter().all(|at| {
            expected.iter().all(|(id, status, pending)| {
                row_state(harness, *at, id, cx).is_some_and(|(shown, count)| {
                    shown.is_some_and(|shown| format!("{shown:?}").eq_ignore_ascii_case(status))
                        && u64::from(count) == *pending
                })
            })
        })
    });
    cx.run_until_parked();
}

/// Session `id`'s row from the captured snapshot, with `edit` applied, as
/// a frame of `kind` (`changed` or `snapshot`).
fn frame(kind: &str, id: &str, edit: impl FnOnce(&mut Value)) -> String {
    let snapshot: Value = serde_json::from_str(&support::ws_frames(TURN)[0]).expect("snapshot");
    let mut row = snapshot["items"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .cloned()
        .unwrap_or_else(|| {
            let mut row = snapshot["items"][0].clone();
            row["id"] = id.into();
            row
        });
    row["runner_online"] = true.into();
    edit(&mut row);
    json!({"type": kind, "items": [row]}).to_string()
}

fn changed(id: &str, status: &str, pending: u64) -> String {
    frame("changed", id, |row| {
        row["status"] = status.into();
        row["pending_elicitations_count"] = pending.into();
    })
}

fn open_session(harness: &Harness, at: usize, id: Option<&str>, cx: &mut TestAppContext) {
    let window = &harness.windows[at];
    let shell = window.shell.clone();
    let id = id.map(str::to_owned);
    cx.update_window(window.handle, move |_, window, cx| {
        window.activate_window();
        shell.update(cx, |shell, cx| match id {
            Some(id) => shell.open_notified(id, window, cx),
            None => shell.go_home(window, cx),
        });
    })
    .unwrap();
    cx.run_until_parked();
}

/// The badge's count now.
fn badge(harness: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    cx.run_until_parked();
    harness.badge.current()
}

fn close(harness: &Harness, at: usize, cx: &mut TestAppContext) {
    cx.update_window(harness.windows[at].handle, |_, window, _| {
        window.remove_window()
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_badge_starts_at_zero_and_counts_each_eligible_session_once(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    assert_eq!(badge(&harness, cx), Some(0));
    open(&mut harness, server(SETTLED, None), cx);
    assert_eq!(
        badge(&harness, cx),
        Some(2),
        "Failed run and Unread idle; the read, muted and project-muted sessions stay out"
    );
}

#[gpui_kit::test]
fn a_session_in_two_windows_on_one_server_counts_once(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    let shared = server(SETTLED, None);
    open(&mut harness, shared.clone(), cx);
    open(&mut harness, shared, cx);
    assert_eq!(badge(&harness, cx), Some(2));
}

#[gpui_kit::test]
fn the_same_session_id_on_two_servers_counts_twice(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    open(&mut harness, server(SETTLED, None), cx);
    open(&mut harness, server(SETTLED, None), cx);
    assert_eq!(badge(&harness, cx), Some(4));
}

#[gpui_kit::test]
fn a_request_for_input_counts_and_a_muted_session_does_not(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    open(&mut harness, server(SETTLED, None), cx);
    send(&harness, 0, &changed(APPROVAL, "running", 1), cx);
    assert_eq!(badge(&harness, cx), Some(3));
    let muted = frame("changed", UNREAD_IDLE, |row| {
        row["labels"]["omnigent.muted"] = "1".into();
    });
    send(&harness, 0, &muted, cx);
    settle(&harness, cx, |harness, cx| {
        cx.update(|cx| {
            harness.windows[0]
                .shell
                .read(cx)
                .sessions()
                .is_some_and(|sessions| sessions.read(cx).is_muted(UNREAD_IDLE))
        })
    });
    assert_eq!(badge(&harness, cx), Some(2));
}

#[gpui_kit::test]
fn the_session_in_front_of_the_viewer_leaves_the_count(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    open(&mut harness, server(SETTLED, None), cx);
    open_session(&harness, 0, Some(UNREAD_IDLE), cx);
    assert_eq!(badge(&harness, cx), Some(1));
    open_session(&harness, 0, None, cx);
    assert_eq!(badge(&harness, cx), Some(1), "read once viewed");
}

#[gpui_kit::test]
fn the_badge_clears_when_nothing_is_left(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    open(&mut harness, server(SETTLED, None), cx);
    open(&mut harness, server(SETTLED, None), cx);
    assert_eq!(badge(&harness, cx), Some(4));
    close(&harness, 1, cx);
    assert_eq!(badge(&harness, cx), Some(2));
    close(&harness, 0, cx);
    assert_eq!(badge(&harness, cx), Some(0));
}

#[gpui_kit::test]
fn a_desktop_without_badges_works_as_before(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    cx.update(|cx| unread_badge::init(std::sync::Arc::new(unread_badge::NoBadge), cx));
    open(&mut harness, server(PARKED, None), cx);
    let count = cx.update(|cx| harness.windows[0].shell.read(cx).inbox_count(cx));
    assert!(count > 0);
    assert_eq!(harness.badge.shown(), [0]);
}
