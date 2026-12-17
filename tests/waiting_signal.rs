mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, SharedString, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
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

/// The sessions of the spec #18 v0.24.0 stack: one running with its
/// approval waiting, and one opened before its turn.
const WAITING: &str = "ed4e0a30d77742debad100993244d8d1";
const WAITING_ELICITATION: &str = "elicit_a00558d581fe94889f364a28bb5045ad";
const FRESH: &str = "47f47cda21d04642a23740aa78bd1fc5";

/// The spec #19 v0.24.0 stack's session that runs with two approvals
/// waiting at once, oldest first.
const TWO: &str = "2b68d08474d24e998e3e2287ac39ff12";
const FIRST: &str = "elicit_8af05df463433f2aa258ee0cc9214160";
const SECOND: &str = "elicit_72b3bb95d9e5af17ee1a950ac98a8053";
/// A further approval the stream asks for.
const ANOTHER: &str = "elicit_00000000000000000000000000000001";
/// The first question prompt of the spec #19 v0.24.0 stack's two, which
/// names no session it is for, so the stream of any session can ask it.
const QUESTION: &str = "elicit_7edb9b3a3c53cfbc0366c3a8e5dabedc";

const WAITING_PLACEHOLDER: &str = "Respond to the pending request above to continue";
const WORKING_PLACEHOLDER: &str = "Send a follow-up (queued) — Esc to stop";
const IDLE_PLACEHOLDER: &str = "Send a message…";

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

fn resolve_path(id: &str, elicitation: &str) -> String {
    format!("/v1/sessions/{id}/elicitations/{elicitation}/resolve")
}

fn enter(cx: &mut TestAppContext) -> Harness {
    enter_in(ENGLISH, "sessions_mine_approval.http", cx)
}

/// Signs in to a server whose own sessions are the list `mine`.
fn enter_in(language: Language, mine: &str, cx: &mut TestAppContext) -> Harness {
    let server = FixtureServer::start(&[
        (PROJECTS, "sessions_projects_empty.http"),
        (MINE, mine),
        (MINE_PINNED, "sessions_mine_pinned_single_user_empty.http"),
        (
            SHARED_PINNED,
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ]);
    server.set_session(WAITING, &["session_snapshot_approval_pending.http"]);
    server.set_session(FRESH, &["session_snapshot_approval_empty.http"]);
    server.set_session(TWO, &["session_snapshot_two_approvals_pending.http"]);
    for id in [WAITING, FRESH, TWO] {
        server
            .streams()
            .serve(&stream_path(id), "sse_approval_accept.http");
    }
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

fn disabled(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).disabled() == Some(true)
    })
    .unwrap()
}

/// What the composer's message box asks for: its placeholder, not that of
/// a question's own-answer box.
fn placeholder(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|found| found.visible())
            .find_map(|found| {
                found
                    .placeholder()
                    .filter(|placeholder| *placeholder != "Type something")
                    .map(str::to_owned)
            })
    })
    .unwrap()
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

/// Lets the stream's thread, the verdict's request and the stub run in
/// real time, and the page take what they report, until `done` holds.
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
        "the page did not settle: placeholder {:?}",
        placeholder(harness, cx)
    );
}

/// Polls the page `times` times, as time passes with nothing new.
fn idle(cx: &mut TestAppContext, times: usize) {
    for _ in 0..times {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Opens the session `id` and waits until its `opened`th stream is open.
fn open(harness: &Harness, id: &str, opened: usize, cx: &mut TestAppContext) {
    click(harness, &format!("session-row-{id}"), cx);
    let path = stream_path(id);
    settle(harness, cx, |harness, _| {
        harness.server.streams().requests(&path).len() == opened
            && harness.server.streams().open(&path) == 1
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

/// The events of the captured approve turn, `range` of them in order.
fn approve_turn(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    support::sse_events("sse_approval_accept.http")[range].to_vec()
}

/// The captured event `index` of the approve turn, reshaped by `change`.
fn reshaped(index: usize, change: impl Fn(&mut serde_json::Value)) -> String {
    let event = &approve_turn(index..=index)[0];
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("a data line");
    let mut json: serde_json::Value = serde_json::from_str(data).expect("json");
    change(&mut json);
    let kind = json["type"].as_str().expect("a type").to_owned();
    format!("event: {kind}\ndata: {json}\n\n")
}

/// The captured request, for the approval `id` of this session.
fn request(id: &str) -> String {
    reshaped(11, |json| json["elicitation_id"] = id.into())
}

/// The captured accept, for the approval `id`.
fn accepted(id: &str) -> String {
    reshaped(12, |json| json["elicitation_id"] = id.into())
}

/// The captured question prompt event `index` of the two the stack asked
/// at once: 9 asks the first, 13 accepts it.
fn question_event(index: usize) -> String {
    support::sse_events("sse_question_two_pending_expiry.http")[index].clone()
}

fn card(elicitation: &str) -> String {
    format!("approval-{elicitation}")
}

fn approve(elicitation: &str) -> String {
    format!("approval-{elicitation}-approve")
}

fn waits(harness: &Harness, cx: &mut TestAppContext) -> bool {
    placeholder(harness, cx).as_deref() == Some(WAITING_PLACEHOLDER)
}

/// The requests that would change the session on the server, other than
/// an answer to one of its approvals.
fn writes(harness: &Harness) -> Vec<(String, String)> {
    harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method != "GET" && !request.path.ends_with("/resolve"))
        .map(|request| (request.method, request.path))
        .collect()
}

#[gpui_kit::test]
fn an_approval_pending_at_open_asks_for_a_response_while_the_session_runs(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, 1, cx);
    assert!(shown(&harness, &card(WAITING_ELICITATION), cx));
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WAITING_PLACEHOLDER)
    );
    assert!(
        !shown(&harness, "transcript-working", cx),
        "no Working row while the agent waits"
    );
    assert_eq!(
        label(&harness, "composer-stop", cx).as_deref(),
        Some("Interrupt"),
        "the session still runs: its turn can be interrupted"
    );
    assert!(writes(&harness).is_empty(), "the status is the server's");
}

#[gpui_kit::test]
fn an_approval_from_the_stream_asks_for_a_response_and_ordinary_running_does_not(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    open(&harness, FRESH, 1, cx);
    assert_eq!(placeholder(&harness, cx).as_deref(), Some(IDLE_PLACEHOLDER));
    push(&harness, FRESH, &approve_turn(3..=10), cx, |harness, cx| {
        shown(harness, "transcript-working", cx)
    });
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER),
        "a running turn with nothing to answer is no wait"
    );
    push(
        &harness,
        FRESH,
        &approve_turn(11..=11),
        cx,
        |harness, cx| shown(harness, &card(WAITING_ELICITATION), cx),
    );
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WAITING_PLACEHOLDER)
    );
    assert!(!shown(&harness, "transcript-working", cx));
    assert!(shown(&harness, "composer-stop", cx), "still running");
    assert!(writes(&harness).is_empty());
}

#[gpui_kit::test]
fn a_question_from_the_stream_while_the_turn_runs_asks_for_a_response_until_answered(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    open(&harness, FRESH, 1, cx);
    push(&harness, FRESH, &approve_turn(3..=10), cx, |harness, cx| {
        shown(harness, "transcript-working", cx)
    });
    assert!(!waits(&harness, cx));
    push(&harness, FRESH, &[question_event(9)], cx, |harness, cx| {
        shown(harness, &format!("{}-next", card(QUESTION)), cx)
    });
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WAITING_PLACEHOLDER)
    );
    assert!(!shown(&harness, "transcript-working", cx));
    assert!(shown(&harness, "composer-stop", cx), "still running");
    push(&harness, FRESH, &[question_event(13)], cx, |harness, cx| {
        !waits(harness, cx)
    });
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER)
    );
    assert!(shown(&harness, "transcript-working", cx));
    assert!(writes(&harness).is_empty());
}

#[gpui_kit::test]
fn an_approval_and_a_question_keep_the_wait_until_both_are_answered(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, 1, cx);
    push(
        &harness,
        WAITING,
        &[question_event(9)],
        cx,
        |harness, cx| shown(harness, &format!("{}-next", card(QUESTION)), cx),
    );
    push(
        &harness,
        WAITING,
        &[accepted(WAITING_ELICITATION)],
        cx,
        |harness, cx| !shown(harness, &approve(WAITING_ELICITATION), cx),
    );
    assert!(waits(&harness, cx), "the question still waits");
    assert!(!shown(&harness, "transcript-working", cx));
    push(
        &harness,
        WAITING,
        &[question_event(13)],
        cx,
        |harness, cx| !waits(harness, cx),
    );
    assert!(!shown(&harness, &format!("{}-next", card(QUESTION)), cx));
    assert!(shown(&harness, "transcript-working", cx));
}

#[gpui_kit::test]
fn a_question_answered_first_leaves_the_approval_waiting(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, 1, cx);
    push(
        &harness,
        WAITING,
        &[question_event(9)],
        cx,
        |harness, cx| shown(harness, &format!("{}-next", card(QUESTION)), cx),
    );
    push(
        &harness,
        WAITING,
        &[question_event(13)],
        cx,
        |harness, cx| !shown(harness, &format!("{}-next", card(QUESTION)), cx),
    );
    assert!(waits(&harness, cx), "the approval still waits");
    push(
        &harness,
        WAITING,
        &[accepted(WAITING_ELICITATION)],
        cx,
        |harness, cx| !waits(harness, cx),
    );
    assert!(writes(&harness).is_empty());
}

#[gpui_kit::test]
fn the_wait_clears_when_the_approval_is_answered_elsewhere_and_the_working_row_returns(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    open(&harness, WAITING, 1, cx);
    assert!(waits(&harness, cx));
    push(
        &harness,
        WAITING,
        &[accepted(WAITING_ELICITATION)],
        cx,
        |harness, cx| !waits(harness, cx),
    );
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER)
    );
    assert!(shown(&harness, "transcript-working", cx));
    assert!(writes(&harness).is_empty());
}

#[gpui_kit::test]
fn answering_one_of_two_approvals_keeps_the_wait_until_none_remain(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, 1, cx);
    push(&harness, WAITING, &[request(ANOTHER)], cx, |harness, cx| {
        shown(harness, &card(ANOTHER), cx)
    });
    push(
        &harness,
        WAITING,
        &[accepted(WAITING_ELICITATION)],
        cx,
        |harness, cx| !shown(harness, &approve(WAITING_ELICITATION), cx),
    );
    assert!(waits(&harness, cx), "one approval still waits");
    assert!(!shown(&harness, "transcript-working", cx));
    push(
        &harness,
        WAITING,
        &[accepted(ANOTHER)],
        cx,
        |harness, cx| !waits(harness, cx),
    );
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER)
    );
    assert!(shown(&harness, "transcript-working", cx));
}

#[gpui_kit::test]
fn two_approvals_pending_in_the_snapshot_wait_until_both_are_answered(cx: &mut TestAppContext) {
    let harness = enter_in(ENGLISH, "sessions_mine_two_approvals.http", cx);
    open(&harness, TWO, 1, cx);
    assert!(shown(&harness, &card(FIRST), cx));
    assert!(shown(&harness, &card(SECOND), cx));
    assert!(waits(&harness, cx));
    let path = resolve_path(TWO, FIRST);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept.http"]);
    click(&harness, &approve(FIRST), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    idle(cx, 10);
    assert!(!shown(&harness, &approve(FIRST), cx));
    assert!(waits(&harness, cx), "the second approval still waits");
    assert!(!shown(&harness, "transcript-working", cx));
    push(&harness, TWO, &[accepted(SECOND)], cx, |harness, cx| {
        !waits(harness, cx)
    });
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER)
    );
    assert!(shown(&harness, "transcript-working", cx));
    assert!(writes(&harness).is_empty());
}

/// The space between the foot of the card `above` and the top of the
/// card `below`, as drawn.
fn gap_between(harness: &Harness, above: &str, below: &str, cx: &mut TestAppContext) -> f32 {
    let (above, below) = (above.to_owned(), below.to_owned());
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        let above = window.find(SharedString::from(above.clone())).bounds();
        let below = window.find(SharedString::from(below.clone())).bounds();
        f32::from(below.top() - above.bottom())
    })
    .unwrap()
}

/// The first card still waiting sits a row gap lower than the rows above
/// it; once answered, the card after it, now the first waiting, takes
/// that gap, in the virtualized list as in the official column (M12-4).
#[gpui_kit::test]
fn the_next_waiting_card_takes_the_gap_of_the_one_answered_above_it(cx: &mut TestAppContext) {
    let harness = enter_in(ENGLISH, "sessions_mine_two_approvals.http", cx);
    open(&harness, TWO, 1, cx);
    assert_eq!(
        gap_between(&harness, &card(FIRST), &card(SECOND), cx),
        16.,
        "one row gap between two waiting cards"
    );
    let path = resolve_path(TWO, FIRST);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept.http"]);
    click(&harness, &approve(FIRST), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    idle(cx, 10);
    assert!(!shown(&harness, &approve(FIRST), cx));
    assert_eq!(
        gap_between(&harness, &card(FIRST), &card(SECOND), cx),
        32.,
        "the card now first to wait sits a row gap lower"
    );
}

#[gpui_kit::test]
fn a_failed_verdict_brings_the_wait_back_and_its_answer_clears_it(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness.server.set_route(
        &path,
        &[
            "synthetic_502_bad_gateway.http",
            "elicitation_resolve_accept.http",
        ],
    );
    let gate = harness.server.hold(&path);
    open(&harness, WAITING, 1, cx);
    click(&harness, &approve(WAITING_ELICITATION), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert!(gate.waiting());
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some(WORKING_PLACEHOLDER),
        "the verdict on its way answers the request"
    );
    gate.release();
    settle(&harness, cx, |harness, cx| {
        shown(harness, &approve(WAITING_ELICITATION), cx)
    });
    assert!(waits(&harness, cx), "the failed verdict asks again");
    assert!(!shown(&harness, "transcript-working", cx));
    click(&harness, &approve(WAITING_ELICITATION), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 2
    });
    idle(cx, 10);
    assert!(!waits(&harness, cx));
    assert!(writes(&harness).is_empty());
}

#[gpui_kit::test]
fn a_reopened_session_and_a_repeated_request_ask_once_more_for_the_same_approval(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    open(&harness, WAITING, 1, cx);
    open(&harness, FRESH, 1, cx);
    assert!(!waits(&harness, cx));
    open(&harness, WAITING, 2, cx);
    assert!(
        waits(&harness, cx),
        "the snapshot read again still lists it"
    );
    push(&harness, WAITING, &approve_turn(11..=11), cx, |_, _| true);
    idle(cx, 10);
    assert!(waits(&harness, cx));
    push(
        &harness,
        WAITING,
        &[accepted(WAITING_ELICITATION), accepted(WAITING_ELICITATION)],
        cx,
        |harness, cx| !waits(harness, cx),
    );
    push(&harness, WAITING, &approve_turn(11..=11), cx, |_, _| true);
    idle(cx, 10);
    assert!(
        !waits(&harness, cx),
        "a request repeated after its answer asks nothing"
    );
    assert!(!shown(&harness, &approve(WAITING_ELICITATION), cx));
}

#[gpui_kit::test]
fn a_stream_that_ends_while_an_approval_waits_keeps_the_wait_and_send_locked(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    harness.server.set_session(
        WAITING,
        &[
            "session_snapshot_approval_pending.http",
            "session_snapshot_approval_pending.http",
        ],
    );
    open(&harness, WAITING, 1, cx);
    push(
        &harness,
        WAITING,
        &["data: [DONE]\n\n".to_owned()],
        cx,
        |harness, _| harness.server.requests_to(&snapshot_path(WAITING)).len() == 2,
    );
    idle(cx, 10);
    assert!(
        waits(&harness, cx),
        "the snapshot read again still lists it"
    );
    type_text(&harness, "Go on", cx);
    assert!(shown(&harness, "composer-send", cx));
    assert!(
        disabled(&harness, "composer-send", cx),
        "Send waits for the response above"
    );
}

#[gpui_kit::test]
fn the_wait_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, "sessions_mine_approval.http", cx);
    open(&harness, WAITING, 1, cx);
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some("أجب عن الطلب المعلّق أعلاه للمتابعة")
    );
}
