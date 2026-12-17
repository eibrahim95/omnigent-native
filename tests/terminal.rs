mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ENGLISH, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::{
    CopyPreference, Settings, TerminalClipboard, TerminalTheme, TranscriptView,
    store as settings_store,
};
use omnigent_native::sign_in::MemoryKeychain;
use omnigent_native::terminal::attach::QUEUE;
use omnigent_native::terminal::model::SCROLLBACK;
use omnigent_native::terminal::{Phase, TERMINAL_POLL, TerminalPane};
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// The spec #19 stack's terminal-first session (`omnigent.ui: terminal`,
/// owner).
const SESSION: &str = "06ffcd7e727b4caa931d9c6d29d001aa";
const SNAPSHOT: &str = "session_snapshot_terminal_running.http";
const SLIM: &str = "synthetic_slim_session_snapshot_terminal_running.http";

/// What the captured Claude Code TUI's seed draws on its first row.
const SEEDED: &str = "Claude Code v2.1.347";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

fn terminals_path() -> String {
    format!("/v1/sessions/{SESSION}/resources/terminals?order=asc&limit=1000")
}

fn enter(language: Language, terminals: &str, cx: &mut TestAppContext) -> Harness {
    enter_with(language, terminals, Settings::default(), cx)
}

fn enter_with(
    language: Language,
    terminals: &str,
    settings: Settings,
    cx: &mut TestAppContext,
) -> Harness {
    let server = FixtureServer::start(&[
        (PROJECTS, "sessions_projects_empty.http"),
        (MINE, "sessions_mine_terminal_running.http"),
        (MINE_PINNED, "sessions_mine_pinned_single_user_empty.http"),
        (
            SHARED_PINNED,
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ]);
    server.set_session(SESSION, &[SNAPSHOT]);
    server.set_route(&terminals_path(), &[terminals]);
    server.streams().serve(
        &format!("/v1/sessions/{SESSION}/stream"),
        "sse_terminal_parked_edges.http",
    );
    server
        .terminals()
        .greet_with_capture("ws_terminal_attach.jsonl");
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
                    settings,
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
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
        shell,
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

/// Whether the switch's segment `id` reads pressed.
fn pressed(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .is_some_and(|found| found.checked() == Some(true))
    })
    .unwrap()
}

fn pane(harness: &Harness, cx: &mut TestAppContext) -> Option<Entity<TerminalPane>> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .transcript()
            .and_then(|page| page.read(cx).terminal_pane().cloned())
    })
}

fn phase(harness: &Harness, cx: &mut TestAppContext) -> Option<Phase> {
    let pane = pane(harness, cx)?;
    Some(cx.update(|cx| pane.read(cx).phase().clone()))
}

fn screen(harness: &Harness, cx: &mut TestAppContext) -> String {
    pane(harness, cx)
        .map(|pane| cx.update(|cx| pane.read(cx).screen_text()))
        .unwrap_or_default()
}

/// Lets the attach thread and the stub run in real time, and the pane
/// take what they report, until `done` holds.
fn settle(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.executor().advance_clock(TERMINAL_POLL);
        cx.run_until_parked();
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the pane did not settle: {:?}", phase(harness, cx));
}

/// Lets time pass on the executor's clock, `step` at a time, with the
/// stub running in real time.
fn wait(harness: &Harness, total: Duration, cx: &mut TestAppContext) {
    let step = Duration::from_millis(250);
    let mut waited = Duration::ZERO;
    while waited < total {
        cx.executor().advance_clock(step);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(2));
        waited += step;
    }
    let _ = harness;
}

fn open_session(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, &format!("session-row-{SESSION}"), cx);
    settle(harness, cx, |harness, cx| {
        shown(harness, "transcript-view-toggle", cx)
    });
}

fn open_terminal(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "transcript-view-terminal", cx);
}

fn live(harness: &Harness, cx: &mut TestAppContext) {
    settle(harness, cx, |harness, cx| {
        phase(harness, cx) == Some(Phase::Live) && screen(harness, cx).contains(SEEDED)
    });
}

#[gpui_kit::test]
fn the_switch_opens_the_agent_terminal_seeded_and_typing_reaches_it(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    assert_eq!(
        label(&harness, "transcript-view-toggle", cx).as_deref(),
        Some("Switch between chat and terminal")
    );
    assert!(pressed(&harness, "transcript-view-chat", cx));
    assert!(shown(&harness, "composer", cx) || shown(&harness, "composer-input", cx));

    open_terminal(&harness, cx);
    live(&harness, cx);
    assert!(pressed(&harness, "transcript-view-terminal", cx));
    assert!(shown(&harness, "terminal-pane", cx));
    assert!(!shown(&harness, "terminal-overlay", cx));
    assert!(screen(&harness, cx).contains("Sonnet 5.5"));

    let handshakes = harness.server.terminals().handshakes();
    assert_eq!(handshakes.len(), 1);
    assert_eq!(
        handshakes[0].path,
        format!("/v1/sessions/{SESSION}/resources/terminals/terminal_claude_main/attach"),
        "writes, with nothing secret in the address"
    );
    let first: serde_json::Value =
        serde_json::from_str(&harness.server.terminals().received()[0]).unwrap();
    assert_eq!(first["type"], "resize", "the size goes first");
    let pane = pane(&harness, cx).unwrap();
    let (columns, rows) = cx.update(|cx| pane.read(cx).grid());
    let told = |harness: &Harness| {
        harness.server.terminals().received().iter().any(|text| {
            serde_json::from_str::<serde_json::Value>(text).is_ok_and(|frame| {
                frame["cols"].as_u64() == Some(columns as u64)
                    && frame["rows"].as_u64() == Some(rows as u64)
            })
        })
    };
    settle(&harness, cx, |harness, _| told(harness));
    let last: serde_json::Value =
        serde_json::from_str(harness.server.terminals().received().last().unwrap()).unwrap();
    assert_eq!(
        (last["cols"].as_u64(), last["rows"].as_u64()),
        (Some(columns as u64), Some(rows as u64)),
        "the server knows the pane's grid"
    );

    cx.simulate_keystrokes(harness.window, "h i enter");
    settle(&harness, cx, |harness, _| {
        harness.server.terminals().received_bytes() == b"hi\r"
    });
    harness
        .server
        .terminals()
        .send_binary(b"\r\n\x1b[1;32mtyped back\x1b[0m");
    settle(&harness, cx, |harness, cx| {
        screen(harness, cx).contains("typed back")
    });
}

#[gpui_kit::test]
fn chat_detaches_and_terminal_attaches_again_to_the_same_terminal(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);

    click(&harness, "transcript-view-chat", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.terminals().open() == 0
    });
    assert!(pane(&harness, cx).is_none());
    assert!(pressed(&harness, "transcript-view-chat", cx));
    assert!(!shown(&harness, "terminal-pane", cx));

    open_terminal(&harness, cx);
    live(&harness, cx);
    let handshakes = harness.server.terminals().handshakes();
    assert_eq!(handshakes.len(), 2);
    assert_eq!(handshakes[0].path, handshakes[1].path);
}

#[gpui_kit::test]
fn the_shortcut_toggles_between_chat_and_terminal(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    click(&harness, "transcript-title", cx);
    cx.simulate_keystrokes(harness.window, omnigent_native::app::TOGGLE_VIEW_KEY);
    live(&harness, cx);
    let before = harness.server.terminals().received_bytes();
    cx.simulate_keystrokes(harness.window, omnigent_native::app::TOGGLE_VIEW_KEY);
    settle(&harness, cx, |harness, cx| pane(harness, cx).is_none());
    assert_eq!(
        harness.server.terminals().received_bytes(),
        before,
        "the chord never reaches the terminal"
    );
}

#[gpui_kit::test]
fn an_ended_or_detached_terminal_shows_why_and_is_not_dialled_again(cx: &mut TestAppContext) {
    for (code, reason) in [
        (4404, "terminal session ended"),
        (4405, "terminal detached"),
    ] {
        let harness = enter(ENGLISH, "terminals_list.http", cx);
        open_session(&harness, cx);
        open_terminal(&harness, cx);
        live(&harness, cx);
        harness.server.terminals().close_with(code, reason);
        let expected = format!("Bridge closed: {reason}");
        settle(&harness, cx, |harness, cx| {
            label(harness, "terminal-overlay", cx).as_deref() == Some(expected.as_str())
        });
        wait(&harness, Duration::from_secs(60), cx);
        assert_eq!(harness.server.terminals().handshakes().len(), 1, "{code}");
        assert_eq!(
            label(&harness, "terminal-overlay", cx).as_deref(),
            Some(expected.as_str())
        );
    }
}

#[gpui_kit::test]
fn a_runner_not_yet_connected_shows_reconnecting_and_dials_with_backoff(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    harness
        .server
        .terminals()
        .greet_with_capture("ws_terminal_attach_runner_offline.jsonl");
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        label(harness, "terminal-overlay", cx).as_deref() == Some("Reconnecting…")
    });
    let dialled = |harness: &Harness| harness.server.terminals().handshakes().len();
    assert_eq!(dialled(&harness), 1);
    settle(&harness, cx, |harness, _| dialled(harness) >= 3);
    assert_eq!(
        label(&harness, "terminal-overlay", cx).as_deref(),
        Some("Reconnecting…")
    );
    harness
        .server
        .terminals()
        .greet_with_capture("ws_terminal_attach.jsonl");
    live(&harness, cx);
    assert!(!shown(&harness, "terminal-overlay", cx));
}

#[gpui_kit::test]
fn a_server_restart_reconnects_after_a_live_attach(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    harness.server.terminals().close(1012);
    settle(&harness, cx, |harness, cx| {
        phase(harness, cx) == Some(Phase::Reconnecting)
    });
    settle(&harness, cx, |harness, cx| {
        harness.server.terminals().handshakes().len() == 2
            && phase(harness, cx) == Some(Phase::Live)
    });
}

/// The harness for a viewer the session reports at `permission_level` 1
/// (read): not its owner.
fn as_reader(harness: &Harness) {
    let mut slim = support::fixture_json(SLIM);
    slim["permission_level"] = 1.into();
    harness
        .server
        .set_json(&support::slim_path(SESSION), &slim.to_string());
}

#[gpui_kit::test]
fn a_refused_viewer_is_told_so_and_never_retried(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    harness.server.terminals().refuse(403);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "terminal-denied", cx)
    });
    assert_eq!(
        label(&harness, "terminal-denied", cx).as_deref(),
        Some("You don't have permission to open this terminal.")
    );
    assert!(!shown(&harness, "terminal-overlay", cx), "not a disconnect");
    assert!(!shown(&harness, "terminal-unavailable", cx));
    wait(&harness, Duration::from_secs(60), cx);
    assert_eq!(harness.server.terminals().handshakes().len(), 1);
}

#[gpui_kit::test]
fn a_refusal_after_opening_is_a_permission_failure_too(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    harness
        .server
        .terminals()
        .close_with(1008, "not authorized");
    settle(&harness, cx, |harness, cx| {
        shown(harness, "terminal-denied", cx)
    });
    wait(&harness, Duration::from_secs(60), cx);
    assert_eq!(harness.server.terminals().handshakes().len(), 1);
}

#[gpui_kit::test]
fn a_reader_watches_read_only_and_sends_nothing(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    as_reader(&harness);
    harness
        .server
        .terminals()
        .greet_with_capture("ws_terminal_attach_reader_read_only_with_owner.jsonl");
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        screen(harness, cx).contains("owner-typed")
    });
    assert!(shown(&harness, "terminal-read-only", cx));
    assert_eq!(
        label(&harness, "terminal-read-only", cx).as_deref(),
        Some("Read-only")
    );
    let handshakes = harness.server.terminals().handshakes();
    assert_eq!(handshakes.len(), 1);
    assert_eq!(
        handshakes[0].path,
        format!(
            "/v1/sessions/{SESSION}/resources/terminals/terminal_claude_main/attach?read_only=true"
        ),
        "reads through the relay, with nothing secret in the address"
    );

    cx.simulate_keystrokes(harness.window, "h i enter ctrl-c");
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("pasted".into()));
    cx.simulate_keystrokes(harness.window, "ctrl-shift-v");
    harness
        .server
        .terminals()
        .send_binary(b"\x1b[c\x1b[6n\x1b[?1000h\x1b[?1006h\r\nowner typed");
    settle(&harness, cx, |harness, cx| {
        screen(harness, cx).contains("owner typed")
    });
    cx.simulate_window_resize(harness.window, size(px(1000.), px(700.)));
    let pane = pane(&harness, cx).unwrap();
    let before = cx.update(|cx| pane.read(cx).grid());
    settle(&harness, cx, |_, cx| {
        cx.update(|cx| pane.read(cx).grid()) != before
    });
    wait(&harness, Duration::from_secs(2), cx);
    assert!(
        harness.server.terminals().received_bytes().is_empty(),
        "no keys, paste or replies"
    );
    assert!(
        harness.server.terminals().received().is_empty(),
        "no size, not even the first"
    );
    cx.update(|cx| pane.update(cx, |pane, cx| pane.scroll(5, cx)));
    assert_eq!(
        cx.update(|cx| pane.read(cx).scrolled()),
        0,
        "nothing above yet"
    );
}

#[gpui_kit::test]
fn a_reader_leaves_and_reopens_read_only(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    as_reader(&harness);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    click(&harness, "transcript-view-chat", cx);
    assert!(pane(&harness, cx).is_none());
    open_terminal(&harness, cx);
    live(&harness, cx);
    let handshakes = harness.server.terminals().handshakes();
    assert_eq!(handshakes.len(), 2);
    assert!(
        handshakes
            .iter()
            .all(|h| h.path.ends_with("?read_only=true"))
    );
    assert!(shown(&harness, "terminal-read-only", cx));
}

#[gpui_kit::test]
fn the_owner_has_no_read_only_badge(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    assert!(!shown(&harness, "terminal-read-only", cx));
}

#[gpui_kit::test]
fn a_session_without_an_agent_terminal_says_so(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list_after_pane_killed.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "terminal-none", cx)
    });
    assert!(harness.server.terminals().handshakes().is_empty());
}

#[gpui_kit::test]
fn a_session_whose_runner_is_offline_says_the_harness_is_not_running(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list_runner_offline.http", cx);
    let mut slim = support::fixture_json(SLIM);
    slim["runner_online"] = false.into();
    harness
        .server
        .set_json(&support::slim_path(SESSION), &slim.to_string());
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "terminal-harness-off", cx)
    });
    assert!(harness.server.terminals().handshakes().is_empty());
}

#[gpui_kit::test]
fn resume_session_starts_the_harness_and_attaches(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list_runner_offline.http", cx);
    let mut slim = support::fixture_json(SLIM);
    slim["runner_online"] = false.into();
    harness
        .server
        .set_json(&support::slim_path(SESSION), &slim.to_string());
    let events = format!("/v1/sessions/{SESSION}/events");
    harness
        .server
        .set_route(&events, &["retry_session_runner_offline.http"]);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "terminal-harness-off", cx)
    });
    harness
        .server
        .set_route(&terminals_path(), &["terminals_list.http"]);
    click(&harness, "terminal-resume", cx);
    live(&harness, cx);
    let posted = harness.server.requests_to(&events);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].method, "POST");
    let body: serde_json::Value = serde_json::from_str(&posted[0].body).unwrap();
    assert_eq!(body["type"], "retry_session");
    assert_eq!(harness.server.terminals().handshakes().len(), 1);
}

#[gpui_kit::test]
fn resizing_the_window_resizes_the_grid_and_the_remote_pane(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    let pane = pane(&harness, cx).unwrap();
    let before = cx.update(|cx| pane.read(cx).grid());
    cx.simulate_window_resize(harness.window, size(px(1000.), px(700.)));
    settle(&harness, cx, |_, cx| {
        cx.update(|cx| pane.read(cx).grid()) != before
    });
    let after = cx.update(|cx| pane.read(cx).grid());
    assert!(
        after.0 < before.0 && after.1 < before.1,
        "{before:?} {after:?}"
    );
    settle(&harness, cx, |harness, _| {
        harness
            .server
            .terminals()
            .received()
            .iter()
            .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok())
            .any(|frame| {
                frame["type"] == "resize" && frame["cols"] == after.0 && frame["rows"] == after.1
            })
    });
}

#[gpui_kit::test]
fn a_burst_stays_bounded_scrolls_back_and_leaves_chat_one_click_away(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    let first = pane(&harness, cx).unwrap();
    let chunk: Vec<u8> = (0..400)
        .flat_map(|line| format!("\x1b[3{}mline {line:05}\x1b[0m\r\n", line % 8).into_bytes())
        .collect();
    for _ in 0..80 {
        harness.server.terminals().send_binary(&chunk);
    }
    let mut most_queued = 0;
    for _ in 0..20 {
        cx.executor().advance_clock(TERMINAL_POLL);
        cx.run_until_parked();
        most_queued = most_queued.max(cx.update(|cx| first.read(cx).queued()));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(most_queued <= QUEUE, "{most_queued}");
    click(&harness, "transcript-view-chat", cx);
    assert!(pane(&harness, cx).is_none(), "Chat answers mid-burst");

    open_terminal(&harness, cx);
    live(&harness, cx);
    let pane = self::pane(&harness, cx).unwrap();
    harness.server.terminals().send_binary(b"\x1b[?1049l");
    for part in 0..80 {
        let numbered: Vec<u8> = (0..400)
            .flat_map(|line| format!("line {:05}\r\n", part * 400 + line).into_bytes())
            .collect();
        harness.server.terminals().send_binary(&numbered);
    }
    settle(&harness, cx, |harness, cx| {
        screen(harness, cx).contains("line 31999") && cx.update(|cx| pane.read(cx).queued()) == 0
    });
    let history = cx.update(|cx| pane.read(cx).history());
    assert!(history > 1000 && history <= SCROLLBACK, "{history}");
    cx.update(|cx| pane.update(cx, |pane, cx| pane.scroll(10_000_000, cx)));
    assert_eq!(cx.update(|cx| pane.read(cx).scrolled()), history);
    let top = screen(&harness, cx);
    assert!(!top.contains("line 31999"), "{top}");
    assert!(!top.contains("line 00000"), "the oldest lines are let go");
}

#[gpui_kit::test]
fn a_terminal_first_session_opens_in_the_terminal_when_that_is_the_default(
    cx: &mut TestAppContext,
) {
    let settings = Settings::default().with_transcript_view(TranscriptView::Terminal);
    let harness = enter_with(ENGLISH, "terminals_list.http", settings, cx);
    open_session(&harness, cx);
    assert!(pressed(&harness, "transcript-view-terminal", cx));
    live(&harness, cx);
}

#[gpui_kit::test]
fn a_terminal_first_session_opens_in_chat_by_default(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    assert!(pressed(&harness, "transcript-view-chat", cx));
    assert!(pane(&harness, cx).is_none());
}

#[gpui_kit::test]
fn the_terminal_theme_pins_the_terminal_light_or_dark_whatever_the_app_shows(
    cx: &mut TestAppContext,
) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    let dark = |harness: &Harness, cx: &mut TestAppContext| {
        pane(harness, cx).and_then(|pane| cx.update(|cx| pane.read(cx).palette_dark()))
    };
    assert_eq!(dark(&harness, cx), Some(false), "it matches the light app");
    cx.update(|cx| cx.set_global(TerminalTheme::Dark));
    settle(&harness, cx, |harness, cx| dark(harness, cx) == Some(true));
    cx.update(|cx| cx.set_global(TerminalTheme::Auto));
    settle(&harness, cx, |harness, cx| dark(harness, cx) == Some(false));
}

fn select_and_copy(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.drag(
            Point::new(px(340.), px(90.)),
            Point::new(px(1400.), px(420.)),
            cx,
        );
        window.press("ctrl-shift-c", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_remembered_copy_choice_holds_for_the_server_s_next_terminal(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    select_and_copy(&harness, cx);
    assert!(
        shown(&harness, "terminal-copy-prompt", cx),
        "the first copy asks"
    );
    assert_eq!(
        label(&harness, "terminal-copy-allow", cx).as_deref(),
        Some("Allow copying"),
        "remembering is ticked from the start"
    );
    click(&harness, "terminal-copy-allow", cx);
    assert!(!shown(&harness, "terminal-copy-prompt", cx));
    let origin = harness.server.origin().to_owned();
    let server = ServerUrl::parse(&origin).expect("server URL");
    assert_eq!(
        cx.update(|cx| TerminalClipboard::get(server.as_str(), cx)),
        CopyPreference::Allow
    );
    let db = Db::open_in(harness._dir.path()).expect("database opens");
    settle(&harness, cx, |_, _| {
        settings_store::load_copy(&db)
            .expect("copy preferences load")
            .get(server.as_str())
            == Some(&CopyPreference::Allow)
    });
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    click(&harness, "transcript-view-chat", cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    select_and_copy(&harness, cx);
    assert!(
        !shown(&harness, "terminal-copy-prompt", cx),
        "the next terminal on the server copies without asking"
    );
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_ne!(copied.as_deref(), Some("before"));
}

#[gpui_kit::test]
fn an_unremembered_copy_choice_lasts_only_while_the_terminal_stays_open(cx: &mut TestAppContext) {
    let harness = enter(ENGLISH, "terminals_list.http", cx);
    open_session(&harness, cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    select_and_copy(&harness, cx);
    click(&harness, "terminal-copy-remember", cx);
    assert_eq!(
        label(&harness, "terminal-copy-allow", cx).as_deref(),
        Some("Allow for this session")
    );
    click(&harness, "terminal-copy-block", cx);
    let origin = harness.server.origin().to_owned();
    let server = ServerUrl::parse(&origin).expect("server URL");
    assert_eq!(
        cx.update(|cx| TerminalClipboard::get(server.as_str(), cx)),
        CopyPreference::Ask
    );
    click(&harness, "transcript-view-chat", cx);
    open_terminal(&harness, cx);
    live(&harness, cx);
    select_and_copy(&harness, cx);
    assert!(
        shown(&harness, "terminal-copy-prompt", cx),
        "a new terminal asks again"
    );
}
