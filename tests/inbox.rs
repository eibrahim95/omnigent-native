mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, SharedString, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::{AppShell, Page};
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::inbox::model::Filter;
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

/// Read state unread; Other waiting on one approval; Mute me, muted,
/// waiting on one question; Label member unread but muted; Project member
/// archived with one approval.
const LISTED: &str = "synthetic_inbox_mine.http";
/// [`LISTED`] once Other's approval was answered elsewhere.
const RESOLVED: &str = "synthetic_inbox_mine_resolved.http";
/// A list with nothing unread and nothing waiting.
const QUIET: &str = "read_state_mine_first_seen.http";

const READ_STATE: &str = "d3e577f812ce453fa791d93c21267757";
const OTHER: &str = "73aa3b718be84f1c827177011096405b";
const LABEL_MEMBER: &str = "c42b5e64bd5e4fc89d4d322de47b64ab";
const PROJECT_MEMBER: &str = "729869271439400e8fbfa143b4a38e41";
const MUTE_ME: &str = "6b3bdf580c4e4b60b53394e80812d720";
/// The approval `session_snapshot_approval_pending.http` waits on.
const APPROVAL: &str = "elicit_a00558d581fe94889f364a28bb5045ad";
/// The question `session_snapshot_question_pending.http` waits on.
const QUESTION: &str = "elicit_6a93df9f16445ab203ef1fcaa148e016";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: gpui_kit::Entity<AppShell>,
}

fn serve(mine: &str, question_readable: bool) -> FixtureServer {
    let mut routes: Vec<(String, String)> = vec![
        ("/v1/info".into(), "v1_info_single_user.http".into()),
        (PROJECTS.into(), "sessions_projects_empty.http".into()),
        (MINE.into(), mine.into()),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http".into(),
        ),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http".into(),
        ),
        (
            preview_path(READ_STATE),
            "synthetic_inbox_preview_items.http".into(),
        ),
    ];
    routes.extend(support::session_routes(
        READ_STATE,
        "session_snapshot_empty.http",
    ));
    routes.extend(support::session_routes(
        OTHER,
        "session_snapshot_approval_pending.http",
    ));
    routes.extend(support::session_routes(
        PROJECT_MEMBER,
        "session_snapshot_approval_pending.http",
    ));
    if question_readable {
        routes.extend(support::session_routes(
            MUTE_ME,
            "session_snapshot_question_pending.http",
        ));
    }
    for id in [READ_STATE, OTHER, MUTE_ME, LABEL_MEMBER] {
        routes.push((
            format!("/v1/sessions/{id}/read-state"),
            "read_state_put_unread.http".into(),
        ));
    }
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), fixture.as_str()))
        .collect();
    FixtureServer::start(&routes)
}

fn preview_path(id: &str) -> String {
    format!("/v1/sessions/{id}/items?limit=12&order=desc")
}

fn enter(mine: &str, cx: &mut TestAppContext) -> Harness {
    enter_with(TempDir::new().expect("temp dir"), serve(mine, true), cx)
}

fn enter_with(dir: TempDir, server: FixtureServer, cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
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
    let (window, shell) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    Harness {
        dir,
        _locale: locale,
        server,
        window,
        shell,
    }
}

fn click(harness: &Harness, id: impl Into<SharedString>, cx: &mut TestAppContext) {
    let id = id.into();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(id.clone(), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn shown(harness: &Harness, id: impl Into<SharedString>, cx: &mut TestAppContext) -> bool {
    let id = id.into();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id.clone())
            .is_some_and(|found| found.visible())
    })
    .unwrap()
}

fn label(
    harness: &Harness,
    id: impl Into<SharedString>,
    cx: &mut TestAppContext,
) -> Option<String> {
    let id = id.into();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id.clone())
            .and_then(|found| found.label().map(str::to_owned))
    })
    .unwrap()
}

fn entry(session: &str, request: Option<&str>) -> String {
    match request {
        Some(request) => format!("inbox-entry-{session}:{request}"),
        None => format!("inbox-entry-{session}"),
    }
}

fn open_inbox(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "nav-inbox", cx);
    settle(harness, cx);
}

/// Lets the list and the Inbox's reads finish, in real time.
fn settle(harness: &Harness, cx: &mut TestAppContext) {
    for _ in 0..4000 {
        cx.run_until_parked();
        let settled = cx.update(|cx| {
            let shell = harness.shell.read(cx);
            let listed = shell
                .sessions()
                .is_some_and(|sessions| !sessions.read(cx).is_loading());
            listed
                && shell
                    .inbox()
                    .is_none_or(|inbox| inbox.read(cx).is_settled())
        });
        if settled {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the Inbox did not settle");
}

fn reload(harness: &Harness, cx: &mut TestAppContext) {
    let sessions = cx.update(|cx| harness.shell.read(cx).sessions().cloned().expect("a list"));
    cx.update_window(harness.window, |_, window, cx| {
        sessions.update(cx, |sessions, cx| sessions.load(window, cx));
    })
    .unwrap();
    settle(harness, cx);
}

fn is_unread(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .sessions()
            .expect("a list")
            .read(cx)
            .is_unread(id)
    })
}

fn count(harness: &Harness, cx: &mut TestAppContext) -> usize {
    cx.update(|cx| harness.shell.read(cx).inbox_count(cx))
}

#[gpui_kit::test]
fn the_sidebar_and_the_inbox_count_each_request_and_unread_session_once(cx: &mut TestAppContext) {
    let harness = enter(LISTED, cx);
    assert_eq!(
        count(&harness, cx),
        2,
        "a muted session's request is not counted"
    );
    assert_eq!(
        label(&harness, "nav-inbox-count", cx).as_deref(),
        Some("2 inbox items waiting")
    );

    open_inbox(&harness, cx);
    assert_eq!(cx.update(|cx| harness.shell.read(cx).page()), Page::Inbox);
    assert!(shown(&harness, "inbox-count", cx));
    assert_eq!(
        label(&harness, "inbox-count", cx).as_deref(),
        Some("1 approval · 1 unread")
    );
    assert!(shown(&harness, entry(OTHER, Some(APPROVAL)), cx));
    assert!(
        shown(&harness, entry(MUTE_ME, Some(QUESTION)), cx),
        "a muted session's request stays"
    );
    assert!(shown(&harness, entry(READ_STATE, None), cx));
    assert!(
        !shown(&harness, entry(OTHER, None), cx),
        "a request stands in for its session's unread row"
    );
    assert!(
        !shown(&harness, entry(LABEL_MEMBER, None), cx),
        "muted unread"
    );
    assert!(
        !shown(&harness, entry(PROJECT_MEMBER, Some(APPROVAL)), cx),
        "archived"
    );
    assert_eq!(
        label(&harness, format!("{}-preview", entry(READ_STATE, None)), cx).as_deref(),
        Some("— The schema diff is ready."),
        "the latest output, its first line on the row"
    );
    assert_eq!(
        label(&harness, entry(MUTE_ME, Some(QUESTION)), cx).as_deref(),
        Some("Question Mute me")
    );
}

#[gpui_kit::test]
fn tabs_filter_the_entries_but_not_the_count_and_are_remembered(cx: &mut TestAppContext) {
    let harness = enter(LISTED, cx);
    open_inbox(&harness, cx);

    click(&harness, "inbox-tab-unread", cx);
    assert!(shown(&harness, entry(READ_STATE, None), cx));
    assert!(!shown(&harness, entry(OTHER, Some(APPROVAL)), cx));
    assert_eq!(
        label(&harness, "inbox-count", cx).as_deref(),
        Some("1 approval · 1 unread")
    );

    click(&harness, "inbox-tab-awaiting", cx);
    assert!(!shown(&harness, entry(READ_STATE, None), cx));
    assert!(shown(&harness, entry(OTHER, Some(APPROVAL)), cx));
    assert!(shown(&harness, entry(MUTE_ME, Some(QUESTION)), cx));
    assert_eq!(count(&harness, cx), 2);
    assert!(
        is_unread(&harness, READ_STATE, cx),
        "the Inbox marks nothing read"
    );

    let Harness {
        dir,
        _locale: locale,
        server,
        window,
        ..
    } = harness;
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    drop(server);
    drop(locale);
    let harness = enter_with(dir, serve(LISTED, true), cx);
    open_inbox(&harness, cx);
    let filter = cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .inbox()
            .expect("inbox")
            .read(cx)
            .filter()
    });
    assert_eq!(filter, Filter::Awaiting);
}

#[gpui_kit::test]
fn each_tab_says_it_is_empty_in_its_own_words(cx: &mut TestAppContext) {
    let harness = enter(QUIET, cx);
    assert!(!shown(&harness, "nav-inbox-count", cx), "no badge at zero");
    open_inbox(&harness, cx);
    assert!(!shown(&harness, "inbox-count", cx));
    assert_eq!(
        label(&harness, "inbox-empty-title", cx).as_deref(),
        Some("Nothing waiting on you")
    );
    click(&harness, "inbox-tab-unread", cx);
    assert_eq!(
        label(&harness, "inbox-empty-title", cx).as_deref(),
        Some("You’re all caught up")
    );
    click(&harness, "inbox-tab-awaiting", cx);
    assert_eq!(
        label(&harness, "inbox-empty-title", cx).as_deref(),
        Some("No approvals waiting")
    );
}

#[gpui_kit::test]
fn a_request_answered_elsewhere_leaves(cx: &mut TestAppContext) {
    let harness = enter(LISTED, cx);
    open_inbox(&harness, cx);
    assert!(shown(&harness, entry(OTHER, Some(APPROVAL)), cx));

    harness.server.set_route(MINE, &[RESOLVED]);
    reload(&harness, cx);
    assert!(!shown(&harness, entry(OTHER, Some(APPROVAL)), cx));
    assert!(
        !shown(&harness, entry(OTHER, None), cx),
        "read, so no unread row"
    );
    assert_eq!(count(&harness, cx), 1);
    assert_eq!(
        label(&harness, "nav-inbox-count", cx).as_deref(),
        Some("1 inbox item waiting")
    );
}

#[gpui_kit::test]
fn a_request_read_that_failed_is_said_and_retried(cx: &mut TestAppContext) {
    let harness = enter_with(TempDir::new().expect("temp dir"), serve(LISTED, false), cx);
    open_inbox(&harness, cx);
    click(&harness, "inbox-tab-awaiting", cx);
    assert_eq!(
        label(&harness, "inbox-load-error", cx).as_deref(),
        Some("Couldn’t load inbox items from 1 session.")
    );
    assert!(!shown(&harness, "inbox-empty", cx));

    for (path, fixture) in
        support::session_routes(MUTE_ME, "session_snapshot_question_pending.http")
    {
        harness.server.set_route(&path, &[fixture.as_str()]);
    }
    click(&harness, "inbox-retry", cx);
    settle(&harness, cx);
    assert!(!shown(&harness, "inbox-load-error", cx));
    assert!(shown(&harness, entry(MUTE_ME, Some(QUESTION)), cx));
}

#[gpui_kit::test]
fn an_entry_opens_its_session_as_the_list_does(cx: &mut TestAppContext) {
    let harness = enter(LISTED, cx);
    open_inbox(&harness, cx);
    assert!(is_unread(&harness, READ_STATE, cx));

    click(&harness, entry(OTHER, Some(APPROVAL)), cx);
    settle(&harness, cx);
    assert_eq!(
        cx.update(|cx| harness.shell.read(cx).page()),
        Page::Sessions
    );
    let open = cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .transcript()
            .map(|page| page.read(cx).session_id().to_owned())
    });
    assert_eq!(open.as_deref(), Some(OTHER));
    assert!(
        shown(&harness, format!("approval-{APPROVAL}"), cx),
        "at its request"
    );

    open_inbox(&harness, cx);
    assert!(
        cx.update(|cx| harness.shell.read(cx).transcript().is_none()),
        "the Inbox leaves the session"
    );
    click(&harness, entry(READ_STATE, None), cx);
    settle(&harness, cx);
    let open = cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .transcript()
            .map(|page| page.read(cx).session_id().to_owned())
    });
    assert_eq!(open.as_deref(), Some(READ_STATE));
    assert!(
        !is_unread(&harness, READ_STATE, cx),
        "read once in front of the viewer"
    );
    assert_eq!(count(&harness, cx), 1);
}
