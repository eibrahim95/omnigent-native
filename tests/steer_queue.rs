mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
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
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// A session of the spec #10 v0.24.0 stack.
const SESSION: &str = "e47ccd861bde40f4b722586bf3790866";

const RUNNING: &str = "session_snapshot_midturn.http";
const IDLE: &str = "session_snapshot_populated.http";
const SENT: &str = "send_text_accepted.http";
const RUNNER_UNAVAILABLE: &str = "send_runner_unavailable_503.http";
const PLAIN: &str = "sse_interrupt_plain.http";

const WORKING: &str = "transcript-working";
const QUEUED: &str = "composer-queued";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

fn events_path() -> String {
    format!("/v1/sessions/{SESSION}/events")
}

fn stream_path() -> String {
    format!("/v1/sessions/{SESSION}/stream")
}

/// The local single-user server listing the session, whose snapshot is
/// `snapshot` and whose events answer the interrupt with a 202.
fn enter(snapshot: &str, cx: &mut TestAppContext) -> Harness {
    let [(slim, slim_fixture), (page, page_fixture)] = support::session_routes(SESSION, snapshot);
    let events = events_path();
    let routes: Vec<(&str, &str)> = vec![
        (PROJECTS, "sessions_projects_empty.http"),
        (MINE, "sessions_mine_transcripts.http"),
        (MINE_PINNED, "sessions_mine_pinned_single_user_empty.http"),
        (
            SHARED_PINNED,
            "sessions_shared_pinned_single_user_empty.http",
        ),
        (&slim, &slim_fixture),
        (&page, &page_fixture),
        (&events, SENT),
    ];
    let server = FixtureServer::start(&routes);
    server.streams().serve(&stream_path(), PLAIN);
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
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
    let window = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens")
        .0;
    cx.run_until_parked();
    let harness = Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
    };
    click(&harness, &format!("session-row-{SESSION}"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 1
    });
    harness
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

fn type_text(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.input(&text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Lets the stream's thread and the stub run in real time until `done` holds.
fn settle(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("did not settle: {:?}", rows(harness, cx));
}

/// Sends events `range` of the capture `fixture` on the session's stream
/// and lets the page take them until `done` holds.
fn push(
    harness: &Harness,
    fixture: &str,
    range: std::ops::RangeInclusive<usize>,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    let events = support::sse_events(fixture);
    for event in &events[range] {
        harness.server.streams().send(&stream_path(), event);
    }
    settle(harness, cx, done);
}

fn last_row_has(text: &'static str) -> impl Fn(&Harness, &mut TestAppContext) -> bool {
    move |harness, cx| {
        rows(harness, cx)
            .last()
            .is_some_and(|row| row.contains(text))
    }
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

fn disabled(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).disabled() == Some(true)
    })
    .unwrap()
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

/// The messages the server received, as `(text, stable_id)`.
fn messages(harness: &Harness) -> Vec<(String, String)> {
    harness
        .server
        .requests_to(&events_path())
        .into_iter()
        .filter_map(|request| {
            let event: serde_json::Value = serde_json::from_str(&request.body).ok()?;
            (event["type"] == "message").then(|| {
                let data = &event["data"];
                let text = data["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|block| block["text"].as_str())
                    .collect::<String>();
                (
                    text,
                    data["stable_id"].as_str().unwrap_or_default().to_owned(),
                )
            })
        })
        .collect()
}

/// The message box's text, read from it as assistive technology reads it.
fn draft(harness: &Harness, cx: &mut TestAppContext) -> String {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .find_by_label("Message the agent")
            .value()
            .unwrap_or_default()
            .to_owned()
    })
    .unwrap()
}

fn texts(harness: &Harness) -> Vec<String> {
    messages(harness)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// The queued rows shown now, head first.
fn queued(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    (0..)
        .map_while(|at| label(harness, &format!("composer-queued-{at}"), cx))
        .collect()
}

fn status(value: &str) -> String {
    format!(
        "event: session.status\ndata: {{\"sequence_number\": null, \"type\": \"session.status\", \"conversation_id\": \"{SESSION}\", \"status\": \"{value}\", \"response_id\": null, \"error\": null, \"background_task_count\": null, \"background_tasks\": null, \"background_agents\": null, \"blocked_on\": null}}\n\n"
    )
}

/// The server reports the session `value` (`running`, `idle`, `waiting`).
fn report(harness: &Harness, value: &str, cx: &mut TestAppContext) {
    harness
        .server
        .streams()
        .send(&stream_path(), &status(value));
    let want_working = value != "idle";
    settle(harness, cx, |harness, cx| {
        shown(harness, WORKING, cx) == want_working
    });
}

/// Lets the page run a while longer, for anything that should not happen.
fn linger(harness: &Harness, cx: &mut TestAppContext) {
    for _ in 0..50 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let _ = harness;
}

fn start_turn(harness: &Harness, cx: &mut TestAppContext) {
    push(harness, PLAIN, 4..=13, cx, last_row_has("word6"));
    assert!(shown(harness, WORKING, cx));
}

#[gpui_kit::test]
fn send_steers_a_running_turn_at_once(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_turn(&harness, cx);
    type_text(&harness, "Also cover the stall", cx);
    assert!(!disabled(&harness, "composer-send", cx));
    press(&harness, "enter", cx);
    settle(&harness, cx, |harness, _| !messages(harness).is_empty());
    assert_eq!(texts(&harness), vec!["Also cover the stall".to_owned()]);
    assert!(!shown(&harness, QUEUED, cx));
    assert!(
        shown(&harness, WORKING, cx),
        "a steer does not end the turn"
    );
}

#[gpui_kit::test]
fn ctrl_enter_queues_until_the_server_reports_idle(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_turn(&harness, cx);
    type_text(&harness, "Then rebase on main", cx);
    press(&harness, "ctrl-enter", cx);
    assert_eq!(queued(&harness, cx), vec!["Then rebase on main".to_owned()]);
    assert_eq!(
        label(&harness, "composer-queued-list", cx).as_deref(),
        Some("Queued messages")
    );
    assert_eq!(draft(&harness, cx), "", "the queued message leaves the box");
    linger(&harness, cx);
    assert!(
        messages(&harness).is_empty(),
        "nothing goes out while the turn runs"
    );
    report(&harness, "idle", cx);
    settle(&harness, cx, |harness, _| !messages(harness).is_empty());
    settle(&harness, cx, |harness, cx| queued(harness, cx).is_empty());
    assert_eq!(texts(&harness), vec!["Then rebase on main".to_owned()]);
    report(&harness, "running", cx);
    report(&harness, "idle", cx);
    report(&harness, "idle", cx);
    linger(&harness, cx);
    assert_eq!(
        messages(&harness).len(),
        1,
        "a repeated idle sends nothing again"
    );
}

#[gpui_kit::test]
fn a_session_waiting_on_background_work_takes_the_queue(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_turn(&harness, cx);
    type_text(&harness, "When the shell is done", cx);
    press(&harness, "ctrl-enter", cx);
    harness
        .server
        .streams()
        .send(&stream_path(), &status("waiting"));
    settle(&harness, cx, |harness, _| !messages(harness).is_empty());
    assert_eq!(texts(&harness), vec!["When the shell is done".to_owned()]);
}

#[gpui_kit::test]
fn queued_follow_ups_go_out_in_order_one_a_turn(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_turn(&harness, cx);
    type_text(&harness, "First", cx);
    press(&harness, "ctrl-enter", cx);
    type_text(&harness, "Second", cx);
    press(&harness, "enter", cx);
    assert_eq!(
        queued(&harness, cx),
        vec!["First".to_owned(), "Second".to_owned()],
        "Send keeps a later message behind those already queued"
    );
    linger(&harness, cx);
    assert!(messages(&harness).is_empty());
    report(&harness, "idle", cx);
    settle(&harness, cx, |harness, cx| queued(harness, cx).len() == 1);
    linger(&harness, cx);
    assert_eq!(
        texts(&harness),
        vec!["First".to_owned()],
        "one message a turn"
    );
    report(&harness, "running", cx);
    linger(&harness, cx);
    assert_eq!(messages(&harness).len(), 1);
    report(&harness, "idle", cx);
    settle(&harness, cx, |harness, cx| queued(harness, cx).is_empty());
    assert_eq!(
        texts(&harness),
        vec!["First".to_owned(), "Second".to_owned()]
    );
}

#[gpui_kit::test]
fn a_failed_queued_send_keeps_its_row_until_retried(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    harness
        .server
        .set_route(&events_path(), &[RUNNER_UNAVAILABLE, SENT]);
    start_turn(&harness, cx);
    type_text(&harness, "Keep me", cx);
    press(&harness, "ctrl-enter", cx);
    report(&harness, "idle", cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "composer-queued-0-failed", cx)
    });
    assert_eq!(queued(&harness, cx), vec!["Keep me".to_owned()]);
    assert_eq!(
        label(&harness, "composer-queued-0-send", cx).as_deref(),
        Some("Retry queued message")
    );
    report(&harness, "running", cx);
    report(&harness, "idle", cx);
    linger(&harness, cx);
    assert_eq!(messages(&harness).len(), 1, "no silent resend");
    click(&harness, "composer-queued-0-send", cx);
    settle(&harness, cx, |harness, cx| queued(harness, cx).is_empty());
    let sent = messages(&harness);
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0], sent[1],
        "the retry is the same message, under the same id"
    );
}

#[gpui_kit::test]
fn send_now_steers_a_queued_follow_up(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_turn(&harness, cx);
    type_text(&harness, "Right away after all", cx);
    press(&harness, "ctrl-enter", cx);
    assert_eq!(
        label(&harness, "composer-queued-0-send", cx).as_deref(),
        Some("Send queued message now")
    );
    click(&harness, "composer-queued-0-send", cx);
    settle(&harness, cx, |harness, cx| queued(harness, cx).is_empty());
    assert_eq!(texts(&harness), vec!["Right away after all".to_owned()]);
    assert!(shown(&harness, WORKING, cx));
}

#[gpui_kit::test]
fn edit_takes_a_queued_follow_up_back_and_remove_drops_it(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_turn(&harness, cx);
    type_text(&harness, "Edit me", cx);
    press(&harness, "ctrl-enter", cx);
    type_text(&harness, "Drop me", cx);
    press(&harness, "ctrl-enter", cx);
    click(&harness, "composer-queued-1-remove", cx);
    assert_eq!(queued(&harness, cx), vec!["Edit me".to_owned()]);
    click(&harness, "composer-queued-0-edit", cx);
    assert!(!shown(&harness, QUEUED, cx));
    assert_eq!(draft(&harness, cx), "Edit me");
    report(&harness, "idle", cx);
    linger(&harness, cx);
    assert!(messages(&harness).is_empty());
}

#[gpui_kit::test]
fn sending_to_an_idle_session_is_unchanged(cx: &mut TestAppContext) {
    let harness = enter(IDLE, cx);
    type_text(&harness, "Hello there", cx);
    press(&harness, "ctrl-enter", cx);
    settle(&harness, cx, |harness, _| !messages(harness).is_empty());
    assert_eq!(texts(&harness), vec!["Hello there".to_owned()]);
    assert!(!shown(&harness, QUEUED, cx));
}

/// Event `at` of the plain turn, with `from` replaced by `to`.
fn plain_event(at: usize, from: &str, to: &str) -> String {
    support::sse_events(PLAIN)[at].replace(from, to)
}

#[gpui_kit::test]
fn a_reply_streaming_around_a_steer_shows_once(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_turn(&harness, cx);
    type_text(&harness, "Also cover the stall", cx);
    press(&harness, "enter", cx);
    settle(&harness, cx, |harness, _| !messages(harness).is_empty());

    let path = stream_path();
    let consumed = support::sse_events(PLAIN)[15].clone();
    let interrupted_text = consumed
        .split("\"text\": \"")
        .nth(1)
        .and_then(|rest| rest.split("\"}").next())
        .expect("the consumed message's text")
        .to_owned();
    harness.server.streams().send(
        &path,
        &consumed.replace(&interrupted_text, "Also cover the stall"),
    );
    settle(&harness, cx, last_row_has("Also cover the stall"));
    harness
        .server
        .streams()
        .send(&path, &plain_event(13, "word6 ", "word7 "));
    harness
        .server
        .streams()
        .send(&path, &plain_event(16, "word6 \"", "word6 word7 \""));
    settle(&harness, cx, |harness, cx| {
        rows(harness, cx).iter().any(|row| row.contains("word7"))
    });
    linger(&harness, cx);
    let replies: Vec<String> = rows(&harness, cx)
        .into_iter()
        .filter(|row| row.contains("word0"))
        .collect();
    assert_eq!(replies.len(), 1, "{:?}", rows(&harness, cx));
    assert!(replies[0].contains("word0 word1 word2 word3 word4 word5 word6 word7"));
}
