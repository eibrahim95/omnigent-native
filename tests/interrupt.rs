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
const READ_ONLY: &str = "synthetic_session_snapshot_midturn_read_only.http";
const ACCEPTED: &str = "interrupt_202.http";
/// A turn interrupted on a v0.24.0 stack: `session.interrupted`, the
/// partial message, `response.cancelled`, then `session.status idle`.
const PLAIN: &str = "sse_interrupt_plain.http";
/// A turn interrupted with a message steered in: the server answers it in a
/// new turn after `response.cancelled`, with no idle between.
const FOLLOW_ON: &str = "sse_interrupt_steer_followon.http";
const INCOMPLETE: &str = "synthetic_sse_interrupt_incomplete.http";
const LATE: &str = "synthetic_sse_interrupt_late_events.http";

const STOP: &str = "composer-stop";
const SEND: &str = "composer-send";
const WORKING: &str = "transcript-working";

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
        (&events, ACCEPTED),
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

fn idle(harness: &Harness, cx: &mut TestAppContext) -> bool {
    !shown(harness, WORKING, cx)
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

/// The interrupt requests the server received, each checked for the
/// headers the official client sends with it.
fn interrupts(harness: &Harness) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(&events_path())
        .into_iter()
        .map(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.header("content-type"), Some("application/json"));
            assert_eq!(
                request.header("x-omnigent-hold-when-host-offline"),
                None,
                "an interrupt is not held for an offline host"
            );
            serde_json::from_str(&request.body).expect("a JSON event")
        })
        .collect()
}

fn interrupt_event() -> serde_json::Value {
    serde_json::json!({"type": "interrupt", "data": {}})
}

/// The turn the plain capture interrupts runs: its prompt and first words
/// are in, and the server reports it working.
fn start_plain_turn(harness: &Harness, cx: &mut TestAppContext) {
    push(harness, PLAIN, 4..=13, cx, last_row_has("word6"));
    assert!(shown(harness, WORKING, cx));
    assert!(shown(harness, STOP, cx));
}

#[gpui_kit::test]
fn the_stop_button_and_esc_send_the_same_interrupt(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    assert_eq!(label(&harness, STOP, cx).as_deref(), Some("Interrupt"));
    assert!(!disabled(&harness, STOP, cx), "the stop button is live");
    click(&harness, STOP, cx);
    assert_eq!(interrupts(&harness), vec![interrupt_event()]);
    press(&harness, "escape", cx);
    assert_eq!(
        interrupts(&harness),
        vec![interrupt_event(), interrupt_event()],
        "Esc in the message box sends the same event"
    );
    assert!(shown(&harness, STOP, cx), "the turn goes on until it ends");
}

#[gpui_kit::test]
fn a_second_press_while_the_interrupt_is_on_its_way_sends_nothing_more(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(STOP, cx);
        window.render_frame(cx);
        window.click(STOP, cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(interrupts(&harness).len(), 1, "sent once");
    click(&harness, STOP, cx);
    assert_eq!(
        interrupts(&harness).len(),
        2,
        "answered, it can be sent again"
    );
}

#[gpui_kit::test]
fn esc_does_nothing_while_the_agent_is_idle(cx: &mut TestAppContext) {
    let harness = enter(IDLE, cx);
    type_text(&harness, "Keep this", cx);
    press(&harness, "escape", cx);
    assert!(interrupts(&harness).is_empty());
    assert!(!shown(&harness, STOP, cx));
    assert!(shown(&harness, SEND, cx));
}

#[gpui_kit::test]
fn a_viewer_with_read_access_cannot_interrupt(cx: &mut TestAppContext) {
    let harness = enter(READ_ONLY, cx);
    assert!(shown(&harness, STOP, cx));
    assert!(
        disabled(&harness, STOP, cx),
        "greyed out, as the official one"
    );
    click(&harness, STOP, cx);
    press(&harness, "escape", cx);
    assert!(interrupts(&harness).is_empty());
}

fn description(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .find(SharedString::from(id.clone()))
            .description()
            .map(str::to_owned)
    })
    .unwrap()
}

fn placeholders(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|found| found.visible())
            .filter_map(|found| found.placeholder().map(str::to_owned))
            .collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_viewer_with_read_access_is_told_so_and_gets_no_interrupt_hint(cx: &mut TestAppContext) {
    let harness = enter(READ_ONLY, cx);
    assert_eq!(
        placeholders(&harness, cx),
        ["You have read-only access to this session"]
    );
    assert_eq!(description(&harness, STOP, cx), None, "no tooltip");
}

#[gpui_kit::test]
fn a_writer_is_offered_a_follow_up_and_the_interrupt_hint(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    assert_eq!(
        placeholders(&harness, cx),
        ["Send a follow-up (queued) — Esc to stop"]
    );
    assert_eq!(
        description(&harness, STOP, cx).as_deref(),
        Some("Interrupt")
    );
}

#[gpui_kit::test]
fn a_viewer_with_read_access_cannot_attach_files(cx: &mut TestAppContext) {
    let harness = enter(READ_ONLY, cx);
    assert!(
        !disabled(&harness, "composer-add", cx),
        "the official + stays live"
    );
    click(&harness, "composer-add", cx);
    assert!(shown(&harness, "composer-add-menu", cx));
    assert!(
        disabled(&harness, "composer-add-files", cx),
        "greyed out, as the official attachDisabled"
    );
    click(&harness, "composer-add-files", cx);
    press(&harness, "enter", cx);
    assert!(
        shown(&harness, "composer-add-menu", cx),
        "a disabled row picks nothing"
    );
    assert!(disabled(&harness, "composer-model", cx));
}

#[gpui_kit::test]
fn a_writer_can_attach_files(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    click(&harness, "composer-add", cx);
    assert!(!disabled(&harness, "composer-add-files", cx));
}

#[gpui_kit::test]
fn esc_closes_the_open_add_menu_before_it_reaches_the_turn(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    click(&harness, "composer-add", cx);
    assert!(shown(&harness, "composer-add-menu", cx));
    press(&harness, "escape", cx);
    assert!(
        !shown(&harness, "composer-add-menu", cx),
        "the menu took it"
    );
    assert!(interrupts(&harness).is_empty());
    press(&harness, "escape", cx);
    assert_eq!(interrupts(&harness), vec![interrupt_event()]);
}

#[gpui_kit::test]
fn a_draft_turns_the_button_into_send_but_esc_still_interrupts(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    type_text(&harness, "Also check the docs", cx);
    assert!(!shown(&harness, STOP, cx));
    press(&harness, "escape", cx);
    assert_eq!(interrupts(&harness), vec![interrupt_event()]);
}

#[gpui_kit::test]
fn the_server_taking_the_interrupt_does_not_end_the_turn(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_plain_turn(&harness, cx);
    click(&harness, STOP, cx);
    let rows_before = rows(&harness, cx).len();
    push(&harness, PLAIN, 14..=15, cx, |harness, cx| {
        rows(harness, cx).len() > rows_before
    });
    assert!(shown(&harness, WORKING, cx), "session.interrupted alone");
    assert!(shown(&harness, STOP, cx));
    assert!(interrupted_markers(&harness, cx).is_empty());
    assert_eq!(
        harness.server.streams().open(&stream_path()),
        1,
        "the stream stays attached"
    );
}

#[gpui_kit::test]
fn a_cancelled_response_settles_the_turn_and_keeps_its_text(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    start_plain_turn(&harness, cx);
    click(&harness, STOP, cx);
    push(&harness, PLAIN, 14..=17, cx, idle);
    assert!(
        !shown(&harness, WORKING, cx),
        "response.cancelled settles it"
    );
    assert!(!shown(&harness, STOP, cx));
    assert!(shown(&harness, SEND, cx));
    let rows = rows(&harness, cx);
    assert!(
        rows.iter()
            .any(|row| row.contains("word0 word1 word2 word3 word4 word5 word6")),
        "{rows:?}"
    );
    assert_eq!(interrupted_markers(&harness, cx), ["Interrupted"]);
    push(&harness, PLAIN, 18..=20, cx, idle);
    assert!(!shown(&harness, WORKING, cx));
    assert_eq!(interrupted_markers(&harness, cx).len(), 1);
    assert_eq!(harness.server.streams().open(&stream_path()), 1);
}

#[gpui_kit::test]
fn an_incomplete_response_settles_the_turn_too(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    push(&harness, INCOMPLETE, 4..=13, cx, last_row_has("word6"));
    assert!(shown(&harness, STOP, cx));
    click(&harness, STOP, cx);
    push(&harness, INCOMPLETE, 14..=17, cx, idle);
    assert!(!shown(&harness, WORKING, cx));
    assert!(shown(&harness, SEND, cx));
    let rows = rows(&harness, cx);
    assert!(
        rows.iter().any(|row| row.contains("word0 word1")),
        "{rows:?}"
    );
    assert_eq!(interrupted_markers(&harness, cx).len(), 1);
}

#[gpui_kit::test]
fn a_new_turn_after_the_interrupt_streams_normally(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    push(&harness, FOLLOW_ON, 4..=20, cx, last_row_has("word12"));
    click(&harness, STOP, cx);
    push(&harness, FOLLOW_ON, 21..=24, cx, idle);
    assert!(!shown(&harness, WORKING, cx));
    assert_eq!(interrupted_markers(&harness, cx).len(), 1);
    push(
        &harness,
        FOLLOW_ON,
        25..=29,
        cx,
        last_row_has("Steered answer after"),
    );
    assert!(shown(&harness, WORKING, cx), "the server works again");
    assert!(shown(&harness, STOP, cx));
    assert!(
        rows(&harness, cx)
            .last()
            .is_some_and(|row| row.contains("Steered answer after")),
        "{:?}",
        rows(&harness, cx)
    );
    push(&harness, FOLLOW_ON, 30..=36, cx, idle);
    assert!(!shown(&harness, WORKING, cx));
    let shown_rows = rows(&harness, cx);
    assert!(
        shown_rows
            .iter()
            .any(|row| row.contains("word0 word1 word2 word3 word4 word5 word6 word7")),
        "the interrupted turn stays: {shown_rows:?}"
    );
    assert!(
        shown_rows
            .last()
            .is_some_and(|row| row.contains("Steered answer after the interrupt.")),
        "{shown_rows:?}"
    );
    assert!(
        interrupted_markers(&harness, cx).is_empty(),
        "the marker follows the active response, as the official one"
    );
    push(&harness, FOLLOW_ON, 37..=50, cx, |harness, cx| {
        idle(harness, cx) && last_row_has("Fresh answer")(harness, cx)
    });
    assert!(
        rows(&harness, cx)
            .last()
            .is_some_and(|row| row.contains("Fresh answer streams normally after the interrupt.")),
    );
}

#[gpui_kit::test]
fn late_events_for_the_interrupted_turn_leave_the_newer_turn_running(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    push(&harness, LATE, 4..=20, cx, last_row_has("word12"));
    click(&harness, STOP, cx);
    push(&harness, LATE, 21..=27, cx, last_row_has("Steered"));
    assert!(shown(&harness, WORKING, cx), "the next turn runs");
    push(&harness, LATE, 28..=31, cx, last_row_has("Steered answer"));
    assert!(
        shown(&harness, WORKING, cx),
        "a repeated cancel, an incomplete and an idle naming the old turn change nothing"
    );
    assert!(shown(&harness, STOP, cx));
    push(
        &harness,
        LATE,
        32..=34,
        cx,
        last_row_has("Steered answer after the interrupt"),
    );
    assert!(
        rows(&harness, cx)
            .last()
            .is_some_and(|row| row.contains("Steered answer after the interrupt")),
        "{:?}",
        rows(&harness, cx)
    );
    assert!(interrupted_markers(&harness, cx).is_empty());
}

#[gpui_kit::test]
fn the_stop_buttons_tooltip_names_esc(cx: &mut TestAppContext) {
    let harness = enter(RUNNING, cx);
    let shown = cx
        .update_window(harness.window, |_, window, _| {
            let context = gpui_kit::KeyContext::parse(omnigent_native::composer::KEY_CONTEXT)
                .expect("a key context");
            window
                .highest_precedence_binding_for_action_in_context(
                    &omnigent_native::composer::Interrupt,
                    context,
                )
                .and_then(|binding| {
                    binding
                        .keystrokes()
                        .first()
                        .map(|k| gpui_kit::component::kbd::Kbd::format(k.inner()))
                })
        })
        .unwrap();
    assert_eq!(shown.as_deref(), Some("Esc"));
}

/// Read again from the server after an interrupt, the turn reads as the
/// official v0.24.0 client draws the same snapshot: the prompt, the
/// `[System: interrupted]` note as "System: Interrupted", then the partial
/// reply. The server keeps no interrupted flag on this harness's reply, so
/// no marker is rebuilt under it.
#[gpui_kit::test]
fn a_reloaded_interrupted_turn_reads_as_the_official_client_draws_it(cx: &mut TestAppContext) {
    let harness = enter("session_snapshot_interrupted.http", cx);
    settle(&harness, cx, |harness, cx| rows(harness, cx).len() >= 3);
    let rows = rows(&harness, cx);
    let at = |text: &str| {
        rows.iter()
            .position(|row| row.contains(text))
            .unwrap_or_else(|| panic!("{text} in {rows:?}"))
    };
    assert!(rows.contains(&"System: Interrupted".to_owned()), "{rows:?}");
    assert!(at("Count slowly") < at("System: Interrupted"));
    assert!(at("System: Interrupted") < at("word0 word1"));
    assert!(interrupted_markers(&harness, cx).is_empty());
}
