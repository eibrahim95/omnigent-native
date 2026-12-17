mod support;

use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::{Duration, SystemTime};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, Role, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use omnigent_native::transcript::{Liveness, STREAM_POLL, WAKE_GAP};
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

const SESSION: &str = "e47ccd861bde40f4b722586bf3790866";
const MIDTURN: &str = "session_snapshot_midturn.http";
const RECOVERED: &str = "synthetic_session_snapshot_recovered.http";
const RECOVERED_WINDOW: &str = "synthetic_session_snapshot_recovered_window.http";
const MIDTURN_STREAM: &str = "sse_connect_midturn.http";
const STREAM_ENDED: &str = "transcript-stream-ended";
const TURN_FAILED: &str = "transcript-turn-failed";
const WORKING: &str = "transcript-working";
const NOT_FOUND: &str = "stream_unknown_session.http";
const UNAUTHORIZED: &str = "stream_no_auth_401.http";
const FORBIDDEN: &str = "synthetic_stream_forbidden_403.http";
const SIGN_IN_PAGE: &str = "synthetic_stream_sign_in_page_200.http";
const UNKNOWN_EVENT: &str = "event: session.from_the_future\ndata: {\"type\": \"session.from_the_future\", \"sequence_number\": 3}\n\n";
const PARTIAL: &str = "First I read the snapshot, then I open the stream, then I merge ";
const FINISHED: &str = "First I read the snapshot, then I open the stream, then I merge the two by item id so nothing shows twice. Each delta grows the same message. A tool call shows as its own row as soon as it arrives. Unknown events are skipped and the view keeps going. That is the whole plan.";
const BAD_GATEWAY: &str = "synthetic_502_bad_gateway.http";
const SNAPSHOT_FORBIDDEN: &str = "stop_session_not_owner_403.http";
const REDIRECT: &str = "synthetic_stream_redirect_302.http";
const WINDOW_APPROVAL: &str = "synthetic_session_snapshot_recovered_window_approval.http";
const APPROVAL: &str = "elicit_a00558d581fe94889f364a28bb5045ad";
const INTERRUPTED_IDLE: &str = "synthetic_session_snapshot_interrupted_idle.http";
const STOPPED_LAGGING: &str = "synthetic_session_snapshot_stopped_lagging.http";
/// A turn interrupted on a v0.24.0 stack (`tests/interrupt.rs`).
const INTERRUPT: &str = "sse_interrupt_plain.http";
const HEARTBEAT: &str = "event: session.heartbeat\ndata: {\"sequence_number\": null, \"type\": \"session.heartbeat\", \"server_time\": null}\n\n";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    /// How far the page's wall clock is set ahead of the real one.
    slept: Arc<Mutex<Duration>>,
}

/// The slim snapshot each reading of the session starts with; its newest
/// page of items follows it.
fn snapshot_path() -> String {
    support::slim_path(SESSION)
}

fn stream_path() -> String {
    format!("/v1/sessions/{SESSION}/stream")
}

/// The local single-user server listing the session, its snapshot
/// answering with each of `snapshots` in turn, and the page's stream
/// counting as stalled after `stall` without bytes.
fn enter(snapshots: &[&str], stall: Duration, cx: &mut TestAppContext) -> Harness {
    enter_sized(snapshots, stall, (1440., 900.), cx)
}

/// As [`enter`], in a window of `window` pixels.
fn enter_sized(
    snapshots: &[&str],
    stall: Duration,
    window: (f32, f32),
    cx: &mut TestAppContext,
) -> Harness {
    let routes = [
        (PROJECTS, "sessions_projects_empty.http"),
        (MINE, "sessions_mine_transcripts.http"),
        (MINE_PINNED, "sessions_mine_pinned_single_user_empty.http"),
        (
            SHARED_PINNED,
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ];
    let server = FixtureServer::start(&routes);
    server.set_session(SESSION, snapshots);
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let slept = Arc::new(Mutex::new(Duration::ZERO));
    let wall = slept.clone();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
        cx.set_global(Liveness {
            stall,
            wall: Arc::new(move || SystemTime::now() + *wall.lock().unwrap()),
        });
    });
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(window.0), px(window.1)),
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
    let (window, _) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
        slept,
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

fn rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        match window.try_find("transcript-rows") {
            None => Vec::new(),
            Some(_) => window
                .within("transcript-rows")
                .find_all_by_role(Role::ListItem)
                .into_iter()
                .filter_map(|found| found.label().map(str::to_owned))
                .collect(),
        }
    })
    .unwrap()
}

fn shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .is_some_and(|found| found.visible())
    })
    .unwrap()
}

/// Lets the stream's thread and the stub run in real time, and the page
/// take what they report, until `done` holds.
fn settle(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.executor().advance_clock(STREAM_POLL);
        cx.run_until_parked();
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the transcript did not settle: {:?}", rows(harness, cx));
}

/// Runs the page for `real` time, sending `each` (if any) on the stream
/// every 100 ms.
fn run_for(harness: &Harness, real: Duration, each: Option<&str>, cx: &mut TestAppContext) {
    let start = std::time::Instant::now();
    let mut sent = start;
    while start.elapsed() < real {
        if let Some(event) = each
            && sent.elapsed() >= Duration::from_millis(100)
        {
            harness.server.streams().send(&stream_path(), event);
            sent = std::time::Instant::now();
        }
        cx.executor().advance_clock(STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn label(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .filter(|found| found.visible())
            .and_then(|found| found.label().map(str::to_owned))
    })
    .unwrap()
}

/// How many times the page asked for the stream, opened or not.
fn asked(harness: &Harness) -> usize {
    harness.server.requests_to(&stream_path()).len()
}

/// Ends the open stream with its next `times` openings answered by
/// `fixture`.
fn lose_to(harness: &Harness, fixture: &str, times: usize) {
    harness
        .server
        .streams()
        .refuse(&stream_path(), fixture, times);
    harness.server.streams().end(&stream_path());
}

fn opened(harness: &Harness) -> usize {
    harness.server.streams().requests(&stream_path()).len()
}

fn events(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    support::sse_events(MIDTURN_STREAM)[range].to_vec()
}

fn send(harness: &Harness, events: &[String]) {
    for event in events {
        harness.server.streams().send(&stream_path(), event);
    }
}

fn last_is(text: &'static str) -> impl Fn(&Harness, &mut TestAppContext) -> bool {
    move |harness, cx| rows(harness, cx).last().map(String::as_str) == Some(text)
}

/// Opens the session mid-turn with its stream answering, and lets the
/// stream grow the turn's text.
fn open_midturn(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    harness
        .server
        .streams()
        .serve(&stream_path(), "sse_text_turn.http");
    click(harness, &format!("session-row-{SESSION}"), cx);
    settle(harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 1
    });
    let before = rows(harness, cx);
    send(harness, &events(0..=2));
    settle(harness, cx, last_is(PARTIAL));
    before
}

/// The paths of the stream and snapshot requests, in the order they came.
fn order(harness: &Harness) -> Vec<String> {
    harness
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .filter(|path| *path == stream_path() || *path == snapshot_path())
        .collect()
}

#[gpui_kit::test]
fn a_dropped_stream_is_opened_again_before_the_snapshot_and_catches_up_once(
    cx: &mut TestAppContext,
) {
    let harness = enter(&[MIDTURN, RECOVERED], Duration::from_secs(45), cx);
    let before = open_midturn(&harness, cx);
    let gate = harness.server.hold(&snapshot_path());
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, _| {
        opened(harness) == 2 && harness.server.streams().open(&stream_path()) == 1
    });
    settle(&harness, cx, |_, _| gate.waiting());
    assert_eq!(
        order(&harness),
        [
            stream_path(),
            snapshot_path(),
            stream_path(),
            snapshot_path()
        ],
        "the new stream opens before the snapshot is read again"
    );
    assert!(
        harness.server.requests_to(&stream_path())[1]
            .header("last-event-id")
            .is_none(),
        "no resume cursor"
    );
    assert!(
        !shown(&harness, STREAM_ENDED, cx),
        "nothing shows meanwhile"
    );
    send(&harness, &events(49..=52));
    run_for(&harness, Duration::from_millis(300), None, cx);
    gate.release();
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx).last().map(String::as_str) == Some(FINISHED)
            && !shown(harness, "transcript-working", cx)
    });
    let mut expected = before.clone();
    expected.push(FINISHED.into());
    assert_eq!(
        rows(&harness, cx),
        expected,
        "the reply both sources sent shows once, and the unfinished text is gone"
    );
    assert!(!shown(&harness, STREAM_ENDED, cx));
    send(&harness, &events(1..=2));
    settle(&harness, cx, last_is(PARTIAL));
    assert_eq!(
        rows(&harness, cx).len(),
        expected.len() + 1,
        "the stream goes on"
    );
}

#[gpui_kit::test]
fn a_new_stream_replaces_the_unfinished_text_with_the_current_one(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    let before = open_midturn(&harness, cx);
    send(&harness, &events(3..=7));
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx)
            .last()
            .is_some_and(|row| row.len() > PARTIAL.len())
    });
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 1 && opened(harness) == 2
    });
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
    let mut expected = before;
    expected.push(PARTIAL.into());
    assert_eq!(rows(&harness, cx), expected);
    assert!(shown(&harness, "transcript-working", cx));
}

#[gpui_kit::test]
fn a_stream_the_server_closes_on_purpose_is_not_opened_again(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, RECOVERED], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    send(&harness, &["data: [DONE]\n\n".to_owned()]);
    settle(&harness, cx, last_is(FINISHED));
    run_for(&harness, Duration::from_millis(500), None, cx);
    assert_eq!(opened(&harness), 1);
    assert!(!shown(&harness, STREAM_ENDED, cx));
}

#[gpui_kit::test]
fn a_silent_stream_is_dropped_at_the_stall_limit_but_heartbeats_keep_it(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, RECOVERED], Duration::from_millis(600), cx);
    open_midturn(&harness, cx);
    run_for(&harness, Duration::from_millis(1500), Some(HEARTBEAT), cx);
    assert_eq!(opened(&harness), 1, "heartbeats count as bytes");
    settle(&harness, cx, |harness, _| opened(harness) == 2);
    settle(&harness, cx, last_is(FINISHED));
    assert!(!shown(&harness, STREAM_ENDED, cx));
}

#[gpui_kit::test]
fn waking_from_sleep_opens_the_stream_again(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, RECOVERED], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    *harness.slept.lock().unwrap() = WAKE_GAP - Duration::from_secs(5);
    run_for(&harness, Duration::from_millis(300), None, cx);
    assert_eq!(opened(&harness), 1, "a short pause is no sleep");
    *harness.slept.lock().unwrap() += WAKE_GAP + Duration::from_secs(25);
    settle(&harness, cx, |harness, _| opened(harness) == 2);
    settle(&harness, cx, last_is(FINISHED));
    // The old stream's thread closes its socket within a read tick of being
    // dropped, so wait for the old stream to close.
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 1
    });
}

#[gpui_kit::test]
fn older_rows_stay_when_the_snapshot_starts_after_them(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, RECOVERED_WINDOW], Duration::from_secs(45), cx);
    let before = open_midturn(&harness, cx);
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, last_is(FINISHED));
    let mut expected = before;
    expected.push(FINISHED.into());
    assert_eq!(rows(&harness, cx), expected);
}

#[gpui_kit::test]
fn a_stream_that_does_not_open_is_tried_again_with_nothing_shown(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    harness
        .server
        .set_route(&stream_path(), &["synthetic_502_bad_gateway.http"]);
    click(&harness, &format!("session-row-{SESSION}"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&stream_path()).len() >= 3
    });
    assert!(!shown(&harness, STREAM_ENDED, cx));
    assert_eq!(rows(&harness, cx).len(), 6, "the rows show meanwhile");
    harness
        .server
        .streams()
        .serve(&stream_path(), "sse_text_turn.http");
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 1
    });
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
}

#[gpui_kit::test]
fn reload_opens_the_session_again_after_the_stream_was_refused(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    harness
        .server
        .set_route(&stream_path(), &["stop_session_not_owner_403.http"]);
    click(&harness, &format!("session-row-{SESSION}"), cx);
    settle(&harness, cx, |harness, cx| shown(harness, TURN_FAILED, cx));
    let refused = harness.server.requests_to(&stream_path()).len();
    run_for(&harness, Duration::from_millis(300), None, cx);
    assert_eq!(
        harness.server.requests_to(&stream_path()).len(),
        refused,
        "a refusal is not retried"
    );
    harness
        .server
        .streams()
        .serve(&stream_path(), "sse_text_turn.http");
    press(&harness, "ctrl-r", cx);
    settle(&harness, cx, |harness, cx| {
        harness.server.streams().open(&stream_path()) == 1 && !shown(harness, TURN_FAILED, cx)
    });
    assert_eq!(rows(&harness, cx).len(), 6, "the rows stay");
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
}

#[gpui_kit::test]
fn a_stream_answering_404_for_a_while_comes_back_and_only_an_opening_clears_the_count(
    cx: &mut TestAppContext,
) {
    let harness = enter(&[MIDTURN, RECOVERED], Duration::from_secs(45), cx);
    let before = open_midturn(&harness, cx);
    lose_to(&harness, NOT_FOUND, 3);
    settle(&harness, cx, last_is(FINISHED));
    assert_eq!(asked(&harness), 1 + 3 + 1, "each 404 is tried again");
    assert_eq!(opened(&harness), 2);
    let mut expected = before;
    expected.push(FINISHED.into());
    assert_eq!(rows(&harness, cx), expected);
    lose_to(&harness, NOT_FOUND, 10);
    settle(&harness, cx, |harness, _| {
        opened(harness) == 3 && harness.server.streams().open(&stream_path()) == 1
    });
    assert_eq!(
        asked(&harness),
        1 + 3 + 1 + 10 + 1,
        "the opening in between started the count afresh"
    );
    run_for(&harness, Duration::from_millis(300), None, cx);
    assert!(!shown(&harness, TURN_FAILED, cx));
    assert!(!shown(&harness, STREAM_ENDED, cx));
}

#[gpui_kit::test]
fn the_eleventh_404_in_a_row_fails_the_turn_under_way_until_reload(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    lose_to(&harness, NOT_FOUND, 11);
    settle(&harness, cx, |harness, cx| shown(harness, TURN_FAILED, cx));
    assert_eq!(asked(&harness), 1 + 11);
    run_for(&harness, Duration::from_millis(300), None, cx);
    assert_eq!(asked(&harness), 1 + 11, "it is not tried again");
    assert!(!shown(&harness, STREAM_ENDED, cx));
    assert_eq!(
        label(&harness, TURN_FAILED, cx).as_deref(),
        Some("Something went wrong")
    );
    assert!(
        !shown(&harness, WORKING, cx),
        "no Working row under a turn the stream gave up on"
    );
    click(&harness, &format!("{TURN_FAILED}-toggle"), cx);
    assert_eq!(
        label(&harness, &format!("{TURN_FAILED}-message"), cx).as_deref(),
        Some("stream unavailable (404)")
    );
    harness
        .server
        .streams()
        .refuse(&stream_path(), NOT_FOUND, 10);
    press(&harness, "ctrl-r", cx);
    settle(&harness, cx, |harness, cx| {
        harness.server.streams().open(&stream_path()) == 1 && !shown(harness, TURN_FAILED, cx)
    });
    assert_eq!(
        asked(&harness),
        1 + 11 + 10 + 1,
        "Reload starts with all ten tries"
    );
    assert!(
        shown(&harness, WORKING, cx),
        "the snapshot read after the new stream says the session runs"
    );
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
}

#[gpui_kit::test]
fn with_no_turn_under_way_the_eleventh_404_shows_the_connection_notice(cx: &mut TestAppContext) {
    let harness = enter(&[RECOVERED], Duration::from_secs(45), cx);
    harness
        .server
        .streams()
        .serve(&stream_path(), "sse_text_turn.http");
    click(&harness, &format!("session-row-{SESSION}"), cx);
    settle(&harness, cx, last_is(FINISHED));
    lose_to(&harness, NOT_FOUND, 11);
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    assert_eq!(asked(&harness), 1 + 11);
    assert!(!shown(&harness, TURN_FAILED, cx));
}

#[gpui_kit::test]
fn a_401_whose_sign_in_renews_opens_the_stream_once_more(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    lose_to(&harness, UNAUTHORIZED, 1);
    settle(&harness, cx, |harness, _| {
        opened(harness) == 2 && harness.server.streams().open(&stream_path()) == 1
    });
    assert_eq!(asked(&harness), 3, "the 401, then one opening");
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
    assert!(!shown(&harness, TURN_FAILED, cx));
    assert!(!shown(&harness, STREAM_ENDED, cx));
}

#[gpui_kit::test]
fn a_second_401_after_the_renewal_stops_and_reads_the_snapshot_once_more(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    lose_to(&harness, UNAUTHORIZED, 2);
    settle(&harness, cx, |harness, cx| {
        shown(harness, TURN_FAILED, cx) && harness.server.requests_to(&snapshot_path()).len() == 3
    });
    run_for(&harness, Duration::from_millis(300), None, cx);
    assert_eq!(
        asked(&harness),
        3,
        "opened once more after the renewal, no more"
    );
    assert_eq!(harness.server.requests_to(&snapshot_path()).len(), 3);
    click(&harness, &format!("{TURN_FAILED}-toggle"), cx);
    assert_eq!(
        label(&harness, &format!("{TURN_FAILED}-message"), cx).as_deref(),
        Some("stream unavailable (401)")
    );
}

#[gpui_kit::test]
fn an_unreachable_server_shows_the_connection_notice_after_30_s_and_clears_it_on_reconnect(
    cx: &mut TestAppContext,
) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    assert!(shown(&harness, WORKING, cx));
    harness.server.streams().stop_serving(&stream_path());
    harness.server.set_route(&stream_path(), &[BAD_GATEWAY]);
    let start = cx.executor().now();
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, _| asked(harness) >= 3);
    assert!(!shown(&harness, STREAM_ENDED, cx), "silent at first");
    assert!(shown(&harness, WORKING, cx));
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    let waited = cx.executor().now() - start;
    assert!(
        waited >= Duration::from_secs(30) && waited < Duration::from_secs(40),
        "shown about 30 s in, not {waited:?}"
    );
    assert!(
        !shown(&harness, WORKING, cx),
        "no Working row under the notice"
    );
    let asked_then = asked(&harness);
    run_fake(Duration::from_secs(12), cx);
    assert!(
        asked(&harness) > asked_then,
        "still tried in the background"
    );
    assert!(shown(&harness, STREAM_ENDED, cx));
    harness
        .server
        .streams()
        .serve(&stream_path(), "sse_text_turn.http");
    settle(&harness, cx, |harness, cx| {
        harness.server.streams().open(&stream_path()) == 1 && !shown(harness, STREAM_ENDED, cx)
    });
    settle(&harness, cx, |harness, cx| shown(harness, WORKING, cx));
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
}

#[gpui_kit::test]
fn a_403_stops_at_once(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    lose_to(&harness, FORBIDDEN, 1);
    settle(&harness, cx, |harness, cx| shown(harness, TURN_FAILED, cx));
    run_for(&harness, Duration::from_millis(300), None, cx);
    assert_eq!(asked(&harness), 2, "a 403 is not tried again");
    assert_eq!(harness.server.requests_to(&snapshot_path()).len(), 1);
    click(&harness, &format!("{TURN_FAILED}-toggle"), cx);
    assert_eq!(
        label(&harness, &format!("{TURN_FAILED}-message"), cx).as_deref(),
        Some("stream unavailable (403)")
    );
}

#[gpui_kit::test]
fn a_page_that_is_no_event_stream_is_tried_for_a_minute_then_given_up(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    let start = cx.executor().now();
    lose_to(&harness, SIGN_IN_PAGE, 1000);
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    assert!(
        cx.executor().now() - start >= Duration::from_secs(60),
        "given up only after a minute of them"
    );
    let asked_then = asked(&harness);
    assert!(asked_then > 3, "tried again meanwhile");
    run_for(&harness, Duration::from_millis(300), None, cx);
    assert_eq!(asked(&harness), asked_then);
    assert!(
        !shown(&harness, TURN_FAILED, cx),
        "the official app shows the connection notice for it"
    );
}

#[gpui_kit::test]
fn an_unknown_event_is_skipped_and_the_next_one_applies(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    send(&harness, &[UNKNOWN_EVENT.to_owned()]);
    send(&harness, &events(3..=7));
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx)
            .last()
            .is_some_and(|row| row.len() > PARTIAL.len())
    });
    assert_eq!(opened(&harness), 1);
    assert_eq!(harness.server.streams().open(&stream_path()), 1);
}

/// Runs the page for `fake` time on its own clock, in `STREAM_POLL`
/// steps, letting the stream's thread and the stub run between them.
fn run_fake(fake: Duration, cx: &mut TestAppContext) {
    let steps = fake.as_millis() / STREAM_POLL.as_millis();
    for _ in 0..steps {
        cx.executor().advance_clock(STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Waits in real time, the page's clock held, until the stream's thread
/// has read to the end of the stream it was sent on, which closes it: the
/// retry's timer cannot open a new stream first.
fn until_taken(harness: &Harness, open: usize) {
    for _ in 0..4000 {
        if harness.server.streams().open(&stream_path()) < open {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the stream's end was not taken");
}

/// Waits in real time, the page's clock held, until one stream is open
/// and no opening is on its way: the counts hold still for 100 ms.
fn until_steady(harness: &Harness, cx: &mut TestAppContext) {
    let counts = |harness: &Harness| {
        (
            opened(harness),
            harness.server.streams().open(&stream_path()),
        )
    };
    let (mut last, mut still) = (counts(harness), 0);
    for _ in 0..4000 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(1));
        let now = counts(harness);
        if now == last && now.1 == 1 {
            still += 1;
            if still >= 100 {
                return;
            }
        } else {
            (last, still) = (now, 0);
        }
    }
    panic!("the streams did not hold still: {last:?}");
}

fn snapshot_reads(harness: &Harness) -> usize {
    harness.server.requests_to(&snapshot_path()).len()
}

#[gpui_kit::test]
fn a_snapshot_that_cannot_be_read_again_is_tried_less_and_less_often_then_left(
    cx: &mut TestAppContext,
) {
    let harness = enter(&[MIDTURN, BAD_GATEWAY], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, _| snapshot_reads(harness) == 2);
    run_fake(Duration::from_secs(10), cx);
    let early = snapshot_reads(&harness);
    assert!(
        (4..=10).contains(&early),
        "tried again, each time later: {early} reads in the first 10 s"
    );
    run_fake(Duration::from_secs(60), cx);
    let reads = snapshot_reads(&harness);
    assert_eq!(reads, 1 + 1 + 10, "ten tries after the first");
    run_fake(Duration::from_secs(10), cx);
    assert_eq!(snapshot_reads(&harness), reads, "then it is left");
    assert!(!shown(&harness, STREAM_ENDED, cx));
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
    harness.server.set_session(SESSION, &[RECOVERED]);
    press(&harness, "ctrl-r", cx);
    settle(&harness, cx, last_is(FINISHED));
}

#[gpui_kit::test]
fn a_snapshot_the_server_refuses_after_a_drop_is_not_read_again(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, SNAPSHOT_FORBIDDEN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, _| {
        snapshot_reads(harness) == 2 && harness.server.streams().open(&stream_path()) == 1
    });
    run_fake(Duration::from_secs(10), cx);
    assert_eq!(snapshot_reads(&harness), 2);
    assert_eq!(opened(&harness), 2, "the new stream stays");
    send(&harness, &events(0..=2));
    settle(&harness, cx, last_is(PARTIAL));
}

#[gpui_kit::test]
fn a_stream_closed_on_purpose_while_a_retry_waits_is_not_opened_again(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, BAD_GATEWAY], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, _| {
        snapshot_reads(harness) >= 4 && harness.server.streams().open(&stream_path()) == 1
    });
    run_fake(Duration::from_millis(150), cx);
    until_steady(&harness, cx);
    let streams = opened(&harness);
    let open = harness.server.streams().open(&stream_path());
    send(&harness, &["data: [DONE]\n\n".to_owned()]);
    until_taken(&harness, open);
    run_fake(Duration::from_secs(15), cx);
    assert_eq!(opened(&harness), streams, "nothing opens after [DONE]");
}

#[gpui_kit::test]
fn waking_from_sleep_does_not_start_the_404_count_afresh(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    lose_to(&harness, NOT_FOUND, 1000);
    settle(&harness, cx, |harness, _| asked(harness) > 7);
    *harness.slept.lock().unwrap() += WAKE_GAP + Duration::from_secs(25);
    settle(&harness, cx, |harness, cx| shown(harness, TURN_FAILED, cx));
    assert!(
        asked(&harness) <= 1 + 11 + 1,
        "eleven 404s in all, and at most one more open cut short by the wake: {}",
        asked(&harness)
    );
}

#[gpui_kit::test]
fn waking_from_sleep_does_not_start_the_non_stream_minute_afresh(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    let start = cx.executor().now();
    lose_to(&harness, SIGN_IN_PAGE, 1000);
    settle(&harness, cx, |_, cx| {
        cx.executor().now() - start >= Duration::from_secs(40)
    });
    *harness.slept.lock().unwrap() += WAKE_GAP + Duration::from_secs(25);
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    assert!(
        cx.executor().now() - start < Duration::from_secs(70),
        "given up a minute after the first, sleep or not"
    );
}

#[gpui_kit::test]
fn a_redirect_instead_of_the_stream_is_tried_for_a_minute_then_given_up(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    let start = cx.executor().now();
    lose_to(&harness, REDIRECT, 1000);
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    assert!(cx.executor().now() - start >= Duration::from_secs(60));
    assert!(asked(&harness) > 3, "tried again meanwhile");
}

/// The rows and cards of the transcript, top to bottom, by their labels.
fn rows_and_cards(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("transcript-rows").is_none() {
            return Vec::new();
        }
        let rows = window.within("transcript-rows");
        let mut found: Vec<_> = [Role::ListItem, Role::Alert]
            .into_iter()
            .flat_map(|role| rows.find_all_by_role(role))
            .filter_map(|found| {
                let top = f32::from(found.bounds().origin.y);
                found.label().map(|label| (top, label.to_owned()))
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|(_, label)| label).collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn an_approval_asked_during_the_gap_stays_after_the_item_before_it_once_answered(
    cx: &mut TestAppContext,
) {
    let harness = enter(&[MIDTURN, WINDOW_APPROVAL], Duration::from_secs(45), cx);
    open_midturn(&harness, cx);
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, cx| {
        shown(harness, &format!("approval-{APPROVAL}"), cx)
    });
    harness.server.set_route(
        &format!("/v1/sessions/{SESSION}/elicitations/{APPROVAL}/resolve"),
        &["elicitation_resolve_accept.http"],
    );
    click(&harness, &format!("approval-{APPROVAL}-approve"), cx);
    settle(&harness, cx, |harness, cx| {
        label(harness, &format!("approval-{APPROVAL}-title"), cx).as_deref() == Some("Approved")
    });
    let shown_rows = rows_and_cards(&harness, cx);
    let card = label(&harness, &format!("approval-{APPROVAL}"), cx).expect("the card");
    assert_eq!(
        shown_rows.iter().position(|row| *row == card),
        Some(shown_rows.len() - 1),
        "the answered card stays after the newest item, as in the snapshot: {shown_rows:?}"
    );
    assert_eq!(shown_rows[shown_rows.len() - 2], FINISHED);
}

/// The labels of the markers under interrupted turns shown now.
fn interrupted_markers(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|found| found.visible())
            .filter(|found| {
                matches!(
                    found.path().last(),
                    Some(gpui_kit::ElementId::Name(name))
                        if name.starts_with("transcript-interrupted-")
                )
            })
            .map(|found| found.label().unwrap_or_default().to_owned())
            .collect()
    })
    .unwrap()
}

/// Opens the session mid-turn and sends events `range` of the interrupted
/// turn's capture.
fn interrupt_turn(
    harness: &Harness,
    range: std::ops::RangeInclusive<usize>,
    cx: &mut TestAppContext,
) {
    harness
        .server
        .streams()
        .serve(&stream_path(), "sse_text_turn.http");
    click(harness, &format!("session-row-{SESSION}"), cx);
    settle(harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 1
    });
    send(harness, &support::sse_events(INTERRUPT)[range]);
    settle(harness, cx, |harness, cx| {
        interrupted_markers(harness, cx).len() == 1
    });
}

#[gpui_kit::test]
fn the_interrupted_marker_outlives_a_lost_stream(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, INTERRUPTED_IDLE], Duration::from_secs(45), cx);
    interrupt_turn(&harness, 4..=18, cx);
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, cx| {
        snapshot_reads(harness) == 2 && !shown(harness, "transcript-working", cx)
    });
    run_fake(Duration::from_millis(300), cx);
    assert_eq!(interrupted_markers(&harness, cx), ["Interrupted"]);
}

#[gpui_kit::test]
fn a_stopped_turn_stays_stopped_when_the_snapshot_still_reads_running(cx: &mut TestAppContext) {
    let harness = enter(&[MIDTURN, STOPPED_LAGGING], Duration::from_secs(45), cx);
    interrupt_turn(&harness, 4..=17, cx);
    assert!(!shown(&harness, "transcript-working", cx));
    harness.server.streams().end(&stream_path());
    settle(&harness, cx, |harness, _| {
        snapshot_reads(harness) == 2 && opened(harness) == 2
    });
    run_fake(Duration::from_millis(300), cx);
    assert!(
        !shown(&harness, "transcript-working", cx),
        "the stopped turn does not work again"
    );
    assert_eq!(interrupted_markers(&harness, cx), ["Interrupted"]);
}

/// Where the first row of the transcript sits in the window.
fn first_row_top(harness: &Harness, cx: &mut TestAppContext) -> f32 {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("transcript-rows")
            .find_all_by_role(Role::ListItem)
            .into_iter()
            .map(|found| f32::from(found.bounds().origin.y))
            .fold(f32::MAX, f32::min)
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_reader_scrolled_up_keeps_their_place_through_a_recovery(cx: &mut TestAppContext) {
    let harness = enter_sized(
        &[MIDTURN, RECOVERED],
        Duration::from_secs(45),
        (900., 420.),
        cx,
    );
    open_midturn(&harness, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.scroll(
            "transcript",
            gpui_kit::ScrollDelta::Pixels(Point::new(px(0.), px(10_000.))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    let top = first_row_top(&harness, cx);
    harness.server.streams().end(&stream_path());
    // Only the rows in view are drawn: the recovered reply, below the
    // view, is looked for once the reader scrolls back down.
    let page = support::newest_page_path(SESSION);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&page).len() == 2
    });
    run_fake(Duration::from_millis(300), cx);
    assert_eq!(
        first_row_top(&harness, cx),
        top,
        "the view stays where it was"
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.scroll(
            "transcript",
            gpui_kit::ScrollDelta::Pixels(Point::new(px(0.), px(-10_000.))),
            cx,
        );
    })
    .unwrap();
    settle(&harness, cx, last_is(FINISHED));
}
