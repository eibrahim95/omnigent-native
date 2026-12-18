//! Older history (tickets #70 and #71): scrolling up near the top of a
//! transcript reads the next older page of its items and puts it above the
//! rows, keeping the row the reader reads at the same place in the view,
//! while the session's stream keeps adding to the bottom.

mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Pixels, Point, Role, ScrollDelta, SharedString,
    TestAppContext, WindowBounds, WindowOptions, point, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use omnigent_native::transcript::work;
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// A session the sessions list holds; it opens as the paged session.
const SESSION: &str = "e47ccd861bde40f4b722586bf3790866";
/// Another session of the list, which opens as a short transcript.
const OTHER: &str = "9ad6a61dda4e4b05a1486ee1df733596";
/// The `last_id` of each page of `synthetic_items_paged_*`, newest first:
/// the cursor of the page after it.
const CURSORS: [&str; 3] = [
    "7a0000000000000000000000000000e6",
    "7a000000000000000000000000000082",
    "7a00000000000000000000000000001e",
];
const OLDER_PAGES: [&str; 3] = [
    "synthetic_items_paged_2.http",
    "synthetic_items_paged_3.http",
    "synthetic_items_paged_last.http",
];
/// Rows in view, each by its label and its top from the view's top.
type Rows = Vec<(String, f32)>;

/// How far a held row may move: layout rounding.
const ROUNDING: f32 = 1.;

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    _shell: gpui_kit::Entity<AppShell>,
}

fn older_path(after: &str) -> String {
    format!("/v1/sessions/{SESSION}/items?limit=100&order=desc&after={after}")
}

/// The local single-user server, the session opening at the newest page
/// of `synthetic_items_paged_*` and each older page answering at its
/// cursor, in a window of `(width, height)`.
fn open(language: Language, size: (f32, f32), cx: &mut TestAppContext) -> Harness {
    open_with(language, size, false, cx)
}

/// As [`open`], with the session's stream open (`live`) and answering
/// what the test sends on it.
fn open_with(language: Language, size: (f32, f32), live: bool, cx: &mut TestAppContext) -> Harness {
    open_session(
        Opening {
            language,
            size,
            live,
            ..Opening::default()
        },
        cx,
    )
}

/// How a test opens the paged session.
struct Opening {
    language: Language,
    size: (f32, f32),
    live: bool,
    /// The newest page the session opens at, in place of
    /// `synthetic_items_paged_newest`.
    newest: Option<String>,
    /// What the server answers a message sent to the session.
    send: Option<&'static str>,
}

impl Default for Opening {
    fn default() -> Self {
        Self {
            language: ENGLISH,
            size: (1440., 900.),
            live: true,
            newest: None,
            send: None,
        }
    }
}

fn open_session(opening: Opening, cx: &mut TestAppContext) -> Harness {
    let Opening {
        language,
        size: (width, height),
        live,
        newest,
        send,
    } = opening;
    let (slim, _) = support::session_fixtures("session_snapshot_populated.http");
    let mut routes: Vec<(String, String)> = vec![
        (PROJECTS.into(), "sessions_projects_empty.http".into()),
        (MINE.into(), "sessions_mine_transcripts.http".into()),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http".into(),
        ),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http".into(),
        ),
        (support::slim_path(SESSION), slim),
        (
            support::newest_page_path(SESSION),
            "synthetic_items_paged_newest.http".into(),
        ),
    ];
    routes.extend(support::session_routes(
        OTHER,
        "session_snapshot_populated.http",
    ));
    routes.extend(
        CURSORS
            .iter()
            .zip(OLDER_PAGES)
            .map(|(after, page)| (older_path(after), page.to_owned())),
    );
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), fixture.as_str()))
        .collect();
    let server = FixtureServer::start(&routes);
    if let Some(newest) = newest {
        server.set_json(&support::newest_page_path(SESSION), &newest);
    }
    if let Some(send) = send {
        server.set_route(&format!("/v1/sessions/{SESSION}/events"), &[send]);
    }
    if live {
        server.streams().serve(&stream_path(), "sse_text_turn.http");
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
                size: size(px(width), px(height)),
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
    cx.run_until_parked();
    let harness = Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
        _shell: shell,
    };
    let row = format!("session-row-{SESSION}");
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(row.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
    if live {
        settle(&harness, cx, |harness, _| {
            harness.server.streams().open(&stream_path()) == 1
        });
    }
    harness
}

fn open_paged(cx: &mut TestAppContext) -> Harness {
    open(ENGLISH, (1440., 900.), cx)
}

/// The `after=` cursor of each older page asked for, in order.
fn older_requests(harness: &Harness) -> Vec<String> {
    harness
        .server
        .requests()
        .into_iter()
        .filter_map(|request| {
            let (_, after) = request.path.split_once("after=")?;
            Some(after.to_owned())
        })
        .collect()
}

/// The transcript's scroll on screen.
fn view(harness: &Harness, cx: &mut TestAppContext) -> Bounds<Pixels> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("transcript-rows").bounds()
    })
    .unwrap()
}

/// The rows in view, top to bottom, each by its `[uN]` or `[aN]` label
/// and how far its top is from the view's top.
fn in_view(harness: &Harness, cx: &mut TestAppContext) -> Rows {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let view = window.find("transcript-rows").bounds();
        window
            .within("transcript-rows")
            .find_all_by_role(Role::ListItem)
            .into_iter()
            .filter(|row| {
                let bounds = row.bounds();
                bounds.bottom() > view.top() && bounds.top() < view.bottom()
            })
            .filter_map(|row| {
                let label = row.label()?;
                let tag = label.split_once(']')?.0.strip_prefix('[')?;
                Some((
                    format!("[{tag}]"),
                    (row.bounds().top() - view.top()).as_f32(),
                ))
            })
            .collect()
    })
    .unwrap()
}

/// The turn and side of a `[uN]` / `[aN]` label, in reading order.
fn order_of(label: &str) -> (usize, usize) {
    let side = usize::from(label.starts_with("[a"));
    let turn = label
        .trim_start_matches(['[', 'u', 'a'])
        .trim_end_matches(']')
        .parse()
        .expect("a turn number");
    (turn, side)
}

/// Asserts `rows` read in order, each once.
fn assert_in_order(rows: &[(String, f32)]) {
    let order: Vec<(usize, usize)> = rows.iter().map(|(label, _)| order_of(label)).collect();
    assert!(
        order.windows(2).all(|pair| pair[0] < pair[1]),
        "in order, each once: {rows:?}"
    );
}

/// Asserts every row of `before` still in view sits where it was, and
/// that at least one is.
fn assert_held(before: &[(String, f32)], after: &[(String, f32)]) {
    let mut kept = 0;
    for (label, y) in before {
        if let Some((_, now)) = after.iter().find(|(other, _)| other == label) {
            assert!(
                (now - y).abs() <= ROUNDING,
                "{label} moved from {y} to {now}: before {before:?}, after {after:?}"
            );
            kept += 1;
        }
    }
    assert!(kept > 0, "a row stays in view: {before:?} -> {after:?}");
}

/// Turns the wheel over the transcript, beside its column, and draws.
/// What it starts is left unfinished.
fn wheel(harness: &Harness, dy: f32, cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        let view = window.find("transcript").bounds();
        let position = point(view.left() + px(8.), view.center().y);
        window.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            gpui_kit::ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// Clicks the transcript beside its column, which gives it the keys.
fn focus_transcript(harness: &Harness, cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let view = window.find("transcript").bounds();
        let position = point(view.left() + px(8.), view.center().y);
        for event in [
            gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            gpui_kit::MouseUpEvent {
                button: gpui_kit::MouseButton::Left,
                position,
                modifiers: Default::default(),
                click_count: 1,
            }
            .to_platform_input(),
        ] {
            window.dispatch_event(event, cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
}

/// Presses `key` in the transcript and draws; what it starts is left
/// unfinished.
fn press(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.press(&key, cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// Lets what was started finish: the older page is read and lands.
fn finish(harness: &Harness, cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// The loading row's label and bounds, while it shows.
fn loading_row(harness: &Harness, cx: &mut TestAppContext) -> Option<(String, Bounds<Pixels>)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find("transcript-loading-earlier")
            .filter(|found| found.visible())
            .map(|found| (found.label().unwrap_or_default().to_owned(), found.bounds()))
    })
    .unwrap()
}

/// Turns the wheel up, one notch at a time, letting each finish, until an
/// older page landed; says where the rows were before it and after it.
fn wheel_up_until_a_page_lands(harness: &Harness, cx: &mut TestAppContext) -> (Rows, Rows) {
    let asked = older_requests(harness).len();
    for _ in 0..200 {
        wheel(harness, 400., cx);
        let before = in_view(harness, cx);
        finish(harness, cx);
        if older_requests(harness).len() > asked {
            return (before, in_view(harness, cx));
        }
    }
    panic!("no older page was read: {:?}", older_requests(harness));
}

#[gpui_kit::test]
fn opening_reads_no_older_page_until_the_reader_scrolls_up_near_the_top(cx: &mut TestAppContext) {
    let harness = open_paged(cx);
    let newest = in_view(&harness, cx);
    assert_eq!(
        newest.last().map(|(label, _)| label.as_str()),
        Some("[a123]"),
        "it opens at its newest reply"
    );
    assert!(
        older_requests(&harness).is_empty(),
        "opening reads no older page"
    );

    // Down at the bottom and a little up, far from the top: nothing.
    wheel(&harness, -400., cx);
    wheel(&harness, 400., cx);
    finish(&harness, cx);
    assert!(
        older_requests(&harness).is_empty(),
        "far from the top: nothing"
    );

    let (before, after) = wheel_up_until_a_page_lands(&harness, cx);
    assert_eq!(
        older_requests(&harness),
        [CURSORS[0]],
        "after the oldest cursor"
    );
    assert_held(&before, &after);
    assert_in_order(&after);
}

#[gpui_kit::test]
fn a_short_newest_page_near_the_top_reads_nothing_by_itself(cx: &mut TestAppContext) {
    let harness = open_paged(cx);
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v0.24.0/synthetic_items_paged_newest.http"),
    )
    .unwrap();
    let mut page: serde_json::Value =
        serde_json::from_str(raw.split_once("\n\n").unwrap().1).unwrap();
    let data = page["data"].as_array_mut().unwrap();
    data.truncate(3);
    let last = data[2]["id"].clone();
    page["last_id"] = last;
    harness
        .server
        .set_json(&support::newest_page_path(SESSION), &page.to_string());
    // Reopened from the list: its whole newest page is in view, the
    // scroll at its top, and no input has asked for anything.
    let row = format!("session-row-{}", "3cd0a81fb99248bb84759c3f3ac3507c");
    let back = format!("session-row-{SESSION}");
    for row in [row, back] {
        cx.update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            window.click(SharedString::from(row.clone()), cx);
        })
        .unwrap();
        finish(&harness, cx);
    }
    assert_eq!(
        in_view(&harness, cx).len(),
        3,
        "{:?}",
        in_view(&harness, cx)
    );
    for _ in 0..5 {
        finish(&harness, cx);
    }
    assert!(
        older_requests(&harness).is_empty(),
        "layout asks for nothing"
    );
}

#[gpui_kit::test]
fn the_reading_position_holds_where_the_reader_moved_while_the_page_was_on_its_way(
    cx: &mut TestAppContext,
) {
    let harness = open_paged(cx);
    focus_transcript(&harness, cx);
    let path = older_path(CURSORS[0]);
    let gate = harness.server.hold(&path);
    press(&harness, "home", cx);
    let view = view(&harness, cx);
    let (label, loading) = loading_row(&harness, cx).expect("the loading row shows at the top");
    assert_eq!(label, "Loading earlier messages…");
    assert!(
        (loading.size.height.as_f32() - 38.4).abs() <= ROUNDING
            && (loading.center().x - view.center().x).abs() <= px(ROUNDING),
        "centred, one 38.4 px row: {loading:?} in {view:?}"
    );
    assert!(
        (loading.top() - view.top()).as_f32() - 80. <= ROUNDING,
        "under the column's top padding: {loading:?}"
    );
    let first = in_view(&harness, cx);

    // The reader moves on while the page is on its way: where they are
    // when it lands is held, not where they were when it was asked for.
    wheel(&harness, -250., cx);
    wheel(&harness, -250., cx);
    let moved = in_view(&harness, cx);
    assert_ne!(moved, first, "the reader moved");
    let release = gate.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        release.release();
    });
    finish(&harness, cx);
    assert_eq!(harness.server.requests_to(&path).len(), 1);
    assert!(loading_row(&harness, cx).is_none(), "the loading row goes");
    let landed = in_view(&harness, cx);
    assert_held(&moved, &landed);
    assert_in_order(&landed);
    assert_eq!(
        older_requests(&harness),
        [CURSORS[0]],
        "scrolling down asks for no more"
    );
}

#[gpui_kit::test]
fn every_page_reads_once_up_to_the_start_and_then_nothing_more(cx: &mut TestAppContext) {
    let harness = open_paged(cx);
    focus_transcript(&harness, cx);
    for (at, cursor) in CURSORS.iter().enumerate() {
        press(&harness, "home", cx);
        let before = in_view(&harness, cx);
        finish(&harness, cx);
        assert_eq!(older_requests(&harness), CURSORS[..=at], "page {}", at + 2);
        let after = in_view(&harness, cx);
        assert_held(&before, &after);
        assert_in_order(&after);
        let _ = cursor;
    }
    for key in ["home", "pageup", "up", "ctrl-home"] {
        press(&harness, key, cx);
        finish(&harness, cx);
    }
    wheel(&harness, 400., cx);
    finish(&harness, cx);
    assert_eq!(
        older_requests(&harness),
        CURSORS,
        "none after has_more false"
    );
    assert!(loading_row(&harness, cx).is_none());

    // The start shows at the top, then every row once, in order.
    let top = in_view(&harness, cx);
    let view = view(&harness, cx);
    assert_eq!(top.first().map(|(label, _)| label.as_str()), Some("[u0]"));
    assert!(
        (top[0].1 - 80.).abs() <= ROUNDING,
        "under the top padding: {top:?}"
    );
    let mut seen: Vec<(String, f32)> = Vec::new();
    for _ in 0..400 {
        for row in in_view(&harness, cx) {
            if seen
                .last()
                .is_none_or(|(last, _)| order_of(last) < order_of(&row.0))
            {
                seen.push(row);
            } else {
                assert!(
                    seen.iter().any(|(label, _)| *label == row.0),
                    "{} out of order after {:?}",
                    row.0,
                    seen.last()
                );
            }
        }
        if seen.last().is_some_and(|(label, _)| label == "[a123]") {
            break;
        }
        wheel(&harness, -(view.size.height.as_f32() / 2.), cx);
    }
    let turns = seen
        .iter()
        .filter(|(label, _)| label.starts_with("[u"))
        .count();
    assert_eq!(turns, 124, "every turn once: {seen:?}");
    assert_eq!(
        older_requests(&harness),
        CURSORS,
        "reading down asks for nothing"
    );
}

#[gpui_kit::test]
fn a_failed_page_keeps_the_rows_and_the_position_and_is_not_asked_again(cx: &mut TestAppContext) {
    for failure in [
        "synthetic_502_bad_gateway.http",
        "items_malformed_cursor.http",
        "items_stale_cursor.http",
    ] {
        let harness = open_paged(cx);
        harness
            .server
            .set_route(&older_path(CURSORS[0]), &[failure]);
        let (before, after) = wheel_up_until_a_page_lands(&harness, cx);
        assert_eq!(after, before, "{failure}: the rows stay where they were");
        assert!(loading_row(&harness, cx).is_none());
        focus_transcript(&harness, cx);
        for key in ["home", "pageup", "up", "home"] {
            press(&harness, key, cx);
            finish(&harness, cx);
        }
        wheel(&harness, 400., cx);
        finish(&harness, cx);
        assert_eq!(
            older_requests(&harness),
            [CURSORS[0]],
            "{failure}: asked once, never again"
        );
        assert!(
            loading_row(&harness, cx).is_none(),
            "{failure}: shows nothing"
        );
        drop(harness);
    }
}

#[gpui_kit::test]
fn the_position_holds_in_the_smallest_window_and_in_arabic(cx: &mut TestAppContext) {
    let harness = open(ARABIC, (720., 480.), cx);
    let (before, after) = wheel_up_until_a_page_lands(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);
    assert_held(&before, &after);
    assert_in_order(&after);
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    assert_eq!(
        loading_row(&harness, cx).map(|(label, _)| label),
        Some("جارٍ تحميل الرسائل السابقة…".to_owned())
    );
    finish(&harness, cx);
}

fn stream_path() -> String {
    format!("/v1/sessions/{SESSION}/stream")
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
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the transcript did not settle: {:?}", in_view(harness, cx));
}

/// Lets the page take what the stream sent for a while, drawing as it goes.
fn take_stream(harness: &Harness, cx: &mut TestAppContext) {
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(2));
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        cx.update_window(harness.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

fn event(name: &str, data: serde_json::Value) -> String {
    format!("event: {name}\ndata: {data}\n\n")
}

/// The events of a turn `n` the session streams: the question taken,
/// the reply growing a word at a time, then finished.
fn turn_events(n: usize) -> Vec<String> {
    let response = format!("resp-live-{n}");
    let words: Vec<String> = (0..12)
        .map(|word| {
            if word == 0 {
                format!("[a{n}] Live")
            } else {
                format!(" word {word} of the reply, long enough to wrap the line in a while.")
            }
        })
        .collect();
    let mut events = vec![
        event(
            "session.input.consumed",
            serde_json::json!({
                "type": "session.input.consumed",
                "data": {
                    "item_id": format!("live-user-{n}"),
                    "type": "message",
                    "data": {
                        "role": "user",
                        "content": [{"type": "input_text", "text": format!("[u{n}] Live question {n}")}],
                    },
                },
            }),
        ),
        event(
            "session.status",
            serde_json::json!({"type": "session.status", "status": "running", "response_id": null}),
        ),
        event(
            "response.in_progress",
            serde_json::json!({"type": "response.in_progress", "response": {"id": response, "status": "in_progress"}}),
        ),
    ];
    events.extend(words.iter().map(|delta| {
        event(
            "response.output_text.delta",
            serde_json::json!({"type": "response.output_text.delta", "delta": delta, "message_id": null, "index": null}),
        )
    }));
    events.push(event(
        "response.output_item.done",
        serde_json::json!({
            "type": "response.output_item.done",
            "item": {
                "id": format!("live-reply-{n}"),
                "response_id": response,
                "type": "message",
                "status": "completed",
                "role": "assistant",
                "content": [{"type": "output_text", "text": words.concat()}],
            },
        }),
    ));
    events.push(event(
        "response.completed",
        serde_json::json!({"type": "response.completed", "response": {"id": response, "status": "completed"}}),
    ));
    events.push(event(
        "session.status",
        serde_json::json!({"type": "session.status", "status": "idle", "response_id": response}),
    ));
    events
}

fn send(harness: &Harness, events: &[String]) {
    for event in events {
        harness.server.streams().send(&stream_path(), event);
    }
}

/// Whether the transcript shows its newest row, its foot at the view's
/// foot.
fn at_latest(harness: &Harness, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let view = window.find("transcript-rows").bounds();
        window
            .try_find("transcript-entry-footer")
            .is_some_and(|footer| (footer.bounds().bottom() - view.bottom()).abs() <= px(ROUNDING))
    })
    .unwrap()
}

/// The label of every row in view, labelled or not, and whether the
/// loading row shows.
fn every_row(harness: &Harness, cx: &mut TestAppContext) -> (Vec<String>, bool) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let rows = window
            .within("transcript-rows")
            .find_all_by_role(Role::ListItem)
            .into_iter()
            .map(|row| row.label().unwrap_or_default().to_owned())
            .collect();
        (
            rows,
            window.try_find("transcript-loading-earlier").is_some(),
        )
    })
    .unwrap()
}

/// Runs one task at a time until the older page after `cursor` was
/// answered, the page not yet taken; a thread releases the server's gate
/// once the request waits at it.
fn answer_held_page(harness: &Harness, cursor: &str, cx: &mut TestAppContext) {
    let path = older_path(cursor);
    let gate = harness.server.hold(&path);
    let release = gate.clone();
    std::thread::spawn(move || {
        while !release.waiting() {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(100));
        release.release();
    });
    for _ in 0..10_000 {
        if !harness.server.requests_to(&path).is_empty() {
            return;
        }
        assert!(cx.executor().tick(), "the page was never asked for");
    }
    panic!("the page was never asked for");
}

/// Reads the transcript from its top down to its newest reply, each row
/// in view once, and asserts every row reads in order.
fn read_down(harness: &Harness, last: &str, cx: &mut TestAppContext) -> Rows {
    let view = view(harness, cx);
    let mut seen: Rows = Vec::new();
    for _ in 0..400 {
        for row in in_view(harness, cx) {
            if seen
                .last()
                .is_none_or(|(last, _)| order_of(last) < order_of(&row.0))
            {
                seen.push(row);
            } else {
                assert!(
                    seen.iter().any(|(label, _)| *label == row.0),
                    "{} out of order after {:?}",
                    row.0,
                    seen.last()
                );
            }
        }
        if seen.last().is_some_and(|(label, _)| label == last) {
            return seen;
        }
        wheel(harness, -(view.size.height.as_f32() / 2.), cx);
    }
    panic!("{last} never came: {seen:?}");
}

#[gpui_kit::test]
fn live_text_and_new_items_do_not_move_a_reader_browsing_history(cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    let (_, landed) = wheel_up_until_a_page_lands(&harness, cx);
    let reading = in_view(&harness, cx);
    assert_held(&landed, &reading);

    // The held page: a new turn streams in below, word by word.
    for event in turn_events(124) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
        assert_eq!(in_view(&harness, cx), reading, "the reader stays put");
    }

    // The reader moves on, which lets go of the hold; the next turn
    // streams in.
    wheel(&harness, -300., cx);
    finish(&harness, cx);
    let reading = in_view(&harness, cx);
    for event in turn_events(125) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
        assert_eq!(in_view(&harness, cx), reading, "the reader stays put");
    }
    assert!(!at_latest(&harness, cx));

    // Both turns came, after the newest reply read.
    focus_transcript(&harness, cx);
    press(&harness, "end", cx);
    finish(&harness, cx);
    let newest = in_view(&harness, cx);
    let labels: Vec<&str> = newest.iter().map(|(label, _)| label.as_str()).collect();
    assert!(
        labels.ends_with(&["[u124]", "[a124]", "[u125]", "[a125]"]),
        "{newest:?}"
    );
    assert_in_order(&newest);
}

#[gpui_kit::test]
fn an_older_page_that_lands_while_a_reply_streams_holds_the_reader(cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    focus_transcript(&harness, cx);
    let path = older_path(CURSORS[0]);
    let gate = harness.server.hold(&path);
    press(&harness, "home", cx);
    wheel(&harness, -250., cx);
    wheel(&harness, -250., cx);
    let reading = in_view(&harness, cx);
    assert!(
        loading_row(&harness, cx).is_none(),
        "out of view mid-scroll"
    );

    // The reply streams while the page is on its way, and goes on after
    // it landed.
    let events = turn_events(124);
    send(&harness, &events[..6]);
    let (stream, release) = (harness.server.streams().clone(), gate.clone());
    let rest = events[6..].to_vec();
    let sender = std::thread::spawn(move || {
        for (at, event) in rest.iter().enumerate() {
            if at == 2 {
                release.release();
            }
            stream.send(&stream_path(), event);
            std::thread::sleep(Duration::from_millis(15));
        }
    });
    for _ in 0..8 {
        take_stream(&harness, cx);
        assert_held(&reading, &in_view(&harness, cx));
        assert_in_order(&in_view(&harness, cx));
    }
    sender.join().unwrap();
    take_stream(&harness, cx);
    assert_eq!(harness.server.requests_to(&path).len(), 1, "the page came");
    assert!(loading_row(&harness, cx).is_none());
    let landed = in_view(&harness, cx);
    assert_held(&reading, &landed);
    assert_in_order(&landed);

    focus_transcript(&harness, cx);
    press(&harness, "end", cx);
    finish(&harness, cx);
    let newest = in_view(&harness, cx);
    assert_eq!(
        newest.last().map(|(label, _)| label.as_str()),
        Some("[a124]"),
        "the reply came whole: {newest:?}"
    );
}

#[gpui_kit::test]
fn the_view_follows_the_newest_reply_at_the_bottom_after_older_pages_landed(
    cx: &mut TestAppContext,
) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    assert!(at_latest(&harness, cx), "it opens at its newest row");

    // The reader asks for the older page and goes back to the newest row
    // before it lands: the view still rides the bottom.
    focus_transcript(&harness, cx);
    let gate = harness.server.hold(&older_path(CURSORS[0]));
    press(&harness, "home", cx);
    press(&harness, "end", cx);
    let release = gate.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        release.release();
    });
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);
    assert!(at_latest(&harness, cx), "the page landed above");
    for event in turn_events(124) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
        assert!(at_latest(&harness, cx), "{:?}", in_view(&harness, cx));
    }

    // A page lands with the reader at the top; the reader wheels back
    // down to the newest row, and the view rides the bottom again.
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), CURSORS[..2]);
    assert!(!at_latest(&harness, cx));
    for _ in 0..400 {
        if at_latest(&harness, cx) {
            break;
        }
        wheel(&harness, -2000., cx);
        finish(&harness, cx);
    }
    assert!(at_latest(&harness, cx));
    for event in turn_events(125) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
        assert!(at_latest(&harness, cx), "{:?}", in_view(&harness, cx));
    }
    let newest = in_view(&harness, cx);
    assert_eq!(
        newest.last().map(|(label, _)| label.as_str()),
        Some("[a125]")
    );
}

#[gpui_kit::test]
fn an_item_the_stream_showed_and_an_older_page_holds_reads_once_in_its_place(
    cx: &mut TestAppContext,
) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    // The stream names a reply of the second page, older than every item
    // read: it shows after the newest.
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v0.24.0/synthetic_items_paged_2.http"),
    )
    .unwrap();
    let page: serde_json::Value = serde_json::from_str(raw.split_once("\n\n").unwrap().1).unwrap();
    let reply = page["data"][2].clone();
    assert!(
        reply["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("[a85]")
    );
    send(
        &harness,
        &[event(
            "response.output_item.done",
            serde_json::json!({"type": "response.output_item.done", "item": reply}),
        )],
    );
    settle(&harness, cx, |harness, cx| {
        in_view(harness, cx).last().map(|(label, _)| label.as_str()) == Some("[a85]")
    });

    focus_transcript(&harness, cx);
    for at in 0..CURSORS.len() {
        press(&harness, "home", cx);
        finish(&harness, cx);
        assert_eq!(older_requests(&harness), CURSORS[..=at]);
    }
    press(&harness, "home", cx);
    finish(&harness, cx);
    let seen = read_down(&harness, "[a123]", cx);
    let labels: Vec<&str> = seen.iter().map(|(label, _)| label.as_str()).collect();
    let at = labels.iter().position(|label| *label == "[a85]").unwrap();
    assert_eq!(labels[at - 1..=at + 1], ["[u85]", "[a85]", "[u86]"]);
    assert_eq!(
        labels
            .iter()
            .filter(|label| label.starts_with("[u"))
            .count(),
        124
    );
    assert_eq!(labels.last(), Some(&"[a123]"), "nothing after the newest");
    focus_transcript(&harness, cx);
    press(&harness, "end", cx);
    finish(&harness, cx);
    assert_eq!(
        in_view(&harness, cx)
            .last()
            .map(|(label, _)| label.as_str()),
        Some("[a123]")
    );
}

#[gpui_kit::test]
fn a_page_for_a_session_no_longer_open_is_dropped(cx: &mut TestAppContext) {
    let harness = open_paged(cx);
    let other = format!("session-row-{OTHER}");
    let back = format!("session-row-{SESSION}");
    let click = |row: &String, cx: &mut TestAppContext| {
        let row = row.clone();
        cx.update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            window.click(SharedString::from(row.clone()), cx);
        })
        .unwrap();
        finish(&harness, cx);
    };
    click(&other, cx);
    let opened = every_row(&harness, cx);
    assert!(!opened.0.is_empty());
    click(&back, cx);

    // The page waits at the server; the reader opens the other session
    // before the answer is taken.
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    answer_held_page(&harness, CURSORS[0], cx);
    click(&other, cx);
    for _ in 0..3 {
        finish(&harness, cx);
    }
    assert_eq!(
        every_row(&harness, cx),
        opened,
        "the other session is untouched"
    );

    // Back on the paged session: it opens anew at its newest page, and
    // the first older page is the one asked for again.
    click(&back, cx);
    assert_eq!(
        in_view(&harness, cx)
            .last()
            .map(|(label, _)| label.as_str()),
        Some("[a123]")
    );
    let (before, after) = wheel_up_until_a_page_lands(&harness, cx);
    assert_held(&before, &after);
    assert_eq!(older_requests(&harness), [CURSORS[0], CURSORS[0]]);
}

/// Ends the stream on purpose and runs one task at a time until the
/// session was read again, its new reading not yet taken.
fn end_stream_until_read_again(harness: &Harness, cx: &mut TestAppContext) {
    let slim = support::slim_path(SESSION);
    let reads = harness.server.requests_to(&slim).len();
    let start = cx.executor().now();
    send(harness, &["data: [DONE]\n\n".to_owned()]);
    let mut loops = 0;
    for _ in 0..10_000 {
        loops += 1;
        if harness.server.requests_to(&slim).len() > reads {
            break;
        }
        // The clock moves without running what it makes ready: one task
        // at a time runs after it.
        cx.executor()
            .dispatcher()
            .as_test()
            .expect("the test dispatcher")
            .scheduler()
            .clock()
            .advance(omnigent_native::transcript::STREAM_POLL);
        std::thread::sleep(Duration::from_millis(1));
        while harness.server.requests_to(&slim).len() == reads && cx.executor().tick() {}
    }
    eprintln!(
        "DBG end_stream loops={loops} fake={:?} reads={} old={:?} loading={:?}",
        cx.executor().now().saturating_duration_since(start),
        harness.server.requests_to(&slim).len(),
        older_requests(harness),
        loading_row(harness, cx)
    );
    assert_eq!(
        harness.server.requests_to(&slim).len(),
        reads + 1,
        "read again"
    );
}

#[gpui_kit::test(iterations = 4)]
fn a_page_asked_for_while_the_session_is_read_again_lands_in_place(cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);

    // The stream ends: the session is read again from its newest page.
    // Before that reading is taken, the reader asks for the next older
    // page of the transcript shown.
    end_stream_until_read_again(&harness, cx);
    press(&harness, "home", cx);
    for _ in 0..3 {
        finish(&harness, cx);
    }

    // The new reading kept the page read before and its cursor: the page
    // asked for meanwhile still follows the oldest row and lands above
    // it, and the next one is the last.
    assert_eq!(older_requests(&harness), [CURSORS[0], CURSORS[1]]);
    assert_in_order(&in_view(&harness, cx));
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), CURSORS);
    press(&harness, "home", cx);
    finish(&harness, cx);
    let seen = read_down(&harness, "[a123]", cx);
    let turns = seen
        .iter()
        .filter(|(label, _)| label.starts_with("[u"))
        .count();
    assert_eq!(turns, 124, "every turn once, no gap: {seen:?}");
    assert_eq!(older_requests(&harness), CURSORS);
}

#[gpui_kit::test(iterations = 2)]
fn a_page_whose_cursor_the_new_reading_no_longer_holds_is_dropped(cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);

    // A whole newest page of turns came while the stream was down: the
    // new reading shares no item with the rows shown, so what was read
    // before cannot join it without a gap.
    let newest = newest_page_with(124..174);
    harness
        .server
        .set_json(&support::newest_page_path(SESSION), &newest);
    end_stream_until_read_again(&harness, cx);
    eprintln!("DBG before press {:?}", older_requests(&harness));
    press(&harness, "home", cx);
    eprintln!(
        "DBG after press {:?} loading={:?} view={:?}",
        older_requests(&harness),
        loading_row(&harness, cx),
        in_view(&harness, cx).first().map(|(l, _)| l.clone())
    );
    for i in 0..3 {
        finish(&harness, cx);
        eprintln!(
            "DBG finish {i} {:?} loading={:?} view={:?}",
            older_requests(&harness),
            loading_row(&harness, cx),
            in_view(&harness, cx).first().map(|(l, _)| l.clone())
        );
    }
    assert_eq!(older_requests(&harness), [CURSORS[0], CURSORS[1]]);
    let top = in_view(&harness, cx);
    assert!(
        top.iter().all(|(label, _)| order_of(label) >= (124, 0)),
        "only the new reading, the late page dropped: {top:?}"
    );
    assert_in_order(&top);
}

/// A body of a fixture page, as JSON.
fn fixture_json(name: &str) -> serde_json::Value {
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/v0.24.0")
            .join(name),
    )
    .unwrap();
    serde_json::from_str(raw.split_once("\n\n").unwrap().1).unwrap()
}

/// A message item of a turn the tests add.
fn message(id: String, response: String, role: &str, text: String, at: usize) -> serde_json::Value {
    let part = if role == "user" {
        "input_text"
    } else {
        "output_text"
    };
    serde_json::json!({
        "id": id,
        "response_id": response,
        "type": "message",
        "status": "completed",
        "created_at": 1_797_200_000 + at,
        "role": role,
        "content": [{"type": part, "text": text}],
    })
}

/// The paged session's newest page once `turns` more turns came after
/// `[a123]`: still 100 items, newest first.
fn newest_page_with(turns: std::ops::Range<usize>) -> String {
    let mut page = fixture_json("synthetic_items_paged_newest.http");
    let data = page["data"].as_array_mut().unwrap();
    for n in turns {
        data.insert(
            0,
            message(
                format!("7b{n:030x}"),
                format!("turn-new-{n}"),
                "user",
                format!("[u{n}] Question {n} after the stream"),
                2 * n,
            ),
        );
        data.insert(
            0,
            message(
                format!("7c{n:030x}"),
                format!("resp-new-{n}"),
                "assistant",
                format!("[a{n}] Answer {n} after the stream."),
                2 * n + 1,
            ),
        );
    }
    data.truncate(100);
    let (first, last) = (data[0]["id"].clone(), data[99]["id"].clone());
    page["first_id"] = first;
    page["last_id"] = last;
    page.to_string()
}

/// Waits until the session was read again `reads` times in all and its
/// reading shows.
fn read_again(harness: &Harness, reads: usize, cx: &mut TestAppContext) {
    let slim = support::slim_path(SESSION);
    settle(harness, cx, |harness, _| {
        harness.server.requests_to(&slim).len() >= reads
    });
    for _ in 0..3 {
        take_stream(harness, cx);
        finish(harness, cx);
    }
}

#[gpui_kit::test]
fn reading_the_session_again_keeps_the_pages_read_and_the_reader_in_place(cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);
    // The reader reads on in the page read, then the stream ends on
    // purpose while a turn came: the session is read again.
    wheel(&harness, -700., cx);
    finish(&harness, cx);
    let reading = in_view(&harness, cx);
    assert!(!at_latest(&harness, cx), "reading history: {reading:?}");
    harness.server.set_json(
        &support::newest_page_path(SESSION),
        &newest_page_with(124..125),
    );
    send(&harness, &["data: [DONE]\n\n".to_owned()]);
    read_again(&harness, 2, cx);
    assert_eq!(in_view(&harness, cx), reading, "the reader stays put");

    // The page read stays, so the next older page is the next one, and
    // the transcript reads whole from the start to the new turn.
    press(&harness, "home", cx);
    finish(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), CURSORS);
    press(&harness, "home", cx);
    finish(&harness, cx);
    let seen = read_down(&harness, "[a124]", cx);
    let turns = seen
        .iter()
        .filter(|(label, _)| label.starts_with("[u"))
        .count();
    assert_eq!(turns, 125, "every turn once, no gap: {seen:?}");
}

/// The last entry, under the newest row, as drawn.
fn footer(harness: &Harness, cx: &mut TestAppContext) -> Bounds<Pixels> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("transcript-entry-footer").bounds()
    })
    .unwrap()
}

/// The column ends in the latest turn's spacer, one row gap under the
/// newest row above the column's foot, while nothing else shows under it
/// (spec #19's `LatestTurnSpacer`, in the list's footer entry, M12-4).
#[gpui_kit::test]
fn the_newest_row_is_followed_by_the_latest_turns_spacer(cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    assert!(at_latest(&harness, cx));
    assert_eq!(footer(&harness, cx).size.height, px(16. + 24.));
    for event in turn_events(124) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
    }
    assert!(at_latest(&harness, cx));
    assert_eq!(footer(&harness, cx).size.height, px(16. + 24.));
}

/// How the session is read again under a reader of history.
#[derive(Clone, Copy)]
enum ReadAgain {
    /// The stream is lost without [DONE]: it is opened again and the
    /// session caught up (spec #13).
    Lost,
    /// Ctrl+R reopens the session (View > Reload).
    Reload,
}

/// The reader reads in the older page read when the session is read
/// again `how` while a turn came: the pages read stay, the reader stays
/// put, the paging goes on from the next older page and the whole
/// transcript reads in order, every turn once (M12-2).
fn read_again_under_a_reader_of_history(how: ReadAgain, cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);
    wheel(&harness, -700., cx);
    finish(&harness, cx);
    let reading = in_view(&harness, cx);
    assert!(!at_latest(&harness, cx), "reading history: {reading:?}");
    harness.server.set_json(
        &support::newest_page_path(SESSION),
        &newest_page_with(124..125),
    );
    match how {
        ReadAgain::Lost => harness.server.streams().end(&stream_path()),
        ReadAgain::Reload => press(&harness, "ctrl-r", cx),
    }
    read_again(&harness, 2, cx);
    assert_eq!(
        harness.server.requests_to(&stream_path()).len(),
        2,
        "a new stream was opened"
    );
    let notice = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("transcript-stream-ended").is_some()
        })
        .unwrap();
    assert!(!notice, "nothing shows the recovery");
    assert_eq!(in_view(&harness, cx), reading, "the reader stays put");

    // The stream opened again follows on: the next turn streams in below
    // the reader, who does not move.
    for event in turn_events(125) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
    }
    assert_eq!(in_view(&harness, cx), reading, "the reader stays put");

    // The page read stays, so the next older page is the next one, and
    // the transcript reads whole from the start to the streamed turn.
    press(&harness, "home", cx);
    finish(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), CURSORS);
    press(&harness, "home", cx);
    finish(&harness, cx);
    let seen = read_down(&harness, "[a125]", cx);
    let turns = seen
        .iter()
        .filter(|(label, _)| label.starts_with("[u"))
        .count();
    assert_eq!(turns, 126, "every turn once, no gap: {seen:?}");
}

#[gpui_kit::test]
fn a_lost_stream_caught_up_keeps_the_pages_read_and_the_reader_in_place(cx: &mut TestAppContext) {
    read_again_under_a_reader_of_history(ReadAgain::Lost, cx);
}

#[gpui_kit::test]
fn reload_keeps_the_pages_read_and_the_reader_in_place(cx: &mut TestAppContext) {
    read_again_under_a_reader_of_history(ReadAgain::Reload, cx);
}

/// Clicks the message box and sends `text` with Enter.
fn send_message(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click("composer-input", cx);
        window.input(&text, cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_message_sent_after_the_stream_ended_keeps_a_reader_of_history_in_place(
    cx: &mut TestAppContext,
) {
    let harness = open_session(
        Opening {
            send: Some("send_text_accepted.http"),
            ..Opening::default()
        },
        cx,
    );
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    let reading = in_view(&harness, cx);
    // The server closes the stream on purpose (a stream lost otherwise is
    // opened again at once, spec #13), and the session is read again.
    send(&harness, &["data: [DONE]\n\n".to_owned()]);
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 0
    });
    read_again(&harness, 2, cx);
    assert_eq!(in_view(&harness, cx), reading, "the reader stays put");
    // The message the server takes opens the stream again, and the
    // session is read again with its new turn.
    harness.server.set_json(
        &support::newest_page_path(SESSION),
        &newest_page_with(124..125),
    );
    send_message(&harness, "Go on", cx);
    read_again(&harness, 3, cx);
    assert_eq!(in_view(&harness, cx), reading, "the reader stays put");

    // Back at the newest row, the new turn shows there and the next one
    // streams in under the reader.
    focus_transcript(&harness, cx);
    press(&harness, "end", cx);
    finish(&harness, cx);
    assert!(at_latest(&harness, cx));
    assert_eq!(
        in_view(&harness, cx)
            .last()
            .map(|(label, _)| label.as_str()),
        Some("[a124]")
    );
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path()) == 1
    });
    for event in turn_events(125) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
        assert!(at_latest(&harness, cx), "{:?}", in_view(&harness, cx));
    }
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(
        older_requests(&harness),
        CURSORS[..2],
        "the page read stays"
    );
}

/// The label of the labelled row right above the entry `id`.
fn row_above(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = id.to_owned();
    let top = cx
        .update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            window.find(SharedString::from(id.clone())).bounds().top()
        })
        .unwrap();
    let view = view(harness, cx);
    in_view(harness, cx)
        .into_iter()
        .rfind(|(_, y)| view.top() + px(*y) < top)
        .map(|(label, _)| label)
}

const FAILED_SEND: &str = "transcript-entry-send-failed-0";

#[gpui_kit::test]
fn a_send_failure_stays_under_its_row_when_the_session_is_read_again(cx: &mut TestAppContext) {
    let harness = open_session(
        Opening {
            send: Some("send_runner_unavailable_503.http"),
            ..Opening::default()
        },
        cx,
    );
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    press(&harness, "end", cx);
    finish(&harness, cx);
    send_message(&harness, "Run the tests", cx);
    finish(&harness, cx);
    assert_eq!(
        row_above(&harness, FAILED_SEND, cx).as_deref(),
        Some("[a123]")
    );

    harness.server.set_json(
        &support::newest_page_path(SESSION),
        &newest_page_with(124..125),
    );
    send(&harness, &["data: [DONE]\n\n".to_owned()]);
    read_again(&harness, 2, cx);
    assert!(at_latest(&harness, cx), "a reader at the bottom follows");
    assert_eq!(
        in_view(&harness, cx)
            .last()
            .map(|(label, _)| label.as_str()),
        Some("[a124]")
    );
    assert_eq!(
        row_above(&harness, FAILED_SEND, cx).as_deref(),
        Some("[a123]"),
        "the failure stays under the row it followed"
    );
}

// ---- A long agent turn ----

/// The items of a session with one long agent turn, oldest first: the
/// question, then 200 steps of a note and a shell call with its output
/// under one response, then ten short turns.
fn long_turn_items() -> Vec<serde_json::Value> {
    let mut items = vec![message(
        format!("7d{:030x}", 0),
        "turn-long".into(),
        "user",
        "[u0] Run the long job".into(),
        0,
    )];
    let at = |items: &Vec<serde_json::Value>| 1_797_300_000 + items.len();
    for step in 0..200 {
        let id = format!("7d{:030x}", items.len());
        let created = at(&items);
        items.push(serde_json::json!({
            "id": id, "response_id": "resp-long", "type": "message", "status": "completed",
            "created_at": created, "role": "assistant",
            "content": [{"type": "output_text", "text": format!("[n{step}] Step {step}: the next part of the job.")}],
        }));
        let id = format!("7d{:030x}", items.len());
        let created = at(&items);
        items.push(serde_json::json!({
            "id": id, "response_id": "resp-long", "type": "function_call", "status": "completed",
            "created_at": created, "name": "sys_os_shell",
            "arguments": format!("{{\"command\": \"make step-{step}\"}}"),
            "call_id": format!("call_long_{step}"),
        }));
        let id = format!("7d{:030x}", items.len());
        let created = at(&items);
        items.push(serde_json::json!({
            "id": id, "response_id": "resp-long", "type": "function_call_output", "status": "completed",
            "created_at": created, "call_id": format!("call_long_{step}"),
            "output": "{\"stdout\": \"ok\\n\", \"stderr\": \"\", \"exit_code\": 0}",
        }));
    }
    for n in 1..=10 {
        let len = items.len();
        items.push(message(
            format!("7d{len:030x}"),
            format!("turn-short-{n}"),
            "user",
            format!("[u{n}] Short question {n}"),
            len,
        ));
        let len = items.len();
        items.push(message(
            format!("7d{len:030x}"),
            format!("resp-short-{n}"),
            "assistant",
            format!("[a{n}] Short answer {n}."),
            len,
        ));
    }
    items
}

/// Serves `items` (oldest first) as pages of 100, newest first, and says
/// the newest page.
fn serve_pages(server: Option<&FixtureServer>, items: &[serde_json::Value]) -> String {
    let mut newest = String::new();
    let mut end = items.len();
    while end > 0 {
        let start = end.saturating_sub(100);
        let data: Vec<serde_json::Value> = items[start..end].iter().rev().cloned().collect();
        let page = serde_json::json!({
            "object": "list",
            "first_id": data[0]["id"],
            "last_id": data[data.len() - 1]["id"],
            "has_more": start > 0,
            "data": data,
        })
        .to_string();
        if end == items.len() {
            newest = page;
        } else if let Some(server) = server {
            let after = items[end]["id"].as_str().unwrap();
            server.set_json(&older_path(after), &page);
        }
        end = start;
    }
    newest
}

fn open_long_turn(send: Option<&'static str>, cx: &mut TestAppContext) -> Harness {
    let items = long_turn_items();
    let harness = open_session(
        Opening {
            newest: Some(serve_pages(None, &items)),
            send,
            ..Opening::default()
        },
        cx,
    );
    serve_pages(Some(&harness.server), &items);
    harness
}

#[gpui_kit::test]
fn a_page_of_a_long_turn_that_shows_new_notes_ends_the_read(cx: &mut TestAppContext) {
    let harness = open_long_turn(None, cx);
    assert_eq!(
        in_view(&harness, cx)
            .last()
            .map(|(label, _)| label.as_str()),
        Some("[a10]")
    );
    let (before, after) = wheel_up_until_a_page_lands(&harness, cx);
    for _ in 0..3 {
        finish(&harness, cx);
    }
    assert_eq!(
        older_requests(&harness).len(),
        1,
        "the page showed the turn's earlier notes: nothing more is read"
    );
    assert_held(&before, &after);
}

#[gpui_kit::test]
fn an_older_page_that_takes_a_streamed_row_back_into_its_turn_keeps_the_failure_in_place(
    cx: &mut TestAppContext,
) {
    let harness = open_long_turn(Some("send_runner_unavailable_503.http"), cx);
    // The stream names a call of the long turn that only an older page
    // holds: it shows after the newest reply.
    let items = long_turn_items();
    let call = items
        .iter()
        .rev()
        .skip(130)
        .find(|item| item["type"] == "function_call")
        .unwrap()
        .clone();
    send(
        &harness,
        &[event(
            "response.output_item.done",
            serde_json::json!({"type": "response.output_item.done", "item": call}),
        )],
    );
    take_stream(&harness, cx);
    send_message(&harness, "Run the tests", cx);
    finish(&harness, cx);
    assert!(at_latest(&harness, cx));

    // The page that holds the call takes it back into its turn.
    wheel_up_until_a_page_lands(&harness, cx);
    focus_transcript(&harness, cx);
    press(&harness, "end", cx);
    finish(&harness, cx);
    assert_eq!(
        row_above(&harness, FAILED_SEND, cx).as_deref(),
        Some("[a10]"),
        "the failure stays under the newest reply"
    );
}

#[gpui_kit::test]
fn a_newest_page_that_shows_nothing_reads_the_older_one(cx: &mut TestAppContext) {
    let data: Vec<serde_json::Value> = (0..100)
        .map(|n| {
            serde_json::json!({
                "id": format!("7e{n:030x}"),
                "response_id": "resp-thinking",
                "type": "reasoning",
                "status": "completed",
                "created_at": 1_797_400_000 + n,
                "summary": [],
            })
        })
        .rev()
        .collect();
    let newest = serde_json::json!({
        "object": "list",
        "first_id": data[0]["id"],
        "last_id": CURSORS[0],
        "has_more": true,
        "data": data,
    });
    let harness = open_session(
        Opening {
            live: false,
            newest: Some(newest.to_string()),
            ..Opening::default()
        },
        cx,
    );
    for _ in 0..3 {
        finish(&harness, cx);
    }
    let empty = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("transcript-empty").is_some()
        })
        .unwrap();
    assert!(!empty, "not an empty session");
    assert_eq!(older_requests(&harness), [CURSORS[0]]);
    let shown = in_view(&harness, cx);
    assert!(
        shown.iter().any(|(label, _)| label == "[u86]"),
        "the older page shows: {shown:?}"
    );
}

/// The control in the transcript that has the keyboard, by its id, with
/// its bounds.
fn focused_control(harness: &Harness, cx: &mut TestAppContext) -> Option<(String, Bounds<Pixels>)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("transcript-rows")
            .elements()
            .into_iter()
            .find(|found| found.focused() == Some(true))
            .map(|found| {
                let name = match found.path().last() {
                    Some(gpui_kit::ElementId::Name(name)) => name.to_string(),
                    other => format!("{other:?}"),
                };
                (name, found.bounds())
            })
    })
    .unwrap()
}

fn tab(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| window.press("tab", cx))
        .unwrap();
    finish(harness, cx);
}

#[gpui_kit::test]
fn tab_brings_each_copy_it_reaches_into_view_after_an_older_page_landed(cx: &mut TestAppContext) {
    let harness = open_paged(cx);
    focus_transcript(&harness, cx);
    press(&harness, "home", cx);
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);
    let view = view(&harness, cx);
    let mut revealed = 0;
    for _ in 0..40 {
        tab(&harness, cx);
        let Some((id, bounds)) = focused_control(&harness, cx) else {
            continue;
        };
        if !id.contains("copy") {
            continue;
        }
        assert!(
            bounds.top() >= view.top() + px(48.) && bounds.bottom() <= view.bottom(),
            "{id} is scrolled into view: {bounds:?} in {view:?}"
        );
        revealed += 1;
    }
    assert!(revealed > 0, "Tab reached a Copy");
}

#[gpui_kit::test]
fn a_fold_opened_from_the_keyboard_after_an_older_page_landed_comes_to_the_top(
    cx: &mut TestAppContext,
) {
    let harness = open_paged(cx);
    focus_transcript(&harness, cx);
    // At the top, the older page asked for and not yet read, the reader
    // tabs to a fold in view.
    press(&harness, "home", cx);
    let view = view(&harness, cx);
    let mut toggle = None;
    for _ in 0..20 {
        cx.update_window(harness.window, |_, window, cx| {
            window.press("tab", cx);
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
        if let Some((id, bounds)) = focused_control(&harness, cx)
            && id.starts_with("transcript-row-")
            && id.ends_with("-toggle")
            && bounds.top() > view.top() + px(300.)
        {
            toggle = Some(id);
            break;
        }
    }
    let toggle = toggle.expect("Tab reaches a fold low in the view");
    // The page lands with the fold holding the keyboard, then the reader
    // opens it.
    finish(&harness, cx);
    assert_eq!(older_requests(&harness), [CURSORS[0]]);
    assert!(focused_control(&harness, cx).is_some_and(|(id, _)| id == toggle));
    press(&harness, "enter", cx);
    for _ in 0..3 {
        finish(&harness, cx);
    }
    let row = toggle.trim_end_matches("-toggle").to_owned();
    let top = cx
        .update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            window.find(SharedString::from(row.clone())).bounds().top()
        })
        .unwrap();
    assert!(
        ((top - view.top()).as_f32() - 60.).abs() <= ROUNDING,
        "the opened fold sits under the header: {top:?} in {view:?}"
    );
}

#[gpui_kit::test]
fn a_reply_that_grows_at_the_bottom_of_a_long_session_is_followed(cx: &mut TestAppContext) {
    let harness = open_with(ENGLISH, (1440., 900.), true, cx);
    assert!(at_latest(&harness, cx));
    for event in turn_events(124) {
        send(&harness, &[event]);
        take_stream(&harness, cx);
        assert!(at_latest(&harness, cx), "{:?}", in_view(&harness, cx));
    }
    assert_eq!(
        in_view(&harness, cx)
            .last()
            .map(|(label, _)| label.as_str()),
        Some("[a124]")
    );
    assert!(
        older_requests(&harness).is_empty(),
        "following asks for nothing"
    );
}

// ---- Streaming into a long transcript ----

/// How many items the long session holds.
const LONG_ITEMS: usize = 5_200;

/// The text of the long session's item `index`: a question, then a reply
/// of one line, a long Markdown answer or a code block in turn, so rows
/// differ in height.
fn long_text(index: usize) -> String {
    let turn = index / 2;
    if index.is_multiple_of(2) {
        return format!("Question {turn:04}");
    }
    match turn % 3 {
        0 => format!("Answer {turn:04} in one line."),
        1 => {
            let mut text = format!("Answer {turn:04}, at length.\n\n");
            for paragraph in 0..6 {
                text.push_str(&format!(
                    "Paragraph {paragraph} of the answer goes on for a while, so that it wraps over more than one line of the column and makes the row tall.\n\n"
                ));
            }
            text
        }
        _ => format!(
            "Answer {turn:04} with code.\n\n```rust\n{}```",
            (0..12)
                .map(|line| format!("let value_{line} = {line};\n"))
                .collect::<String>()
        ),
    }
}

/// Every item of the long session in one newest page, newest first.
fn long_page() -> String {
    long_page_of(LONG_ITEMS)
}

/// A session of `count` items, as [`long_page`], in one newest page.
fn long_page_of(count: usize) -> String {
    let data: Vec<serde_json::Value> = (0..count)
        .rev()
        .map(|index| {
            let role = if index.is_multiple_of(2) {
                "user"
            } else {
                "assistant"
            };
            message(
                format!("7f{index:030x}"),
                format!("resp-longsession-{}", index / 2),
                role,
                long_text(index),
                index,
            )
        })
        .collect();
    serde_json::json!({
        "object": "list",
        "first_id": data[0]["id"],
        "last_id": data[data.len() - 1]["id"],
        "has_more": false,
        "data": data,
    })
    .to_string()
}

/// How long the page takes to take each event of a streamed turn and draw
/// it: sorted.
fn stream_frames(harness: &Harness, n: usize, cx: &mut TestAppContext) -> Vec<Duration> {
    let mut frames = Vec::new();
    for event in turn_events(n) {
        send(harness, &[event]);
        std::thread::sleep(Duration::from_millis(5));
        let started = std::time::Instant::now();
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        cx.update_window(harness.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        frames.push(started.elapsed());
    }
    frames.sort();
    frames
}

fn report(what: &str, frames: &[Duration]) {
    let mean = frames.iter().sum::<Duration>() / frames.len() as u32;
    eprintln!(
        "TIMING {LONG_ITEMS} items, {what}: mean {mean:?}, p95 {:?}, max {:?} ({} frames)",
        frames[frames.len() * 95 / 100],
        frames[frames.len() - 1],
        frames.len()
    );
}

/// A timing check, not a gate: run it in release mode for numbers to
/// compare with the spec,
/// `cargo test --release --test older_history streaming_into_a_long_transcript_timing -- --ignored --nocapture`.
#[gpui_kit::test]
#[ignore]
fn streaming_into_a_long_transcript_timing(cx: &mut TestAppContext) {
    let harness = open_session(
        Opening {
            newest: Some(long_page()),
            ..Opening::default()
        },
        cx,
    );
    let mut idle: Vec<Duration> = (0..40)
        .map(|_| {
            let started = std::time::Instant::now();
            cx.executor()
                .advance_clock(omnigent_native::transcript::STREAM_POLL);
            cx.run_until_parked();
            cx.update_window(harness.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
            started.elapsed()
        })
        .collect();
    idle.sort();
    report("a frame with no event", &idle);
    let mut other: Vec<Duration> = (0..40)
        .map(|_| {
            let started = std::time::Instant::now();
            cx.update(|cx| harness._shell.update(cx, |_, cx| cx.notify()));
            cx.update_window(harness.window, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            started.elapsed()
        })
        .collect();
    other.sort();
    report("a frame drawn for another view", &other);
    let mut following = Vec::new();
    for n in 0..4 {
        following.extend(stream_frames(&harness, 9_000 + n, cx));
    }
    following.sort();
    report("following the newest row", &following);
    for _ in 0..20 {
        wheel(&harness, 2_000., cx);
    }
    finish(&harness, cx);
    let mut reading = Vec::new();
    for n in 0..4 {
        reading.extend(stream_frames(&harness, 9_100 + n, cx));
    }
    reading.sort();
    report("reading mid-history", &reading);
}

// ---- Work bounded by the view, not by the history read (P12) ----

/// A short session whose newest rows read as the long session's do: the
/// same text, every sixth item alike.
const SHORT_ITEMS: usize = 64;

/// Opens a session of `count` items, at its newest row.
fn open_items(count: usize, cx: &mut TestAppContext) -> Harness {
    let harness = open_session(
        Opening {
            newest: Some(long_page_of(count)),
            ..Opening::default()
        },
        cx,
    );
    finish(&harness, cx);
    harness
}

/// The most work one stream event cost, over every event of a streamed
/// turn: each is sent alone, and taken and drawn before the next. Rows
/// drawn count per frame drawn: how many frames a poll draws depends on
/// when the stream's thread delivered.
fn work_per_event(harness: &Harness, n: usize, cx: &mut TestAppContext) -> work::Work {
    let mut most = work::Work::default();
    for event in turn_events(n) {
        send(harness, &[event]);
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(2));
            work::take();
            cx.executor()
                .advance_clock(omnigent_native::transcript::STREAM_POLL);
            cx.run_until_parked();
            cx.update_window(harness.window, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let done = work::take();
            most = work::Work {
                renders: most.renders.max(done.renders),
                rows_drawn: most
                    .rows_drawn
                    .max(done.rows_drawn.div_ceil(done.renders.max(1))),
                bubbles_built: most.bubbles_built.max(done.bubbles_built),
                rows_synced: most.rows_synced.max(done.rows_synced),
            };
        }
    }
    most
}

#[gpui_kit::test]
fn a_frame_drawn_for_another_view_does_not_draw_the_transcript_again(cx: &mut TestAppContext) {
    let harness = open_items(LONG_ITEMS, cx);
    cx.update_window(harness.window, |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    work::take();
    // The shell around the transcript changes (as the sidebar does each
    // frame its spinner turns) and a frame is drawn.
    cx.update(|cx| harness._shell.update(cx, |_, cx| cx.notify()));
    cx.update_window(harness.window, |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let done = work::take();
    assert_eq!(
        (done.renders, done.rows_drawn),
        (0, 0),
        "the transcript drawn last is reused: {done:?}"
    );
    assert!(
        !every_row(&harness, cx).0.is_empty(),
        "and still shows its rows"
    );
}

#[gpui_kit::test]
fn a_stream_event_costs_the_same_with_five_thousand_items_read_as_with_sixty(
    cx: &mut TestAppContext,
) {
    let short = open_items(SHORT_ITEMS, cx);
    let few = work_per_event(&short, 9_200, cx);
    drop(short);
    let long = open_items(LONG_ITEMS, cx);
    let many = work_per_event(&long, 9_200, cx);
    assert!(
        few.bubbles_built > 0 && few.rows_synced > 0 && few.rows_drawn > 0,
        "the turn was taken and drawn: {few:?}"
    );
    assert_eq!(
        (many.bubbles_built, many.rows_synced),
        (few.bubbles_built, few.rows_synced),
        "rows read again per event, {LONG_ITEMS} items against {SHORT_ITEMS}"
    );
    assert!(
        many.rows_drawn <= few.rows_drawn,
        "rows drawn per frame: {many:?} against {few:?}"
    );
}
