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

/// Two v0.24.0 sessions with the same title, "Fix SSE reconnect after
/// sleep", told apart only by their ids.
const A: &str = "96e35b6f40c6444b8bc0e4106c3f8b72";
const B: &str = "c34042ba7bc845e3adaeedf641542d21";
const HEAD: &str = "subagents_sse_root_resolve.http";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    _server: FixtureServer,
    main: AnyWindowHandle,
}

fn stream_path(id: &str) -> String {
    format!("/v1/sessions/{id}/stream")
}

/// The local single-user server listing A and B, entered in the main
/// window, with no session open there.
fn enter(cx: &mut TestAppContext) -> Harness {
    let mut routes: Vec<(String, String)> = vec![
        (PROJECTS.into(), "sessions_projects_empty.http".into()),
        (MINE.into(), "subagents_sessions_mine_two.http".into()),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http".into(),
        ),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http".into(),
        ),
    ];
    for id in [A, B] {
        routes.push((
            support::slim_path(id),
            "subagents_pending_slim_root.http".into(),
        ));
        routes.push((
            support::newest_page_path(id),
            "subagents_pending_items_root.http".into(),
        ));
    }
    let borrowed: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), fixture.as_str()))
        .collect();
    let server = FixtureServer::start(&borrowed);
    for id in [A, B] {
        server.streams().serve(&stream_path(id), HEAD);
    }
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
    let main = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens")
        .0;
    cx.run_until_parked();
    let harness = Harness {
        _dir: dir,
        _locale: locale,
        _server: server,
        main,
    };
    settle(cx, |cx| {
        shown(harness.main, &format!("session-row-{A}"), cx)
    });
    harness
}

fn settle(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..4000 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("did not settle");
}

fn click(handle: AnyWindowHandle, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn shown(handle: AnyWindowHandle, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .is_some_and(|found| found.visible())
    })
    .unwrap_or(false)
}

fn windows(cx: &mut TestAppContext) -> Vec<AnyWindowHandle> {
    cx.update(|cx| cx.windows())
}

/// The session each open window shows, the main window first.
fn showing(harness: &Harness, cx: &mut TestAppContext) -> Vec<Option<String>> {
    let mut handles = windows(cx);
    handles.sort_by_key(|handle| handle.window_id() != harness.main.window_id());
    handles
        .into_iter()
        .map(|handle| {
            cx.update_window(handle, |root, _, cx| {
                shell(root, cx)
                    .read(cx)
                    .transcript()
                    .map(|page| page.read(cx).session_id().to_owned())
            })
            .unwrap()
        })
        .collect()
}

fn shell(root: gpui_kit::AnyView, cx: &gpui_kit::App) -> gpui_kit::Entity<AppShell> {
    root.downcast::<gpui_kit::base::Root>()
        .expect("a GPUI Kit root")
        .read(cx)
        .view()
        .clone()
        .downcast::<AppShell>()
        .expect("an app window")
}

fn window_showing(harness: &Harness, id: &str, cx: &mut TestAppContext) -> AnyWindowHandle {
    windows(cx)
        .into_iter()
        .filter(|handle| handle.window_id() != harness.main.window_id())
        .find(|handle| {
            cx.update_window(*handle, |root, _, cx| {
                shell(root, cx)
                    .read(cx)
                    .transcript()
                    .is_some_and(|page| page.read(cx).session_id() == id)
            })
            .unwrap()
        })
        .expect("a window shows the session")
}

fn open_from_row(handle: AnyWindowHandle, id: &str, cx: &mut TestAppContext) {
    click(handle, &format!("session-actions-{id}"), cx);
    click(handle, "session-menu-open-window", cx);
    cx.run_until_parked();
}

fn active(cx: &mut TestAppContext) -> Option<AnyWindowHandle> {
    cx.update(|cx| cx.active_window())
}

#[gpui_kit::test]
fn open_in_new_window_shows_the_session_beside_the_main_window(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open_from_row(harness.main, A, cx);
    settle(cx, |cx| windows(cx).len() == 2);
    let popped = window_showing(&harness, A, cx);
    assert_eq!(showing(&harness, cx), [None, Some(A.to_owned())]);
    settle(cx, |cx| shown(popped, "transcript-title", cx));
    assert!(
        shown(popped, "sidebar-open", cx),
        "a session window starts with its sidebar closed"
    );
    assert!(!shown(popped, &format!("session-row-{A}"), cx));
    assert!(shown(harness.main, &format!("session-row-{A}"), cx));
    assert!(!shown(harness.main, "sidebar-open", cx));

    click(popped, "transcript-actions", cx);
    assert!(
        !shown(popped, "transcript-menu-open-window", cx),
        "a session window does not offer to open its own session again"
    );
    assert!(
        shown(popped, "transcript-menu-mark-unread", cx)
            || shown(popped, "transcript-menu-pin", cx)
    );

    click(popped, "transcript-actions", cx);
    click(popped, "sidebar-open", cx);
    settle(cx, |cx| shown(popped, &format!("session-row-{B}"), cx));
    click(popped, &format!("session-actions-{A}"), cx);
    assert!(!shown(popped, "session-menu-open-window", cx));
}

#[gpui_kit::test]
fn sessions_with_equal_titles_each_get_a_window_and_a_repeat_focuses_the_first(
    cx: &mut TestAppContext,
) {
    let harness = enter(cx);
    open_from_row(harness.main, A, cx);
    settle(cx, |cx| windows(cx).len() == 2);
    open_from_row(harness.main, B, cx);
    settle(cx, |cx| windows(cx).len() == 3);
    let first = window_showing(&harness, A, cx);
    let second = window_showing(&harness, B, cx);
    assert_ne!(first.window_id(), second.window_id());

    cx.update_window(harness.main, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    open_from_row(harness.main, A, cx);
    assert_eq!(windows(cx).len(), 3, "no duplicate window");
    assert_eq!(
        active(cx).map(|handle| handle.window_id()),
        Some(first.window_id()),
        "the window already showing the session comes forward"
    );
    assert_eq!(showing(&harness, cx)[0], None, "the main window stays put");
}

#[gpui_kit::test]
fn a_closed_session_window_opens_afresh(cx: &mut TestAppContext) {
    let harness = enter(cx);
    open_from_row(harness.main, A, cx);
    open_from_row(harness.main, B, cx);
    settle(cx, |cx| windows(cx).len() == 3);
    let first = window_showing(&harness, A, cx);
    let second = window_showing(&harness, B, cx);
    cx.update_window(first, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(windows(cx).len(), 2);

    open_from_row(harness.main, A, cx);
    settle(cx, |cx| windows(cx).len() == 3);
    let again = window_showing(&harness, A, cx);
    assert_ne!(again.window_id(), first.window_id());
    assert_eq!(
        window_showing(&harness, B, cx).window_id(),
        second.window_id()
    );
}

#[gpui_kit::test]
fn the_header_menu_opens_the_shown_session_in_a_new_window(cx: &mut TestAppContext) {
    let harness = enter(cx);
    click(harness.main, &format!("session-row-{A}"), cx);
    settle(cx, |cx| shown(harness.main, "transcript-title", cx));
    click(harness.main, "transcript-actions", cx);
    click(harness.main, "transcript-menu-open-window", cx);
    settle(cx, |cx| windows(cx).len() == 2);
    window_showing(&harness, A, cx);
    assert_eq!(
        showing(&harness, cx)[0].as_deref(),
        Some(A),
        "the invoking window keeps its session"
    );
}

#[gpui_kit::test]
fn the_sidebar_closes_and_opens_again(cx: &mut TestAppContext) {
    let harness = enter(cx);
    click(harness.main, "sidebar-collapse", cx);
    assert!(!shown(harness.main, &format!("session-row-{A}"), cx));
    assert!(shown(harness.main, "sidebar-open", cx));
    click(harness.main, "sidebar-open", cx);
    assert!(shown(harness.main, &format!("session-row-{A}"), cx));
    assert!(!shown(harness.main, "sidebar-open", cx));
}

fn point_at(handle: AnyWindowHandle, target: Option<&str>, cx: &mut TestAppContext) {
    use gpui_kit::InputEvent as _;
    let target = target.map(SharedString::from);
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        let position = match &target {
            Some(id) => window.find(id.clone()).bounds().center(),
            None => {
                let viewport = window.viewport_size();
                Point::new(viewport.width - px(40.), viewport.height - px(40.))
            }
        };
        window.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position,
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

#[gpui_kit::test]
fn resting_on_open_sidebar_peeks_the_sidebar_until_the_pointer_leaves(cx: &mut TestAppContext) {
    let harness = enter(cx);
    let row = format!("session-row-{A}");
    click(harness.main, "sidebar-collapse", cx);
    point_at(harness.main, Some("sidebar-open"), cx);
    cx.executor()
        .advance_clock(omnigent_native::app::PEEK_DWELL / 2);
    cx.run_until_parked();
    assert!(!shown(harness.main, "sidebar-peek", cx));
    cx.executor()
        .advance_clock(omnigent_native::app::PEEK_DWELL);
    cx.run_until_parked();
    assert!(shown(harness.main, "sidebar-peek", cx));
    assert!(shown(harness.main, &row, cx));

    point_at(harness.main, Some("sidebar-peek"), cx);
    point_at(harness.main, None, cx);
    assert!(shown(harness.main, "sidebar-peek", cx));
    cx.executor()
        .advance_clock(omnigent_native::app::PEEK_GRACE);
    cx.run_until_parked();
    assert!(!shown(harness.main, "sidebar-peek", cx));
    assert!(shown(harness.main, "sidebar-open", cx));
}

#[gpui_kit::test]
fn the_toggle_in_a_peeking_sidebar_pins_it_open(cx: &mut TestAppContext) {
    let harness = enter(cx);
    click(harness.main, "sidebar-collapse", cx);
    point_at(harness.main, Some("sidebar-open"), cx);
    cx.executor()
        .advance_clock(omnigent_native::app::PEEK_DWELL);
    cx.run_until_parked();
    assert!(shown(harness.main, "sidebar-peek", cx));
    click(harness.main, "sidebar-collapse", cx);
    assert!(!shown(harness.main, "sidebar-peek", cx));
    assert!(!shown(harness.main, "sidebar-open", cx));
    assert!(shown(harness.main, &format!("session-row-{A}"), cx));
}
