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
use serde_json::{Value, json};
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// The spec #19 v0.24.0 stack's session with Claude's two questions
/// waiting (`AskUserQuestion` through the permission hook): a
/// single-select "Banner" question and a multi-select "Docs" one.
const ASKED: &str = "75be84d6437c47c6b21f2c8d6ae955c5";
const ASKED_ELICITATION: &str = "elicit_6a93df9f16445ab203ef1fcaa148e016";
/// A Pi-shape prompt: id-keyed questions, one with no own answer, one
/// typed with a default, one multi-select.
const PI: &str = "0000000000000000000000000000f019";
const PI_ELICITATION: &str = "elicit_000000000000000000000000000pi019";

/// The spec #19 v0.24.0 stack's session that asked two question prompts
/// at once; the first was answered elsewhere, the second expired.
const TWO: &str = "258d817ad51844c7a7d52cda7d1833e2";
const TWO_FIRST: &str = "elicit_7edb9b3a3c53cfbc0366c3a8e5dabedc";
const TWO_SECOND: &str = "elicit_2eb1a5840a8f8cb879bb8721c1db3b03";

/// The Pi-shape prompt whose second question is secret.
const SECRET_ELICITATION: &str = "elicit_0000000000000000000000000secret19";

const BANNER: &str = "What should the banner say while the client refetches after a 45 s stall?";
const DOCS: &str = "Which sections should mention partial output?";

const WAITING_PLACEHOLDER: &str = "Respond to the pending request above to continue";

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
    enter_in(ENGLISH, cx)
}

fn enter_in(language: Language, cx: &mut TestAppContext) -> Harness {
    let server = FixtureServer::start(&[
        (PROJECTS, "sessions_projects_empty.http"),
        (MINE, "sessions_mine_questions.http"),
        (MINE_PINNED, "sessions_mine_pinned_single_user_empty.http"),
        (
            SHARED_PINNED,
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ]);
    server.set_session(ASKED, &["session_snapshot_question_pending.http"]);
    server.set_session(PI, &["session_snapshot_question_pi_pending.http"]);
    server.set_session(TWO, &["session_snapshot_two_questions_pending.http"]);
    for id in [ASKED, PI] {
        server
            .streams()
            .serve(&stream_path(id), "sse_question_answer.http");
    }
    server
        .streams()
        .serve(&stream_path(TWO), "sse_question_two_pending_expiry.http");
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

/// Clicks `id` and leaves what the click started unfinished.
fn press(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
}

fn click(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    press(harness, id, cx);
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

fn found<T>(
    harness: &Harness,
    id: &str,
    cx: &mut TestAppContext,
    read: impl Fn(&gpui_kit::base::test_support::ElementSnapshot) -> T + 'static,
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

fn label(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    found(harness, id, cx, |found| found.label().map(str::to_owned)).flatten()
}

fn checked(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    found(harness, id, cx, |found| found.checked() == Some(true)).unwrap_or(false)
}

fn disabled(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    found(harness, id, cx, |found| found.disabled() == Some(true)).unwrap_or(false)
}

fn description(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    found(harness, id, cx, |found| {
        found.description().map(str::to_owned)
    })
    .flatten()
}

/// What the composer's message box asks for: its placeholder.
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

fn waits(harness: &Harness, cx: &mut TestAppContext) -> bool {
    placeholder(harness, cx).as_deref() == Some(WAITING_PLACEHOLDER)
}

/// Whether a text of the window reads `text`, or a text box holds it or,
/// empty, asks for it.
fn reads(harness: &Harness, text: &str, cx: &mut TestAppContext) -> bool {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window)
            .iter()
            .any(|found| found.visible() && found.text() == text)
            || gpui_kit::base::test_support::snapshots(window)
                .iter()
                .filter(|found| found.visible())
                .any(|found| {
                    found.value() == Some(text.as_str())
                        || (found.value().is_none_or(str::is_empty)
                            && found.placeholder() == Some(text.as_str()))
                })
    })
    .unwrap()
}

/// Lets the stream's thread, the answer's request and the stub run in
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
    panic!("the page did not settle");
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

/// Opens the session `id` and waits until its stream is open.
fn open(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    click(harness, &format!("session-row-{id}"), cx);
    let path = stream_path(id);
    settle(harness, cx, |harness, _| {
        harness.server.streams().open(&path) == 1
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

/// The captured events of the answered prompt that `pick` keeps.
fn captured(pick: impl Fn(&str) -> bool) -> Vec<String> {
    support::sse_events("sse_question_answer.http")
        .into_iter()
        .filter(|event| pick(event))
        .collect()
}

/// The server's `accept` for the captured prompt, as it publishes it twice
/// for one Submit.
fn accepted() -> String {
    captured(|event| event.contains("response.elicitation_resolved"))
        .into_iter()
        .next()
        .expect("an accept")
}

/// The captured request for the prompt, sent again.
fn requested() -> String {
    captured(|event| event.contains("response.elicitation_request"))
        .into_iter()
        .next()
        .expect("a request")
}

fn resolved(elicitation: &str, action: Value, reason: Value) -> String {
    let data = json!({
        "sequence_number": null,
        "type": "response.elicitation_resolved",
        "elicitation_id": elicitation,
        "action": action,
        "reason": reason,
    });
    format!("event: response.elicitation_resolved\ndata: {data}\n\n")
}

fn part(elicitation: &str, name: &str) -> String {
    format!("approval-{elicitation}-{name}")
}

fn q(name: &str) -> String {
    part(ASKED_ELICITATION, name)
}

/// Presses `key` where the keyboard is.
fn key(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.press(&key, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// The captured events of the two prompts asked at once, `range` of them.
fn two_events(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    support::sse_events("sse_question_two_pending_expiry.http")[range].to_vec()
}

/// Ends the stream, which reads the snapshot again, and waits until it
/// has been read `reads` times and the page has settled on it.
fn reconnect(harness: &Harness, id: &str, reads: usize, cx: &mut TestAppContext) {
    let path = snapshot_path(id);
    push(
        harness,
        id,
        &["data: [DONE]\n\n".to_owned()],
        cx,
        |harness, _| harness.server.requests_to(&path).len() == reads,
    );
    idle(cx, 20);
}

/// The interrupts sent to the session `id`.
fn interrupts(harness: &Harness, id: &str) -> usize {
    harness
        .server
        .requests_to(&format!("/v1/sessions/{id}/events"))
        .len()
}

fn bodies(harness: &Harness, id: &str, elicitation: &str) -> Vec<Value> {
    harness
        .server
        .requests_to(&resolve_path(id, elicitation))
        .into_iter()
        .map(|request| {
            assert_eq!(request.method, "POST");
            serde_json::from_str(&request.body).expect("a JSON body")
        })
        .collect()
}

/// Answers the captured prompt: "Resyncing…" for the banner, then "FAQ"
/// and an own answer for the docs, ending on step 2.
fn answer_both(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, &q("option-1"), cx);
    click(harness, &q("next"), cx);
    click(harness, &q("option-2"), cx);
    click(harness, &q("own"), cx);
    type_text(harness, "Troubleshooting", cx);
}

fn submitted_body() -> Value {
    json!({
        "action": "accept",
        "content": {
            BANNER: "Resyncing…",
            DOCS: ["FAQ", "Troubleshooting"],
        }
    })
}

#[gpui_kit::test]
fn a_question_pending_at_open_shows_its_first_step_and_asks_for_a_response(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    open(&harness, ASKED, cx);
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Claude has questions")
    );
    assert!(
        !shown(&harness, &q("policy"), cx),
        "no `· policy` on a pending question"
    );
    assert!(
        !shown(&harness, &q("message"), cx),
        "the gating message stays hidden"
    );
    assert_eq!(
        label(&harness, &q("progress"), cx).as_deref(),
        Some("Question 1 of 2:")
    );
    assert_eq!(label(&harness, &q("header"), cx).as_deref(), Some("Banner"));
    assert_eq!(label(&harness, &q("question"), cx).as_deref(), Some(BANNER));
    assert_eq!(
        label(&harness, &q("option-0"), cx).as_deref(),
        Some("Reconnecting…")
    );
    assert!(
        checked(&harness, &q("option-0"), cx),
        "option 1 starts chosen"
    );
    assert!(!checked(&harness, &q("option-1"), cx));
    assert_eq!(
        label(&harness, &q("option-1-description"), cx).as_deref(),
        Some("Says that data is being refetched")
    );
    assert!(shown(&harness, &q("option-2-key"), cx));
    assert!(!checked(&harness, &q("own"), cx));
    assert!(reads(&harness, "Type something", cx));
    assert!(disabled(&harness, &q("prev"), cx));
    assert!(shown(&harness, &q("next"), cx));
    assert!(!shown(&harness, &q("submit"), cx));
    assert_eq!(label(&harness, &q("cancel"), cx).as_deref(), Some("Cancel"));
    assert!(waits(&harness, cx), "the session waits for the viewer");
    assert!(!shown(&harness, "transcript-working", cx));
}

#[gpui_kit::test]
fn choices_and_own_text_over_both_steps_are_kept_and_sent_once_keyed_by_question(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_question_accept.http"]);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    assert_eq!(
        label(&harness, &q("progress"), cx).as_deref(),
        Some("Question 2 of 2:")
    );
    assert_eq!(label(&harness, &q("header"), cx).as_deref(), Some("Docs"));
    assert!(checked(&harness, &q("option-2"), cx));
    assert!(checked(&harness, &q("own"), cx));
    assert!(
        !checked(&harness, &q("option-0"), cx),
        "multi-select starts empty"
    );
    assert!(!shown(&harness, &q("next"), cx));
    assert!(!disabled(&harness, &q("submit"), cx));
    assert!(!disabled(&harness, &q("prev"), cx));

    click(&harness, &q("prev"), cx);
    assert_eq!(
        label(&harness, &q("progress"), cx).as_deref(),
        Some("Question 1 of 2:")
    );
    assert!(
        checked(&harness, &q("option-1"), cx),
        "the banner answer stays"
    );
    assert!(!checked(&harness, &q("option-0"), cx));
    click(&harness, &q("next"), cx);
    assert!(
        checked(&harness, &q("option-2"), cx),
        "the docs answers stay"
    );
    assert!(checked(&harness, &q("own"), cx));
    assert!(reads(&harness, "Troubleshooting", cx));

    press(&harness, &q("submit"), cx);
    assert!(
        !shown(&harness, &q("submit"), cx),
        "Submit is gone at once, so it cannot be sent twice"
    );
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    idle(cx, 20);
    assert_eq!(
        bodies(&harness, ASKED, ASKED_ELICITATION),
        [submitted_body()]
    );
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted")
    );
    assert_eq!(
        label(&harness, &q("policy"), cx).as_deref(),
        Some("Claude Code")
    );
    assert_eq!(
        label(&harness, &q("answer-0"), cx),
        Some(format!("{BANNER} Resyncing…"))
    );
    assert_eq!(
        label(&harness, &q("answer-1"), cx),
        Some(format!("{DOCS} FAQ, Troubleshooting"))
    );
}

#[gpui_kit::test]
fn submit_waits_for_every_answer_and_names_the_first_one_missing(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, ASKED, cx);
    click(&harness, &q("next"), cx);
    assert!(
        disabled(&harness, &q("submit"), cx),
        "no docs section is chosen"
    );
    assert_eq!(
        description(&harness, &q("submit"), cx).as_deref(),
        Some("Answer question 2 (Docs) to submit")
    );
    click(&harness, &q("option-0"), cx);
    assert!(!disabled(&harness, &q("submit"), cx));
    assert_eq!(description(&harness, &q("submit"), cx), None);
    click(&harness, &q("option-0"), cx);
    assert!(disabled(&harness, &q("submit"), cx), "unchecked again");
    click(&harness, &q("option-0"), cx);

    click(&harness, &q("prev"), cx);
    click(&harness, &q("own"), cx);
    assert!(checked(&harness, &q("own"), cx));
    assert!(
        !checked(&harness, &q("option-0"), cx),
        "the own answer takes the option's place"
    );
    click(&harness, &q("next"), cx);
    assert!(
        disabled(&harness, &q("submit"), cx),
        "the own answer is empty"
    );
    assert_eq!(
        description(&harness, &q("submit"), cx).as_deref(),
        Some("Answer question 1 (Banner) to submit")
    );
    click(&harness, &q("submit"), cx);
    idle(cx, 10);
    assert!(
        bodies(&harness, ASKED, ASKED_ELICITATION).is_empty(),
        "a disabled Submit sends nothing"
    );
    click(&harness, &q("prev"), cx);
    type_text(&harness, "  ", cx);
    click(&harness, &q("next"), cx);
    assert!(
        disabled(&harness, &q("submit"), cx),
        "blank text is no answer"
    );
    click(&harness, &q("prev"), cx);
    click(&harness, &q("option-2"), cx);
    assert!(
        !checked(&harness, &q("own"), cx),
        "an option takes the own answer's place"
    );
    click(&harness, &q("next"), cx);
    assert!(!disabled(&harness, &q("submit"), cx));
}

#[gpui_kit::test]
fn an_id_keyed_prompt_sends_its_answers_by_id_as_text_or_labels(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(PI, PI_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_question_accept.http"]);
    open(&harness, PI, cx);
    let p = |name: &str| part(PI_ELICITATION, name);
    assert_eq!(
        label(&harness, &p("title"), cx).as_deref(),
        Some("Pi needs your input")
    );
    assert_eq!(
        label(&harness, &p("progress"), cx).as_deref(),
        Some("Question 1 of 3:")
    );
    assert!(
        !shown(&harness, &p("own"), cx),
        "no own answer here (isOther: false)"
    );
    assert!(!shown(&harness, &p("header"), cx));
    click(&harness, &p("option-1-text"), cx);
    assert!(checked(&harness, &p("option-1"), cx));
    click(&harness, &p("next"), cx);
    assert_eq!(label(&harness, &p("header"), cx).as_deref(), Some("Editor"));
    assert!(!shown(&harness, &p("option-0"), cx), "only a typed answer");
    assert!(
        checked(&harness, &p("own"), cx),
        "the typed answer starts chosen"
    );
    assert!(reads(&harness, "Omnigent 0.24.1", cx));
    click(&harness, &p("next"), cx);
    assert!(disabled(&harness, &p("submit"), cx));
    assert_eq!(
        description(&harness, &p("submit"), cx).as_deref(),
        Some("Answer question 3 (Checks) to submit")
    );
    click(&harness, &p("option-0"), cx);
    click(&harness, &p("option-2"), cx);
    click(&harness, &p("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(
        bodies(&harness, PI, PI_ELICITATION),
        [json!({
            "action": "accept",
            "content": {"0": "release/0.24", "1": "Omnigent 0.24.1", "2": ["Lint", "E2E"]}
        })]
    );
    assert_eq!(
        label(&harness, &p("title"), cx).as_deref(),
        Some("Submitted")
    );
    assert_eq!(label(&harness, &p("policy"), cx).as_deref(), Some("Pi"));
    assert_eq!(
        label(&harness, &p("answer-2"), cx).as_deref(),
        Some("Which checks should run first? Lint, E2E")
    );
}

#[gpui_kit::test]
fn submit_shows_at_once_ends_the_wait_and_sends_once_while_in_flight(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_question_accept.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    assert!(waits(&harness, cx));
    press(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert!(gate.waiting(), "the server has not answered yet");
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted")
    );
    for control in ["submit", "prev", "cancel", "option-0", "own"] {
        assert!(!shown(&harness, &q(control), cx), "{control} is gone");
    }
    assert!(
        !waits(&harness, cx),
        "nothing waits for the viewer any more"
    );
    idle(cx, 10);
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    idle(cx, 10);
    assert_eq!(bodies(&harness, ASKED, ASKED_ELICITATION).len(), 1);
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted")
    );
}

#[gpui_kit::test]
fn a_duplicate_answer_and_the_two_accept_events_keep_the_submitted_card(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_question_accept_repeat.http"]);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    click(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    push(
        &harness,
        ASKED,
        &[accepted(), accepted(), requested()],
        cx,
        |_, _| true,
    );
    idle(cx, 20);
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted")
    );
    assert_eq!(
        label(&harness, &q("answer-1"), cx),
        Some(format!("{DOCS} FAQ, Troubleshooting"))
    );
    assert!(!shown(&harness, &q("submit"), cx));
    assert!(!waits(&harness, cx));
    assert_eq!(bodies(&harness, ASKED, ASKED_ELICITATION).len(), 1);
}

#[gpui_kit::test]
fn a_failed_submit_brings_back_the_form_at_its_step_with_the_answers_and_a_retry_succeeds(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness.server.set_route(
        &path,
        &[
            "synthetic_502_bad_gateway.http",
            "elicitation_resolve_question_accept.http",
        ],
    );
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    click(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, cx| shown(harness, &q("submit"), cx));
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Claude has questions")
    );
    assert_eq!(
        label(&harness, &q("progress"), cx).as_deref(),
        Some("Question 2 of 2:")
    );
    assert!(checked(&harness, &q("option-2"), cx));
    assert!(checked(&harness, &q("own"), cx));
    assert!(reads(&harness, "Troubleshooting", cx));
    assert!(!disabled(&harness, &q("submit"), cx));
    assert!(waits(&harness, cx), "the wait comes back with the form");
    click(&harness, &q("prev"), cx);
    assert!(checked(&harness, &q("option-1"), cx));
    click(&harness, &q("next"), cx);
    click(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 2
    });
    idle(cx, 20);
    assert_eq!(
        bodies(&harness, ASKED, ASKED_ELICITATION),
        [submitted_body(), submitted_body()]
    );
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted")
    );
    assert!(!waits(&harness, cx));
}

#[gpui_kit::test]
fn an_answer_from_another_client_while_the_submit_fails_is_final(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["synthetic_502_bad_gateway.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    press(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    push(&harness, ASKED, &[accepted()], cx, |_, _| true);
    idle(cx, 10);
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    idle(cx, 20);
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Approved"),
        "the server's accept stands; the answers it took are not known here"
    );
    assert!(
        !shown(&harness, &q("submit"), cx),
        "the form does not come back"
    );
    assert!(!shown(&harness, &q("answers"), cx));
    assert!(!waits(&harness, cx));
}

#[gpui_kit::test]
fn an_unanswered_prompt_expires_and_its_controls_never_return(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, ASKED, cx);
    click(&harness, &q("option-2"), cx);
    push(
        &harness,
        ASKED,
        &[resolved(
            ASKED_ELICITATION,
            Value::Null,
            json!("unanswered"),
        )],
        cx,
        |harness, cx| label(harness, &q("title"), cx).as_deref() == Some("Prompt expired"),
    );
    assert_eq!(
        label(&harness, &q("hint"), cx).as_deref(),
        Some("Nobody answered before the agent stopped waiting. Send a message to continue.")
    );
    assert_eq!(
        label(&harness, &q("policy"), cx).as_deref(),
        Some("Claude Code")
    );
    assert!(!waits(&harness, cx));
    push(
        &harness,
        ASKED,
        &[
            requested(),
            resolved(ASKED_ELICITATION, json!("accept"), Value::Null),
        ],
        cx,
        |_, _| true,
    );
    idle(cx, 20);
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Prompt expired")
    );
    for control in ["next", "submit", "cancel", "option-0", "own", "progress"] {
        assert!(!shown(&harness, &q(control), cx), "{control} is gone");
    }
    assert!(!waits(&harness, cx));
    assert!(
        bodies(&harness, ASKED, ASKED_ELICITATION).is_empty(),
        "nothing was sent"
    );
}

#[gpui_kit::test]
fn a_prompt_settled_elsewhere_without_a_verdict_reads_resolved_elsewhere(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, ASKED, cx);
    push(
        &harness,
        ASKED,
        &[resolved(ASKED_ELICITATION, Value::Null, Value::Null)],
        cx,
        |harness, cx| label(harness, &q("title"), cx).as_deref() == Some("Resolved elsewhere"),
    );
    assert!(!shown(&harness, &q("next"), cx));
    assert!(!waits(&harness, cx));
}

#[gpui_kit::test]
fn cancel_declines_the_prompt(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_decline.http"]);
    open(&harness, ASKED, cx);
    click(&harness, &q("cancel"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(
        bodies(&harness, ASKED, ASKED_ELICITATION),
        [json!({"action": "decline"})]
    );
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Rejected")
    );
    assert!(!shown(&harness, &q("next"), cx));
    assert!(!waits(&harness, cx));
}

#[gpui_kit::test]
fn the_question_card_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, cx);
    open(&harness, ASKED, cx);
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("لدى Claude أسئلة")
    );
    assert_eq!(
        label(&harness, &q("progress"), cx).as_deref(),
        Some("السؤال 1 من 2:")
    );
    assert_eq!(label(&harness, &q("next"), cx).as_deref(), Some("التالي"));
    assert!(reads(&harness, "اكتب شيئًا", cx));
}

#[gpui_kit::test]
fn two_questions_keep_the_wait_until_both_are_settled_and_a_reread_keeps_them_settled(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    harness.server.set_session(
        TWO,
        &[
            "session_snapshot_two_questions_pending.http",
            "session_snapshot_after_question_expiry.http",
        ],
    );
    open(&harness, TWO, cx);
    let first = |name: &str| part(TWO_FIRST, name);
    let second = |name: &str| part(TWO_SECOND, name);
    assert!(shown(&harness, &first("next"), cx));
    assert!(shown(&harness, &second("option-0"), cx));
    assert!(waits(&harness, cx));
    push(&harness, TWO, &two_events(13..=14), cx, |harness, cx| {
        label(harness, &first("title"), cx).as_deref() == Some("Approved")
    });
    assert!(!shown(&harness, &first("next"), cx));
    assert!(waits(&harness, cx), "the second question still waits");
    assert!(!shown(&harness, "transcript-working", cx));
    push(&harness, TWO, &two_events(17..=17), cx, |harness, cx| {
        !waits(harness, cx)
    });
    assert_eq!(
        label(&harness, &second("title"), cx).as_deref(),
        Some("Prompt expired")
    );
    assert!(shown(&harness, "transcript-working", cx));
    reconnect(&harness, TWO, 2, cx);
    assert!(!waits(&harness, cx));
    for control in [first("next"), second("next"), second("option-0")] {
        assert!(!shown(&harness, &control, cx), "{control} stays gone");
    }
}

/// The form a reread snapshot must leave as it was: step 2 of the
/// captured prompt, answered by `answer_both`, still waiting.
fn assert_kept(harness: &Harness, cx: &mut TestAppContext) {
    assert_eq!(
        label(harness, &q("progress"), cx).as_deref(),
        Some("Question 2 of 2:")
    );
    assert!(checked(harness, &q("option-2"), cx));
    assert!(checked(harness, &q("own"), cx));
    assert!(reads(harness, "Troubleshooting", cx));
    assert!(waits(harness, cx));
    click(harness, &q("prev"), cx);
    assert!(checked(harness, &q("option-1"), cx));
    click(harness, &q("next"), cx);
}

/// Opens the captured prompt with its snapshot to be read twice and its
/// answer refused by the server once `gate` lets it through.
fn enter_twice_read(cx: &mut TestAppContext) -> (Harness, String) {
    let harness = enter(cx);
    let snapshot = "session_snapshot_question_pending.http";
    harness.server.set_session(ASKED, &[snapshot, snapshot]);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["synthetic_502_bad_gateway.http"]);
    (harness, path)
}

#[gpui_kit::test]
fn a_reread_snapshot_keeps_the_draft_of_a_question(cx: &mut TestAppContext) {
    let (harness, _) = enter_twice_read(cx);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    reconnect(&harness, ASKED, 2, cx);
    assert_kept(&harness, cx);
}

#[gpui_kit::test]
fn a_reread_snapshot_keeps_the_answer_in_flight_which_then_rolls_back(cx: &mut TestAppContext) {
    let (harness, path) = enter_twice_read(cx);
    let gate = harness.server.hold(&path);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    press(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    reconnect(&harness, ASKED, 2, cx);
    assert!(gate.waiting());
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted"),
        "the answer on its way stays sent over the reread"
    );
    assert_eq!(
        label(&harness, &q("answer-1"), cx),
        Some(format!("{DOCS} FAQ, Troubleshooting"))
    );
    assert!(!waits(&harness, cx));
    gate.release();
    settle(&harness, cx, |harness, cx| shown(harness, &q("submit"), cx));
    assert_kept(&harness, cx);
}

#[gpui_kit::test]
fn a_reread_snapshot_keeps_a_rolled_back_form(cx: &mut TestAppContext) {
    let (harness, path) = enter_twice_read(cx);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    click(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, cx| shown(harness, &q("submit"), cx));
    reconnect(&harness, ASKED, 2, cx);
    assert_kept(&harness, cx);
    assert_eq!(harness.server.requests_to(&path).len(), 1);
}

#[gpui_kit::test]
fn a_secret_answer_is_masked_once_submitted_and_not_brought_back_after_a_failed_submit(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    harness
        .server
        .set_session(PI, &["synthetic_question_secret_pending.http"]);
    let path = resolve_path(PI, SECRET_ELICITATION);
    harness.server.set_route(
        &path,
        &[
            "synthetic_502_bad_gateway.http",
            "elicitation_resolve_question_accept.http",
        ],
    );
    open(&harness, PI, cx);
    let p = |name: &str| part(SECRET_ELICITATION, name);
    click(&harness, &p("option-1-text"), cx);
    click(&harness, &p("next"), cx);
    assert_eq!(label(&harness, &p("header"), cx).as_deref(), Some("Secret"));
    click(&harness, &p("own-answer"), cx);
    type_text(&harness, "hunter2", cx);
    assert!(!disabled(&harness, &p("submit"), cx));
    click(&harness, &p("submit"), cx);
    settle(&harness, cx, |harness, cx| shown(harness, &p("submit"), cx));
    assert_eq!(
        label(&harness, &p("progress"), cx).as_deref(),
        Some("Question 2 of 2:")
    );
    assert!(
        !reads(&harness, "hunter2", cx),
        "the secret answer starts over"
    );
    assert!(reads(&harness, "Type something", cx), "its box is empty");
    click(&harness, &p("prev"), cx);
    assert!(checked(&harness, &p("option-1"), cx), "other answers stay");
    click(&harness, &p("next"), cx);
    click(&harness, &p("own-answer"), cx);
    type_text(&harness, "hunter2", cx);
    assert!(reads(&harness, "hunter2", cx), "typed again");
    click(&harness, &p("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 2
    });
    idle(cx, 20);
    assert_eq!(
        bodies(&harness, PI, SECRET_ELICITATION)[1],
        json!({"action": "accept", "content": {"0": "release/0.24", "1": "hunter2"}})
    );
    assert_eq!(
        label(&harness, &p("title"), cx).as_deref(),
        Some("Submitted")
    );
    assert_eq!(
        label(&harness, &p("answer-1"), cx).as_deref(),
        Some("Signing key passphrase ••••••")
    );
    assert!(!reads(&harness, "hunter2", cx), "never shown");
}

#[gpui_kit::test]
fn the_two_accepts_before_the_submit_returns_keep_the_submitted_answers(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_question_accept.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, ASKED, cx);
    answer_both(&harness, cx);
    press(&harness, &q("submit"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    push(&harness, ASKED, &[accepted(), accepted()], cx, |_, _| true);
    idle(cx, 10);
    assert!(gate.waiting(), "the server has not answered the POST yet");
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted")
    );
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    idle(cx, 20);
    assert_eq!(
        label(&harness, &q("title"), cx).as_deref(),
        Some("Submitted")
    );
    assert_eq!(
        label(&harness, &q("answer-1"), cx),
        Some(format!("{DOCS} FAQ, Troubleshooting"))
    );
    assert!(!shown(&harness, &q("submit"), cx));
    assert!(!waits(&harness, cx));
    assert_eq!(
        bodies(&harness, ASKED, ASKED_ELICITATION),
        [submitted_body()]
    );
}

#[gpui_kit::test]
fn digits_pick_a_row_and_enter_goes_on_then_submits_from_the_card(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_question_accept.http"]);
    open(&harness, ASKED, cx);
    click(&harness, &q("option-0"), cx);
    key(&harness, "2", cx);
    assert!(checked(&harness, &q("option-1"), cx));
    assert!(!checked(&harness, &q("option-0"), cx));
    key(&harness, "3", cx);
    key(&harness, "9", cx);
    assert!(checked(&harness, &q("option-2"), cx), "no row 9");
    key(&harness, "enter", cx);
    assert_eq!(
        label(&harness, &q("progress"), cx).as_deref(),
        Some("Question 2 of 2:")
    );
    key(&harness, "enter", cx);
    assert!(
        bodies(&harness, ASKED, ASKED_ELICITATION).is_empty(),
        "Enter submits nothing while a question has no answer"
    );
    click(&harness, &q("option-1"), cx);
    key(&harness, "1", cx);
    key(&harness, "enter", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(
        bodies(&harness, ASKED, ASKED_ELICITATION),
        [json!({
            "action": "accept",
            "content": {BANNER: "Connection lost, retrying…", DOCS: ["Reconnect rules", "Overview"]}
        })]
    );
}

#[gpui_kit::test]
fn the_digit_after_the_options_picks_the_own_answer_where_digits_are_text(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, ASKED, cx);
    click(&harness, &q("option-0"), cx);
    key(&harness, "4", cx);
    assert!(
        checked(&harness, &q("own"), cx),
        "the row after the options"
    );
    key(&harness, "1", cx);
    assert!(checked(&harness, &q("own"), cx));
    assert!(!checked(&harness, &q("option-0"), cx));
    assert!(reads(&harness, "1", cx));
}

#[gpui_kit::test]
fn esc_on_the_card_cancels_without_interrupting_and_a_composer_draft_keeps_it(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_decline.http"]);
    open(&harness, ASKED, cx);
    click(&harness, "composer-input", cx);
    type_text(&harness, "Keep going", cx);
    key(&harness, "escape", cx);
    idle(cx, 10);
    assert!(
        bodies(&harness, ASKED, ASKED_ELICITATION).is_empty(),
        "a draft keeps Esc for the composer"
    );
    let interrupted = interrupts(&harness, ASKED);
    click(&harness, &q("option-1"), cx);
    key(&harness, "escape", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(
        bodies(&harness, ASKED, ASKED_ELICITATION),
        [json!({"action": "decline"})]
    );
    assert_eq!(
        interrupts(&harness, ASKED),
        interrupted,
        "Esc on the card does not interrupt the turn"
    );
}

#[gpui_kit::test]
fn esc_from_the_empty_composer_cancels_the_question(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(ASKED, ASKED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_decline.http"]);
    open(&harness, ASKED, cx);
    click(&harness, "composer-input", cx);
    key(&harness, "escape", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(
        bodies(&harness, ASKED, ASKED_ELICITATION),
        [json!({"action": "decline"})]
    );
    assert_eq!(interrupts(&harness, ASKED), 0, "the turn goes on");
}
