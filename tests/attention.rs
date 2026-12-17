mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, SharedString, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::ServerUrl;
use omnigent_native::sessions::LiveUpdates;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// The list after `Approval row slow` asked for and got its approval and
/// finished its turn, with idle, failed, unread and muted rows beside it.
const SETTLED: &str = "attention_mine_approval_resolved_slow.http";
/// The list with two sessions parked on an approval, one of them muted.
const PARKED: &str = "attention_mine_parked.http";
/// The socket's frames while `Approval row slow` ran a turn that asked for
/// one approval: 0 snapshot; 1 running; 2 running with the approval
/// pending; 3 running once it was answered; 4 idle.
const TURN: &str = "ws_attention_approval_slow.jsonl";

const APPROVAL: &str = "ec37d8d142da45b094d7c362fa64b7fb";
const READ_IDLE: &str = "499b513c9f574a79b688f40e8f0f333a";
const FAILED_READ: &str = "adc4217ba6e2436da1c09abfc5ce6bd3";
const WAITING: &str = "e2d6ac70fd074f6aa9e8df4e5604faf2";
const MUTED_WAITING: &str = "7d8df1c577474fa1baf532d1c5ec1663";
const UNREAD_IDLE: &str = "0aa7ca5e82b149dfa9b4af4d7a030605";
const MUTED_UNREAD: &str = "eb29c25fdb00422fbd2e61ccde26b910";
const FAILED_UNREAD: &str = "36459b3df58b42389104a508e8dc378c";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: gpui_kit::Entity<AppShell>,
}

/// Opens the app on the local single-user server listing `mine`, and lets
/// the list load and its socket start watching.
fn enter(mine: &str, cx: &mut TestAppContext) -> Harness {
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
    for id in [UNREAD_IDLE, WAITING] {
        routes.push((read_state_path(id), "read_state_put_unread.http"));
        routes.push((
            format!("/v1/sessions/{id}"),
            "session_mute_patch_muted.http",
        ));
    }
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), *fixture))
        .collect();
    let server = FixtureServer::start(&routes);
    let dir = TempDir::new().expect("temp dir");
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
    let harness = Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
        shell,
    };
    settle_live(&harness, cx, |harness, _| {
        let updates = harness.server.updates();
        updates.open() == 1 && !updates.watches().is_empty()
    });
    harness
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

/// What the end of row `id` shows about its session: the badge's
/// accessible name (its tooltip) and the words it draws, if any.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    label: String,
    text: Option<String>,
}

fn status(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<Shown> {
    let id = SharedString::from(format!("session-status-{id}"));
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id.clone())
            .filter(|found| found.visible())
            .map(|found| Shown {
                label: found.label().unwrap_or_default().to_owned(),
                text: found.description().map(str::to_owned),
            })
    })
    .unwrap()
}

fn muted_icon(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = SharedString::from(format!("session-muted-{id}"));
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id.clone())
            .is_some_and(|found| found.visible())
    })
    .unwrap()
}

fn needs_response(tooltip: &str) -> Option<Shown> {
    Some(Shown {
        label: tooltip.into(),
        text: Some("Needs response".into()),
    })
}

fn glyph(tooltip: &str) -> Option<Shown> {
    Some(Shown {
        label: tooltip.into(),
        text: None,
    })
}

/// Sends `frame` and lets the list take it, until row `id` shows `expected`.
fn push(
    harness: &Harness,
    frame: &str,
    id: &'static str,
    expected: Option<Shown>,
    cx: &mut TestAppContext,
) {
    harness.server.updates().send(frame);
    settle_live(harness, cx, |harness, cx| {
        status(harness, id, cx) == expected
    });
}

/// The captured frame `index` of [`TURN`], with `edit` applied to its row.
fn turn_frame(index: usize, edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut frame: serde_json::Value =
        serde_json::from_str(&support::ws_frames(TURN)[index]).expect("frame");
    edit(&mut frame["items"][0]);
    frame.to_string()
}

#[gpui_kit::test]
fn running_idle_and_failed_rows_are_told_apart(cx: &mut TestAppContext) {
    let harness = enter(SETTLED, cx);
    push(
        &harness,
        &turn_frame(1, |_| {}),
        APPROVAL,
        glyph("Session running"),
        cx,
    );
    assert_eq!(status(&harness, READ_IDLE, cx), None);
    assert_eq!(
        status(&harness, FAILED_READ, cx),
        glyph("Latest message is an error")
    );
}

#[gpui_kit::test]
fn a_running_row_shows_needs_response_while_its_request_waits_then_its_run_status(
    cx: &mut TestAppContext,
) {
    let harness = enter(SETTLED, cx);
    let frames = support::ws_frames(TURN);
    push(&harness, &frames[1], APPROVAL, glyph("Session running"), cx);
    push(
        &harness,
        &frames[2],
        APPROVAL,
        needs_response("1 approval prompt waiting"),
        cx,
    );
    push(&harness, &frames[3], APPROVAL, glyph("Session running"), cx);
    push(&harness, &frames[4], APPROVAL, None, cx);
}

#[gpui_kit::test]
fn needs_response_stays_until_the_last_of_several_requests_is_answered(cx: &mut TestAppContext) {
    let harness = enter(SETTLED, cx);
    let pending =
        |count: u64| turn_frame(2, |row| row["pending_elicitations_count"] = count.into());
    push(
        &harness,
        &pending(2),
        APPROVAL,
        needs_response("2 approval prompts waiting"),
        cx,
    );
    push(
        &harness,
        &pending(1),
        APPROVAL,
        needs_response("1 approval prompt waiting"),
        cx,
    );
    push(
        &harness,
        &pending(0),
        APPROVAL,
        glyph("Session running"),
        cx,
    );
}

#[gpui_kit::test]
fn a_session_listed_with_a_waiting_request_shows_needs_response_even_when_muted(
    cx: &mut TestAppContext,
) {
    let harness = enter(PARKED, cx);
    assert_eq!(
        status(&harness, WAITING, cx),
        needs_response("1 approval prompt waiting")
    );
    assert_eq!(
        status(&harness, MUTED_WAITING, cx),
        needs_response("1 approval prompt waiting")
    );
    assert!(!muted_icon(&harness, MUTED_WAITING, cx));
}

#[gpui_kit::test]
fn a_session_blocked_in_its_terminal_may_need_input(cx: &mut TestAppContext) {
    let harness = enter(SETTLED, cx);
    let blocked = |reason: &str| turn_frame(1, |row| row["blocked_on"] = reason.into());
    push(
        &harness,
        &blocked("terminal prompt"),
        APPROVAL,
        Some(Shown {
            label: "May need your input in the agent's terminal".into(),
            text: Some("May need input".into()),
        }),
        cx,
    );
    push(
        &harness,
        &blocked("permission prompt"),
        APPROVAL,
        needs_response("Waiting for you in the agent's terminal (permission prompt)"),
        cx,
    );
    push(&harness, &turn_frame(4, |_| {}), APPROVAL, None, cx);
}

fn read_state_path(id: &str) -> String {
    format!("/v1/sessions/{id}/read-state")
}

/// The unread dot at the end of row `id`, by its accessible name, while it
/// shows.
fn dot(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = SharedString::from(format!("session-unread-{id}"));
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id.clone())
            .filter(|found| found.visible())
            .map(|found| found.label().unwrap_or_default().to_owned())
    })
    .unwrap()
}

fn new_messages() -> Option<String> {
    Some("New messages".into())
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

/// Chooses `item` (`mark-read`, `mark-unread`, `mute`) in row `id`'s menu,
/// then moves the pointer off the row so its end shows again.
fn choose(harness: &Harness, id: &str, item: &str, cx: &mut TestAppContext) {
    click(harness, format!("session-actions-{id}"), cx);
    click(harness, format!("session-menu-{item}"), cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.pointer_move(gpui_kit::point(px(1000.), px(800.)), None, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn only_an_unread_unmuted_row_with_nothing_else_to_show_has_the_dot(cx: &mut TestAppContext) {
    let harness = enter(SETTLED, cx);
    assert_eq!(dot(&harness, UNREAD_IDLE, cx), new_messages());
    assert_eq!(status(&harness, UNREAD_IDLE, cx), None);
    assert!(!muted_icon(&harness, UNREAD_IDLE, cx));
    assert_eq!(dot(&harness, READ_IDLE, cx), None);

    assert!(is_unread(&harness, MUTED_UNREAD, cx));
    assert_eq!(dot(&harness, MUTED_UNREAD, cx), None);
    assert!(muted_icon(&harness, MUTED_UNREAD, cx));

    assert!(is_unread(&harness, FAILED_UNREAD, cx));
    assert_eq!(dot(&harness, FAILED_UNREAD, cx), None);
    assert_eq!(
        status(&harness, FAILED_UNREAD, cx),
        glyph("Latest message is an error")
    );
}

#[gpui_kit::test]
fn marking_read_or_unread_and_muting_or_unmuting_move_the_dot_on_the_open_list(
    cx: &mut TestAppContext,
) {
    let harness = enter(SETTLED, cx);
    choose(&harness, UNREAD_IDLE, "mark-read", cx);
    assert_eq!(dot(&harness, UNREAD_IDLE, cx), None);
    choose(&harness, UNREAD_IDLE, "mark-unread", cx);
    assert_eq!(dot(&harness, UNREAD_IDLE, cx), new_messages());

    choose(&harness, UNREAD_IDLE, "mute", cx);
    assert!(is_unread(&harness, UNREAD_IDLE, cx));
    assert_eq!(dot(&harness, UNREAD_IDLE, cx), None);
    assert!(muted_icon(&harness, UNREAD_IDLE, cx));
    harness.server.set_route(
        &format!("/v1/sessions/{UNREAD_IDLE}"),
        &["session_mute_patch_unmuted.http"],
    );
    choose(&harness, UNREAD_IDLE, "mute", cx);
    assert_eq!(dot(&harness, UNREAD_IDLE, cx), new_messages());
    assert!(!muted_icon(&harness, UNREAD_IDLE, cx));
}

#[gpui_kit::test]
fn a_row_waiting_on_the_viewer_keeps_needs_response_whether_read_unread_or_muted(
    cx: &mut TestAppContext,
) {
    let harness = enter(PARKED, cx);
    let waiting = needs_response("1 approval prompt waiting");
    choose(&harness, WAITING, "mark-unread", cx);
    assert!(is_unread(&harness, WAITING, cx));
    assert_eq!(status(&harness, WAITING, cx), waiting);
    assert_eq!(dot(&harness, WAITING, cx), None);
    choose(&harness, WAITING, "mark-read", cx);
    assert!(!is_unread(&harness, WAITING, cx));
    assert_eq!(status(&harness, WAITING, cx), waiting);
    choose(&harness, WAITING, "mute", cx);
    assert_eq!(status(&harness, WAITING, cx), waiting);
    assert!(!muted_icon(&harness, WAITING, cx));
}

#[gpui_kit::test]
fn drawing_the_list_changes_no_read_state(cx: &mut TestAppContext) {
    let harness = enter(SETTLED, cx);
    for _ in 0..3 {
        assert_eq!(dot(&harness, UNREAD_IDLE, cx), new_messages());
        assert_eq!(dot(&harness, READ_IDLE, cx), None);
    }
    assert!(is_unread(&harness, UNREAD_IDLE, cx));
    assert!(!is_unread(&harness, READ_IDLE, cx));
    assert!(
        harness
            .server
            .requests()
            .iter()
            .all(|request| !request.path.ends_with("/read-state")),
        "drawing sends no read state"
    );
}
