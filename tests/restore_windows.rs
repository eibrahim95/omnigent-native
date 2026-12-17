mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::Theme;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, WindowBounds};
use omnigent_native::app::{self, AppShell, Screen};
use omnigent_native::connect::{SavedServer, store as server_store};
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::open_windows::{self, Kind, Placement, Rect, SavedWindow};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::{MemoryKeychain, SharedKeychain};
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// A v0.24.0 session id, which every fixture server serves.
const A: &str = "96e35b6f40c6444b8bc0e4106c3f8b72";
/// A session no fixture server has.
const GONE: &str = "0000000000000000000000000000dead";
const HEAD: &str = "subagents_sse_root_resolve.http";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
}

/// A single-user server listing session A, which it serves.
fn server() -> FixtureServer {
    let mut routes: Vec<(String, String)> = vec![
        (
            "/.well-known/omnigent.json".into(),
            "well_known_header_single_user.http".into(),
        ),
        ("/v1/info".into(), "v1_info_single_user.http".into()),
        ("/v1/me".into(), "v1_me_single_user.http".into()),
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
        (
            support::slim_path(A),
            "subagents_pending_slim_root.http".into(),
        ),
        (
            support::newest_page_path(A),
            "subagents_pending_items_root.http".into(),
        ),
    ];
    routes.sort();
    let borrowed: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), fixture.as_str()))
        .collect();
    let server = FixtureServer::start(&borrowed);
    server
        .streams()
        .serve(&format!("/v1/sessions/{A}/stream"), HEAD);
    server
}

fn url_of(origin: &str) -> ServerUrl {
    ServerUrl::parse(origin).expect("server URL")
}

fn placement(x: f32, y: f32, width: f32, height: f32) -> Option<Placement> {
    Some(Placement {
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        maximized: false,
    })
}

fn record(
    kind: Kind,
    server: Option<&str>,
    session: Option<&str>,
    placement: Option<Placement>,
) -> SavedWindow {
    SavedWindow {
        kind,
        server: server.map(url_of),
        session: session.map(str::to_owned),
        placement,
    }
}

/// The app as it launches with `servers` saved (the last one current) and
/// `windows` saved from the last quit.
fn relaunch(servers: &[&str], windows: Vec<SavedWindow>, cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    for origin in servers {
        server_store::save_entered(&db, &url_of(origin)).expect("save");
    }
    open_windows::store::save(&db, &windows).expect("windows save");
    let current = server_store::current(&db).expect("current");
    let known: Vec<SavedServer> = server_store::saved(&db).expect("saved");
    let saved = open_windows::store::load(&db).expect("windows load");
    let shell_db = db.clone();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
        Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());
        open_windows::init(shell_db.clone(), cx);
        let keychain: SharedKeychain = MemoryKeychain::shared();
        if saved.is_empty() {
            app::open_main_window(
                shell_db,
                Settings::default(),
                current,
                keychain,
                support::FakeBrowser::shared(),
                cx,
            );
        } else {
            app::restore_windows(
                shell_db,
                Settings::default(),
                current,
                &known,
                saved,
                keychain,
                support::FakeBrowser::shared(),
                cx,
            );
        }
    });
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        db,
    }
}

fn settle(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..4000 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("did not settle");
}

fn windows(cx: &mut TestAppContext) -> Vec<AnyWindowHandle> {
    let mut windows = cx.update(|cx| cx.windows());
    windows.sort_by_key(|handle| handle.window_id().as_u64());
    windows
}

fn shell(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Entity<AppShell> {
    cx.update_window(handle, |root, _, cx| {
        root.downcast::<gpui_kit::base::Root>()
            .expect("a GPUI Kit root")
            .read(cx)
            .view()
            .clone()
            .downcast::<AppShell>()
            .expect("an app window")
    })
    .unwrap()
}

fn entered(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Option<ServerUrl> {
    let shell = shell(handle, cx);
    cx.update(|cx| {
        shell
            .read(cx)
            .entered_server()
            .map(|server| server.url().clone())
    })
}

/// The session the window shows, once its transcript is read.
fn showing(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Option<String> {
    let shell = shell(handle, cx);
    cx.update(|cx| {
        shell.read(cx).transcript().and_then(|page| {
            let page = page.read(cx);
            page.transcript().map(|_| page.session_id().to_owned())
        })
    })
}

fn is_session_window(handle: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
    let shell = shell(handle, cx);
    cx.update(|cx| shell.read(cx).is_session_window())
}

fn connect_form(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Option<String> {
    let shell = shell(handle, cx);
    cx.update(|cx| match shell.read(cx).screen() {
        Screen::Connect(page) => Some(page.read(cx).typed(cx)),
        _ => None,
    })
}

fn bounds(handle: AnyWindowHandle, cx: &mut TestAppContext) -> (f32, f32, f32, f32) {
    let bounds = cx
        .update_window(handle, |_, window, _| window.window_bounds())
        .unwrap();
    let rect = match bounds {
        WindowBounds::Windowed(rect)
        | WindowBounds::Maximized(rect)
        | WindowBounds::Fullscreen(rect) => rect,
    };
    (
        f32::from(rect.origin.x),
        f32::from(rect.origin.y),
        f32::from(rect.size.width),
        f32::from(rect.size.height),
    )
}

fn close(handle: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
}

fn stored(harness: &Harness, cx: &mut TestAppContext) -> Vec<SavedWindow> {
    cx.update(open_windows::flush).detach();
    cx.run_until_parked();
    open_windows::store::load(&harness.db).expect("windows load")
}

#[gpui_kit::test]
fn each_window_returns_on_its_server_with_its_session(cx: &mut TestAppContext) {
    let (one, two) = (server(), server());
    let (first, second) = (one.origin().to_owned(), two.origin().to_owned());
    let _harness = relaunch(
        &[&first, &second],
        vec![
            record(Kind::Main, Some(&first), Some(A), None),
            record(Kind::Session, Some(&second), Some(A), None),
            record(Kind::Session, Some(&second), Some(A), None),
        ],
        cx,
    );
    settle(cx, |cx| {
        let windows = windows(cx);
        windows.len() == 2 && windows.iter().all(|&window| showing(window, cx).is_some())
    });
    let windows = windows(cx);
    assert_eq!(entered(windows[0], cx), Some(url_of(&first)));
    assert_eq!(entered(windows[1], cx), Some(url_of(&second)));
    assert_eq!(showing(windows[0], cx).as_deref(), Some(A));
    assert_eq!(showing(windows[1], cx).as_deref(), Some(A));
    assert!(!is_session_window(windows[0], cx));
    assert!(is_session_window(windows[1], cx));
}

#[gpui_kit::test]
fn windows_on_one_server_all_enter_it(cx: &mut TestAppContext) {
    let one = server();
    let origin = one.origin().to_owned();
    let _harness = relaunch(
        &[&origin],
        vec![
            record(Kind::Main, Some(&origin), None, None),
            record(Kind::Session, Some(&origin), Some(A), None),
        ],
        cx,
    );
    settle(cx, |cx| {
        let windows = windows(cx);
        windows.len() == 2 && showing(windows[1], cx).is_some()
    });
    let windows = windows(cx);
    assert_eq!(entered(windows[0], cx), Some(url_of(&origin)));
    assert_eq!(entered(windows[1], cx), Some(url_of(&origin)));
    assert_eq!(showing(windows[0], cx), None);
    assert!(is_session_window(windows[1], cx));
}

#[gpui_kit::test]
fn a_closed_window_stays_closed_and_the_last_one_is_kept(cx: &mut TestAppContext) {
    let one = server();
    let origin = one.origin().to_owned();
    let harness = relaunch(
        &[&origin],
        vec![
            record(Kind::Main, Some(&origin), None, None),
            record(Kind::Session, Some(&origin), Some(A), None),
        ],
        cx,
    );
    settle(cx, |cx| {
        let windows = windows(cx);
        windows.len() == 2 && showing(windows[1], cx).is_some()
    });
    let windows = windows(cx);
    assert_eq!(stored(&harness, cx).len(), 2);
    close(windows[1], cx);
    let left = stored(&harness, cx);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].kind, Kind::Main);
    assert_eq!(left[0].server, Some(url_of(&origin)));
    close(windows[0], cx);
    assert_eq!(stored(&harness, cx).len(), 1);
}

#[gpui_kit::test]
fn usable_bounds_return_and_off_screen_ones_open_at_the_default(cx: &mut TestAppContext) {
    let one = server();
    let origin = one.origin().to_owned();
    let _harness = relaunch(
        &[&origin],
        vec![
            record(
                Kind::Main,
                Some(&origin),
                None,
                placement(40., 60., 900., 640.),
            ),
            record(
                Kind::Session,
                Some(&origin),
                Some(A),
                placement(9000., 9000., 900., 640.),
            ),
        ],
        cx,
    );
    settle(cx, |cx| {
        let windows = windows(cx);
        windows.len() == 2 && showing(windows[1], cx).is_some()
    });
    let windows = windows(cx);
    assert_eq!(bounds(windows[0], cx), (40., 60., 900., 640.));
    let (x, y, width, height) = bounds(windows[1], cx);
    assert_eq!((width, height), (960., 820.));
    assert!(x >= 0. && y >= 0. && x + width <= 1920. && y + height <= 1080.);
    assert_eq!(showing(windows[1], cx).as_deref(), Some(A));
}

#[gpui_kit::test]
fn a_missing_session_leaves_the_window_on_its_server(cx: &mut TestAppContext) {
    let one = server();
    let origin = one.origin().to_owned();
    let _harness = relaunch(
        &[&origin],
        vec![
            record(Kind::Session, Some(&origin), Some(GONE), None),
            record(Kind::Main, Some(&origin), Some(A), None),
        ],
        cx,
    );
    settle(cx, |cx| {
        let windows = windows(cx);
        windows.len() == 2
            && showing(windows[1], cx).is_some()
            && entered(windows[0], cx).is_some()
            && shell(windows[0], cx).read_with(cx, |shell, _| shell.transcript().is_none())
    });
    let windows = windows(cx);
    assert_eq!(entered(windows[0], cx), Some(url_of(&origin)));
    assert!(!is_session_window(windows[0], cx));
    assert_eq!(showing(windows[1], cx).as_deref(), Some(A));
}

#[gpui_kit::test]
fn a_removed_server_opens_on_connect_and_others_restore(cx: &mut TestAppContext) {
    let one = server();
    let origin = one.origin().to_owned();
    let removed = support::closed_origin();
    let _harness = relaunch(
        &[&origin],
        vec![
            record(
                Kind::Session,
                Some(&removed),
                Some(A),
                placement(40., 60., 900., 640.),
            ),
            record(Kind::Main, Some(&origin), Some(A), None),
        ],
        cx,
    );
    settle(cx, |cx| {
        let windows = windows(cx);
        windows.len() == 2 && showing(windows[1], cx).is_some()
    });
    let windows = windows(cx);
    assert_eq!(entered(windows[0], cx), None);
    assert!(connect_form(windows[0], cx).is_some());
    assert_ne!(connect_form(windows[0], cx), Some(removed.clone()));
    let (_, _, width, height) = bounds(windows[0], cx);
    assert_eq!((width, height), (1024., 720.));
    assert_eq!(entered(windows[1], cx), Some(url_of(&origin)));
}

#[gpui_kit::test]
fn an_unreachable_server_keeps_the_window_on_it(cx: &mut TestAppContext) {
    let one = server();
    let origin = one.origin().to_owned();
    let down = support::closed_origin();
    let harness = relaunch(
        &[&down, &origin],
        vec![
            record(Kind::Session, Some(&down), Some(A), None),
            record(Kind::Main, Some(&origin), Some(A), None),
        ],
        cx,
    );
    settle(cx, |cx| {
        let windows = windows(cx);
        windows.len() == 2 && showing(windows[1], cx).is_some()
    });
    let windows = windows(cx);
    assert_eq!(entered(windows[0], cx), None);
    assert_eq!(
        connect_form(windows[0], cx).map(|form| url_of(&form)),
        Some(url_of(&down))
    );
    let kept = stored(&harness, cx);
    assert!(kept.iter().any(|window| window.kind == Kind::Session
        && window.server == Some(url_of(&down))
        && window.session.as_deref() == Some(A)));
}

#[gpui_kit::test]
fn with_nothing_saved_one_main_window_opens(cx: &mut TestAppContext) {
    let one = server();
    let origin = one.origin().to_owned();
    let harness = relaunch(&[&origin], Vec::new(), cx);
    assert_eq!(windows(cx).len(), 1);
    let window = windows(cx)[0];
    assert!(connect_form(window, cx).is_some());
    let kept = stored(&harness, cx);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].kind, Kind::Main);
}
