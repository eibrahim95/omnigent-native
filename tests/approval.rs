mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, Role, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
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
const WINDOW: (f32, f32) = (1440., 900.);

/// The sessions of the spec #18 v0.24.0 stack (`approval_probe`: policy
/// ASK on OS tools): one waiting on its approval, the one that was then
/// rejected, and one opened before its turn.
const WAITING: &str = "ed4e0a30d77742debad100993244d8d1";
const WAITING_ELICITATION: &str = "elicit_a00558d581fe94889f364a28bb5045ad";
const REJECTED: &str = "d0e0f9308e0145d780c35dc134f84103";
const REJECTED_ELICITATION: &str = "elicit_42d54d9964a996fdabfbaff1cf4a3b44";
const FRESH: &str = "47f47cda21d04642a23740aa78bd1fc5";

const MESSAGE: &str =
    "require_os_approval: Agent wants to call sys_os_shell('printf approval-resumed'). Approve?";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

/// The slim snapshot a transcript opens with.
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
    enter_sized(language, WINDOW, cx)
}

fn enter_sized(language: Language, window: (f32, f32), cx: &mut TestAppContext) -> Harness {
    let sessions: Vec<(String, String)> = [
        (WAITING, "session_snapshot_approval_pending.http"),
        (REJECTED, "session_snapshot_approval_pending_reject.http"),
        (FRESH, "session_snapshot_approval_empty.http"),
    ]
    .iter()
    .flat_map(|(id, fixture)| support::session_routes(id, fixture))
    .collect();
    let mut routes = vec![
        (PROJECTS, "sessions_projects_empty.http"),
        (MINE, "sessions_mine_approval.http"),
        (MINE_PINNED, "sessions_mine_pinned_single_user_empty.http"),
        (
            SHARED_PINNED,
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ];
    routes.extend(sessions.iter().map(|(p, f)| (p.as_str(), f.as_str())));
    let server = FixtureServer::start(&routes);
    for id in [WAITING, REJECTED, FRESH] {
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

fn shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    label_or_shown(harness, id, cx).is_some()
}

fn label_or_shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<()> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .filter(|found| found.visible())
            .map(|_| ())
    })
    .unwrap()
}

fn bounds(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Bounds<gpui_kit::Pixels> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).bounds()
    })
    .unwrap()
}

/// The transcript's rows and cards, top to bottom, by their labels.
fn rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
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
    panic!("the transcript did not settle: {:?}", rows(harness, cx));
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

/// The events of the captured approve turn, `range` of them in order.
fn approve_turn(range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    support::sse_events("sse_approval_accept.http")[range].to_vec()
}

fn card(elicitation: &str) -> String {
    format!("approval-{elicitation}")
}

fn part(elicitation: &str, name: &str) -> String {
    format!("approval-{elicitation}-{name}")
}

fn sent_actions(harness: &Harness, id: &str, elicitation: &str) -> Vec<(String, String)> {
    harness
        .server
        .requests_to(&resolve_path(id, elicitation))
        .into_iter()
        .map(|request| (request.method, request.body))
        .collect()
}

#[gpui_kit::test]
fn a_pending_approval_in_the_snapshot_shows_the_call_and_both_choices(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    let id = WAITING_ELICITATION;
    assert_eq!(
        rows(&harness, cx),
        [
            "Run the approval-gated command [turn-cfff0c0c]",
            "Approval required"
        ]
    );
    assert_eq!(
        label(&harness, &part(id, "title"), cx).as_deref(),
        Some("Approval required")
    );
    assert_eq!(
        label(&harness, &part(id, "policy"), cx).as_deref(),
        Some("require_os_approval")
    );
    assert_eq!(
        label(&harness, &part(id, "phase"), cx).as_deref(),
        Some("(tool_call)")
    );
    assert_eq!(
        label(&harness, &part(id, "separator"), cx).as_deref(),
        Some("·")
    );
    let separator = bounds(&harness, &part(id, "separator"), cx);
    let policy = bounds(&harness, &part(id, "policy"), cx);
    assert!(
        bounds(&harness, &part(id, "title"), cx).right() <= separator.left()
            && separator.right() <= policy.left()
            && policy.left() - separator.right() < px(6.),
        "one space between the dot and the policy, as in `· policy`"
    );
    assert_eq!(
        label(&harness, &part(id, "message"), cx).as_deref(),
        Some(MESSAGE)
    );
    assert_eq!(
        label(&harness, &part(id, "preview"), cx).as_deref(),
        Some("{\n  \"command\": \"printf approval-resumed\"\n}")
    );
    assert_eq!(
        label(&harness, &part(id, "approve"), cx).as_deref(),
        Some("Approve")
    );
    assert_eq!(
        label(&harness, &part(id, "reject"), cx).as_deref(),
        Some("Reject")
    );
    assert!(
        !shown(&harness, "transcript-working", cx),
        "a pending approval stands in for the running indicator"
    );
}

#[gpui_kit::test]
fn a_pending_approval_from_the_stream_shows_below_the_call_it_gates(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, FRESH, cx);
    let id = WAITING_ELICITATION;
    push(&harness, FRESH, &approve_turn(3..=10), cx, |harness, cx| {
        rows(harness, cx).last().map(String::as_str) == Some("printf approval-resumed")
    });
    assert!(shown(&harness, "transcript-working", cx));
    push(
        &harness,
        FRESH,
        &approve_turn(11..=11),
        cx,
        |harness, cx| shown(harness, &card(WAITING_ELICITATION), cx),
    );
    assert_eq!(
        rows(&harness, cx),
        [
            "Run the approval-gated command [turn-cfff0c0c]",
            "printf approval-resumed",
            "Approval required"
        ]
    );
    assert_eq!(
        label(&harness, &part(id, "message"), cx).as_deref(),
        Some(MESSAGE)
    );
    assert!(shown(&harness, &part(id, "approve"), cx));
    assert!(shown(&harness, &part(id, "reject"), cx));
    assert!(!shown(&harness, "transcript-working", cx));
}

#[gpui_kit::test]
fn approve_sends_accept_and_shows_approved_before_the_server_answers(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, WAITING, cx);
    let id = WAITING_ELICITATION;
    click(&harness, &part(id, "approve"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(
        sent_actions(&harness, WAITING, id),
        [("POST".to_owned(), r#"{"action":"accept"}"#.to_owned())]
    );
    assert!(gate.waiting(), "the server has not answered yet");
    assert_eq!(
        label(&harness, &part(id, "title"), cx).as_deref(),
        Some("Approved")
    );
    assert!(!shown(&harness, &part(id, "approve"), cx));
    assert!(!shown(&harness, &part(id, "reject"), cx));
    assert!(!shown(&harness, &part(id, "preview"), cx));
    assert_eq!(
        label(&harness, &part(id, "policy"), cx).as_deref(),
        Some("require_os_approval")
    );
    assert!(!shown(&harness, &part(id, "phase"), cx));
    assert_eq!(
        label(&harness, &part(id, "message"), cx).as_deref(),
        Some(MESSAGE)
    );
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    settle(&harness, cx, |harness, cx| {
        label(harness, &part(WAITING_ELICITATION, "title"), cx).as_deref() == Some("Approved")
    });
    assert!(!shown(&harness, &part(id, "approve"), cx));
    assert_eq!(sent_actions(&harness, WAITING, id).len(), 1);
}

#[gpui_kit::test]
fn reject_sends_decline_and_shows_rejected_before_the_server_answers(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(REJECTED, REJECTED_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_decline.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, REJECTED, cx);
    let id = REJECTED_ELICITATION;
    click(&harness, &part(id, "reject"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(
        sent_actions(&harness, REJECTED, id),
        [("POST".to_owned(), r#"{"action":"decline"}"#.to_owned())]
    );
    assert!(gate.waiting());
    assert_eq!(
        label(&harness, &part(id, "title"), cx).as_deref(),
        Some("Rejected")
    );
    assert!(!shown(&harness, &part(id, "approve"), cx));
    assert!(!shown(&harness, &part(id, "reject"), cx));
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    assert_eq!(
        label(&harness, &part(id, "title"), cx).as_deref(),
        Some("Rejected")
    );
}

#[gpui_kit::test]
fn the_servers_answer_for_an_already_resolved_approval_is_success(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept_repeat.http"]);
    open(&harness, WAITING, cx);
    let id = WAITING_ELICITATION;
    click(&harness, &part(id, "approve"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    for _ in 0..20 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        label(&harness, &part(id, "title"), cx).as_deref(),
        Some("Approved")
    );
    assert!(!shown(&harness, &part(id, "approve"), cx));
    assert_eq!(sent_actions(&harness, WAITING, id).len(), 1);
}

#[gpui_kit::test]
fn a_failed_verdict_brings_back_the_pending_card_and_a_retry_succeeds(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness.server.set_route(
        &path,
        &[
            "synthetic_502_bad_gateway.http",
            "elicitation_resolve_accept.http",
        ],
    );
    open(&harness, WAITING, cx);
    let id = WAITING_ELICITATION;
    click(&harness, &part(id, "approve"), cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, &part(WAITING_ELICITATION, "approve"), cx)
    });
    assert_eq!(
        label(&harness, &part(id, "title"), cx).as_deref(),
        Some("Approval required")
    );
    assert!(shown(&harness, &part(id, "reject"), cx));
    assert!(shown(&harness, &part(id, "preview"), cx));
    assert!(!shown(&harness, "transcript-working", cx));
    click(&harness, &part(id, "approve"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 2
    });
    for _ in 0..20 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        label(&harness, &part(id, "title"), cx).as_deref(),
        Some("Approved")
    );
    assert!(!shown(&harness, &part(id, "approve"), cx));
    assert_eq!(
        sent_actions(&harness, WAITING, id),
        [
            ("POST".to_owned(), r#"{"action":"accept"}"#.to_owned()),
            ("POST".to_owned(), r#"{"action":"accept"}"#.to_owned())
        ]
    );
}

#[gpui_kit::test]
fn a_verdict_is_sent_once_however_often_the_card_is_clicked(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, WAITING, cx);
    let approve = part(WAITING_ELICITATION, "approve");
    let at = bounds(&harness, &approve, cx).center();
    click(&harness, &approve, cx);
    cx.update_window(harness.window, move |_, window, cx| {
        use gpui_kit::test::TestEventExt as _;
        window.render_frame(cx);
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    })
    .unwrap();
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    assert_eq!(harness.server.requests_to(&path).len(), 1);
}

#[gpui_kit::test]
fn the_same_approval_from_the_snapshot_and_the_stream_shows_once(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    push(&harness, WAITING, &approve_turn(11..=11), cx, |_, _| true);
    for _ in 0..10 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let cards = rows(&harness, cx)
        .into_iter()
        .filter(|row| row == "Approval required")
        .count();
    assert_eq!(cards, 1);
}

/// The captured request, as a sub-agent's prompt mirrored into this
/// session (`params.target_session_id` names the child), or as a question
/// form (`requestedSchema` with fields): neither is this ticket's card.
fn reshaped_request(change: impl Fn(&mut serde_json::Value)) -> String {
    let event = &approve_turn(11..=11)[0];
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("a data line");
    let mut json: serde_json::Value = serde_json::from_str(data).expect("json");
    change(&mut json);
    format!("event: response.elicitation_request\ndata: {json}\n\n")
}

#[gpui_kit::test]
fn a_mirrored_request_names_its_sub_agent_and_a_question_without_a_form_shows_no_card(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    open(&harness, FRESH, cx);
    let mirrored = reshaped_request(|json| {
        json["params"]["target_session_id"] = "0123456789abcdef0123456789abcdef".into();
    });
    let question = reshaped_request(|json| {
        json["elicitation_id"] = "elicit_00000000000000000000000000000001".into();
        json["params"]["requestedSchema"] = serde_json::json!({
            "type": "object",
            "properties": {"answer": {"type": "string"}}
        });
    });
    let mine = reshaped_request(|json| {
        json["elicitation_id"] = "elicit_00000000000000000000000000000002".into();
        json["params"]["target_session_id"] = FRESH.into();
    });
    push(
        &harness,
        FRESH,
        &[mirrored, question, mine],
        cx,
        |harness, cx| {
            shown(
                harness,
                "approval-elicit_00000000000000000000000000000002",
                cx,
            )
        },
    );
    assert!(shown(&harness, &card(WAITING_ELICITATION), cx));
    assert_eq!(
        label(&harness, &part(WAITING_ELICITATION, "requester"), cx).as_deref(),
        Some("Requested by a sub-agent")
    );
    assert!(!shown(
        &harness,
        &part("elicit_00000000000000000000000000000002", "requester"),
        cx
    ));
    assert!(!shown(
        &harness,
        "approval-elicit_00000000000000000000000000000001",
        cx
    ));
}

#[gpui_kit::test]
fn the_card_reads_in_arabic_and_starts_at_the_right_edge(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, cx);
    open(&harness, WAITING, cx);
    let id = WAITING_ELICITATION;
    let title = label(&harness, &part(id, "title"), cx).expect("a title");
    assert_ne!(title, "Approval required");
    assert_ne!(
        label(&harness, &part(id, "approve"), cx).as_deref(),
        Some("Approve")
    );
    assert_eq!(
        label(&harness, &part(id, "message"), cx).as_deref(),
        Some(MESSAGE),
        "the server's text shows as sent"
    );
    let card = bounds(&harness, &card(id), cx);
    let approve = bounds(&harness, &part(id, "approve"), cx);
    let reject = bounds(&harness, &part(id, "reject"), cx);
    assert!(
        approve.right() > reject.right(),
        "Approve comes first, at the start edge"
    );
    assert!(card.right() - approve.right() < px(24.));
    let title = bounds(&harness, &part(id, "title"), cx);
    let separator = bounds(&harness, &part(id, "separator"), cx);
    let policy = bounds(&harness, &part(id, "policy"), cx);
    assert!(
        title.left() >= separator.right() && separator.left() >= policy.right(),
        "the dot sits between the title and the policy: {title:?} {separator:?} {policy:?}"
    );
}

#[gpui_kit::test]
fn an_answered_card_stays_in_its_turn_and_folds_into_worked_for_when_it_ends_and_opens_with_it(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    let path = resolve_path(FRESH, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept.http"]);
    open(&harness, FRESH, cx);
    push(&harness, FRESH, &approve_turn(3..=11), cx, |harness, cx| {
        shown(harness, &card(WAITING_ELICITATION), cx)
    });
    click(&harness, &part(WAITING_ELICITATION, "approve"), cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "transcript-working", cx)
    });
    assert_eq!(
        rows(&harness, cx),
        [
            "Run the approval-gated command [turn-cfff0c0c]",
            "printf approval-resumed",
            "Approved"
        ],
        "the gated call runs on above its answered card"
    );
    push(
        &harness,
        FRESH,
        &approve_turn(12..=16),
        cx,
        |harness, cx| rows(harness, cx).contains(&"Ran 1 shell command".to_owned()),
    );
    assert_eq!(
        rows(&harness, cx),
        [
            "Run the approval-gated command [turn-cfff0c0c]",
            "Ran 1 shell command",
            "Approved"
        ]
    );
    push(
        &harness,
        FRESH,
        &approve_turn(17..=25),
        cx,
        |harness, cx| {
            !shown(harness, "transcript-working", cx)
                && rows(harness, cx).last().map(String::as_str) == Some("The command ran.")
        },
    );
    assert_eq!(
        rows(&harness, cx),
        [
            "Run the approval-gated command [turn-cfff0c0c]",
            "Worked for 1s",
            "The command ran."
        ]
    );
    assert!(!shown(&harness, &card(WAITING_ELICITATION), cx));
    click(&harness, "transcript-row-fc_da193ddfa6ab-toggle", cx);
    assert!(
        shown(&harness, &card(WAITING_ELICITATION), cx),
        "the answered card shows inside the opened fold"
    );
    assert_eq!(
        rows(&harness, cx),
        [
            "Run the approval-gated command [turn-cfff0c0c]",
            "Worked for 1s",
            "Ran 1 shell command",
            "Approved",
            "The command ran."
        ]
    );
    assert_eq!(harness.server.requests_to(&path).len(), 1);
}

/// The captured `response.elicitation_resolved` event `index` of the
/// approve turn, reshaped by `change`.
fn resolution(index: usize, change: impl Fn(&mut serde_json::Value)) -> String {
    let event = &approve_turn(index..=index)[0];
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("a data line");
    let mut json: serde_json::Value = serde_json::from_str(data).expect("json");
    assert_eq!(json["type"], "response.elicitation_resolved");
    change(&mut json);
    format!("event: response.elicitation_resolved\ndata: {json}\n\n")
}

/// The captured `reason: "unanswered"` event of an interrupted turn, for
/// the pending approval of the session `WAITING`.
fn unanswered() -> String {
    let event = support::sse_events("sse_approval_interrupt_unanswered.http")
        .into_iter()
        .find(|event| event.contains("\"unanswered\""))
        .expect("the unanswered event");
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("a data line");
    let mut json: serde_json::Value = serde_json::from_str(data).expect("json");
    json["elicitation_id"] = WAITING_ELICITATION.into();
    format!("event: response.elicitation_resolved\ndata: {json}\n\n")
}

fn title(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    label(harness, &part(WAITING_ELICITATION, "title"), cx)
}

fn has_choices(harness: &Harness, cx: &mut TestAppContext) -> bool {
    shown(harness, &part(WAITING_ELICITATION, "approve"), cx)
        || shown(harness, &part(WAITING_ELICITATION, "reject"), cx)
}

fn cards(harness: &Harness, cx: &mut TestAppContext) -> usize {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("transcript-rows")
            .find_all_by_role(Role::Alert)
            .len()
    })
    .unwrap()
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

#[gpui_kit::test]
fn the_replayed_accept_null_accept_sequence_settles_one_approved_card(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    let mut seen = Vec::new();
    for index in [12, 13, 17] {
        push(
            &harness,
            WAITING,
            &approve_turn(index..=index),
            cx,
            |harness, cx| !has_choices(harness, cx),
        );
        idle(cx, 10);
        seen.push((
            title(&harness, cx),
            has_choices(&harness, cx),
            cards(&harness, cx),
        ));
    }
    let approved = (Some("Approved".to_owned()), false, 1);
    assert_eq!(seen, [approved.clone(), approved.clone(), approved]);
    assert!(
        harness
            .server
            .requests_to(&resolve_path(WAITING, WAITING_ELICITATION))
            .is_empty(),
        "another client answered: this one sends nothing"
    );
}

#[gpui_kit::test]
fn another_clients_rejection_shows_rejected(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, REJECTED, cx);
    let decline = support::sse_events("sse_approval_decline.http")[12].clone();
    push(&harness, REJECTED, &[decline], cx, |harness, cx| {
        label(harness, &part(REJECTED_ELICITATION, "title"), cx).as_deref() == Some("Rejected")
    });
    assert!(!shown(&harness, &part(REJECTED_ELICITATION, "reject"), cx));
    assert!(!shown(&harness, &part(REJECTED_ELICITATION, "preview"), cx));
    assert_eq!(
        label(&harness, &part(REJECTED_ELICITATION, "message"), cx).as_deref(),
        Some(MESSAGE)
    );
}

#[gpui_kit::test]
fn an_unanswered_approval_shows_prompt_expired(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    push(&harness, WAITING, &[unanswered()], cx, |harness, cx| {
        title(harness, cx).as_deref() == Some("Prompt expired")
    });
    assert!(!has_choices(&harness, cx));
    assert_eq!(
        label(&harness, &part(WAITING_ELICITATION, "hint"), cx).as_deref(),
        Some("Nobody answered before the agent stopped waiting. Send a message to continue.")
    );
    assert_eq!(
        label(&harness, &part(WAITING_ELICITATION, "policy"), cx).as_deref(),
        Some("require_os_approval")
    );
    assert!(!shown(&harness, &part(WAITING_ELICITATION, "phase"), cx));
}

#[gpui_kit::test]
fn a_resolution_without_a_verdict_shows_resolved_elsewhere(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    push(
        &harness,
        WAITING,
        &approve_turn(13..=13),
        cx,
        |harness, cx| title(harness, cx).as_deref() == Some("Resolved elsewhere"),
    );
    assert!(!has_choices(&harness, cx));
    assert!(!shown(&harness, &part(WAITING_ELICITATION, "hint"), cx));
    assert_eq!(
        label(&harness, &part(WAITING_ELICITATION, "detail"), cx).as_deref(),
        Some(
            "This request was answered outside this view, for example in the agent's own \
             terminal, another tab, or the approve page."
        )
    );
    push(&harness, WAITING, &approve_turn(17..=17), cx, |_, _| true);
    idle(cx, 10);
    assert_eq!(
        title(&harness, cx).as_deref(),
        Some("Resolved elsewhere"),
        "the first settlement is final"
    );
}

#[gpui_kit::test]
fn a_cancelled_approval_shows_cancelled(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    let cancel = resolution(12, |json| json["action"] = "cancel".into());
    push(&harness, WAITING, &[cancel], cx, |harness, cx| {
        title(harness, cx).as_deref() == Some("Cancelled")
    });
    assert!(!has_choices(&harness, cx));
}

#[gpui_kit::test]
fn the_servers_verdict_supersedes_the_viewers_and_a_late_failed_post_reopens_nothing(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["synthetic_502_bad_gateway.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, WAITING, cx);
    click(&harness, &part(WAITING_ELICITATION, "approve"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    assert_eq!(title(&harness, cx).as_deref(), Some("Approved"));
    let decline = resolution(12, |json| json["action"] = "decline".into());
    push(&harness, WAITING, &[decline], cx, |harness, cx| {
        title(harness, cx).as_deref() == Some("Rejected")
    });
    assert!(gate.waiting(), "the verdict is still on its way");
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    idle(cx, 20);
    assert_eq!(title(&harness, cx).as_deref(), Some("Rejected"));
    assert!(!has_choices(&harness, cx));
    assert_eq!(harness.server.requests_to(&path).len(), 1);
}

#[gpui_kit::test]
fn a_resolution_without_a_verdict_keeps_the_viewers_verdict_unless_its_post_fails(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["synthetic_502_bad_gateway.http"]);
    let gate = harness.server.hold(&path);
    open(&harness, WAITING, cx);
    click(&harness, &part(WAITING_ELICITATION, "approve"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    push(&harness, WAITING, &approve_turn(13..=13), cx, |_, _| true);
    idle(cx, 10);
    assert_eq!(title(&harness, cx).as_deref(), Some("Approved"));
    gate.release();
    settle(&harness, cx, |harness, cx| {
        title(harness, cx).as_deref() == Some("Resolved elsewhere")
    });
    assert!(!has_choices(&harness, cx), "the card does not reopen");
}

#[gpui_kit::test]
fn a_null_action_duplicate_never_erases_a_sent_verdict(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept.http"]);
    open(&harness, WAITING, cx);
    click(&harness, &part(WAITING_ELICITATION, "approve"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    idle(cx, 20);
    push(&harness, WAITING, &approve_turn(13..=13), cx, |_, _| true);
    idle(cx, 10);
    assert_eq!(title(&harness, cx).as_deref(), Some("Approved"));
    assert_eq!(cards(&harness, cx), 1);
}

#[gpui_kit::test]
fn a_request_repeated_after_the_card_settled_does_not_reopen_it(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    push(
        &harness,
        WAITING,
        &approve_turn(12..=12),
        cx,
        |harness, cx| title(harness, cx).as_deref() == Some("Approved"),
    );
    push(&harness, WAITING, &approve_turn(11..=11), cx, |_, _| true);
    idle(cx, 10);
    assert_eq!(title(&harness, cx).as_deref(), Some("Approved"));
    assert!(!has_choices(&harness, cx));
    assert_eq!(cards(&harness, cx), 1);
}

#[gpui_kit::test]
fn a_rejected_turn_keeps_its_card_as_the_latest_news(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, FRESH, cx);
    let turn = support::sse_events("sse_approval_decline.http");
    push(&harness, FRESH, &turn[3..=17], cx, |harness, cx| {
        !shown(harness, "transcript-working", cx)
            && label(harness, &part(REJECTED_ELICITATION, "title"), cx).as_deref()
                == Some("Rejected")
    });
    assert_eq!(
        rows(&harness, cx).last().map(String::as_str),
        Some("Rejected")
    );
}

#[gpui_kit::test]
fn settled_cards_read_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, cx);
    open(&harness, WAITING, cx);
    push(&harness, WAITING, &[unanswered()], cx, |harness, cx| {
        shown(harness, &part(WAITING_ELICITATION, "hint"), cx)
    });
    let title = title(&harness, cx).expect("a title");
    assert_ne!(title, "Prompt expired");
    assert_ne!(
        label(&harness, &part(WAITING_ELICITATION, "hint"), cx).as_deref(),
        Some("Nobody answered before the agent stopped waiting. Send a message to continue.")
    );
    let card = bounds(&harness, &card(WAITING_ELICITATION), cx);
    let title = bounds(&harness, &part(WAITING_ELICITATION, "title"), cx);
    assert!(
        card.right() - title.right() < px(48.),
        "the title starts at the right edge"
    );
}

#[gpui_kit::test]
fn a_snapshot_read_while_a_verdict_is_on_its_way_keeps_the_verdict_and_sends_it_once(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    let path = resolve_path(WAITING, WAITING_ELICITATION);
    harness
        .server
        .set_route(&path, &["elicitation_resolve_accept.http"]);
    harness.server.set_session(
        WAITING,
        &[
            "session_snapshot_approval_pending.http",
            "session_snapshot_approval_pending.http",
        ],
    );
    let gate = harness.server.hold(&path);
    open(&harness, WAITING, cx);
    click(&harness, &part(WAITING_ELICITATION, "approve"), cx);
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&path).len() == 1
    });
    push(
        &harness,
        WAITING,
        &["data: [DONE]\n\n".to_owned()],
        cx,
        |harness, _| harness.server.requests_to(&snapshot_path(WAITING)).len() == 2,
    );
    idle(cx, 10);
    assert_eq!(title(&harness, cx).as_deref(), Some("Approved"));
    assert!(!has_choices(&harness, cx), "no second verdict can be sent");
    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    idle(cx, 10);
    assert_eq!(title(&harness, cx).as_deref(), Some("Approved"));
    assert!(!has_choices(&harness, cx));
    assert_eq!(cards(&harness, cx), 1);
    assert_eq!(harness.server.requests_to(&path).len(), 1);
}

#[gpui_kit::test]
fn a_send_failure_stays_where_it_happened_once_the_approval_above_it_is_answered(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    harness.server.set_route(
        &format!("/v1/sessions/{FRESH}/events"),
        &["synthetic_502_bad_gateway.http"],
    );
    let verdict = resolve_path(FRESH, WAITING_ELICITATION);
    harness
        .server
        .set_route(&verdict, &["synthetic_502_bad_gateway.http"]);
    let gate = harness.server.hold(&verdict);
    open(&harness, FRESH, cx);
    let idle_status = approve_turn(4..=4)[0].replace("\"running\"", "\"idle\"");
    let mut turn = approve_turn(3..=11);
    turn.push(idle_status);
    push(&harness, FRESH, &turn, cx, |harness, cx| {
        shown(harness, &card(WAITING_ELICITATION), cx) && !shown(harness, "transcript-working", cx)
    });
    click(&harness, &part(WAITING_ELICITATION, "approve"), cx);
    settle(&harness, cx, |_, _| gate.waiting());
    click(&harness, "composer-input", cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.input("Also run the linter", cx);
        window.press("enter", cx);
    })
    .unwrap();
    settle(&harness, cx, |harness, cx| {
        shown(harness, "transcript-send-failed-0", cx)
    });
    gate.release();
    settle(&harness, cx, |harness, cx| {
        shown(harness, &part(WAITING_ELICITATION, "approve"), cx)
    });
    let next = approve_turn(3..=3)[0]
        .replace(
            "b8f0c7b2f7914d70b30e1929bb464cfc",
            "c9f0c7b2f7914d70b30e1929bb464cfd",
        )
        .replace("[turn-cfff0c0c]", "[turn-next]");
    push(
        &harness,
        FRESH,
        &[approve_turn(12..=12)[0].clone(), next],
        cx,
        |harness, cx| {
            rows(harness, cx).contains(&"Run the approval-gated command [turn-next]".to_owned())
        },
    );
    let failure = bounds(&harness, "transcript-send-failed-0", cx);
    let approved = bounds(&harness, &card(WAITING_ELICITATION), cx);
    let next_message = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("transcript-rows")
                .find_all_by_role(Role::ListItem)
                .into_iter()
                .find(|found| found.label().is_some_and(|l| l.ends_with("[turn-next]")))
                .map(|found| found.bounds())
        })
        .unwrap()
        .expect("the next message");
    assert!(
        approved.bottom() <= failure.top() && failure.bottom() <= next_message.top(),
        "the failure stays under the turn it followed: {approved:?} {failure:?} {next_message:?}"
    );
}

/// The minimum window size (`app::MIN_WINDOW_SIZE`).
const SMALLEST: (f32, f32) = (720., 480.);

/// The lines of the text `id`, by their bounds: each must draw on one line,
/// since GPUI breaks a wrapped Arabic paragraph after its first letter.
fn lines(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Vec<Bounds<gpui_kit::Pixels>> {
    (0..)
        .map_while(|line| {
            let line = format!("{id}-{line}");
            shown(harness, &line, cx).then(|| bounds(harness, &line, cx))
        })
        .collect()
}

#[gpui_kit::test]
fn the_arabic_expiry_hint_draws_each_line_unwrapped_in_the_smallest_window(
    cx: &mut TestAppContext,
) {
    let harness = enter_sized(ARABIC, SMALLEST, cx);
    open(&harness, WAITING, cx);
    push(&harness, WAITING, &[unanswered()], cx, |harness, cx| {
        shown(harness, &part(WAITING_ELICITATION, "hint"), cx)
    });
    let card = bounds(&harness, &card(WAITING_ELICITATION), cx);
    let lines = lines(&harness, &part(WAITING_ELICITATION, "hint"), cx);
    assert!(!lines.is_empty());
    for line in lines {
        assert!(line.size.height < px(20.), "{line:?} wraps");
        assert!(line.left() >= card.left() && line.right() <= card.right());
    }
}

#[gpui_kit::test]
fn the_arabic_resolved_elsewhere_tooltip_draws_each_line_unwrapped(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, cx);
    open(&harness, WAITING, cx);
    push(
        &harness,
        WAITING,
        &approve_turn(13..=13),
        cx,
        |harness, cx| shown(harness, &part(WAITING_ELICITATION, "detail"), cx),
    );
    let detail = part(WAITING_ELICITATION, "detail");
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.hover(SharedString::from(detail.clone()), cx);
    })
    .unwrap();
    idle(cx, 40);
    let lines = lines(&harness, &part(WAITING_ELICITATION, "tooltip"), cx);
    assert!(lines.len() > 1, "{lines:?}");
    for line in lines {
        assert!(line.size.height < px(20.), "{line:?} wraps");
        assert!(line.size.width <= px(288.));
    }
}

#[gpui_kit::test]
fn the_resolved_elsewhere_tooltip_wraps_in_its_box(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open(&harness, WAITING, cx);
    push(
        &harness,
        WAITING,
        &approve_turn(13..=13),
        cx,
        |harness, cx| shown(harness, &part(WAITING_ELICITATION, "detail"), cx),
    );
    let detail = part(WAITING_ELICITATION, "detail");
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.hover(SharedString::from(detail.clone()), cx);
    })
    .unwrap();
    idle(cx, 40);
    let lines = lines(&harness, &part(WAITING_ELICITATION, "tooltip"), cx);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].size.width <= px(272.), "{lines:?}");
    assert!(
        lines[0].size.height > px(40.),
        "{lines:?} wraps to the official three lines"
    );
}
