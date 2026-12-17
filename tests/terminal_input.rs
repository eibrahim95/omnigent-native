mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Point, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use omnigent_native::transcript::terminal_wait;
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// The spec #19 v0.24.0 stack's session that reports, through
/// `external_session_status`, what it waits for in its terminal.
const TERMINAL: &str = "06ffcd7e727b4caa931d9c6d29d001aa";
/// The spec #18 stack's session that runs with its own approval waiting.
const WAITING: &str = "ed4e0a30d77742debad100993244d8d1";
const WAITING_ELICITATION: &str = "elicit_a00558d581fe94889f364a28bb5045ad";

const PERMISSION_PROMPT: &str = "Waiting for your approval in the agent's terminal.";
const DIALOG_OPEN: &str = "Waiting on a dialog in the terminal.";
const FREE_TEXT: &str = "Waiting for you in the agent's terminal (rate limit retry).";
/// The working row of a terminal-first session, which points to its Terminal view.
const PERMISSION_PROMPT_ROW: &str =
    "Waiting for your approval in the agent's terminal. Open the Terminal view to respond.";
const DIALOG_OPEN_ROW: &str =
    "Waiting on a dialog in the terminal. Open the terminal tab to respond.";
const FREE_TEXT_ROW: &str = "Waiting for you in the agent's terminal (rate limit retry). Open the Terminal view to respond.";
const WAITING_PLACEHOLDER: &str = "Respond to the pending request above to continue";
const WORKING_PLACEHOLDER: &str = "Send a follow-up (queued) — Esc to stop";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

/// The slim snapshot each reading of the session `id` starts with; its
/// newest page of items follows it.
fn snapshot_path(id: &str) -> String {
    support::slim_path(id)
}

fn stream_path(id: &str) -> String {
    format!("/v1/sessions/{id}/stream")
}

/// Signs in to a server whose own sessions are the list `mine`.
fn enter(language: Language, mine: &str, cx: &mut TestAppContext) -> Harness {
    let server = FixtureServer::start(&[
        (PROJECTS, "sessions_projects_empty.http"),
        (MINE, mine),
        (MINE_PINNED, "sessions_mine_pinned_single_user_empty.http"),
        (
            SHARED_PINNED,
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ]);
    server.set_session(TERMINAL, &["session_snapshot_terminal_running.http"]);
    server.set_session(WAITING, &["session_snapshot_approval_pending.http"]);
    server
        .streams()
        .serve(&stream_path(TERMINAL), "sse_terminal_parked_edges.http");
    server
        .streams()
        .serve(&stream_path(WAITING), "sse_approval_accept.http");
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    cx.update(|cx| {
        gpui_kit::init(cx);
        language.apply(cx);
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
    let (window, _shell) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        server,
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

/// What the Working row says, if it shows.
fn working(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    label(harness, "transcript-working-label", cx)
}

/// The ids of the shown elements that start with `prefix`.
fn shown_with_prefix(harness: &Harness, prefix: &str, cx: &mut TestAppContext) -> Vec<String> {
    let prefix = prefix.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|found| found.visible())
            .filter_map(|found| match found.path().last() {
                Some(ElementId::Name(name)) if name.starts_with(prefix.as_str()) => {
                    Some(name.to_string())
                }
                _ => None,
            })
            .collect()
    })
    .unwrap()
}

/// What the composer's message box asks for: its placeholder.
fn placeholder(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|found| found.visible())
            .find_map(|found| found.placeholder().map(str::to_owned))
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
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!(
        "the page did not settle: working row {:?}",
        working(harness, cx)
    );
}

/// Opens the session `id` and waits until its stream is open.
fn open(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    click(harness, &format!("session-row-{id}"), cx);
    let path = stream_path(id);
    settle(harness, cx, |harness, cx| {
        harness.server.streams().open(&path) == 1 && shown(harness, "transcript-header", cx)
    });
}

fn push(
    harness: &Harness,
    id: &str,
    events: &[String],
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for event in events {
        harness.server.streams().send(&stream_path(id), event);
    }
    settle(harness, cx, done);
}

/// The captured `session.status` edges of the parked session, in order:
/// "dialog open", none, then the free text "rate limit retry".
fn edges() -> Vec<String> {
    support::sse_events("sse_terminal_parked_edges.http")
        .into_iter()
        .filter(|event| event.starts_with("event: session.status"))
        .collect()
}

/// The captured `session.status` that parks the session on a permission
/// prompt in its terminal.
fn parked() -> String {
    support::sse_events("sse_terminal_parked_permission_prompt.http")
        .into_iter()
        .find(|event| event.starts_with("event: session.status"))
        .expect("a captured status")
}

/// The captured edge `edge`, with its status changed to `status`.
fn with_status(edge: &str, status: &str) -> String {
    let data = edge
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("a data line");
    let mut json: serde_json::Value = serde_json::from_str(data).expect("json");
    json["status"] = status.into();
    format!("event: session.status\ndata: {json}\n\n")
}

/// The captured accept of the spec #18 session's approval.
fn accepted() -> String {
    support::sse_events("sse_approval_accept.http")[12].clone()
}

/// No card, no form and no action for terminal-only input: nothing to
/// answer in the chat, nowhere to open while the app has no terminal.
fn assert_nothing_to_answer_here(harness: &Harness, cx: &mut TestAppContext) {
    assert!(
        shown_with_prefix(harness, "approval-", cx).is_empty(),
        "no chat card"
    );
    assert!(
        shown_with_prefix(harness, "transcript-terminal", cx).is_empty(),
        "no action: the session's terminal cannot be opened here"
    );
}

/// The composer asks for a follow-up, as for any running turn.
fn assert_composer_unchanged(harness: &Harness, cx: &mut TestAppContext) {
    assert_eq!(
        placeholder(harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER),
        "the composer is unchanged"
    );
}

#[gpui_kit::test]
fn a_terminal_wait_from_the_stream_takes_the_working_rows_place_with_nothing_to_answer_in_chat(
    cx: &mut TestAppContext,
) {
    let harness = enter(ENGLISH, "sessions_mine_terminal_running.http", cx);
    open(&harness, TERMINAL, cx);
    let before = working(&harness, cx).expect("the running session shows its Working row");
    assert!(!before.contains("terminal"), "{before}");
    push(&harness, TERMINAL, &[parked()], cx, |harness, cx| {
        working(harness, cx).as_deref() == Some(PERMISSION_PROMPT_ROW)
    });
    assert_eq!(
        label(&harness, "transcript-working", cx).as_deref(),
        Some(PERMISSION_PROMPT_ROW),
        "read to screen readers as it reads"
    );
    assert_nothing_to_answer_here(&harness, cx);
    assert_composer_unchanged(&harness, cx);
    assert_eq!(
        label(&harness, "composer-stop", cx).as_deref(),
        Some("Interrupt"),
        "the session still runs"
    );
}

#[gpui_kit::test]
fn a_terminal_wait_the_list_row_names_shows_at_open_before_the_stream_says_anything(
    cx: &mut TestAppContext,
) {
    let harness = enter(ENGLISH, "sessions_mine_terminal_parked.http", cx);
    open(&harness, TERMINAL, cx);
    settle(&harness, cx, |harness, cx| working(harness, cx).is_some());
    assert_eq!(
        working(&harness, cx).as_deref(),
        Some(PERMISSION_PROMPT_ROW)
    );
    assert_nothing_to_answer_here(&harness, cx);
    assert_composer_unchanged(&harness, cx);
}

#[gpui_kit::test]
fn each_later_status_says_what_the_session_waits_for_and_one_without_a_reason_clears_it(
    cx: &mut TestAppContext,
) {
    let harness = enter(ENGLISH, "sessions_mine_terminal_parked.http", cx);
    open(&harness, TERMINAL, cx);
    let edges = edges();
    push(&harness, TERMINAL, &edges[0..1], cx, |harness, cx| {
        working(harness, cx).as_deref() == Some(DIALOG_OPEN_ROW)
    });
    push(&harness, TERMINAL, &edges[1..2], cx, |harness, cx| {
        working(harness, cx).as_deref() != Some(DIALOG_OPEN_ROW)
    });
    let cleared = working(&harness, cx).expect("still running");
    assert!(!cleared.contains("terminal"), "{cleared}");
    assert_eq!(
        label(&harness, "transcript-working", cx).as_deref(),
        Some("Working…")
    );
    push(&harness, TERMINAL, &edges[2..3], cx, |harness, cx| {
        working(harness, cx).as_deref() == Some(FREE_TEXT_ROW)
    });
    assert_nothing_to_answer_here(&harness, cx);
    assert_composer_unchanged(&harness, cx);
    push(
        &harness,
        TERMINAL,
        &[with_status(&edges[1], "idle")],
        cx,
        |harness, cx| !shown(harness, "transcript-working", cx),
    );
}

#[gpui_kit::test]
fn a_snapshot_read_again_keeps_the_wait_the_stream_cleared(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "sessions_mine_terminal_parked.http", cx);
    harness.server.set_session(
        TERMINAL,
        &[
            "session_snapshot_terminal_running.http",
            "session_snapshot_terminal_running.http",
        ],
    );
    open(&harness, TERMINAL, cx);
    settle(&harness, cx, |harness, cx| {
        working(harness, cx).as_deref() == Some(PERMISSION_PROMPT_ROW)
    });
    push(&harness, TERMINAL, &edges()[1..2], cx, |harness, cx| {
        working(harness, cx).as_deref() != Some(PERMISSION_PROMPT_ROW)
    });
    let cleared = working(&harness, cx);
    push(
        &harness,
        TERMINAL,
        &["data: [DONE]\n\n".to_owned()],
        cx,
        |harness, _| harness.server.requests_to(&snapshot_path(TERMINAL)).len() == 2,
    );
    for _ in 0..10 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        working(&harness, cx),
        cleared,
        "the list row still names the prompt the stream has since cleared"
    );
    assert_nothing_to_answer_here(&harness, cx);
}

#[gpui_kit::test]
fn the_sessions_own_pending_approval_wins_over_its_terminal_wait(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "sessions_mine_approval.http", cx);
    open(&harness, WAITING, cx);
    push(&harness, WAITING, &[parked()], cx, |_, _| true);
    for _ in 0..10 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(shown(
        &harness,
        &format!("approval-{WAITING_ELICITATION}"),
        cx
    ));
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WAITING_PLACEHOLDER)
    );
    assert!(
        !shown(&harness, "transcript-working", cx),
        "the card and the waiting signal stand in for the Working row"
    );
    push(&harness, WAITING, &[accepted()], cx, |harness, cx| {
        working(harness, cx).is_some()
    });
    assert_eq!(
        working(&harness, cx).as_deref(),
        Some(PERMISSION_PROMPT_ROW)
    );
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER)
    );
}

#[gpui_kit::test]
fn the_terminal_wait_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = enter(ARABIC, "sessions_mine_terminal_parked.http", cx);
    open(&harness, TERMINAL, cx);
    settle(&harness, cx, |harness, cx| working(harness, cx).is_some());
    assert_eq!(
        working(&harness, cx).as_deref(),
        Some("بانتظار موافقتك في طرفية الوكيل. افتح عرض الطرفية للرد.")
    );
}

#[gpui_kit::test]
fn the_official_copy_points_to_the_terminal_only_once_there_is_a_route(cx: &mut TestAppContext) {
    let _harness = enter(ENGLISH, "sessions_mine_terminal_running.http", cx);
    let cases = [
        (
            "permission prompt",
            PERMISSION_PROMPT,
            "Waiting for your approval in the agent's terminal. Open the Terminal view to respond.",
        ),
        (
            "dialog open",
            DIALOG_OPEN,
            "Waiting on a dialog in the terminal. Open the terminal tab to respond.",
        ),
        (
            "terminal prompt",
            "Something in the agent's terminal may need your input.",
            "Something in the agent's terminal may need your input. Open the Terminal view to check.",
        ),
        (
            "rate limit retry",
            FREE_TEXT,
            "Waiting for you in the agent's terminal (rate limit retry). Open the Terminal view to respond.",
        ),
    ];
    for (reason, without_route, with_route) in cases {
        assert_eq!(terminal_wait(reason, false), without_route);
        assert_eq!(terminal_wait(reason, true), with_route);
    }
}
