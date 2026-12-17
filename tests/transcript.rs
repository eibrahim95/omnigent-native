mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Point, Role, ScrollDelta, SharedString,
    TestAppContext, WindowBounds, WindowOptions, point, px, size,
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

/// The sessions of the spec #10 v0.24.0 stack.
const POPULATED: &str = "e47ccd861bde40f4b722586bf3790866";
const EMPTY: &str = "3cd0a81fb99248bb84759c3f3ac3507c";
const FIRST_LIVE: &str = "9ad6a61dda4e4b05a1486ee1df733596";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: gpui_kit::Entity<AppShell>,
}

/// The slim snapshot a transcript opens with.
fn snapshot_path(id: &str) -> String {
    support::slim_path(id)
}

/// The local single-user server with the three sessions listed, each
/// snapshot answering with the fixture paired with it.
fn enter(snapshots: &[(&str, &str)], cx: &mut TestAppContext) -> Harness {
    enter_in(ENGLISH, snapshots, cx)
}

fn enter_in(language: Language, snapshots: &[(&str, &str)], cx: &mut TestAppContext) -> Harness {
    enter_sized(language, WINDOW, snapshots, cx)
}

/// [`enter_in`] in a window of `(width, height)`.
fn enter_sized(
    language: Language,
    (width, height): (f32, f32),
    snapshots: &[(&str, &str)],
    cx: &mut TestAppContext,
) -> Harness {
    let routes: Vec<(String, &str)> = vec![
        (PROJECTS.into(), "sessions_projects_empty.http"),
        (MINE.into(), "sessions_mine_transcripts.http"),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http",
        ),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ];
    let sessions: Vec<(String, String)> = snapshots
        .iter()
        .flat_map(|(id, fixture)| support::session_routes(id, fixture))
        .collect();
    let mut routes: Vec<(&str, &str)> = routes.iter().map(|(p, f)| (p.as_str(), *f)).collect();
    routes.extend(sessions.iter().map(|(p, f)| (p.as_str(), f.as_str())));
    let server = FixtureServer::start(&routes);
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
    Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
        shell,
    }
}

fn row_id(id: &str) -> String {
    format!("session-row-{id}")
}

/// Scrolls the transcript, as a reader would, until `id` is in view. The
/// transcript draws only the rows near its view, so a row far from it is
/// looked for by turning the wheel up to the top, then down to the end.
fn reveal(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let mut up = true;
    for _ in 0..400 {
        let id = id.to_owned();
        let step = cx
            .update_window(harness.window, move |_, window, cx| {
                window.render_frame(cx);
                let view = window.try_find("transcript")?.bounds();
                let Some(found) = window.try_find(SharedString::from(id.clone())) else {
                    window.try_find("transcript-rows")?;
                    let drawn = |window: &mut gpui_kit::Window| {
                        window
                            .find_all("transcript-column")
                            .into_iter()
                            .map(|column| (column.path().to_vec(), column.bounds().top()))
                            .collect::<Vec<_>>()
                    };
                    let before = drawn(window);
                    wheel_beside(window, px(if up { 600. } else { -600. }), cx);
                    return Some(drawn(window) != before);
                };
                let bounds = found.bounds();
                if !(found.visible() && bounds.bottom() <= view.bottom()) {
                    // Below the page's header.
                    let delta = view.top() + px(80.) - bounds.top();
                    wheel_beside(window, delta, cx);
                }
                None
            })
            .unwrap();
        match step {
            None => return,
            Some(true) => {}
            Some(false) if up => up = false,
            Some(false) => return,
        }
    }
}

/// Turns the wheel at the transcript's start edge, beside its column, so
/// a box in the column that scrolls on its own does not take it.
fn wheel_beside(window: &mut gpui_kit::Window, dy: gpui_kit::Pixels, cx: &mut gpui_kit::App) {
    use gpui_kit::InputEvent as _;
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
            delta: ScrollDelta::Pixels(point(px(0.), dy)),
            ..Default::default()
        }
        .to_platform_input(),
        cx,
    );
    window.render_frame(cx);
}

/// Clicks `id` and leaves what the click started unfinished.
fn press(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    reveal(harness, id, cx);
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

/// The transcript's rows, top to bottom.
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
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .is_some_and(|found| found.visible())
    })
    .unwrap()
}

fn snapshot(
    harness: &Harness,
    id: &str,
    cx: &mut TestAppContext,
) -> gpui_kit::test::ElementSnapshot {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone()))
    })
    .unwrap()
}

#[gpui_kit::test]
fn selecting_a_row_opens_its_transcript_from_its_newest_page_of_items(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    assert!(shown(&harness, "landing-heading", cx));
    click(&harness, &row_id(POPULATED), cx);
    let requests = harness.server.requests_to(&snapshot_path(POPULATED));
    assert_eq!(requests.len(), 1, "one slim snapshot, without its items");
    let pages = harness
        .server
        .requests_to(&support::newest_page_path(POPULATED));
    assert_eq!(pages.len(), 1, "the newest page of items, once");
    let item_reads: Vec<String> = harness
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .filter(|path| path.contains("/items"))
        .collect();
    assert_eq!(
        item_reads,
        [support::newest_page_path(POPULATED)],
        "no older page is read on opening"
    );
    assert_eq!(
        rows(&harness, cx),
        [
            "Say hello and explain what you will do [turn-87bcc80e]",
            "Here is what I found. The stream sends each word as its own delta, so this line should grow in place. When the turn ends, the finished message replaces it in the same row.",
            "List the files in the workspace [turn-1ee080d6]",
            "Worked for 4s",
            "The workspace is empty apart from the dot entries.",
        ]
    );
    assert_eq!(
        label(&harness, "transcript-title", cx).as_deref(),
        Some("Populated transcript")
    );
    assert!(!shown(&harness, "landing-heading", cx));
    assert_eq!(
        snapshot(&harness, &row_id(POPULATED), cx).selected(),
        Some(true)
    );
    for id in ["nav-new-session", "nav-inbox"] {
        assert_ne!(snapshot(&harness, id, cx).selected(), Some(true), "{id}");
    }
}

#[gpui_kit::test]
fn the_header_buttons_but_the_actions_and_the_side_panel_are_inactive(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    click(&harness, &row_id(POPULATED), cx);
    let chat = snapshot(&harness, "transcript-view-chat", cx);
    let terminal = snapshot(&harness, "transcript-view-terminal", cx);
    assert_ne!(
        chat.disabled(),
        Some(true),
        "a terminal-first session switches"
    );
    assert_eq!(chat.checked(), Some(true), "Chat is the view shown");
    assert_ne!(terminal.checked(), Some(true));
    let actions = snapshot(&harness, "transcript-actions", cx);
    assert_ne!(actions.disabled(), Some(true));
    assert_ne!(actions.selected(), Some(true));
    let panel = snapshot(&harness, "transcript-side-panel", cx);
    assert_ne!(panel.disabled(), Some(true), "the side panel opens Agents");
    assert_ne!(panel.selected(), Some(true), "and starts closed");
    for id in ["transcript-folder", "transcript-agent-info"] {
        let button = snapshot(&harness, id, cx);
        assert_eq!(button.disabled(), Some(true), "{id}");
        assert_ne!(button.selected(), Some(true), "{id}");
        assert_ne!(button.checked(), Some(true), "{id}");
    }
}

#[gpui_kit::test]
fn a_session_with_nothing_to_draw_shows_the_official_empty_state(cx: &mut TestAppContext) {
    let harness = enter(&[(EMPTY, "session_snapshot_empty.http")], cx);
    click(&harness, &row_id(EMPTY), cx);
    assert!(rows(&harness, cx).is_empty());
    assert_eq!(
        label(&harness, "transcript-empty-heading", cx).as_deref(),
        Some("What should we work on?")
    );
    assert_eq!(
        label(&harness, "transcript-empty-hint", cx).as_deref(),
        Some("Send a message to get started.")
    );
    assert!(!shown(&harness, "transcript-loading", cx));
    assert!(!shown(&harness, "transcript-failed", cx));
}

#[gpui_kit::test]
fn the_snapshot_shows_loading_until_it_arrives(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    press(&harness, &row_id(POPULATED), cx);
    assert_eq!(
        label(&harness, "transcript-loading", cx).as_deref(),
        Some("Loading conversation…")
    );
    assert!(rows(&harness, cx).is_empty());
    assert!(!shown(&harness, "transcript-empty", cx));
    cx.run_until_parked();
    assert!(!shown(&harness, "transcript-loading", cx));
    assert_eq!(rows(&harness, cx).len(), 5);
}

#[gpui_kit::test]
fn a_session_the_server_does_not_know_reads_conversation_not_found(cx: &mut TestAppContext) {
    let harness = enter(&[(EMPTY, "session_snapshot_unknown.http")], cx);
    click(&harness, &row_id(EMPTY), cx);
    assert_eq!(
        label(&harness, "transcript-failed-heading", cx).as_deref(),
        Some("Conversation not found")
    );
    assert_eq!(
        label(&harness, "transcript-failed-detail", cx),
        Some(format!("Couldn't load {EMPTY}: Session not found"))
    );
    assert!(
        !shown(&harness, "transcript-try-again", cx),
        "a 404 is not retried"
    );
    assert_ne!(
        snapshot(&harness, "transcript-start-new-chat", cx).disabled(),
        Some(true)
    );
    assert!(!shown(&harness, "transcript-empty", cx));
    click(&harness, "transcript-start-new-chat", cx);
    assert!(
        shown(&harness, "new-session-host", cx),
        "Start a new chat opens the New session landing"
    );
}

#[gpui_kit::test]
fn a_server_error_offers_try_again_which_reads_the_snapshot_again(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    let path = snapshot_path(POPULATED);
    let (slim, page) = support::session_fixtures("session_snapshot_populated.http");
    harness
        .server
        .set_route(&path, &["synthetic_502_bad_gateway.http", &slim]);
    harness
        .server
        .set_route(&support::newest_page_path(POPULATED), &[&page]);
    click(&harness, &row_id(POPULATED), cx);
    assert_eq!(
        label(&harness, "transcript-failed-heading", cx).as_deref(),
        Some("Couldn't load this conversation")
    );
    assert_eq!(
        label(&harness, "transcript-failed-detail", cx),
        Some(format!("Couldn't load {POPULATED}: 502 Bad Gateway"))
    );
    click(&harness, "transcript-try-again", cx);
    assert_eq!(harness.server.requests_to(&path).len(), 2);
    assert!(!shown(&harness, "transcript-failed", cx));
    assert_eq!(rows(&harness, cx).len(), 5);
}

#[gpui_kit::test]
fn switching_sessions_never_shows_the_previous_snapshot(cx: &mut TestAppContext) {
    let harness = enter(
        &[
            (POPULATED, "session_snapshot_populated.http"),
            (EMPTY, "session_snapshot_empty.http"),
        ],
        cx,
    );
    press(&harness, &row_id(POPULATED), cx);
    let first = snapshot_path(POPULATED);
    for _ in 0..1000 {
        if !harness.server.requests_to(&first).is_empty() {
            break;
        }
        if !cx.executor().tick() {
            break;
        }
    }
    assert_eq!(
        harness.server.requests_to(&first).len(),
        1,
        "the first snapshot was read before the switch"
    );
    press(&harness, &row_id(EMPTY), cx);
    cx.run_until_parked();
    assert!(rows(&harness, cx).is_empty(), "{:?}", rows(&harness, cx));
    assert_eq!(
        label(&harness, "transcript-empty-heading", cx).as_deref(),
        Some("What should we work on?")
    );
    assert_eq!(
        label(&harness, "transcript-title", cx).as_deref(),
        Some("Empty session")
    );
    assert_eq!(harness.server.requests_to(&snapshot_path(EMPTY)).len(), 1);
}

#[gpui_kit::test]
fn switching_back_reads_the_snapshot_afresh(cx: &mut TestAppContext) {
    let harness = enter(
        &[
            (POPULATED, "session_snapshot_populated.http"),
            (FIRST_LIVE, "session_snapshot_unknown.http"),
        ],
        cx,
    );
    click(&harness, &row_id(POPULATED), cx);
    click(&harness, &row_id(FIRST_LIVE), cx);
    assert!(rows(&harness, cx).is_empty());
    assert_eq!(
        label(&harness, "transcript-failed-heading", cx).as_deref(),
        Some("Conversation not found")
    );
    click(&harness, &row_id(POPULATED), cx);
    assert_eq!(rows(&harness, cx).len(), 5);
    assert_eq!(
        harness.server.requests_to(&snapshot_path(POPULATED)).len(),
        2
    );
}

#[gpui_kit::test]
fn a_running_session_keeps_its_finished_turns_folded(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_midturn.http")], cx);
    click(&harness, &row_id(POPULATED), cx);
    let rows = rows(&harness, cx);
    assert_eq!(rows[3], "Worked for 4s");
    assert_eq!(
        rows.last().map(String::as_str),
        Some("Describe the plan in detail [turn-914105fe]")
    );
}

#[gpui_kit::test]
fn the_selection_clearing_brings_back_the_landing(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    click(&harness, &row_id(POPULATED), cx);
    cx.update(|cx| {
        let sessions = harness.shell.read(cx).sessions().cloned().expect("a list");
        sessions.update(cx, |sessions, cx| sessions.select(None, cx));
    });
    cx.run_until_parked();
    assert!(!shown(&harness, "transcript", cx));
    assert!(shown(&harness, "landing-heading", cx));
}

#[gpui_kit::test]
fn system_notes_wrap_inside_the_column_in_either_direction(cx: &mut TestAppContext) {
    for language in [ENGLISH, ARABIC] {
        let harness = enter_in(
            language,
            &[(POPULATED, "synthetic_design_transcript_middle.http")],
            cx,
        );
        click(&harness, &row_id(POPULATED), cx);
        let column = column_bounds(&harness, cx);
        // The transcript draws the rows near its view: read up to its top.
        let mut notes: std::collections::HashMap<String, Bounds<gpui_kit::Pixels>> =
            Default::default();
        for _ in 0..20 {
            cx.update_window(harness.window, |_, window, cx| {
                window.render_frame(cx);
                for found in window
                    .within("transcript-rows")
                    .find_all_by_role(Role::ListItem)
                    .into_iter()
                    .filter(|found| {
                        found
                            .label()
                            .is_some_and(|l| l.contains("is blocked awaiting"))
                    })
                {
                    notes.insert(element_name(found.path()), found.bounds());
                }
                wheel_beside(window, px(400.), cx);
            })
            .unwrap();
        }
        let notes: Vec<_> = notes.into_values().collect();
        assert_eq!(notes.len(), 2, "{language:?}");
        for note in notes {
            assert!(
                note.left() >= column.left() && note.right() <= column.right(),
                "{language:?}: {note:?} outside {column:?}"
            );
            assert!(note.size.height > px(40.), "{language:?}: {note:?} wraps");
        }
        drop(harness);
    }
}

// ---- Markdown and code in messages (ticket #65) ----

/// The design's reply (`synthetic_design_transcript_top.http`) and the
/// Markdown kitchen sink's (`synthetic_markdown_tools_as_design.http`).
const DESIGN_REPLY: &str = "00000000000000000000000000005114";
const SINK_REPLY: &str = "4292b942115947c3a671641311d5c8ad";
/// `synthetic_markdown_shell_and_long_line.http`: a two-line user message
/// and a reply with a bash block and a rust block with one long line.
const SHELL_USER: &str = "00000000000000000000000000005111";
const SHELL_REPLY: &str = "00000000000000000000000000005114";

fn open_session(fixture: &str, language: Language, cx: &mut TestAppContext) -> Harness {
    let harness = enter_in(language, &[(POPULATED, fixture)], cx);
    click(&harness, &row_id(POPULATED), cx);
    harness
}

fn message(item: &str) -> String {
    format!("transcript-row-{item}")
}

fn element_name(path: &[ElementId]) -> String {
    match path.last() {
        Some(ElementId::Name(name)) => name.to_string(),
        other => format!("{other:?}"),
    }
}

/// The code cards of a message, top to bottom: their id and label.
fn code_cards(harness: &Harness, item: &str, cx: &mut TestAppContext) -> Vec<(String, String)> {
    let scope = message(item);
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .within(SharedString::from(scope.clone()))
            .find_all_by_role(Role::Group)
            .into_iter()
            .map(|card| {
                (
                    element_name(card.path()),
                    card.label().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    })
    .unwrap()
}

/// The card of a message's code block labelled `language`.
fn card(harness: &Harness, item: &str, language: &str, cx: &mut TestAppContext) -> String {
    code_cards(harness, item, cx)
        .into_iter()
        .find(|(_, label)| label == language)
        .unwrap_or_else(|| panic!("a {language} card"))
        .0
}

fn in_message(
    harness: &Harness,
    item: &str,
    id: &str,
    cx: &mut TestAppContext,
) -> Option<gpui_kit::test::ElementSnapshot> {
    let (scope, id) = (message(item), id.to_owned());
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .within(SharedString::from(scope.clone()))
            .try_find(SharedString::from(id.clone()))
    })
    .unwrap()
}

fn part(
    harness: &Harness,
    item: &str,
    card: &str,
    part: &str,
    cx: &mut TestAppContext,
) -> gpui_kit::test::ElementSnapshot {
    in_message(harness, item, &format!("{card}-{part}"), cx)
        .unwrap_or_else(|| panic!("{card}-{part}"))
}

/// The text the message's Markdown painted, paragraph by paragraph.
fn painted(
    harness: &Harness,
    item: &str,
    cx: &mut TestAppContext,
) -> Vec<(String, Bounds<gpui_kit::Pixels>)> {
    let scope = ElementId::Name(message(item).into());
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&scope))
            .map(|text| (text.text().to_owned(), text.bounds()))
            .collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_reply_reads_as_formatted_markdown_with_its_code_in_a_card(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_design_transcript_top.http", ENGLISH, cx);
    let texts: Vec<String> = painted(&harness, DESIGN_REPLY, cx)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    let inline = texts
        .iter()
        .position(|text| text == "id:")
        .expect("the inline code draws as its own run");
    assert_eq!(texts[inline - 1], "The stream has no ");
    assert!(texts[inline + 1].starts_with(" lines and no replay"));
    for shown in [
        "Plan:",
        "Trip a stall guard after 45 s with no bytes.",
        "Drop stale partial output and merge items by id.",
    ] {
        assert!(
            texts.iter().any(|text| text == shown),
            "{shown:?} in {texts:?}"
        );
    }
    assert!(
        texts
            .iter()
            .all(|text| !text.contains("**") && !text.contains('`') && !text.starts_with("- ")),
        "no Markdown markup is drawn: {texts:?}"
    );
    assert_eq!(
        code_cards(&harness, DESIGN_REPLY, cx)
            .into_iter()
            .map(|(_, label)| label)
            .collect::<Vec<_>>(),
        ["rust"]
    );
    let rust = card(&harness, DESIGN_REPLY, "rust", cx);
    assert_eq!(
        part(&harness, DESIGN_REPLY, &rust, "language", cx).label(),
        Some("rust")
    );
    let source = [
        "pub const SSE_STALL_TIMEOUT: Duration = Duration::from_secs(45);",
        "",
        "pub fn on_bytes(&mut self, now: Instant) {",
        "    self.last_bytes = now; // any frame, heartbeats included",
        "}",
        "",
        "pub fn is_stalled(&self, now: Instant) -> bool {",
        "    now.duration_since(self.last_bytes) >= SSE_STALL_TIMEOUT",
        "}",
    ];
    let mut code_start = None;
    for (index, line) in source.iter().enumerate() {
        let number = index + 1;
        let gutter = part(
            &harness,
            DESIGN_REPLY,
            &rust,
            &format!("number-{number}"),
            cx,
        );
        let code = part(&harness, DESIGN_REPLY, &rust, &format!("line-{number}"), cx);
        assert_eq!(gutter.label(), Some(number.to_string().as_str()));
        assert_eq!(code.label(), Some(*line));
        assert!(gutter.bounds().right() <= code.bounds().left());
        let start = *code_start.get_or_insert(code.bounds().left());
        assert_eq!(
            code.bounds().left(),
            start,
            "line {number} starts with the others"
        );
    }
    let buttons: Vec<_> = [
        ("wrap", "Toggle word wrap"),
        ("copy", "Copy Code"),
        ("download", "Download file"),
    ]
    .into_iter()
    .map(|(name, label)| {
        let button = part(&harness, DESIGN_REPLY, &rust, name, cx);
        assert_eq!(button.label(), Some(label), "{name}");
        assert_ne!(button.disabled(), Some(true), "{name}");
        button.bounds()
    })
    .collect();
    assert!(
        buttons
            .windows(2)
            .all(|pair| pair[0].left() < pair[1].left())
    );
    assert_eq!(
        part(&harness, DESIGN_REPLY, &rust, "wrap", cx).checked(),
        Some(true),
        "long lines wrap until turned off"
    );
    assert!(in_message(&harness, DESIGN_REPLY, &format!("{rust}-shell"), cx).is_none());
}

#[gpui_kit::test]
fn headings_quotes_and_images_keep_the_official_structure(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let texts = painted(&harness, SINK_REPLY, cx);
    let height = |shown: &str| {
        texts
            .iter()
            .find(|(text, _)| text == shown)
            .unwrap_or_else(|| panic!("{shown:?} in {texts:?}"))
            .1
            .size
            .height
    };
    let line = height("Line one Line two after a single newline.");
    assert!(
        line < px(30.),
        "a single newline folds into one line: {line:?}"
    );
    let (h1, h2, h3) = (
        height("Stall guard notes"),
        height("What changed"),
        height("Why it matters"),
    );
    assert!(
        h1 > h2 && h2 > line && h3 >= line,
        "headings step down to prose: {h1:?} {h2:?} {h3:?} {line:?}"
    );
    height("Heartbeats count as bytes. A quiet stream is not a dead one.");
    assert!(
        texts.iter().all(|(text, _)| !text.starts_with('#')
            && !text.contains("**")
            && !text.contains("~~")
            && !text.contains("alert(")),
        "markup and script never draw: {texts:?}"
    );
    assert_eq!(
        code_cards(&harness, SINK_REPLY, cx)
            .into_iter()
            .map(|(_, label)| label)
            .collect::<Vec<_>>(),
        ["rust", "python", "Code", "frobnicate", "Code", "text"],
        "every fenced and indented block is a card, inline code is not"
    );
    for blocked in [
        "[Image blocked: html image]",
        "[Image blocked: markdown image]",
    ] {
        let found = cx
            .update_window(harness.window, |_, window, cx| {
                window.render_frame(cx);
                window
                    .within(SharedString::from(message(SINK_REPLY)))
                    .find_all_by_label(blocked)
                    .len()
            })
            .unwrap();
        assert_eq!(found, 1, "{blocked}");
    }
}

#[gpui_kit::test]
fn code_with_no_known_language_stays_readable_as_plain_lines(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let cards = code_cards(&harness, SINK_REPLY, cx);
    let line = |card: &str, number: usize, cx: &mut TestAppContext| {
        part(&harness, SINK_REPLY, card, &format!("line-{number}"), cx)
            .label()
            .map(str::to_owned)
    };
    let frobnicate = card(&harness, SINK_REPLY, "frobnicate", cx);
    assert_eq!(
        line(&frobnicate, 1, cx).as_deref(),
        Some("frob x := 1 -> y   # no grammar for this")
    );
    let unlabelled = &cards[2].0;
    assert_eq!(
        part(&harness, SINK_REPLY, unlabelled, "language", cx).label(),
        Some("")
    );
    assert_eq!(
        line(unlabelled, 1, cx).as_deref(),
        Some("plain block, no language")
    );
    assert_eq!(
        line(unlabelled, 2, cx).as_deref(),
        Some("    four spaces kept   and trailing spaces   ")
    );
    let indented = &cards[4].0;
    assert_eq!(
        line(indented, 1, cx).as_deref(),
        Some("$ cargo test -p omnigent-native sse")
    );
    let python = card(&harness, SINK_REPLY, "python", cx);
    assert_eq!(
        line(&python, 2, cx).as_deref(),
        Some("    seen = {item[\"id\"] for item in items}  # tab-indented line"),
        "a tab sets out to the next stop of four"
    );
    let text = card(&harness, SINK_REPLY, "text", cx);
    assert_eq!(
        line(&text, 1, cx).as_deref(),
        Some("مرحبا 🚀 café — 日本語")
    );
    for (card, _) in &cards {
        let first = part(&harness, SINK_REPLY, card, "line-1", cx).bounds();
        assert!(
            first.size.width > px(0.) && first.size.height > px(0.),
            "{card}"
        );
    }
}

#[gpui_kit::test]
fn a_shell_block_offers_open_in_a_new_shell_greyed_out(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_shell_and_long_line.http", ENGLISH, cx);
    let bash = card(&harness, SHELL_REPLY, "bash", cx);
    let shell = part(&harness, SHELL_REPLY, &bash, "shell", cx);
    assert_eq!(shell.label(), Some("Open in a new shell"));
    assert_eq!(shell.disabled(), Some(true));
    assert_ne!(shell.checked(), Some(true));
    let wrap = part(&harness, SHELL_REPLY, &bash, "wrap", cx).bounds();
    let copy = part(&harness, SHELL_REPLY, &bash, "copy", cx).bounds();
    assert!(wrap.left() < shell.bounds().left() && shell.bounds().left() < copy.left());
    let rust = card(&harness, SHELL_REPLY, "rust", cx);
    assert!(in_message(&harness, SHELL_REPLY, &format!("{rust}-shell"), cx).is_none());
}

#[gpui_kit::test]
fn the_wrap_toggle_switches_every_block_and_is_kept(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_shell_and_long_line.http", ENGLISH, cx);
    let rust = card(&harness, SHELL_REPLY, "rust", cx);
    let bash = card(&harness, SHELL_REPLY, "bash", cx);
    let short = part(&harness, SHELL_REPLY, &rust, "line-1", cx).bounds();
    let long = part(&harness, SHELL_REPLY, &rust, "line-2", cx).bounds();
    let body = part(&harness, SHELL_REPLY, &rust, "lines", cx).bounds();
    assert!(
        long.size.height > short.size.height * 1.5,
        "the long line wraps"
    );
    assert!(long.right() <= body.right());

    let wrap = format!("{rust}-wrap");
    let scope = message(SHELL_REPLY);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within(SharedString::from(scope.clone()))
            .click(SharedString::from(wrap.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();

    for card in [&rust, &bash] {
        let toggle = part(&harness, SHELL_REPLY, card, "wrap", cx);
        assert_eq!(toggle.checked(), Some(false), "{card}");
        assert_eq!(toggle.label(), Some("Toggle word wrap"));
    }
    let long = part(&harness, SHELL_REPLY, &rust, "line-2", cx).bounds();
    let body = part(&harness, SHELL_REPLY, &rust, "lines", cx).bounds();
    assert_eq!(
        long.size.height, short.size.height,
        "one line, scrolled sideways"
    );
    assert!(long.right() > body.right());
    let stored = omnigent_native::settings::store::load(
        &Db::open_in(harness._dir.path()).expect("database opens"),
    )
    .expect("settings load");
    assert!(!stored.code_wrap());
}

#[gpui_kit::test]
fn a_user_message_keeps_its_line_breaks(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_shell_and_long_line.http", ENGLISH, cx);
    let texts = painted(&harness, SHELL_USER, cx);
    let lines: f32 = texts
        .iter()
        .map(|(_, bounds)| f32::from(bounds.size.height) / 22.4)
        .sum();
    assert!(
        lines.round() >= 2.,
        "\"Run the stall test\" and \"then show me the guard\" draw on two lines: {texts:?}"
    );
}

#[gpui_kit::test]
fn a_code_card_mirrors_its_header_in_arabic(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_design_transcript_top.http", ARABIC, cx);
    let rust = card(&harness, DESIGN_REPLY, "rust", cx);
    let wrap = part(&harness, DESIGN_REPLY, &rust, "wrap", cx);
    let copy = part(&harness, DESIGN_REPLY, &rust, "copy", cx);
    let download = part(&harness, DESIGN_REPLY, &rust, "download", cx);
    assert_eq!(copy.label(), Some("نسخ الشيفرة"));
    assert!(download.bounds().left() < copy.bounds().left());
    assert!(copy.bounds().left() < wrap.bounds().left());
    let language = part(&harness, DESIGN_REPLY, &rust, "language", cx);
    assert!(
        language.bounds().left() > wrap.bounds().right(),
        "the label sits at the start, on the right"
    );
    let line = part(&harness, DESIGN_REPLY, &rust, "line-1", cx);
    assert_eq!(
        line.label(),
        Some("pub const SSE_STALL_TIMEOUT: Duration = Duration::from_secs(45);")
    );
    let number = part(&harness, DESIGN_REPLY, &rust, "number-1", cx);
    assert!(
        number.bounds().right() <= line.bounds().left(),
        "the code reads left to right, its numbers before it"
    );
}

fn by_role(
    harness: &Harness,
    item: &str,
    role: Role,
    cx: &mut TestAppContext,
) -> Vec<gpui_kit::test::ElementSnapshot> {
    let scope = message(item);
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .within(SharedString::from(scope.clone()))
            .find_all_by_role(role)
    })
    .unwrap()
}

fn lists_follow(language: Language, cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", language, cx);
    let rtl = language == ARABIC;
    let items = by_role(&harness, SINK_REPLY, Role::ListItem, cx);
    let markers: Vec<String> = items
        .iter()
        .map(|item| {
            let id = element_name(item.path());
            let marker = in_message(&harness, SINK_REPLY, &format!("{id}-marker"), cx)
                .unwrap_or_else(|| panic!("{id}-marker"));
            let (row, mark) = (item.bounds(), marker.bounds());
            if rtl {
                assert!(
                    mark.right() >= row.right() - px(1.),
                    "{id} marker at the right"
                );
            } else {
                assert!(
                    mark.left() <= row.left() + px(1.),
                    "{id} marker at the left"
                );
            }
            marker.label().unwrap_or_default().to_owned()
        })
        .collect();
    assert_eq!(markers, ["1.", "2.", "•", "•", "3.", "", ""]);
    let boxes = by_role(&harness, SINK_REPLY, Role::CheckBox, cx);
    assert_eq!(
        boxes.iter().map(|task| task.checked()).collect::<Vec<_>>(),
        [Some(true), Some(false)],
        "the boxes show their state and take no input"
    );
    let row = items[5].bounds();
    let task = boxes[0].bounds();
    if rtl {
        assert!(
            task.left() > row.center().x,
            "the box sits by its label, at the right"
        );
    } else {
        assert!(task.right() < row.center().x);
    }
    let texts = painted(&harness, SINK_REPLY, cx);
    let left = |shown: &str| {
        texts
            .iter()
            .find(|(text, _)| text == shown)
            .unwrap_or_else(|| panic!("{shown:?} in {texts:?}"))
            .1
            .left()
    };
    assert_eq!(
        left("Setting") < left("Value"),
        !rtl,
        "a table's first column is at the start edge"
    );
}

#[gpui_kit::test]
fn lists_tasks_and_tables_start_at_the_left_in_english(cx: &mut TestAppContext) {
    lists_follow(ENGLISH, cx);
}

#[gpui_kit::test]
fn lists_tasks_and_tables_start_at_the_right_in_arabic(cx: &mut TestAppContext) {
    lists_follow(ARABIC, cx);
}

#[gpui_kit::test]
fn a_paragraph_with_inline_code_is_laid_out_by_the_transcript_in_arabic(cx: &mut TestAppContext) {
    let shown = "The stream had no id: lines, so a dropped connection could not resume. \
                 See the SSE spec, a bare link https://example.com/docs, and the old plan.";
    for (language, own) in [(ENGLISH, 0), (ARABIC, 1)] {
        let harness = open_session("synthetic_markdown_tools_as_design.http", language, cx);
        let found = cx
            .update_window(harness.window, |_, window, cx| {
                window.render_frame(cx);
                window
                    .within(SharedString::from(message(SINK_REPLY)))
                    .find_all_by_label(shown)
                    .len()
            })
            .unwrap();
        assert_eq!(found, own, "{language:?}");
    }
}

/// `synthetic_arabic_markdown_review.http`: a reply whose first message
/// has an Arabic paragraph after a stray `<`, and whose second has Arabic
/// and CJK paragraphs with inline code broken by single newlines.
const ARABIC_MARKDOWN: &str = "synthetic_arabic_markdown_review.http";
const STRAY_REPLY: &str = "00000000000000000000000000007014";
const SOFT_BREAK_REPLY: &str = "00000000000000000000000000007015";

#[gpui_kit::test]
fn arabic_after_a_stray_angle_bracket_reads_as_written(cx: &mut TestAppContext) {
    let harness = open_session(ARABIC_MARKDOWN, ARABIC, cx);
    let texts: Vec<String> = painted(&harness, STRAY_REPLY, cx)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    for shown in ["1 < 2 في الرياضيات", "سطر ثان"] {
        assert!(
            texts.iter().any(|text| text == shown),
            "{shown:?} in {texts:?}"
        );
    }
}

#[gpui_kit::test]
fn a_single_newline_in_an_arabic_paragraph_with_inline_code_reflows(cx: &mut TestAppContext) {
    let harness = open_session(ARABIC_MARKDOWN, ARABIC, cx);
    for (shown, lines) in [("السطر الأول مع code والسطر الثاني", 1.), ("x 日本語", 1.)]
    {
        let found = cx
            .update_window(harness.window, |_, window, cx| {
                window.render_frame(cx);
                window
                    .within(SharedString::from(message(SOFT_BREAK_REPLY)))
                    .find_all_by_label(shown)
            })
            .unwrap();
        assert_eq!(found.len(), 1, "{shown:?} reads as one line of prose");
        let height = f32::from(found[0].bounds().size.height);
        assert_eq!(
            (height / 22.4).round(),
            lines,
            "{shown:?} draws on one line: {height}"
        );
    }
}

// ---- Copy a message or a code block as its source (ticket #67) ----

/// `synthetic_copy_source.http`: a user message and a two-message reply,
/// the session idle.
const COPY_USER: &str = "00000000000000000000000000006711";
const COPY_REPLY: &str = "00000000000000000000000000006714";
const COPY_USER_SOURCE: &str = "Keep this exactly:\n\n\tone tab\n    four spaces   \ntrailing spaces   \nمرحبا 🚀 日本語 café\n**bold** and `code`\n";
const COPY_REPLY_FIRST: &str =
    "First part with `code`:\n\n```rust\nfn main() {\n\tprintln!(\"مرحبا 🚀\");   \n}\n```\n";
const COPY_REPLY_SECOND: &str = "Second part   \n\n- item\n  - nested   \n\n日本語 ✅\n";
/// What the clipboard holds before a copy, to tell a copy from none.
const UNTOUCHED: &str = "untouched";

fn actions_part(part: &str, key: &str) -> String {
    format!("transcript-{part}-{key}")
}

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// Scrolls the transcript until `id` sits in the middle of the window.
fn center_on(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    for _ in 0..20 {
        let id = id.to_owned();
        let off = cx
            .update_window(harness.window, move |_, window, cx| {
                window.render_frame(cx);
                let center = window
                    .find(SharedString::from(id.clone()))
                    .bounds()
                    .center();
                let off = px(WINDOW.1 / 2.) - center.y;
                if off.abs() > px(4.) {
                    window.scroll(
                        "transcript",
                        gpui_kit::ScrollDelta::Pixels(Point::new(px(0.), off)),
                        cx,
                    );
                }
                off
            })
            .unwrap();
        cx.run_until_parked();
        if off.abs() <= px(4.) {
            return;
        }
    }
}

/// Puts the pointer over what of `id` shows in the window, shown or not,
/// as a viewer reaching for a message's actions.
fn hover(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    reveal(harness, id, cx);
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        let bounds = window.find(SharedString::from(id.clone())).bounds();
        let shown = bounds.intersect(&Bounds::new(
            Point::default(),
            size(px(WINDOW.0), px(WINDOW.1)),
        ));
        assert!(shown.size.height > px(0.), "{id} is in the window");
        window.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: shown.center(),
                pressed_button: None,
                modifiers: Default::default(),
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Clicks `id` inside message `item`, the clipboard first set to
/// [`UNTOUCHED`], and returns what the clipboard then holds.
fn copy_in(harness: &Harness, item: &str, id: &str, cx: &mut TestAppContext) -> Option<String> {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(UNTOUCHED.into()));
    hover(harness, id, cx);
    let (scope, id) = (item.to_owned(), id.to_owned());
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .within(SharedString::from(scope.clone()))
            .click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
    clipboard(cx)
}

/// The text of an item of a fixture's snapshot, as the server holds it.
fn source_of(fixture: &str, item: &str) -> String {
    let raw = std::fs::read_to_string(format!(
        "{}/tests/fixtures/v0.24.0/{fixture}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let body = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .expect("a body")
        .1;
    let snapshot: serde_json::Value = serde_json::from_str(body).expect("JSON");
    snapshot["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|found| found["id"] == item)
        .and_then(|found| found["data"]["content"][0]["text"].as_str())
        .expect("the item's text")
        .to_owned()
}

#[gpui_kit::test]
fn each_code_block_copies_its_code_and_a_closing_newline(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let cards = code_cards(&harness, SINK_REPLY, cx);
    // The official copies of the same blocks (notes/browser/clipboard-code-copy.json).
    let expected = [
        (
            "rust",
            "pub const SSE_STALL_TIMEOUT: Duration = Duration::from_secs(45);\n\npub fn on_bytes(&mut self, now: Instant) {\n    self.last_bytes = now; // any frame, heartbeats included\n}\n",
        ),
        (
            "python",
            "def merge(items, fresh):\n\tseen = {item[\"id\"] for item in items}  # tab-indented line\n\treturn items + [i for i in fresh if i[\"id\"] not in seen]\n",
        ),
        (
            "",
            "plain block, no language\n    four spaces kept   and trailing spaces   \n",
        ),
        ("frobnicate", "frob x := 1 -> y   # no grammar for this\n"),
        (
            "",
            "$ cargo test -p omnigent-native sse\ntest sse::stall ... ok\n",
        ),
        ("text", "مرحبا 🚀 café — 日本語\n"),
    ];
    assert_eq!(
        cards
            .iter()
            .map(|(_, label)| label.as_str())
            .collect::<Vec<_>>(),
        ["rust", "python", "Code", "frobnicate", "Code", "text"]
    );
    for ((card, _), (language, code)) in cards.iter().zip(expected) {
        let copy = format!("{card}-copy");
        center_on(&harness, &copy, cx);
        assert_eq!(
            copy_in(&harness, &message(SINK_REPLY), &copy, cx).as_deref(),
            Some(code),
            "the {language:?} block"
        );
    }
}

#[gpui_kit::test]
fn a_code_copy_shows_copied_for_two_seconds_and_ignores_clicks_meanwhile(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_copy_source.http", ENGLISH, cx);
    let rust = card(&harness, COPY_REPLY, "rust", cx);
    let copy = format!("{rust}-copy");
    let code = "fn main() {\n\tprintln!(\"مرحبا 🚀\");   \n}\n";
    assert_eq!(
        copy_in(&harness, &message(COPY_REPLY), &copy, cx).as_deref(),
        Some(code)
    );
    assert_eq!(
        part(&harness, COPY_REPLY, &rust, "copy", cx).label(),
        Some("Copied")
    );
    assert_eq!(
        copy_in(&harness, &message(COPY_REPLY), &copy, cx).as_deref(),
        Some(UNTOUCHED),
        "a click while it shows copied copies nothing"
    );
    cx.executor()
        .advance_clock(omnigent_native::transcript::COPIED_FOR);
    cx.run_until_parked();
    assert_eq!(
        part(&harness, COPY_REPLY, &rust, "copy", cx).label(),
        Some("Copy Code")
    );
    assert_eq!(
        copy_in(&harness, &message(COPY_REPLY), &copy, cx).as_deref(),
        Some(code)
    );
}

#[gpui_kit::test]
fn a_message_copies_its_exact_markdown_source(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_copy_source.http", ENGLISH, cx);
    let user = copy_in(
        &harness,
        "transcript-rows",
        &actions_part("copy", COPY_USER),
        cx,
    );
    assert_eq!(user.as_deref(), Some(COPY_USER_SOURCE));
    let reply = copy_in(
        &harness,
        "transcript-rows",
        &actions_part("copy", COPY_REPLY),
        cx,
    )
    .expect("a copy");
    assert_eq!(
        reply,
        format!("{COPY_REPLY_FIRST}\n\n{COPY_REPLY_SECOND}"),
        "both messages of the reply, a blank line between, nothing trimmed"
    );
    assert!(!reply.contains('\r'), "line feeds only");
    assert_eq!(
        label(&harness, &actions_part("copy", COPY_REPLY), cx).as_deref(),
        Some("Copied")
    );
}

#[gpui_kit::test]
fn the_kitchen_sink_reply_and_its_prompt_copy_as_the_server_holds_them(cx: &mut TestAppContext) {
    let fixture = "synthetic_markdown_tools_as_design.http";
    let prompt = "2025ea6fcab74abbb2ea873fdb5ceb29";
    let harness = open_session(fixture, ENGLISH, cx);
    for item in [SINK_REPLY, prompt] {
        let source = source_of(fixture, item);
        assert_eq!(
            copy_in(&harness, "transcript-rows", &actions_part("copy", item), cx),
            Some(source),
            "{item}"
        );
    }
    assert!(source_of(fixture, SINK_REPLY).ends_with(".\n"));
}

#[gpui_kit::test]
fn message_actions_show_on_hover_and_always_under_an_idle_last_reply(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let actions = actions_part("actions", SINK_REPLY);
    assert!(!shown(&harness, &actions, cx), "hidden at rest");
    hover(&harness, &actions, cx);
    assert!(shown(&harness, &actions, cx), "shown under the pointer");
    let prompt = "2025ea6fcab74abbb2ea873fdb5ceb29";
    assert!(!shown(&harness, &actions_part("actions", prompt), cx));
    hover(&harness, &message(prompt), cx);
    assert!(shown(&harness, &actions_part("actions", prompt), cx));
    assert!(!shown(&harness, &actions, cx), "hidden again once left");
    drop(harness);

    let harness = open_session("synthetic_copy_source.http", ENGLISH, cx);
    assert!(
        shown(&harness, &actions_part("actions", COPY_REPLY), cx),
        "the idle session's last reply keeps its actions"
    );
    assert!(!shown(&harness, &actions_part("actions", COPY_USER), cx));
}

#[gpui_kit::test]
fn the_actions_follow_the_official_order_and_only_copy_is_active(cx: &mut TestAppContext) {
    for language in [ENGLISH, ARABIC] {
        let harness = open_session("synthetic_copy_source.http", language, cx);
        let rtl = language == ARABIC;
        hover(&harness, &message(COPY_USER), cx);
        let order = |key: &str, parts: &[&str], cx: &mut TestAppContext| {
            let mut bounds: Vec<_> = parts
                .iter()
                .map(|part| snapshot(&harness, &actions_part(part, key), cx).bounds())
                .collect();
            if rtl {
                bounds.reverse();
            }
            assert!(
                bounds
                    .windows(2)
                    .all(|pair| pair[0].right() <= pair[1].left()),
                "{language:?} {parts:?}"
            );
        };
        order(COPY_REPLY, &["copy", "fork", "link", "time"], cx);
        order(COPY_USER, &["time", "copy", "edit", "link"], cx);
        let (copy, fork, link, edit) = if rtl {
            ("نسخ", "تفرّع من هنا", "نسخ الرابط", "تعديل وإعادة الإرسال")
        } else {
            ("Copy", "Fork from here", "Copy link", "Edit and resend")
        };
        for (key, part, name) in [
            (COPY_REPLY, "fork", fork),
            (COPY_REPLY, "link", link),
            (COPY_USER, "edit", edit),
            (COPY_USER, "link", link),
        ] {
            let button = snapshot(&harness, &actions_part(part, key), cx);
            assert_eq!(button.label(), Some(name));
            assert_eq!(button.disabled(), Some(true), "{part} is greyed out");
            assert_ne!(button.checked(), Some(true), "{part} never looks active");
            assert_eq!(
                copy_in(&harness, "transcript-rows", &actions_part(part, key), cx).as_deref(),
                Some(UNTOUCHED),
                "{part} does nothing"
            );
        }
        for key in [COPY_REPLY, COPY_USER] {
            let button = snapshot(&harness, &actions_part("copy", key), cx);
            assert_eq!(button.label(), Some(copy));
            assert_ne!(button.disabled(), Some(true));
        }
        let now = jiff::ZonedDateTime::now();
        for (key, at) in [(COPY_REPLY, 1797015003.), (COPY_USER, 1797015000.)] {
            assert_eq!(
                label(&harness, &actions_part("time", key), cx),
                omnigent_native::transcript::message_time(at, &now),
                "{language:?}: the reply shows its newest item's time"
            );
        }
    }
}

// ---- Follow the session stream (ticket #64) ----

fn stream_path(id: &str) -> String {
    format!("/v1/sessions/{id}/stream")
}

/// The events of a v0.24.0 stream capture, `range` of them in order.
fn events(fixture: &str, range: std::ops::RangeInclusive<usize>) -> Vec<String> {
    support::sse_events(fixture)[range].to_vec()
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
    panic!("the transcript did not settle: {:?}", rows(harness, cx));
}

/// Opens `id` with its stream answering, and waits until the stream is open.
fn open_live(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    harness
        .server
        .streams()
        .serve(&stream_path(id), "sse_text_turn.http");
    click(harness, &row_id(id), cx);
    let path = stream_path(id);
    settle(harness, cx, |harness, _| {
        harness.server.streams().open(&path) == 1
    });
}

/// Sends `events` on `id`'s stream and lets the page take them until `done` holds.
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

/// Drops `id`'s stream with the server refusing to open it again (403),
/// so the page gives it up.
fn lose_stream(harness: &Harness, id: &str) {
    let path = stream_path(id);
    harness.server.streams().stop_serving(&path);
    harness
        .server
        .set_route(&path, &["stop_session_not_owner_403.http"]);
    harness.server.streams().end(&path);
}

fn last_row(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    rows(harness, cx).pop()
}

fn last_is(text: &'static str) -> impl Fn(&Harness, &mut TestAppContext) -> bool {
    move |harness, cx| last_row(harness, cx).as_deref() == Some(text)
}

#[gpui_kit::test]
fn the_stream_of_the_selected_session_opens_before_its_snapshot(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    open_live(&harness, POPULATED, cx);
    let opened = harness.server.streams().requests(&stream_path(POPULATED));
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].method, "GET");
    assert_eq!(opened[0].header("accept"), Some("text/event-stream"));
    let changes = format!("/v1/sessions/{POPULATED}/resources/environments/default/changes");
    let order: Vec<String> = harness
        .server
        .requests()
        .into_iter()
        .map(|request| request.path)
        .filter(|path| path.starts_with(&format!("/v1/sessions/{POPULATED}")))
        .filter(|path| *path != changes)
        .collect();
    assert_eq!(harness.server.requests_to(&changes).len(), 1);
    assert_eq!(
        order,
        [
            stream_path(POPULATED),
            snapshot_path(POPULATED),
            support::newest_page_path(POPULATED),
            format!(
                "/v1/sessions/{POPULATED}/child_sessions?descendants=true&max_depth=3&limit=1000"
            )
        ]
    );
    assert_eq!(rows(&harness, cx).len(), 5);
}

#[gpui_kit::test]
fn text_chunks_grow_one_message_that_the_finished_item_keeps(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_midturn.http")], cx);
    open_live(&harness, POPULATED, cx);
    let before = rows(&harness, cx);
    assert_eq!(
        before.last().map(String::as_str),
        Some("Describe the plan in detail [turn-914105fe]")
    );
    let midturn = "sse_connect_midturn.http";
    push(
        &harness,
        POPULATED,
        &events(midturn, 0..=2),
        cx,
        last_is("First I read the snapshot, then I open the stream, then I merge "),
    );
    assert_eq!(rows(&harness, cx).len(), before.len() + 1);
    push(
        &harness,
        POPULATED,
        &events(midturn, 3..=7),
        cx,
        last_is("First I read the snapshot, then I open the stream, then I merge the two "),
    );
    assert_eq!(
        rows(&harness, cx).len(),
        before.len() + 1,
        "one growing row"
    );
    let finished = "First I read the snapshot, then I open the stream, then I merge the two by item id so nothing shows twice. Each delta grows the same message. A tool call shows as its own row as soon as it arrives. Unknown events are skipped and the view keeps going. That is the whole plan.";
    push(
        &harness,
        POPULATED,
        &events(midturn, 8..=52),
        cx,
        move |harness, cx| {
            last_row(harness, cx).as_deref() == Some(finished)
                && !shown(harness, "transcript-working", cx)
        },
    );
    assert_eq!(rows(&harness, cx).len(), before.len() + 1, "still one row");
}

#[gpui_kit::test]
fn a_finished_item_the_snapshot_already_holds_stays_one_row(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    open_live(&harness, POPULATED, cx);
    let before = rows(&harness, cx);
    let text = "sse_text_turn.http";
    push(
        &harness,
        POPULATED,
        &events(text, 0..=5),
        cx,
        |harness, cx| shown(harness, "transcript-working", cx),
    );
    push(
        &harness,
        POPULATED,
        &events(text, 6..=46),
        cx,
        |harness, cx| !shown(harness, "transcript-working", cx),
    );
    assert_eq!(rows(&harness, cx), before);
}

#[gpui_kit::test]
fn a_tool_call_shows_as_a_running_row_before_the_turn_ends(cx: &mut TestAppContext) {
    let harness = enter(&[(EMPTY, "session_snapshot_empty.http")], cx);
    open_live(&harness, EMPTY, cx);
    let tool = "sse_tool_turn.http";
    let call = "transcript-tool-call_d22a66cf4299";
    push(&harness, EMPTY, &events(tool, 0..=7), cx, last_is("ls -la"));
    assert_eq!(
        rows(&harness, cx),
        ["List the files in the workspace [turn-1ee080d6]", "ls -la"]
    );
    assert!(shown(&harness, &format!("{call}-running"), cx));
    push(&harness, EMPTY, &events(tool, 8..=10), cx, |harness, cx| {
        !shown(harness, "transcript-tool-call_d22a66cf4299-running", cx)
    });
    assert_eq!(rows(&harness, cx).len(), 2, "the call keeps its row");
    assert!(shown(&harness, call, cx));
    push(&harness, EMPTY, &events(tool, 11..=11), cx, last_is("The "));
    assert_eq!(
        rows(&harness, cx),
        [
            "List the files in the workspace [turn-1ee080d6]",
            "Listed 1 directory",
            "The "
        ]
    );
    push(
        &harness,
        EMPTY,
        &events(tool, 12..=24),
        cx,
        |harness, cx| {
            !shown(harness, "transcript-working", cx)
                && last_row(harness, cx).as_deref()
                    == Some("The workspace is empty apart from the dot entries.")
        },
    );
    let rows = rows(&harness, cx);
    assert_eq!(rows.len(), 3);
    assert!(rows[1].starts_with("Worked for "), "{rows:?}");
}

#[gpui_kit::test]
fn unknown_events_are_skipped_and_later_events_still_apply(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_midturn.http")], cx);
    open_live(&harness, POPULATED, cx);
    let before = rows(&harness, cx);
    let unknown = [
        "event: response.mystery\ndata: {\"type\": \"response.mystery\", \"item\": {\"id\": \"x\"}}\n\n".to_owned(),
        "event: response.output_text.delta\ndata: {not json\n\n".to_owned(),
        "data: {\"type\": \"response.output_text.delta\", \"delta\": \"orphan \"}\n\n".to_owned(),
        "event: response.output_text.delta\ndata: {\"type\": \"response.output_text.delta\", \"delta\": 7}\n\n".to_owned(),
    ];
    let mut sent = unknown.to_vec();
    sent.extend(events("sse_connect_midturn.http", 0..=2));
    push(
        &harness,
        POPULATED,
        &sent,
        cx,
        last_is("First I read the snapshot, then I open the stream, then I merge "),
    );
    let mut expected = before;
    expected.push("First I read the snapshot, then I open the stream, then I merge ".into());
    assert_eq!(rows(&harness, cx), expected);
}

#[gpui_kit::test]
fn an_empty_session_shows_its_first_live_item(cx: &mut TestAppContext) {
    let harness = enter(
        &[(FIRST_LIVE, "session_snapshot_first_item_before.http")],
        cx,
    );
    open_live(&harness, FIRST_LIVE, cx);
    assert!(shown(&harness, "transcript-empty-heading", cx));
    let first = "sse_first_item_turn.http";
    push(
        &harness,
        FIRST_LIVE,
        &events(first, 0..=8),
        cx,
        |harness, cx| shown(harness, "transcript-working", cx),
    );
    assert!(!shown(&harness, "transcript-empty", cx));
    assert_eq!(rows(&harness, cx), ["Hello [turn-c6067116]"]);
    push(
        &harness,
        FIRST_LIVE,
        &events(first, 9..=23),
        cx,
        |harness, cx| !shown(harness, "transcript-working", cx),
    );
    assert_eq!(
        rows(&harness, cx),
        [
            "Hello [turn-c6067116]",
            "Hello. This is the first item in this session."
        ]
    );
    assert!(!shown(&harness, "transcript-empty", cx));
}

#[gpui_kit::test]
fn switching_sessions_discards_what_the_old_stream_still_sends(cx: &mut TestAppContext) {
    let harness = enter(
        &[
            (POPULATED, "session_snapshot_midturn.http"),
            (EMPTY, "session_snapshot_empty.http"),
        ],
        cx,
    );
    open_live(&harness, POPULATED, cx);
    for event in events("sse_connect_midturn.http", 0..=2) {
        harness
            .server
            .streams()
            .send(&stream_path(POPULATED), &event);
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    open_live(&harness, EMPTY, cx);
    let old = stream_path(POPULATED);
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&old) == 0
    });
    for _ in 0..20 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
    }
    assert!(rows(&harness, cx).is_empty(), "{:?}", rows(&harness, cx));
    assert!(shown(&harness, "transcript-empty-heading", cx));
    assert!(!shown(&harness, "transcript-working", cx));
    assert_eq!(
        harness.server.streams().requests(&stream_path(EMPTY)).len(),
        1
    );
    assert_eq!(harness.server.streams().open(&stream_path(EMPTY)), 1);
}

#[gpui_kit::test]
fn the_running_indicator_follows_the_session_status(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    open_live(&harness, POPULATED, cx);
    assert!(!shown(&harness, "transcript-working", cx));
    let text = "sse_text_turn.http";
    push(
        &harness,
        POPULATED,
        &events(text, 5..=5),
        cx,
        |harness, cx| shown(harness, "transcript-working", cx),
    );
    assert_eq!(
        label(&harness, "transcript-working", cx).as_deref(),
        Some("Working…")
    );
    assert_eq!(
        label(&harness, "transcript-working-label", cx).as_deref(),
        Some("Working…")
    );
    cx.executor()
        .advance_clock(omnigent_native::transcript::WORKING_ROTATION);
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "transcript-working-label", cx).as_deref(),
        Some("Cooking…")
    );
    assert_eq!(
        label(&harness, "transcript-working", cx).as_deref(),
        Some("Working…"),
        "screen readers keep one label"
    );
    push(
        &harness,
        POPULATED,
        &events(text, 45..=45),
        cx,
        |harness, cx| !shown(harness, "transcript-working", cx),
    );
}

#[gpui_kit::test]
fn a_running_snapshot_shows_the_indicator_at_once(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_midturn.http")], cx);
    open_live(&harness, POPULATED, cx);
    assert!(shown(&harness, "transcript-working", cx));
}

// ---- The stream's end (code review of spec #10) ----

const STREAM_ENDED: &str = "transcript-stream-ended";
const TURN_FAILED: &str = "transcript-turn-failed";
const STREAM_RETRY: &str = "transcript-stream-try-again";
const STREAM_DISCLOSURE: &str = "transcript-stream-ended-toggle";
const STREAM_MESSAGE: &str = "transcript-stream-ended-message";
const STREAM_DISMISS: &str = "transcript-stream-ended-dismiss";
const STREAM_COPY: &str = "transcript-stream-ended-copy";

#[gpui_kit::test]
fn a_stream_the_server_closes_reads_the_snapshot_once_more(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    let path = snapshot_path(POPULATED);
    harness.server.set_session(
        POPULATED,
        &[
            "session_snapshot_midturn.http",
            "synthetic_session_snapshot_recovered.http",
        ],
    );
    open_live(&harness, POPULATED, cx);
    assert!(shown(&harness, "transcript-working", cx));
    push(
        &harness,
        POPULATED,
        &["data: [DONE]\n\n".to_owned()],
        cx,
        |harness, cx| {
            harness.server.requests_to(&snapshot_path(POPULATED)).len() == 2
                && !shown(harness, "transcript-working", cx)
        },
    );
    assert_eq!(rows(&harness, cx).len(), 7);
    assert!(
        !shown(&harness, STREAM_ENDED, cx),
        "a closed stream is no failure"
    );
    for _ in 0..40 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
    }
    assert_eq!(
        harness.server.requests_to(&path).len(),
        2,
        "read once more only"
    );
    assert_eq!(
        harness
            .server
            .streams()
            .requests(&stream_path(POPULATED))
            .len(),
        1
    );
}

#[gpui_kit::test]
fn a_stream_lost_for_good_hides_the_working_row_and_stops_its_calls(cx: &mut TestAppContext) {
    let harness = enter(&[(EMPTY, "session_snapshot_empty.http")], cx);
    open_live(&harness, EMPTY, cx);
    let tool = "sse_tool_turn.http";
    push(&harness, EMPTY, &events(tool, 0..=7), cx, last_is("ls -la"));
    let running = "transcript-tool-call_d22a66cf4299-running";
    assert!(shown(&harness, running, cx));
    assert!(shown(&harness, "transcript-working", cx));
    lose_stream(&harness, EMPTY);
    settle(&harness, cx, |harness, cx| shown(harness, TURN_FAILED, cx));
    assert!(
        !shown(&harness, "transcript-working", cx),
        "no Working row once the stream was given up on, though the last known status reads running"
    );
    cx.executor()
        .advance_clock(omnigent_native::transcript::WORKING_ROTATION);
    cx.run_until_parked();
    assert!(!shown(&harness, "transcript-working", cx));
    assert!(!shown(&harness, running, cx), "no call spins on");
    assert!(
        shown(&harness, "transcript-tool-call_d22a66cf4299-failed", cx),
        "the unanswered call reads failed, as the official failed turn's"
    );
}

#[gpui_kit::test]
fn the_connection_notice_is_the_official_pill(cx: &mut TestAppContext) {
    let harness = enter(&[(EMPTY, "session_snapshot_empty.http")], cx);
    open_live(&harness, EMPTY, cx);
    lose_stream(&harness, EMPTY);
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    assert_eq!(
        label(&harness, STREAM_ENDED, cx).as_deref(),
        Some("The live connection to the assistant is unavailable")
    );
    assert!(
        !shown(&harness, STREAM_RETRY, cx),
        "the official notice offers no retry"
    );
    assert!(!shown(&harness, STREAM_MESSAGE, cx), "starts folded");
    assert_eq!(
        label(&harness, STREAM_DISMISS, cx).as_deref(),
        Some("Dismiss error message")
    );
    assert_eq!(
        snapshot(&harness, STREAM_DISCLOSURE, cx).expanded(),
        Some(false)
    );
    let key = cx
        .update_window(harness.window, |_, window, cx| {
            for _ in 0..40 {
                window.focus_next(cx);
                window.render_frame(cx);
                if window.find(SharedString::from(STREAM_DISCLOSURE)).focused() == Some(true) {
                    return true;
                }
            }
            false
        })
        .unwrap();
    assert!(key, "the disclosure is reached from the keyboard");
    cx.update_window(harness.window, |_, window, cx| window.press("enter", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        snapshot(&harness, STREAM_DISCLOSURE, cx).expanded(),
        Some(true)
    );
    assert_eq!(
        label(&harness, STREAM_MESSAGE, cx).as_deref(),
        Some("Reload the page to reconnect.")
    );
    assert_eq!(
        label(&harness, STREAM_COPY, cx).as_deref(),
        Some("Copy error message")
    );
    click(&harness, STREAM_COPY, cx);
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("Reload the page to reconnect.")
    );
    assert_eq!(
        label(&harness, STREAM_COPY, cx).as_deref(),
        Some("Error message copied")
    );
    click(&harness, STREAM_DISCLOSURE, cx);
    assert!(!shown(&harness, STREAM_MESSAGE, cx), "folds again");
    click(&harness, STREAM_DISMISS, cx);
    assert!(!shown(&harness, STREAM_ENDED, cx));
    assert!(
        shown(&harness, "transcript-empty-heading", cx),
        "the rest of the page stays"
    );
}

#[gpui_kit::test]
fn the_connection_notice_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, &[(EMPTY, "session_snapshot_empty.http")], cx);
    open_live(&harness, EMPTY, cx);
    lose_stream(&harness, EMPTY);
    settle(&harness, cx, |harness, cx| shown(harness, STREAM_ENDED, cx));
    click(&harness, STREAM_DISCLOSURE, cx);
    for id in [STREAM_ENDED, STREAM_MESSAGE, STREAM_DISMISS, STREAM_COPY] {
        let text = label(&harness, id, cx).unwrap_or_default();
        assert!(
            text.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)),
            "{id}: {text:?}"
        );
    }
}

#[gpui_kit::test]
fn a_stream_that_does_not_open_is_reported_and_opening_the_session_again_opens_it(
    cx: &mut TestAppContext,
) {
    let harness = enter(
        &[
            (POPULATED, "session_snapshot_midturn.http"),
            (EMPTY, "session_snapshot_empty.http"),
        ],
        cx,
    );
    click(&harness, &row_id(POPULATED), cx);
    settle(&harness, cx, |harness, cx| shown(harness, TURN_FAILED, cx));
    assert!(
        !shown(&harness, "transcript-working", cx),
        "the stream was given up on, though the snapshot's status reads running"
    );
    assert_eq!(rows(&harness, cx).len(), 6);
    let stream = stream_path(POPULATED);
    harness
        .server
        .streams()
        .serve(&stream, "sse_text_turn.http");
    click(&harness, &row_id(EMPTY), cx);
    click(&harness, &row_id(POPULATED), cx);
    settle(&harness, cx, |harness, cx| {
        harness.server.streams().open(&stream) == 1 && shown(harness, "transcript-working", cx)
    });
    assert!(!shown(&harness, TURN_FAILED, cx));
}

#[gpui_kit::test]
fn the_wordmark_returns_to_the_landing_and_stops_the_stream(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, "session_snapshot_populated.http")], cx);
    open_live(&harness, POPULATED, cx);
    click(&harness, "sidebar-brand", cx);
    assert!(!shown(&harness, "transcript", cx));
    assert!(shown(&harness, "landing-heading", cx));
    assert_ne!(
        snapshot(&harness, &row_id(POPULATED), cx).selected(),
        Some(true)
    );
    assert!(cx.update(|cx| harness.shell.read(cx).transcript().is_none()));
    let stream = stream_path(POPULATED);
    settle(&harness, cx, |harness, _| {
        harness.server.streams().open(&stream) == 0
    });
    click(&harness, &row_id(POPULATED), cx);
    assert_eq!(rows(&harness, cx).len(), 5, "the row opens again");
}

// ---- Tool calls and their results (ticket #66) ----

/// Whether `id` is on the page, scrolled into view first.
fn seen(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    reveal(harness, id, cx);
    shown(harness, id, cx)
}

/// The label of `id`, scrolled into view first.
fn read(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    reveal(harness, id, cx);
    label(harness, id, cx)
}

const TOOLS: &str = "synthetic_markdown_tools_as_design.http";
/// The second turn's fold, its run, and its calls.
const WORKED: &str = "transcript-row-3e1a1d79f6f744efada12790bf505323";
const WORKED_RUN: &str = "transcript-row-run-3e1a1d79f6f744efada12790bf505323";
const CAT: &str = "transcript-tool-call_b4ab582b25e7";
const READ: &str = "transcript-tool-call_553df3da5991";
/// The reply after the second turn's work.
const PROSE: &str = "transcript-row-44c7cd7d4dd34259bfffda64be899aec";
/// The third turn's run and its two failed calls.
const FAILED_RUN: &str = "transcript-row-run-fc6e3db86dc54393ac3b5938561c92ca";
const LS: &str = "transcript-tool-call_327d0bf7e6bd";
const MISSING: &str = "transcript-tool-call_f399e1342d4f";
const WORKSPACE: &str = "/home/user/fixtures/spec11/workspace";

fn toggle(id: &str) -> String {
    format!("{id}-toggle")
}

fn call_part(id: &str, part: &str) -> String {
    format!("{id}-{part}")
}

/// Opens the tools session and its second turn down to its calls.
fn open_second_turn(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, &row_id(POPULATED), cx);
    click(harness, &toggle(WORKED), cx);
    click(harness, &toggle(WORKED_RUN), cx);
}

#[gpui_kit::test]
fn folds_open_and_close_on_click_down_to_each_call(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    click(&harness, &row_id(POPULATED), cx);
    assert_eq!(
        snapshot(&harness, &toggle(WORKED), cx).expanded(),
        Some(false)
    );
    assert!(
        !seen(&harness, WORKED_RUN, cx),
        "the turn's work starts folded"
    );
    click(&harness, &toggle(WORKED), cx);
    assert_eq!(
        snapshot(&harness, &toggle(WORKED), cx).expanded(),
        Some(true)
    );
    assert_eq!(
        read(&harness, WORKED_RUN, cx).as_deref(),
        Some("Read 2 files, edited 1 file")
    );
    assert!(!seen(&harness, CAT, cx));
    click(&harness, &toggle(WORKED_RUN), cx);
    assert_eq!(
        read(&harness, CAT, cx).as_deref(),
        Some("cat notes.md +1 line")
    );
    assert!(
        !seen(&harness, &call_part(CAT, "body"), cx),
        "a call starts closed"
    );
    click(&harness, &toggle(CAT), cx);
    assert_eq!(snapshot(&harness, &toggle(CAT), cx).expanded(), Some(true));
    assert!(seen(&harness, &call_part(CAT, "body"), cx));
    click(&harness, &toggle(CAT), cx);
    assert!(
        !seen(&harness, &call_part(CAT, "body"), cx),
        "and closes again"
    );
    click(&harness, &toggle(WORKED), cx);
    assert!(!seen(&harness, CAT, cx));
}

#[gpui_kit::test]
fn an_opened_turn_fold_comes_to_the_top_with_what_was_open_in_it(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    open_second_turn(&harness, cx);
    click(&harness, &toggle(CAT), cx);
    click(&harness, &toggle(READ), cx);
    let above = snapshot(&harness, WORKED, cx).bounds().top();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.scroll(
            "transcript",
            ScrollDelta::Pixels(point(px(0.), px(300.) - above)),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    click(&harness, &toggle(WORKED), cx);
    assert!(!seen(&harness, CAT, cx));
    click(&harness, &toggle(WORKED), cx);
    assert!(
        seen(&harness, &call_part(CAT, "body"), cx),
        "what was open stays open"
    );
    let top = snapshot(&harness, WORKED, cx).bounds().top();
    let view = snapshot(&harness, "transcript", cx).bounds().top();
    assert!(
        (top - view - px(60.)).abs() < px(2.),
        "an opened fold comes to the top, under the header: {top:?}"
    );
    let cat = call_part(CAT, "raw");
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(cat.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        snapshot(&harness, WORKED, cx).bounds().top(),
        top,
        "what opens under it leaves the fold where it is"
    );
}

#[gpui_kit::test]
fn a_shell_call_shows_its_command_apart_from_its_output_and_the_prose(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    open_second_turn(&harness, cx);
    click(&harness, &toggle(CAT), cx);
    assert_eq!(
        read(&harness, &call_part(CAT, "cwd"), cx).as_deref(),
        Some(WORKSPACE)
    );
    assert_eq!(
        read(&harness, &call_part(CAT, "command"), cx).as_deref(),
        Some("cat notes.md\nprintf \"caf\\u00e9 \\u2014 done\\n\"")
    );
    assert_eq!(
        read(&harness, &call_part(CAT, "output"), cx).as_deref(),
        Some("# Notes\n\n- stall guard: 45 s\n- backoff cap: 30 s\ncafé — done")
    );
    assert_eq!(
        read(&harness, &call_part(CAT, "status"), cx).as_deref(),
        Some("exit 0")
    );
    let command = snapshot(&harness, &call_part(CAT, "command"), cx).bounds();
    let output = snapshot(&harness, &call_part(CAT, "output"), cx).bounds();
    let body = snapshot(&harness, &call_part(CAT, "body"), cx).bounds();
    assert!(
        command.bottom() <= output.top(),
        "the call, then its result"
    );
    let prose = snapshot(&harness, PROSE, cx).bounds();
    assert!(
        body.bottom() <= prose.top(),
        "the reply stays apart, under the work"
    );
    let row = snapshot(&harness, CAT, cx).bounds();
    assert_eq!(body.left(), row.left() + px(8.), "indented from the start");
    assert!(
        !seen(&harness, &call_part(CAT, "error"), cx),
        "a shell call has no error box"
    );
}

#[gpui_kit::test]
fn copy_buttons_write_the_calls_own_strings(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    open_second_turn(&harness, cx);
    click(&harness, &toggle(CAT), cx);
    let copy_command = call_part(CAT, "copy-command");
    assert_eq!(
        read(&harness, &copy_command, cx).as_deref(),
        Some("Copy command")
    );
    click(&harness, &copy_command, cx);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("cat notes.md\nprintf \"caf\\u00e9 \\u2014 done\\n\"")
    );
    assert_eq!(read(&harness, &copy_command, cx).as_deref(), Some("Copied"));
    click(&harness, &call_part(CAT, "copy-output"), cx);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("# Notes\n\n- stall guard: 45 s\n- backoff cap: 30 s\ncafé — done")
    );
    assert_eq!(
        read(&harness, &copy_command, cx).as_deref(),
        Some("Copy command"),
        "only the last copy shows as copied"
    );
    assert!(!seen(&harness, &call_part(CAT, "input"), cx));
    click(&harness, &call_part(CAT, "raw"), cx);
    click(&harness, &call_part(CAT, "copy-input"), cx);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some(
            r#"{
  "command": "cat notes.md\nprintf \"caf\\u00e9 \\u2014 done\\n\"",
  "timeout": 10
}"#
        )
    );
    click(&harness, &call_part(CAT, "copy-result"), cx);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some(&*format!(
            r##"{{
  "stdout": "# Notes\n\n- stall guard: 45 s\n- backoff cap: 30 s\ncafé — done\n",
  "stderr": "",
  "exit_code": 0,
  "timed_out": false,
  "shell": "/usr/bin/bash",
  "cwd": "{WORKSPACE}"
}}"##
        ))
    );
}

#[gpui_kit::test]
fn another_call_shows_its_input_and_result_as_fields_or_raw(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    open_second_turn(&harness, cx);
    click(&harness, &toggle(READ), cx);
    assert_eq!(
        read(&harness, &call_part(READ, "input-label"), cx).as_deref(),
        Some("Input")
    );
    assert_eq!(
        read(&harness, &call_part(READ, "result-label"), cx).as_deref(),
        Some("Result")
    );
    assert_eq!(
        read(&harness, &call_part(READ, "view"), cx).as_deref(),
        Some("Tool call view")
    );
    let input = snapshot(&harness, &call_part(READ, "input"), cx).bounds();
    let result = snapshot(&harness, &call_part(READ, "result"), cx).bounds();
    assert!(input.bottom() < result.top(), "the input, then the result");
    assert_eq!(
        snapshot(&harness, &call_part(READ, "tab-fields"), cx).selected(),
        Some(true)
    );
    let tabs = snapshot(&harness, &call_part(READ, "view"), cx).bounds();
    assert_eq!(tabs.size.height, px(24.), "the official h-6 switch");
    click(&harness, &call_part(READ, "tab-raw"), cx);
    assert_eq!(
        snapshot(&harness, &call_part(READ, "tab-raw"), cx).selected(),
        Some(true)
    );
    assert!(!seen(&harness, &call_part(READ, "input-label"), cx));
    assert_eq!(
        read(&harness, &call_part(READ, "input"), cx).as_deref(),
        Some("{\n  \"path\": \"notes.md\"\n}")
    );
    click(&harness, &call_part(READ, "copy-input"), cx);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("{\n  \"path\": \"notes.md\"\n}")
    );
    // The opened result runs below the fold, under the composer.
    wheel(&harness, &call_part(READ, "input"), -400., cx);
    click(&harness, &call_part(READ, "copy-result"), cx);
    let copied = clipboard(cx).unwrap_or_default();
    assert!(
        copied.starts_with(&format!(
            "{{\n  \"path\": \"{WORKSPACE}/notes.md\",\n  \"content\": "
        )),
        "{copied}"
    );
    assert_eq!(
        read(&harness, &call_part(READ, "result"), cx).as_deref(),
        Some(copied.as_str())
    );
}

#[gpui_kit::test]
fn a_failed_result_shows_the_error_box_and_a_failed_command_its_exit_code(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    click(&harness, &row_id(POPULATED), cx);
    assert_eq!(
        read(&harness, FAILED_RUN, cx).as_deref(),
        Some("Listed 1 directory, read 1 file")
    );
    click(&harness, &toggle(FAILED_RUN), cx);
    click(&harness, &toggle(MISSING), cx);
    let error = snapshot(&harness, &call_part(MISSING, "error"), cx);
    assert_eq!(error.role(), Some(Role::Alert));
    assert_eq!(
        error.label(),
        Some(&*format!(
            "os_env helper exception: [Errno 2] No such file or directory: '{WORKSPACE}/missing.txt'"
        ))
    );
    assert!(
        !seen(&harness, &call_part(MISSING, "result"), cx),
        "the error is the result"
    );
    click(&harness, &toggle(LS), cx);
    assert_eq!(
        read(&harness, &call_part(LS, "status"), cx).as_deref(),
        Some("exit 2")
    );
    assert_eq!(
        read(&harness, &call_part(LS, "output"), cx).as_deref(),
        Some("ls: cannot access '/nonexistent-dir': No such file or directory")
    );
    assert!(!seen(&harness, &call_part(LS, "error"), cx));
    assert!(
        !seen(&harness, &format!("{MISSING}-failed"), cx),
        "the row keeps its status icon"
    );
}

#[gpui_kit::test]
fn an_opened_call_mirrors_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, &[(POPULATED, TOOLS)], cx);
    open_second_turn(&harness, cx);
    click(&harness, &toggle(READ), cx);
    let body = snapshot(&harness, &call_part(READ, "body"), cx).bounds();
    let row = snapshot(&harness, READ, cx).bounds();
    assert_eq!(
        body.right(),
        row.right() - px(8.),
        "indented from the right"
    );
    for id in [call_part(READ, "input-label"), call_part(READ, "view")] {
        let text = read(&harness, &id, cx).unwrap_or_default();
        assert!(
            text.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)),
            "{id}: {text:?}"
        );
    }
}

const TURN_ERROR: &str = "transcript-error-dd4c563011284c02a37b5db98f288475";

#[gpui_kit::test]
fn a_recorded_failure_shows_as_the_official_error_pill(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    click(&harness, &row_id(POPULATED), cx);
    assert_eq!(
        read(&harness, TURN_ERROR, cx).as_deref(),
        Some("Hello_world ran into an error during this turn.")
    );
    let message = call_part(TURN_ERROR, "message");
    assert!(!seen(&harness, &message, cx), "the pill starts folded");
    click(&harness, &toggle(TURN_ERROR), cx);
    assert_eq!(
        read(&harness, &message, cx).as_deref(),
        Some(
            "inner executor error: OpenAI Agents SDK error: Tool no_such_tool not found in agent \
             Omnigent"
        )
    );
    click(&harness, &call_part(TURN_ERROR, "copy"), cx);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some(
            "inner executor error: OpenAI Agents SDK error: Tool no_such_tool not found in agent \
             Omnigent"
        )
    );
    click(&harness, &call_part(TURN_ERROR, "dismiss"), cx);
    assert!(!seen(&harness, TURN_ERROR, cx), "dismissed, it is gone");
}

#[gpui_kit::test]
fn the_tool_wrap_toggle_is_the_code_blocks_one(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    open_second_turn(&harness, cx);
    click(&harness, &toggle(CAT), cx);
    assert!(cx.update(|cx| omnigent_native::transcript::CodeWrap::get(cx)));
    let wrap = call_part(CAT, "wrap");
    click(&harness, &wrap, cx);
    assert!(
        !cx.update(|cx| omnigent_native::transcript::CodeWrap::get(cx)),
        "one choice for every code block and panel"
    );
    assert_eq!(
        read(&harness, &wrap, cx).as_deref(),
        Some("Enable word wrap")
    );
}

const WRITE: &str = "transcript-tool-call_ca901b8dc607";

#[gpui_kit::test]
fn a_write_shows_its_added_lines_and_opens_to_its_diff(cx: &mut TestAppContext) {
    let harness = enter(&[(POPULATED, TOOLS)], cx);
    open_second_turn(&harness, cx);
    assert_eq!(
        read(&harness, WRITE, cx).as_deref(),
        Some("Write notes.md +4")
    );
    assert_eq!(
        read(&harness, &call_part(WRITE, "counts"), cx).as_deref(),
        Some("+4")
    );
    assert_eq!(
        read(&harness, &call_part(WRITE, "path"), cx).as_deref(),
        Some("notes.md"),
        "the path is drawn as a link"
    );
    assert!(
        !seen(&harness, &call_part(READ, "counts"), cx),
        "a read changes nothing"
    );
    click(&harness, &toggle(WRITE), cx);
    assert_eq!(
        read(&harness, &call_part(WRITE, "tab-fields"), cx).as_deref(),
        Some("Diff")
    );
    let diff = "+# Notes\n+\n+- stall guard: 45 s\n+- backoff cap: 30 s";
    assert_eq!(
        read(&harness, &call_part(WRITE, "diff"), cx).as_deref(),
        Some(diff)
    );
    click(&harness, &call_part(WRITE, "copy-diff"), cx);
    assert_eq!(clipboard(cx).as_deref(), Some(diff));
    click(&harness, &call_part(WRITE, "tab-raw"), cx);
    assert!(seen(&harness, &call_part(WRITE, "input"), cx));
    assert!(!seen(&harness, &call_part(WRITE, "diff"), cx));
}

// ---- Very large messages and tool results (ticket #68) ----

/// `synthetic_large_items_as_design.http`: a 2,527,844-unit reply, a
/// `seq` shell call printing 80,000 lines (3.36 MB), and a 15,051-unit
/// prompt.
const LARGE: &str = "synthetic_large_items_as_design.http";
const LARGE_REPLY: &str = "17f1d56bc92f4691a1aa2c98df6c742f";
const LARGE_PROMPT: &str = "003eddb947a3432799d0d1e16d68e97d";
const SEQ_WORKED: &str = "transcript-row-0ef5263f1d0c4e1a9574eca6c87a7a0c";
const SEQ_RUN: &str = "transcript-row-run-0ef5263f1d0c4e1a9574eca6c87a7a0c";
const SEQ: &str = "transcript-tool-call_e5e96e115a59";

fn text_part(item: &str, part: &str) -> String {
    format!("transcript-text-{item}-{part}")
}

/// The `seq` call's printed text, as the shell panel reads it: stdout
/// without its closing newline.
fn seq_output() -> String {
    let raw = std::fs::read_to_string(format!(
        "{}/tests/fixtures/v0.24.0/{LARGE}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let body = raw.split_once("\r\n\r\n").expect("a body").1;
    let snapshot: serde_json::Value = serde_json::from_str(body).expect("JSON");
    let output = snapshot["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| {
            item["data"]["call_id"] == "call_e5e96e115a59" && item["data"]["output"].is_string()
        })
        .and_then(|item| item["data"]["output"].as_str())
        .expect("the output");
    let record: serde_json::Value = serde_json::from_str(output).expect("JSON output");
    record["stdout"]
        .as_str()
        .expect("stdout")
        .trim_end_matches('\n')
        .to_owned()
}

#[gpui_kit::test]
fn a_huge_reply_shows_plain_marked_text_that_expands_and_copies_whole(cx: &mut TestAppContext) {
    let harness = open_session(LARGE, ENGLISH, cx);
    let more = text_part(LARGE_REPLY, "more");
    assert_eq!(
        read(&harness, &more, cx).as_deref(),
        Some("… [2327844 more characters not shown]"),
        "the official marker, its count in UTF-16 units"
    );
    let toggle = text_part(LARGE_REPLY, "toggle");
    assert_eq!(read(&harness, &toggle, cx).as_deref(), Some("Expand"));
    assert!(!seen(&harness, &text_part(LARGE_REPLY, "full"), cx));
    let source = source_of(LARGE, LARGE_REPLY);
    assert_eq!(source.chars().count(), 2_500_067);
    assert_eq!(
        copy_in(
            &harness,
            "transcript-rows",
            &actions_part("copy", LARGE_REPLY),
            cx
        )
        .as_deref(),
        Some(source.as_str()),
        "Copy writes the whole reply, not what shows"
    );
    click(&harness, &toggle, cx);
    assert!(seen(&harness, &text_part(LARGE_REPLY, "full"), cx));
    assert!(!seen(&harness, &more, cx));
    assert_eq!(read(&harness, &toggle, cx).as_deref(), Some("Collapse"));
    let full = snapshot(&harness, &text_part(LARGE_REPLY, "full"), cx);
    assert_eq!(full.bounds().size.height, px(576.), "36rem tall");
    click(&harness, &toggle, cx);
    assert!(seen(&harness, &more, cx));
}

#[gpui_kit::test]
fn a_huge_shell_output_previews_80_lines_and_expands_in_place(cx: &mut TestAppContext) {
    let harness = open_session(LARGE, ENGLISH, cx);
    click(&harness, &toggle(SEQ_WORKED), cx);
    click(&harness, &toggle(SEQ_RUN), cx);
    click(&harness, &toggle(SEQ), cx);
    let bar = call_part(SEQ, "output-bar");
    assert_eq!(
        read(&harness, &bar, cx).as_deref(),
        Some(
            "Previewing output (80 lines / 3,359 chars shown; 79,920 lines hidden, 3,356,640 chars hidden)"
        )
    );
    let preview = snapshot(&harness, &call_part(SEQ, "output"), cx);
    assert!(
        preview.bounds().size.height < px(400.),
        "the preview is cut at 20rem: {:?}",
        preview.bounds()
    );
    let output = seq_output();
    click(&harness, &call_part(SEQ, "copy-output"), cx);
    assert_eq!(
        clipboard(cx),
        Some(output),
        "Copy output writes the whole output"
    );
    click(&harness, &call_part(SEQ, "output-toggle"), cx);
    assert_eq!(
        read(&harness, &bar, cx).as_deref(),
        Some("Showing full output (80,000 lines / 3,359,999 chars)")
    );
    assert_eq!(
        read(&harness, &call_part(SEQ, "output-toggle"), cx).as_deref(),
        Some("Collapse")
    );
    let full = snapshot(&harness, &call_part(SEQ, "output-full"), cx);
    assert_eq!(full.bounds().size.height, px(576.));
    click(&harness, &call_part(SEQ, "raw"), cx);
    let raw = read(&harness, &call_part(SEQ, "result-bar"), cx).unwrap_or_default();
    assert!(
        raw.starts_with("Previewing output (") && raw.contains("12,000 chars shown"),
        "the raw result previews too: {raw}"
    );
}

#[gpui_kit::test]
fn an_expanded_output_unwrapped_keeps_its_scroll_across_redraws(cx: &mut TestAppContext) {
    let harness = open_session(LARGE, ENGLISH, cx);
    click(&harness, &toggle(SEQ_WORKED), cx);
    click(&harness, &toggle(SEQ_RUN), cx);
    click(&harness, &toggle(SEQ), cx);
    click(&harness, &call_part(SEQ, "wrap"), cx);
    assert!(!cx.update(|cx| omnigent_native::transcript::CodeWrap::get(cx)));
    click(&harness, &call_part(SEQ, "output-toggle"), cx);
    let full = call_part(SEQ, "output-full");
    reveal(&harness, &full, cx);
    let line = |number: usize| format!("{full}-line-{number}");
    // The rows the list lays out: those its own scroll brings into view.
    let in_sight = |cx: &mut TestAppContext| -> Vec<usize> {
        let line = &line;
        cx.update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            (1..=400)
                .filter(|n| window.try_find(SharedString::from(line(*n))).is_some())
                .collect()
        })
        .unwrap()
    };
    let before = in_sight(cx).first().copied().unwrap_or_default();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.scroll(
            SharedString::from(full.clone()),
            ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        );
    })
    .unwrap();
    let scrolled = in_sight(cx);
    assert!(
        scrolled.first().is_some_and(|first| *first > before + 50),
        "the output scrolled from line {before}: {scrolled:?}"
    );
    harness.shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(
        in_sight(cx),
        scrolled,
        "a redraw keeps the output where it was"
    );
}

#[gpui_kit::test]
fn a_long_prompt_folds_and_copies_whole(cx: &mut TestAppContext) {
    for (language, show, hide) in [
        (
            ENGLISH,
            "Show full prompt (15,051 chars)",
            "Collapse prompt",
        ),
        (ARABIC, "عرض الطلب كاملًا (15,051 حرفًا)", "طي الطلب"),
    ] {
        let harness = open_session(LARGE, language, cx);
        let toggle = format!("transcript-prompt-{LARGE_PROMPT}-toggle");
        assert_eq!(read(&harness, &toggle, cx).as_deref(), Some(show));
        let folded = snapshot(&harness, &message(LARGE_PROMPT), cx).bounds();
        assert!(folded.size.height < px(340.), "{folded:?}");
        click(&harness, &toggle, cx);
        assert_eq!(read(&harness, &toggle, cx).as_deref(), Some(hide));
        let open = snapshot(&harness, &message(LARGE_PROMPT), cx).bounds();
        assert!(open.size.height > folded.size.height * 2.);
        assert_eq!(
            copy_in(
                &harness,
                "transcript-rows",
                &actions_part("copy", LARGE_PROMPT),
                cx
            ),
            Some(source_of(LARGE, LARGE_PROMPT))
        );
    }
}

/// Frame times with the platform's own text system (the test platform's
/// draws no text), for the large session: opened, scrolled through, and
/// with the reply and the `seq` output expanded and scrolled inside.
/// Prints each phase's mean and worst frame; fails past a frame budget
/// far above what an interactive frame takes, so a frame that lays out the
/// whole of a multi-megabyte item fails it (that took minutes). The budget
/// is wide (2 s) so a busy machine or CI runner, where an ordinary frame here
/// was measured at up to 275 ms, does not fail it.
#[test]
fn large_items_keep_every_frame_short() {
    let text = gpui_kit::platform::current_platform(true).text_system();
    let mut context = TestAppContext::build_with_text_system(
        gpui_kit::TestDispatcher::new(0),
        Some("large_items_keep_every_frame_short"),
        text,
    );
    let cx = &mut context;
    let opened = std::time::Instant::now();
    let harness = open_session(LARGE, ENGLISH, cx);
    eprintln!("open the session: {:?}", opened.elapsed());
    let frame = |harness: &Harness, cx: &mut TestAppContext, scroll: Option<(&str, f32)>| {
        let scroll = scroll.map(|(id, by)| (id.to_owned(), by));
        cx.update_window(harness.window, move |_, window, cx| {
            match &scroll {
                // The transcript itself, not a box in it that scrolls.
                Some((id, by)) if id == "transcript" => wheel_beside(window, px(*by), cx),
                Some((id, by)) => window.scroll(
                    SharedString::from(id.clone()),
                    ScrollDelta::Pixels(point(px(0.), px(*by))),
                    cx,
                ),
                None => {}
            }
            let start = std::time::Instant::now();
            window.render_frame(cx);
            start.elapsed()
        })
        .unwrap()
    };
    let mut report = Vec::new();
    let mut phase = |name: &str, times: Vec<std::time::Duration>| {
        let worst = times.iter().max().copied().unwrap_or_default();
        let mean = times.iter().sum::<std::time::Duration>() / times.len().max(1) as u32;
        eprintln!(
            "{name}: {} frames, mean {mean:?}, worst {worst:?}",
            times.len()
        );
        report.push((name.to_owned(), worst));
    };
    phase("first frame", vec![frame(&harness, cx, None)]);
    phase(
        "scroll the transcript",
        (0..40)
            .map(|_| frame(&harness, cx, Some(("transcript", 400.))))
            .collect(),
    );
    let expand = text_part(LARGE_REPLY, "toggle");
    click(&harness, &expand, cx);
    phase("reply expanded", vec![frame(&harness, cx, None)]);
    let full = text_part(LARGE_REPLY, "full");
    reveal(&harness, &full, cx);
    phase(
        "scroll the expanded reply",
        (0..40)
            .map(|_| frame(&harness, cx, Some((full.as_str(), -500.))))
            .collect(),
    );
    click(&harness, &expand, cx);
    click(&harness, &toggle(SEQ_WORKED), cx);
    click(&harness, &toggle(SEQ_RUN), cx);
    click(&harness, &toggle(SEQ), cx);
    phase("shell call opened", vec![frame(&harness, cx, None)]);
    click(&harness, &call_part(SEQ, "output-toggle"), cx);
    phase("output expanded", vec![frame(&harness, cx, None)]);
    let output = call_part(SEQ, "output-full");
    reveal(&harness, &output, cx);
    phase(
        "scroll the expanded output",
        (0..40)
            .map(|_| frame(&harness, cx, Some((output.as_str(), -500.))))
            .collect(),
    );
    phase(
        "scroll the transcript again",
        (0..40)
            .map(|_| frame(&harness, cx, Some(("transcript", -400.))))
            .collect(),
    );
    for (name, worst) in report {
        assert!(
            worst < std::time::Duration::from_secs(2),
            "{name}: a frame took {worst:?}"
        );
    }
}

/// A folded prompt has its height on the first layout, so a session that
/// ends with one opens at its bottom as the official one does.
#[test]
fn a_session_ending_in_a_long_prompt_opens_at_the_bottom() {
    let text = gpui_kit::platform::current_platform(true).text_system();
    let mut context = TestAppContext::build_with_text_system(
        gpui_kit::TestDispatcher::new(0),
        Some("a_session_ending_in_a_long_prompt_opens_at_the_bottom"),
        text,
    );
    let cx = &mut context;
    let harness = open_session(LARGE, ENGLISH, cx);
    let (view, last) = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            (
                window.find("transcript").bounds(),
                window
                    .find("transcript-row-2a35ad4c4b6149fa88b490dba4fd17df")
                    .bounds(),
            )
        })
        .unwrap();
    assert!(
        last.bottom() <= view.bottom() && last.top() >= view.top(),
        "the last reply {last:?} shows in {view:?}"
    );
}

// ---- Smoke fixes ----

/// The text painted in the transcript's rows, and the transcript's bounds.
fn row_texts(
    harness: &Harness,
    cx: &mut TestAppContext,
) -> (
    Bounds<gpui_kit::Pixels>,
    Vec<(String, Bounds<gpui_kit::Pixels>)>,
) {
    let rows = ElementId::Name("transcript-rows".into());
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        let view = window.find("transcript").bounds();
        let texts = gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&rows))
            .map(|text| (text.text().to_owned(), text.bounds()))
            .collect();
        (view, texts)
    })
    .unwrap()
}

#[gpui_kit::test]
fn text_wraps_inside_the_transcript_at_the_smallest_window(cx: &mut TestAppContext) {
    for language in [ENGLISH, ARABIC] {
        let harness = enter_sized(
            language,
            omnigent_native::app::MIN_WINDOW_SIZE,
            &[(POPULATED, "synthetic_markdown_tools_as_design.http")],
            cx,
        );
        click(&harness, &row_id(POPULATED), cx);
        for step in 0..3 {
            let (view, texts) = row_texts(&harness, cx);
            assert!(!texts.is_empty(), "{language:?}: the transcript is drawn");
            // Below the official `md` breakpoint the column keeps 16 px
            // gutters (`px-4`, `Transcript.tsx:495`).
            let gutter = px(16.);
            // A right-aligned line can end a rounding error past its edge.
            let slack = px(0.5);
            for (text, bounds) in texts {
                // The space a line wraps at hangs past the line and paints
                // nothing, as in CSS.
                if text.trim().is_empty() {
                    continue;
                }
                assert!(
                    bounds.left() >= view.left() + gutter - slack
                        && bounds.right() <= view.right() - gutter + slack,
                    "{language:?}, step {step}: {text:?} at {bounds:?} runs out of {view:?}"
                );
            }
            cx.update_window(harness.window, |_, window, cx| {
                window.render_frame(cx);
                window.scroll(
                    "transcript",
                    ScrollDelta::Pixels(point(px(0.), px(600.))),
                    cx,
                );
            })
            .unwrap();
            cx.run_until_parked();
        }
        drop(harness);
    }
}

/// Turns the mouse wheel by `dy` over `id`, as a reader does.
fn wheel(harness: &Harness, id: &str, dy: f32, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.scroll(
            SharedString::from(id.clone()),
            ScrollDelta::Pixels(point(px(0.), px(dy))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
}

/// Where `id` sits in the window: it moves only when the transcript does.
/// The transcript's column, as one of its drawn rows has it.
fn column_bounds(harness: &Harness, cx: &mut TestAppContext) -> Bounds<gpui_kit::Pixels> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.find_all("transcript-column")[0].bounds()
    })
    .unwrap()
}

/// The scroll's entries drawn now, by element id, with their bounds.
fn entry_bounds(
    harness: &Harness,
    cx: &mut TestAppContext,
) -> Vec<(String, Bounds<gpui_kit::Pixels>)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .find_all("transcript-column")
            .into_iter()
            .filter_map(|column| {
                let path = column.path();
                let entry = path.get(path.len().checked_sub(2)?)?;
                Some((element_name(std::slice::from_ref(entry)), column.bounds()))
            })
            .collect()
    })
    .unwrap()
}

/// How far the rows moved down between two readings, by an entry drawn
/// in both.
fn moved(
    before: &[(String, Bounds<gpui_kit::Pixels>)],
    after: &[(String, Bounds<gpui_kit::Pixels>)],
) -> gpui_kit::Pixels {
    before
        .iter()
        .find_map(|(key, was)| {
            after
                .iter()
                .find(|(other, _)| other == key)
                .map(|(_, now)| now.top() - was.top())
        })
        .expect("an entry drawn in both readings")
}

fn top_of(harness: &Harness, id: &str, cx: &mut TestAppContext) -> gpui_kit::Pixels {
    snapshot(harness, id, cx).bounds().top()
}

/// The first of the first 200 lines of `id` that shows, to tell where
/// its own scroll is; `None` once it is scrolled past them.
fn first_shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<usize> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        // A list lays out the rows a scroll brings in on the frame after.
        window.render_frame(cx);
        window.render_frame(cx);
        (1..=200).find(|line| {
            window
                .try_find(SharedString::from(format!("{id}-line-{line}")))
                .is_some_and(|found| found.visible())
        })
    })
    .unwrap()
}

/// Scrolls the transcript with the wheel at its start edge, beside the
/// column, until `id` sits in the middle of the window.
fn center_beside(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    for _ in 0..20 {
        let center = snapshot(harness, id, cx).bounds().center().y;
        let off = px(WINDOW.1 / 2.) - center;
        if off.abs() <= px(4.) {
            return;
        }
        cx.update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            wheel_beside(window, off, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

/// The wheel over a box that scrolls on its own moves the box while it
/// can move that way, and the transcript only from the box's end, as the
/// browser does: here from its top, and from its bottom too when the box
/// knows how tall all of it is (`whole`).
fn the_box_takes_the_wheel_until_its_end(
    harness: &Harness,
    full: &str,
    whole: bool,
    cx: &mut TestAppContext,
) {
    center_beside(harness, full, cx);
    let (page, inner) = (top_of(harness, full, cx), first_shown(harness, full, cx));
    assert_eq!(inner, Some(1), "the box opens at its top");
    wheel(harness, full, -200., cx);
    assert_eq!(top_of(harness, full, cx), page, "the transcript stays put");
    let moved = first_shown(harness, full, cx);
    assert!(
        moved.is_some_and(|line| line > 1),
        "the box scrolled: {moved:?}"
    );
    wheel(harness, full, 100_000., cx);
    assert_eq!(
        top_of(harness, full, cx),
        page,
        "the step back to the top stays in the box"
    );
    assert_eq!(first_shown(harness, full, cx), Some(1));
    wheel(harness, full, 200., cx);
    assert!(
        top_of(harness, full, cx) > page,
        "from the box's top, the transcript scrolls"
    );
    if whole {
        center_beside(harness, full, cx);
        let page = top_of(harness, full, cx);
        wheel(harness, full, -100_000_000., cx);
        assert_eq!(
            top_of(harness, full, cx),
            page,
            "the step to the end stays in the box"
        );
        assert_eq!(first_shown(harness, full, cx), None);
        wheel(harness, full, -200., cx);
        assert!(
            top_of(harness, full, cx) < page,
            "from the box's end, the transcript scrolls"
        );
    }
}

#[gpui_kit::test]
fn an_expanded_message_takes_the_wheel_until_its_end(cx: &mut TestAppContext) {
    let harness = open_session(LARGE, ENGLISH, cx);
    click(&harness, &text_part(LARGE_REPLY, "toggle"), cx);
    the_box_takes_the_wheel_until_its_end(&harness, &text_part(LARGE_REPLY, "full"), false, cx);
}

#[gpui_kit::test]
fn an_expanded_output_takes_the_wheel_until_its_end(cx: &mut TestAppContext) {
    for wrap in [false, true] {
        let harness = open_session(LARGE, ENGLISH, cx);
        click(&harness, &toggle(SEQ_WORKED), cx);
        click(&harness, &toggle(SEQ_RUN), cx);
        click(&harness, &toggle(SEQ), cx);
        if !wrap {
            click(&harness, &call_part(SEQ, "wrap"), cx);
        }
        click(&harness, &call_part(SEQ, "output-toggle"), cx);
        the_box_takes_the_wheel_until_its_end(&harness, &call_part(SEQ, "output-full"), !wrap, cx);
        drop(harness);
    }
}

/// Presses Tab until `id` has focus, at most `limit` times; whether it got
/// there.
fn tab_to(harness: &Harness, id: &str, limit: usize, cx: &mut TestAppContext) -> bool {
    for _ in 0..limit {
        cx.update_window(harness.window, |_, window, cx| window.press("tab", cx))
            .unwrap();
        cx.run_until_parked();
        let wanted = id.to_owned();
        let focused = cx
            .update_window(harness.window, move |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(SharedString::from(wanted.clone()))
                    .is_some_and(|found| found.focused() == Some(true))
            })
            .unwrap();
        if focused {
            return true;
        }
    }
    false
}

#[gpui_kit::test]
fn a_message_copy_reached_with_tab_shows_its_actions_in_view(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let prompt = "2025ea6fcab74abbb2ea873fdb5ceb29";
    let (row, copy) = (
        actions_part("actions", prompt),
        actions_part("copy", prompt),
    );
    assert!(!shown(&harness, &row, cx), "hidden at rest");
    assert!(
        tab_to(&harness, &copy, 80, cx),
        "Tab reaches the prompt's Copy"
    );
    assert!(
        shown(&harness, &row, cx),
        "the actions show while one has focus"
    );
    let (view, button) = (
        snapshot(&harness, "transcript", cx).bounds(),
        snapshot(&harness, &copy, cx).bounds(),
    );
    assert!(
        button.top() >= view.top() + px(48.) && button.bottom() <= view.bottom(),
        "the focused Copy is scrolled into view, below the header: {button:?} in {view:?}"
    );
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(UNTOUCHED.into()));
    cx.update_window(harness.window, |_, window, cx| window.press("enter", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        clipboard(cx).as_deref(),
        Some(source_of("synthetic_markdown_tools_as_design.http", prompt).as_str())
    );
}

#[gpui_kit::test]
fn tab_scrolls_the_control_it_reaches_into_view(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let rust = card(&harness, SINK_REPLY, "rust", cx);
    let copy = in_message(&harness, SINK_REPLY, &format!("{rust}-copy"), cx)
        .expect("the rust card's Copy");
    let view = snapshot(&harness, "transcript", cx).bounds();
    assert!(
        copy.bounds().bottom() < view.top(),
        "the card starts out of view, above: {:?}",
        copy.bounds()
    );
    let id = element_name(copy.path());
    assert!(tab_to(&harness, &id, 80, cx), "Tab reaches the card's Copy");
    let button = snapshot(&harness, &id, cx).bounds();
    assert!(
        button.top() >= view.top() + px(48.) && button.bottom() <= view.bottom(),
        "the focused Copy is scrolled into view, below the header: {button:?} in {view:?}"
    );
}

/// Clicks the transcript beside its column, where nothing else takes the
/// click, as a reader does before paging with the keyboard.
fn click_beside(harness: &Harness, cx: &mut TestAppContext) {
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

fn key(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| window.press(&key, cx))
        .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_page_keys_scroll_the_transcript_it_has_focus_in(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let view = snapshot(&harness, "transcript", cx).bounds();
    let scroll = snapshot(&harness, "transcript-rows", cx).bounds();
    let first = "transcript-entry-e97f83063612458db12396f598fb2732";
    let at_end = |cx: &mut TestAppContext| {
        entry_bounds(&harness, cx).into_iter().any(|(key, bounds)| {
            key == "transcript-entry-footer" && bounds.bottom() == scroll.bottom()
        })
    };
    let at_top = |cx: &mut TestAppContext| {
        entry_bounds(&harness, cx)
            .into_iter()
            .any(|(key, bounds)| key == first && bounds.top() == view.top() + px(64.))
    };
    assert!(at_end(cx), "it opens at its end");
    assert!(!at_top(cx));
    click_beside(&harness, cx);
    let before = entry_bounds(&harness, cx);
    key(&harness, "pageup", cx);
    let after = entry_bounds(&harness, cx);
    let paged = moved(&before, &after);
    assert!(
        paged > view.size.height * 0.5 && paged < view.size.height,
        "PageUp goes back most of a view: {paged:?}"
    );
    key(&harness, "up", cx);
    let up = entry_bounds(&harness, cx);
    let line = moved(&after, &up);
    assert!(
        line > px(20.) && line < px(100.),
        "Up goes back a little: {line:?}"
    );
    key(&harness, "down", cx);
    assert_eq!(
        moved(&up, &entry_bounds(&harness, cx)),
        -line,
        "Down comes forward as much"
    );
    key(&harness, "pagedown", cx);
    assert!(at_end(cx));
    key(&harness, "ctrl-home", cx);
    assert!(at_top(cx), "ctrl-Home goes to the top");
    key(&harness, "end", cx);
    assert!(at_end(cx), "End goes to the end");
    key(&harness, "home", cx);
    assert!(at_top(cx), "Home goes to the top");
    key(&harness, "ctrl-end", cx);
    assert!(at_end(cx), "ctrl-End goes to the end");

    let prompt = "2025ea6fcab74abbb2ea873fdb5ceb29";
    assert!(tab_to(&harness, &actions_part("copy", prompt), 80, cx));
    let focused = entry_bounds(&harness, cx);
    key(&harness, "pageup", cx);
    assert!(
        moved(&focused, &entry_bounds(&harness, cx)) > px(0.),
        "a focused control in it pages the transcript too"
    );
}

/// The box of the painted text `shown` in message `item`.
fn text_box(texts: &[(String, Bounds<gpui_kit::Pixels>)], shown: &str) -> Bounds<gpui_kit::Pixels> {
    texts
        .iter()
        .find(|(text, _)| text == shown)
        .unwrap_or_else(|| panic!("{shown:?} in {texts:?}"))
        .1
}

#[gpui_kit::test]
fn headings_keep_the_official_space_above_and_below(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    reveal(&harness, &message(SINK_REPLY), cx);
    let texts = painted(&harness, SINK_REPLY, cx);
    let at = |shown: &str| text_box(&texts, shown);
    let gap = |above: Bounds<gpui_kit::Pixels>, below: Bounds<gpui_kit::Pixels>| {
        f32::from(below.top() - above.bottom())
    };
    let (h1, h2, h3) = (
        at("Stall guard notes"),
        at("What changed"),
        at("Why it matters"),
    );
    let (paragraph, paragraph_end) = (
        at("The stream had no "),
        at("spec, a bare link https://example.com/docs, and the old plan."),
    );
    let quote = at("Heartbeats count as bytes. A quiet stream is not a dead one.");
    // `margin-block: 1.6em 0.6em`, collapsing with the 16 px of a
    // paragraph or a quote: the larger of two margins that meet.
    for (what, found, official) in [
        ("h1 to h2: h2's 1.6em", gap(h1, h2), 1.6 * 19.6),
        ("h2 to its paragraph: 0.6em", gap(h2, paragraph), 0.6 * 19.6),
        (
            "paragraph to h3: h3's 1.6em",
            gap(paragraph_end, h3),
            1.6 * 16.8,
        ),
        ("h3 to the quote: the quote's 16 px", gap(h3, quote), 16.),
    ] {
        assert!(
            (found - official).abs() <= 1.,
            "{what}: {found} against {official}"
        );
    }
    assert_eq!(
        h1.top(),
        snapshot(&harness, &message(SINK_REPLY), cx).bounds().top(),
        "the first heading has no space above it"
    );
}

#[gpui_kit::test]
fn a_reply_with_a_table_spans_its_cards_over_the_column(cx: &mut TestAppContext) {
    let harness = open_session("synthetic_markdown_tools_as_design.http", ENGLISH, cx);
    let column = column_bounds(&harness, cx);
    assert_eq!(column.size.width, px(768.));
    let cards = code_cards(&harness, SINK_REPLY, cx);
    assert!(!cards.is_empty());
    for (card, _) in cards {
        let bounds = snapshot(&harness, &card, cx).bounds();
        assert_eq!(
            (bounds.left(), bounds.size.width),
            (column.left(), column.size.width),
            "{card} spans the column"
        );
    }
    let table = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within(SharedString::from(message(SINK_REPLY)))
                .find_all_by_role(Role::Table)
                .into_iter()
                .map(|table| table.bounds())
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(table.len(), 1);
    assert_eq!(table[0].size.width, column.size.width, "the table spans it");
    reveal(&harness, &message(SINK_REPLY), cx);
    let texts = painted(&harness, SINK_REPLY, cx);
    for prose in [
        " lines, so a dropped connection could not resume. See the SSE ",
        "Heartbeats count as bytes. A quiet stream is not a dead one.",
    ] {
        let right = text_box(&texts, prose).right();
        assert!(
            // 707 px and a hanging space.
            right <= column.left() + px(720.),
            "{prose:?} keeps the prose width: ends at {right:?}"
        );
    }
    drop(harness);

    let harness = open_session("synthetic_design_transcript_top.http", ENGLISH, cx);
    let rust = card(&harness, DESIGN_REPLY, "rust", cx);
    assert!(
        snapshot(&harness, &rust, cx).bounds().size.width == px(707.),
        "without a table, a card keeps the prose width"
    );
}

// ---- Long transcripts (ticket #69) ----

/// How many items the long session holds.
const LONG_ITEMS: usize = 5_200;

/// The text of the long session's item `index`: a one-line prompt, then
/// a reply that is one line, a long Markdown answer or a code block in
/// turn, so its rows differ in height.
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

/// A newest page holding every item of the long session, newest first,
/// as `GET /v1/sessions/{id}/items` sends them (E5 `items_desc.json`).
fn long_page() -> String {
    let items: Vec<serde_json::Value> = (0..LONG_ITEMS)
        .rev()
        .map(|index| {
            let (role, part) = if index.is_multiple_of(2) {
                ("user", "input_text")
            } else {
                ("assistant", "output_text")
            };
            serde_json::json!({
                "id": format!("long{index:05}"),
                "type": "message",
                "status": "completed",
                "response_id": format!("resp_long{:05}", index / 2),
                "created_at": 1_797_000_000 + index,
                "role": role,
                "content": [{"type": part, "text": long_text(index)}],
            })
        })
        .collect();
    serde_json::json!({
        "object": "list",
        "data": items,
        "first_id": format!("long{:05}", LONG_ITEMS - 1),
        "last_id": "long00000",
        "has_more": false,
    })
    .to_string()
}

/// The long session, opened.
fn open_long(cx: &mut TestAppContext) -> Harness {
    let harness = enter(&[], cx);
    let (slim, _) = support::session_fixtures("session_snapshot_populated.http");
    harness
        .server
        .set_route(&snapshot_path(POPULATED), &[&slim]);
    harness
        .server
        .set_json(&support::newest_page_path(POPULATED), &long_page());
    click(&harness, &row_id(POPULATED), cx);
    harness
}

/// The rows drawn now, top to bottom, by their label.
fn drawn_rows(
    harness: &Harness,
    cx: &mut TestAppContext,
) -> Vec<(String, Bounds<gpui_kit::Pixels>)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("transcript-rows")
            .find_all_by_role(Role::ListItem)
            .into_iter()
            .filter_map(|found| Some((found.label()?.to_owned(), found.bounds())))
            .collect()
    })
    .unwrap()
}

/// The question numbers among `rows`.
fn questions(rows: &[(String, Bounds<gpui_kit::Pixels>)]) -> Vec<usize> {
    rows.iter()
        .filter_map(|(label, _)| label.strip_prefix("Question ")?.get(..4)?.parse().ok())
        .collect()
}

#[gpui_kit::test]
fn a_long_session_draws_only_the_rows_in_view(cx: &mut TestAppContext) {
    let harness = open_long(cx);
    let view = snapshot(&harness, "transcript", cx).bounds();
    let newest = drawn_rows(&harness, cx);
    let last_turn = (LONG_ITEMS - 1) / 2;
    assert!(
        newest.iter().any(
            |(label, bounds)| label.starts_with(&format!("Answer {last_turn:04}"))
                && bounds.bottom() <= view.bottom()
        ),
        "it opens at its newest reply: {newest:?}"
    );
    assert!(
        newest.len() <= 30,
        "{} of {LONG_ITEMS} rows drawn",
        newest.len()
    );

    let mut seen = questions(&newest);
    for _ in 0..40 {
        cx.update_window(harness.window, |_, window, cx| {
            wheel_beside(window, px(2_000.), cx)
        })
        .unwrap();
        let drawn = drawn_rows(&harness, cx);
        assert!(
            drawn.len() <= 30,
            "{} rows drawn while scrolling",
            drawn.len()
        );
        let shown = questions(&drawn);
        assert!(!shown.is_empty(), "rows show while scrolling: {drawn:?}");
        assert!(
            shown.iter().max() < seen.iter().min(),
            "older questions come into view: {shown:?} after {seen:?}"
        );
        seen = shown;
    }

    click_beside(&harness, cx);
    key(&harness, "ctrl-home", cx);
    let top = drawn_rows(&harness, cx);
    assert_eq!(
        top.first().map(|(label, _)| label.as_str()),
        Some("Question 0000")
    );
    assert_eq!(
        top_of(&harness, "transcript-entry-head", cx),
        view.top(),
        "the start at the top"
    );
    assert_eq!(
        top_of(&harness, "transcript-entry-long00000", cx),
        view.top() + px(64.),
        "the first row under the head, its own 16 px gap before it"
    );
    assert!(top.len() <= 30);
    assert!(
        harness
            .server
            .requests()
            .iter()
            .all(|request| !request.path.contains("after=")),
        "a session read whole reads no older page"
    );
}

/// A timing check, not a gate: run it in release mode,
/// `cargo test --release --test transcript long_session_timing -- --ignored --nocapture`.
#[gpui_kit::test]
#[ignore]
fn long_session_timing(cx: &mut TestAppContext) {
    let harness = enter(&[], cx);
    let (slim, _) = support::session_fixtures("session_snapshot_populated.http");
    harness
        .server
        .set_route(&snapshot_path(POPULATED), &[&slim]);
    harness
        .server
        .set_json(&support::newest_page_path(POPULATED), &long_page());
    let started = std::time::Instant::now();
    click(&harness, &row_id(POPULATED), cx);
    let drawn = drawn_rows(&harness, cx).len();
    let opened = started.elapsed();
    let mut frames = Vec::new();
    for step in 0..200 {
        let dy = if step < 100 { 1_200. } else { -1_200. };
        let started = std::time::Instant::now();
        cx.update_window(harness.window, |_, window, cx| {
            wheel_beside(window, px(dy), cx)
        })
        .unwrap();
        frames.push(started.elapsed());
    }
    frames.sort();
    let mean = frames.iter().sum::<std::time::Duration>() / frames.len() as u32;
    eprintln!(
        "TIMING {LONG_ITEMS} items: open (click to drawn, fixture server) {opened:?}, {drawn} rows drawn; scroll frame mean {mean:?}, p95 {:?}, max {:?}",
        frames[frames.len() * 95 / 100],
        frames[frames.len() - 1]
    );
}
