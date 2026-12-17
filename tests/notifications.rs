mod support;

use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SystemNotification,
    SystemNotificationResponse, TestAppContext, WindowBounds, WindowOptions, px, size,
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
/// The newest items of a session, ending on a two-line assistant reply.
const REPLY_ITEMS: &str = "synthetic_inbox_preview_items.http";

const APPROVAL: &str = "ec37d8d142da45b094d7c362fa64b7fb";
const MUTED_UNREAD: &str = "eb29c25fdb00422fbd2e61ccde26b910";
const WAITING: &str = "e2d6ac70fd074f6aa9e8df4e5604faf2";
const MUTED_WAITING: &str = "7d8df1c577474fa1baf532d1c5ec1663";

const ASKS: &str = "Agent is asking for your input.";
const FINISHED: &str = "Agent finished and is ready for your input.";
const REPLY: &str = "The schema diff is ready.\nApplying it needs psql.";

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
    });
    Harness {
        _dir: dir,
        _locale: locale,
        windows: Vec::new(),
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

fn shown(cx: &TestAppContext) -> Vec<(String, String)> {
    cx.shown_system_notifications()
        .into_iter()
        .map(|SystemNotification { title, body, .. }| (title.to_string(), body.to_string()))
        .collect()
}

fn notice(title: &str, body: &str) -> (String, String) {
    (title.to_owned(), body.to_owned())
}

/// Advances the clock by `wait` and lets a preview read answer.
fn wait(wait: Duration, cx: &mut TestAppContext) {
    cx.executor().advance_clock(wait);
    for _ in 0..200 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// One window on a server answering the newest items with a reply.
fn one_window(cx: &mut TestAppContext) -> Harness {
    let mut harness = start(true, cx);
    open(&mut harness, server(SETTLED, Some(REPLY_ITEMS)), cx);
    harness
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

#[gpui_kit::test]
fn a_live_request_for_input_notifies_at_once(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    let frames = support::ws_frames(TURN);
    send(&harness, 0, &frames[1], cx);
    assert!(shown(cx).is_empty());
    send(&harness, 0, &frames[2], cx);
    assert_eq!(shown(cx), [notice("Approval row slow", ASKS)]);
}

#[gpui_kit::test]
fn a_turn_end_notifies_only_after_ten_idle_seconds_with_the_last_reply(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    send(&harness, 0, &changed(APPROVAL, "running", 0), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_millis(9_900), cx);
    assert!(shown(cx).is_empty());
    wait(Duration::from_millis(100), cx);
    assert_eq!(shown(cx), [notice("Approval row slow", REPLY)]);
}

#[gpui_kit::test]
fn a_turn_end_with_no_reply_to_read_says_the_agent_finished(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    open(&mut harness, server(SETTLED, None), cx);
    send(&harness, 0, &changed(APPROVAL, "running", 0), cx);
    send(&harness, 0, &changed(APPROVAL, "failed", 0), cx);
    wait(Duration::from_secs(10), cx);
    assert_eq!(shown(cx), [notice("Approval row slow", FINISHED)]);
}

#[gpui_kit::test]
fn running_again_cancels_the_settle_and_the_next_end_settles_afresh(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    send(&harness, 0, &changed(APPROVAL, "running", 0), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_secs(6), cx);
    send(&harness, 0, &changed(APPROVAL, "running", 0), cx);
    wait(Duration::from_secs(6), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_secs(6), cx);
    assert!(shown(cx).is_empty());
    wait(Duration::from_secs(4), cx);
    assert_eq!(shown(cx), [notice("Approval row slow", REPLY)]);
}

#[gpui_kit::test]
fn a_request_for_input_replaces_a_pending_turn_end(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    send(&harness, 0, &changed(APPROVAL, "running", 0), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_secs(3), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 1), cx);
    assert_eq!(shown(cx), [notice("Approval row slow", ASKS)]);
    wait(Duration::from_secs(20), cx);
    assert_eq!(shown(cx).len(), 1);
}

#[gpui_kit::test]
fn snapshots_and_changes_across_a_reconnect_never_notify(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    send(
        &harness,
        0,
        &frame("snapshot", APPROVAL, |row| {
            row["status"] = "running".into();
            row["pending_elicitations_count"] = 2.into();
        }),
        cx,
    );
    send(&harness, 0, &changed(APPROVAL, "running", 0), cx);
    let updates = harness.windows[0].server.updates();
    updates.close(1012);
    settle(&harness, cx, |harness, cx| {
        cx.executor().advance_clock(Duration::from_millis(100));
        let updates = harness.windows[0].server.updates();
        updates.handshakes().len() == 2 && updates.open() == 1 && updates.watches().len() >= 2
    });
    send(&harness, 0, &changed(APPROVAL, "idle", 1), cx);
    wait(Duration::from_secs(20), cx);
    assert!(shown(cx).is_empty());
}

#[gpui_kit::test]
fn one_notice_per_session_until_the_viewer_looks_at_it(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    send(&harness, 0, &changed(APPROVAL, "running", 1), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_secs(10), cx);
    send(&harness, 0, &changed(APPROVAL, "running", 1), cx);
    assert_eq!(shown(cx), [notice("Approval row slow", ASKS)]);

    open_session(&harness, 0, Some(APPROVAL), cx);
    send(&harness, 0, &changed(APPROVAL, "running", 2), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_secs(10), cx);
    assert_eq!(shown(cx).len(), 1, "the session in front of the viewer");

    open_session(&harness, 0, None, cx);
    send(&harness, 0, &changed(APPROVAL, "running", 1), cx);
    assert_eq!(
        shown(cx),
        [
            notice("Approval row slow", ASKS),
            notice("Approval row slow", ASKS)
        ]
    );
}

#[gpui_kit::test]
fn muted_and_offline_sessions_never_notify(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    send(&harness, 0, &changed(MUTED_UNREAD, "running", 0), cx);
    send(&harness, 0, &changed(MUTED_UNREAD, "running", 1), cx);
    send(&harness, 0, &changed(MUTED_UNREAD, "idle", 0), cx);
    let offline = |status: &str, pending: u64| {
        frame("changed", APPROVAL, |row| {
            row["status"] = status.into();
            row["pending_elicitations_count"] = pending.into();
            row["runner_online"] = false.into();
        })
    };
    send(&harness, 0, &offline("running", 0), cx);
    send(&harness, 0, &offline("running", 1), cx);
    send(&harness, 0, &offline("idle", 0), cx);
    wait(Duration::from_secs(20), cx);
    assert!(shown(cx).is_empty());
}

#[gpui_kit::test]
fn muting_while_the_turn_end_settles_keeps_it_silent(cx: &mut TestAppContext) {
    let harness = one_window(cx);
    send(&harness, 0, &changed(APPROVAL, "running", 0), cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_secs(5), cx);
    send(
        &harness,
        0,
        &frame("changed", APPROVAL, |row| {
            row["status"] = "idle".into();
            row["labels"]["omnigent.muted"] = "1".into();
        }),
        cx,
    );
    settle(&harness, cx, |harness, cx| {
        cx.update(|cx| {
            harness.windows[0]
                .shell
                .read(cx)
                .sessions()
                .is_some_and(|sessions| sessions.read(cx).is_muted(APPROVAL))
        })
    });
    wait(Duration::from_secs(10), cx);
    assert!(shown(cx).is_empty());
}

#[gpui_kit::test]
fn two_windows_on_one_server_notify_once(cx: &mut TestAppContext) {
    let mut harness = start(true, cx);
    let shared = server(SETTLED, Some(REPLY_ITEMS));
    open(&mut harness, shared.clone(), cx);
    open(&mut harness, shared, cx);
    let frames = support::ws_frames(TURN);
    send(&harness, 0, &frames[1], cx);
    send(&harness, 0, &frames[2], cx);
    send(&harness, 0, &changed(APPROVAL, "idle", 0), cx);
    wait(Duration::from_secs(10), cx);
    assert_eq!(shown(cx), [notice("Approval row slow", ASKS)]);
}

#[gpui_kit::test]
fn with_two_servers_the_title_names_the_server_and_a_click_opens_the_session_there(
    cx: &mut TestAppContext,
) {
    let mut harness = start(true, cx);
    open(&mut harness, server(SETTLED, Some(REPLY_ITEMS)), cx);
    open(&mut harness, server(SETTLED, Some(REPLY_ITEMS)), cx);
    let other = harness.windows[1].server.authority().to_owned();
    send(&harness, 1, &changed(APPROVAL, "running", 1), cx);
    let notices = cx.shown_system_notifications();
    assert_eq!(
        shown(cx),
        [notice(&format!("[{other}] Approval row slow"), ASKS)]
    );

    open_session(&harness, 0, None, cx);
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag: notices[0].tag.clone(),
        action_id: None,
    });
    cx.run_until_parked();
    let open_in = |at: usize, cx: &mut TestAppContext| {
        cx.update(|cx| {
            harness.windows[at]
                .shell
                .read(cx)
                .shows_session(APPROVAL, cx)
        })
    };
    assert!(open_in(1, cx), "the window on the notice's server");
    assert!(!open_in(0, cx), "never the same id on another server");
}

#[gpui_kit::test]
fn the_inbox_count_leaves_out_muted_sessions_and_the_one_in_front_of_the_viewer(
    cx: &mut TestAppContext,
) {
    let mut harness = start(true, cx);
    open(&mut harness, server(PARKED, None), cx);
    let count = |harness: &Harness, cx: &mut TestAppContext| {
        cx.update(|cx| harness.windows[0].shell.read(cx).inbox_count(cx))
    };
    let at_home = count(&harness, cx);
    let muted_pending = row_state(&harness, 0, MUTED_WAITING, cx).map_or(0, |(_, n)| n);
    assert!(muted_pending > 0);
    let waiting = row_state(&harness, 0, WAITING, cx).map_or(0, |(_, n)| n) as usize;
    assert!(waiting > 0);
    open_session(&harness, 0, Some(WAITING), cx);
    assert_eq!(count(&harness, cx), at_home - waiting);
}

#[gpui_kit::test]
fn a_desktop_that_refuses_notifications_keeps_the_inbox_working(cx: &mut TestAppContext) {
    let mut harness = start(false, cx);
    open(&mut harness, server(PARKED, None), cx);
    let before = cx.update(|cx| harness.windows[0].shell.read(cx).inbox_count(cx));
    send(&harness, 0, &changed(WAITING, "running", 3), cx);
    assert!(cx.shown_system_notifications().is_empty());
    let after = cx.update(|cx| harness.windows[0].shell.read(cx).inbox_count(cx));
    assert!(after > before);
}
