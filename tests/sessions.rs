mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, Role, ScrollDelta, SharedString,
    TestAppContext, WindowBounds, WindowOptions, point, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::{
    ApiError, Client, RequestError, ServerUrl, SessionsQuery, UpdateFrame, Visibility,
};
use omnigent_native::sessions::{LiveEvent, LiveUpdates, SessionSource, store as sessions_store};
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use support::FixtureServer;
use tempfile::TempDir;

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";
/// The official app's window in the captures: 1440 by 900.
const WINDOW: (f32, f32) = (1440., 900.);

/// The main list's page after the session `id`.
fn after(id: &str) -> String {
    format!("{MINE}&after={id}")
}

fn folder(name: &str) -> String {
    format!(
        "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=mine&project={name}&expand_families=true"
    )
}

/// alice on the seeded v0.24.0 accounts server: five projects, 300 unfiled
/// sessions, three pins (one of them bob's, shared with her).
fn alice() -> Vec<(String, &'static str)> {
    vec![
        (PROJECTS.into(), "sessions_projects_alice.http"),
        (MINE.into(), "sessions_mine_p1.http"),
        (
            after("5f0b8135721544d3b6367040cb65cadd"),
            "sessions_mine_p2.http",
        ),
        (MINE_PINNED.into(), "sessions_mine_pinned.http"),
        (SHARED_PINNED.into(), "sessions_shared_pinned.http"),
        (folder("docs-site"), "sessions_project_docs_site_p1.http"),
        (folder("empty-project"), "sessions_project_empty_p1.http"),
        (folder("infra"), "sessions_project_infra_p1.http"),
        (folder("ledger-api"), "sessions_project_ledger_api_p1.http"),
        (
            folder("omnigent-native"),
            "sessions_project_omnigent_native_p1.http",
        ),
    ]
}

/// carol on the same server: no projects and no sessions.
fn carol() -> Vec<(String, &'static str)> {
    vec![
        (PROJECTS.into(), "sessions_projects_empty.http"),
        (MINE.into(), "sessions_mine_empty.http"),
        (MINE_PINNED.into(), "sessions_mine_pinned_empty.http"),
        (SHARED_PINNED.into(), "sessions_shared_pinned_empty.http"),
    ]
}

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: gpui_kit::Entity<AppShell>,
}

fn start(routes: &[(String, &'static str)]) -> FixtureServer {
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(target, fixture)| (target.as_str(), *fixture))
        .collect();
    FixtureServer::start(&routes)
}

/// Opens the app on `server` as `viewer`, with the data in `dir`, and lets
/// the list load unless `park` is false.
fn enter_with(
    dir: TempDir,
    server: FixtureServer,
    viewer: &str,
    park: bool,
    cx: &mut TestAppContext,
) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let db = Db::open_in(dir.path()).expect("database opens");
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
    });
    let (shell_db, url, viewer) = (
        db.clone(),
        ServerUrl::parse(server.origin()).expect("server URL"),
        viewer.to_owned(),
    );
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(WINDOW.0), px(WINDOW.1)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = AppShell::new(
                    shell_db,
                    Settings::default(),
                    None,
                    MemoryKeychain::shared(),
                    support::FakeBrowser::shared(),
                    window,
                    cx,
                );
                shell.enter(EnteredServer::new(url, viewer), window, cx);
                shell
            })
        })
    });
    let (window, shell) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    if park {
        cx.run_until_parked();
    }
    Harness {
        _dir: dir,
        _locale: locale,
        db,
        server,
        window,
        shell,
    }
}

fn enter(routes: &[(String, &'static str)], viewer: &str, cx: &mut TestAppContext) -> Harness {
    let dir = TempDir::new().expect("temp dir");
    enter_with(dir, start(routes), viewer, true, cx)
}

/// The labels of the rows with `role` inside `scope`, top to bottom.
fn labels_in(harness: &Harness, scope: &str, role: Role, cx: &mut TestAppContext) -> Vec<String> {
    let scope = SharedString::from(scope.to_owned());
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        match window.try_find(scope.clone()) {
            None => Vec::new(),
            Some(_) => window
                .within(scope)
                .find_all_by_role(role)
                .into_iter()
                .filter(|found| found.visible())
                .filter_map(|found| found.label().map(str::to_owned))
                .collect(),
        }
    })
    .unwrap()
}

/// The session rows listed in `scope`, top to bottom, scrolled into view or not.
fn rows(harness: &Harness, scope: &str, cx: &mut TestAppContext) -> Vec<String> {
    let scope = SharedString::from(scope.to_owned());
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        match window.try_find(scope.clone()) {
            None => Vec::new(),
            Some(_) => window
                .within(scope)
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

fn visible(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .is_some_and(|found| found.visible())
    })
    .unwrap()
}

fn expanded(harness: &Harness, project: &str, cx: &mut TestAppContext) -> Option<bool> {
    let id = format!("project-{project}");
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).expanded()
    })
    .unwrap()
}

fn click(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    press(harness, id, cx);
    cx.run_until_parked();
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

/// Scrolls the session list down by `distance` pixels, or up when negative.
fn scroll_by(harness: &Harness, distance: f32, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.scroll(
            "session-list",
            ScrollDelta::Pixels(point(px(0.), px(-distance))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
}

/// Scrolls the session list until `id` shows whole.
fn reveal(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = SharedString::from(id.to_owned());
    let (target, list) = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            (
                window.find(id.clone()).bounds(),
                window.find("session-list").bounds(),
            )
        })
        .unwrap();
    if target.bottom() > list.bottom() {
        scroll_by(harness, f32::from(target.bottom() - list.bottom()) + 8., cx);
    } else if target.top() < list.top() {
        scroll_by(harness, f32::from(target.top() - list.top()) - 8., cx);
    }
}

/// Whether `id` is drawn at all, scrolled into view or not.
fn listed(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.try_find(SharedString::from(id.clone())).is_some()
    })
    .unwrap()
}

/// Scrolls the session list as far down as it goes, and lets what that
/// starts finish.
fn scroll_to_end(harness: &Harness, cx: &mut TestAppContext) {
    scroll_by(harness, 100_000., cx);
}

#[gpui_kit::test]
fn the_list_loads_projects_the_first_page_and_every_pin(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    for target in [PROJECTS, MINE, MINE_PINNED, SHARED_PINNED] {
        assert_eq!(harness.server.requests_to(target).len(), 1, "{target}");
    }
    let folder_requests = harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.path.contains("project="))
        .count();
    assert_eq!(folder_requests, 0, "closed folders are not read");
}

#[gpui_kit::test]
fn pinned_sessions_of_the_viewer_and_shared_with_them_come_first_by_pin_time(
    cx: &mut TestAppContext,
) {
    let harness = enter(&alice(), "alice", cx);
    assert_eq!(
        label(&harness, "section-pinned-heading", cx).as_deref(),
        Some("Pinned")
    );
    assert_eq!(
        rows(&harness, "section-pinned", cx),
        [
            "Bob: reconnect test plan",
            "Native task 03",
            "Release checklist v0.3"
        ]
    );
    let shared = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("section-pinned")
                .find_by_label("Bob: reconnect test plan")
                .description()
                .map(str::to_owned)
        })
        .unwrap();
    assert_eq!(shared.as_deref(), Some("Shared with you"));
}

#[gpui_kit::test]
fn projects_are_folders_in_the_server_order_and_start_closed(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    assert_eq!(
        labels_in(&harness, "section-projects", Role::TreeItem, cx),
        [
            "docs-site",
            "empty-project",
            "infra",
            "ledger-api",
            "omnigent-native"
        ]
    );
    for project in ["docs-site", "infra", "omnigent-native"] {
        assert_eq!(expanded(&harness, project, cx), Some(false), "{project}");
    }
    assert!(rows(&harness, "section-projects", cx).is_empty());
}

#[gpui_kit::test]
fn sessions_lists_the_viewers_unfiled_unpinned_sessions_newest_first(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    let expected: Vec<String> = (1..=36)
        .map(|n| format!("Unfiled session {n:03}"))
        .collect();
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        expected,
        "the first page, then the second, loaded because the list's end was in view"
    );
}

#[gpui_kit::test]
fn an_open_folder_shows_its_first_five_unpinned_sessions(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    click(&harness, "project-omnigent-native", cx);
    assert_eq!(expanded(&harness, "omnigent-native", cx), Some(true));
    assert_eq!(
        harness.server.requests_to(&folder("omnigent-native")).len(),
        1
    );
    assert_eq!(
        rows(&harness, "section-projects", cx),
        [
            "Reconnect banner copy",
            "Native task 01",
            "Native task 02",
            "Native task 04",
            "Native task 05"
        ]
    );

    click(&harness, "project-omnigent-native", cx);
    assert_eq!(expanded(&harness, "omnigent-native", cx), Some(false));
    assert!(rows(&harness, "section-projects", cx).is_empty());
}

#[gpui_kit::test]
fn a_folder_marks_sessions_shared_with_others_and_files_label_only_projects(
    cx: &mut TestAppContext,
) {
    let harness = enter(&alice(), "alice", cx);
    click(&harness, "project-docs-site", cx);
    click(&harness, "project-infra", cx);
    assert_eq!(
        rows(&harness, "section-projects", cx),
        [
            "Rewrite the quickstart for v0.24",
            "Fix broken anchors in API reference",
            "Add a changelog page",
            "Bump runner image to Debian 13",
            "Rotate staging TLS certificates"
        ]
    );
    let shared = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("section-projects")
                .find_by_label("Rewrite the quickstart for v0.24")
                .description()
                .map(str::to_owned)
        })
        .unwrap();
    assert_eq!(shared.as_deref(), Some("Shared with others"));
}

#[gpui_kit::test]
fn an_empty_folder_says_so(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    click(&harness, "project-empty-project", cx);
    assert_eq!(
        label(&harness, "project-empty-empty-project", cx).as_deref(),
        Some("No sessions. Start a new session.")
    );
}

#[gpui_kit::test]
fn open_folders_stay_open_on_the_next_visit(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    click(&harness, "project-ledger-api", cx);
    assert_eq!(expanded(&harness, "ledger-api", cx), Some(true));
    let url = ServerUrl::parse(harness.server.origin()).expect("server URL");
    let open = sessions_store::open_folders(&harness.db, &url).expect("folders load");
    assert_eq!(open.into_iter().collect::<Vec<_>>(), ["ledger-api"]);

    let Harness {
        _dir: dir,
        _locale: locale,
        server,
        ..
    } = harness;
    drop(locale);
    let harness = enter_with(dir, server, "alice", true, cx);
    assert_eq!(expanded(&harness, "ledger-api", cx), Some(true));
    assert_eq!(expanded(&harness, "docs-site", cx), Some(false));
    assert_eq!(
        rows(&harness, "section-projects", cx),
        [
            "Ledger task 01",
            "Ledger task 02",
            "Ledger task 03",
            "Ledger task 04",
            "Ledger task 05"
        ]
    );
}

#[gpui_kit::test]
fn an_account_with_nothing_shows_no_projects_and_no_sessions(cx: &mut TestAppContext) {
    let harness = enter(&carol(), "carol", cx);
    assert!(!visible(&harness, "section-pinned", cx));
    assert_eq!(
        label(&harness, "projects-empty", cx).as_deref(),
        Some("No projects")
    );
    assert_eq!(
        label(&harness, "sessions-empty", cx).as_deref(),
        Some("No sessions")
    );
    assert_eq!(label(&harness, "user-name", cx).as_deref(), Some("carol"));
}

#[gpui_kit::test]
fn the_list_says_it_is_loading_until_the_server_answers(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter_with(dir, start(&carol()), "carol", false, cx);
    assert_eq!(
        label(&harness, "sessions-loading", cx).as_deref(),
        Some("Loading sessions…")
    );
    assert!(!visible(&harness, "section-projects", cx));
    cx.run_until_parked();
    assert!(!visible(&harness, "sessions-loading", cx));
    assert!(visible(&harness, "section-projects", cx));
}

/// `Retry` follows the status sentence as the official `sessionStatus`
/// paragraph puts it: after it on its line when there is room, otherwise
/// wrapped to the start of the next line, right under it. (The test text
/// system measures wider than the real font, so these sentences wrap here.)
fn assert_retry_follows(harness: &Harness, text: &str, retry: &str, cx: &mut TestAppContext) {
    let (text, retry) = (
        snapshot(harness, text, cx).bounds(),
        snapshot(harness, retry, cx).bounds(),
    );
    let same_line = retry.left() >= text.right() && retry.top() < text.bottom();
    let wrapped = retry.left() == text.left() && retry.top() == text.bottom();
    assert!(same_line || wrapped, "{text:?} then {retry:?}");
}

#[gpui_kit::test]
fn a_long_load_error_wraps_inside_the_sidebar(cx: &mut TestAppContext) {
    let mut routes = carol();
    routes[1].1 = "stop_session_runner_unavailable_503.http";
    let harness = enter(&routes, "carol", cx);
    assert_eq!(
        label(&harness, "sessions-error", cx).as_deref(),
        Some("Failed to load: Couldn't confirm the session's runner stopped. Please try again.")
    );
    let list = snapshot(&harness, "session-list", cx).bounds();
    for id in ["sessions-error", "sessions-retry"] {
        let bounds = snapshot(&harness, id, cx).bounds();
        assert!(
            bounds.left() >= list.left() && bounds.right() <= list.right(),
            "{id} {bounds:?} inside {list:?}"
        );
    }
    assert_retry_follows(&harness, "sessions-error", "sessions-retry", cx);
}

#[gpui_kit::test]
fn a_failed_load_shows_the_error_and_retry_reloads(cx: &mut TestAppContext) {
    let mut routes = carol();
    routes[1].1 = "synthetic_502_bad_gateway.http";
    let harness = enter(&routes, "carol", cx);
    assert_eq!(
        label(&harness, "sessions-error", cx).as_deref(),
        Some("Failed to load: 502 Bad Gateway")
    );
    assert!(!visible(&harness, "section-projects", cx));
    assert_retry_follows(&harness, "sessions-error", "sessions-retry", cx);

    harness
        .server
        .set_route(MINE, &["sessions_mine_empty.http"]);
    click(&harness, "sessions-retry", cx);
    assert!(!visible(&harness, "sessions-error", cx));
    assert_eq!(
        label(&harness, "sessions-empty", cx).as_deref(),
        Some("No sessions")
    );
}

#[gpui_kit::test]
fn a_single_user_server_files_its_sessions_and_names_the_local_user(cx: &mut TestAppContext) {
    let routes = vec![
        (PROJECTS.to_owned(), "sessions_projects_single_user.http"),
        (MINE.to_owned(), "sessions_mine_single_user.http"),
        (
            MINE_PINNED.to_owned(),
            "sessions_mine_pinned_single_user_empty.http",
        ),
        (
            SHARED_PINNED.to_owned(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
        (folder("demo"), "sessions_project_demo_single_user.http"),
    ];
    let harness = enter(&routes, "local", cx);
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        ["Single-user unfiled session"]
    );
    click(&harness, "project-demo", cx);
    assert_eq!(
        rows(&harness, "section-projects", cx),
        ["Single-user filed session"]
    );
    assert_eq!(
        label(&harness, "user-name", cx).as_deref(),
        Some("Local user")
    );
    assert_eq!(
        label(&harness, "user-host", cx),
        Some(harness.server.authority().to_owned())
    );
}

#[test]
fn a_stale_cursor_restarts_the_list_from_its_first_page() {
    let stale = format!("{MINE}&after=00000000000000000000000000000000");
    let server = FixtureServer::start(&[
        (stale.as_str(), "sessions_mine_stale_cursor.http"),
        (MINE, "sessions_mine_p1.http"),
    ]);
    let source = SessionSource::local(ServerUrl::parse(server.origin()).expect("url"));
    let query = SessionsQuery::page(Visibility::Mine, SessionsQuery::PAGE_SIZE)
        .after("00000000000000000000000000000000");
    let page = source.sessions(&query).expect("restarted");
    assert_eq!(page.data.len(), 30);
    assert_eq!(server.requests_to(&stale).len(), 1);
    assert_eq!(server.requests_to(MINE).len(), 1);
}

#[test]
fn an_api_error_body_keeps_its_code_and_message() {
    let stale = format!("{MINE}&after=00000000000000000000000000000000");
    let server = FixtureServer::start(&[(stale.as_str(), "sessions_mine_stale_cursor.http")]);
    let client = Client::new(ServerUrl::parse(server.origin()).expect("server URL"));
    let query = SessionsQuery::page(Visibility::Mine, SessionsQuery::PAGE_SIZE)
        .after("00000000000000000000000000000000");
    let Err(RequestError::Api(error)) = client.sessions(&query) else {
        panic!("an API error");
    };
    assert_eq!(error.status, "400 Bad Request");
    assert_eq!(error.code, ApiError::STALE_CURSOR);
    assert!(error.message.starts_with("pagination cursor"));
}

/// The id of the synthetic list's session `n` (1 to 330).
fn synthetic_id(n: usize) -> String {
    format!("5e55{n:028x}")
}

/// The synthetic list's page `n` (1 to 11): the page after its session
/// `30 * (n - 1)`.
fn synthetic_page(n: usize) -> String {
    if n == 1 {
        MINE.to_owned()
    } else {
        after(&synthetic_id(30 * (n - 1)))
    }
}

/// A single-user server with 330 unfiled sessions, 30 to a page, and no
/// projects or pins. Session 250 is titled "Fix SSE reconnect after sleep".
fn hundreds() -> Vec<(String, &'static str)> {
    const PAGES: [&str; 11] = [
        "synthetic_sessions_mine_p1.http",
        "synthetic_sessions_mine_p2.http",
        "synthetic_sessions_mine_p3.http",
        "synthetic_sessions_mine_p4.http",
        "synthetic_sessions_mine_p5.http",
        "synthetic_sessions_mine_p6.http",
        "synthetic_sessions_mine_p7.http",
        "synthetic_sessions_mine_p8.http",
        "synthetic_sessions_mine_p9.http",
        "synthetic_sessions_mine_p10.http",
        "synthetic_sessions_mine_p11.http",
    ];
    let mut routes = vec![
        (PROJECTS.to_owned(), "sessions_projects_empty.http"),
        (MINE_PINNED.to_owned(), "sessions_mine_pinned_empty.http"),
        (
            SHARED_PINNED.to_owned(),
            "sessions_shared_pinned_empty.http",
        ),
    ];
    routes.extend(
        PAGES
            .iter()
            .enumerate()
            .map(|(index, fixture)| (synthetic_page(index + 1), *fixture)),
    );
    routes
}

/// How many times each page of the synthetic list was asked for, pages 1 to 11.
fn page_requests(harness: &Harness) -> Vec<usize> {
    (1..=11)
        .map(|n| harness.server.requests_to(&synthetic_page(n)).len())
        .collect()
}

#[gpui_kit::test]
fn the_list_loads_the_next_page_each_time_its_end_comes_into_view_three_times(
    cx: &mut TestAppContext,
) {
    let harness = enter(&hundreds(), "local", cx);
    assert_eq!(page_requests(&harness), [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(rows(&harness, "section-sessions", cx).len(), 30);

    for loaded in 2..=4 {
        scroll_to_end(&harness, cx);
        let mut expected = [0; 11];
        expected[..loaded].fill(1);
        assert_eq!(page_requests(&harness), expected, "page {loaded}");
        assert_eq!(rows(&harness, "section-sessions", cx).len(), 30 * loaded);
    }

    scroll_to_end(&harness, cx);
    assert_eq!(
        page_requests(&harness),
        [1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
        "after three automatic loads the list waits for Load more"
    );
    assert_eq!(
        label(&harness, "sessions-load-more", cx).as_deref(),
        Some("Load more")
    );
}

#[gpui_kit::test]
fn load_more_reads_one_page_per_click_and_says_loading_meanwhile(cx: &mut TestAppContext) {
    let harness = enter(&hundreds(), "local", cx);
    for _ in 0..4 {
        scroll_to_end(&harness, cx);
    }
    press(&harness, "sessions-load-more", cx);
    assert_eq!(
        label(&harness, "sessions-load-more", cx).as_deref(),
        Some("Loading…")
    );
    cx.run_until_parked();
    assert_eq!(page_requests(&harness), [1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(rows(&harness, "section-sessions", cx).len(), 150);
    reveal(&harness, "sessions-load-more", cx);
    assert_eq!(
        label(&harness, "sessions-load-more", cx).as_deref(),
        Some("Load more")
    );
}

#[gpui_kit::test]
fn a_session_hundreds_down_is_reached_and_the_list_ends_at_the_last_page(cx: &mut TestAppContext) {
    let harness = enter(&hundreds(), "local", cx);
    for _ in 0..4 {
        scroll_to_end(&harness, cx);
    }
    let far = format!("session-row-{}", synthetic_id(250));
    while !listed(&harness, &far, cx) {
        click(&harness, "sessions-load-more", cx);
        scroll_to_end(&harness, cx);
    }
    assert_eq!(
        page_requests(&harness),
        [1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0],
        "session 250 is on page 9"
    );
    while !visible(&harness, &far, cx) {
        scroll_by(&harness, -200., cx);
    }
    assert_eq!(
        label(&harness, &far, cx).as_deref(),
        Some("Fix SSE reconnect after sleep")
    );

    for _ in 0..2 {
        scroll_to_end(&harness, cx);
        click(&harness, "sessions-load-more", cx);
    }
    scroll_to_end(&harness, cx);
    assert_eq!(page_requests(&harness), [1; 11]);
    let all = rows(&harness, "section-sessions", cx);
    assert_eq!(all.len(), 330);
    assert_eq!(all.last().map(String::as_str), Some("Session 330"));
    assert_eq!(
        label(&harness, &format!("session-row-{}", synthetic_id(330)), cx).as_deref(),
        Some("Session 330")
    );
    assert!(
        !listed(&harness, "sessions-load-more", cx),
        "no Load more and no spinner once the server has no more"
    );
    assert_eq!(page_requests(&harness), [1; 11], "nothing past the end");
}

#[gpui_kit::test]
fn a_stale_cursor_restarts_the_list_from_its_first_page_and_paging_goes_on(
    cx: &mut TestAppContext,
) {
    let harness = enter(&hundreds(), "local", cx);
    harness.server.set_route(
        &synthetic_page(2),
        &[
            "sessions_mine_stale_cursor.http",
            "synthetic_sessions_mine_p2.http",
        ],
    );
    scroll_to_end(&harness, cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 2, "page 1 again");
    assert_eq!(harness.server.requests_to(&synthetic_page(2)).len(), 2);
    let expected: Vec<String> = (1..=60).map(|n| format!("Session {n:03}")).collect();
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        expected,
        "the list starts over, with no row twice"
    );
}

#[gpui_kit::test]
fn show_more_adds_five_rows_and_reads_the_next_server_page_when_they_run_out(
    cx: &mut TestAppContext,
) {
    let mut routes = alice();
    let second = format!(
        "{}&after=928fce3e721d47cd8bcd04cee270602d",
        folder("omnigent-native")
    );
    routes.push((second.clone(), "sessions_project_omnigent_native_p2.http"));
    let harness = enter(&routes, "alice", cx);
    click(&harness, "project-omnigent-native", cx);
    assert_eq!(rows(&harness, "section-projects", cx).len(), 5);
    let show_more = "project-show-more-omnigent-native";
    assert_eq!(label(&harness, show_more, cx).as_deref(), Some("Show more"));

    for shown in [10, 15, 19] {
        reveal(&harness, show_more, cx);
        click(&harness, show_more, cx);
        assert_eq!(rows(&harness, "section-projects", cx).len(), shown);
        assert!(harness.server.requests_to(&second).is_empty());
    }
    reveal(&harness, show_more, cx);
    assert_eq!(
        label(&harness, show_more, cx).as_deref(),
        Some("Show more"),
        "the server has more of the folder"
    );

    reveal(&harness, show_more, cx);
    press(&harness, show_more, cx);
    assert_eq!(label(&harness, show_more, cx).as_deref(), Some("Loading…"));
    cx.run_until_parked();
    assert_eq!(harness.server.requests_to(&second).len(), 1);
    let shown = rows(&harness, "section-projects", cx);
    assert_eq!(shown.len(), 24);
    assert_eq!(shown.last().map(String::as_str), Some("Native task 24"));
    assert!(
        !listed(&harness, show_more, cx),
        "gone once every session of the folder shows"
    );
}

#[gpui_kit::test]
fn a_folder_with_five_sessions_or_fewer_has_no_show_more(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    click(&harness, "project-docs-site", cx);
    assert_eq!(rows(&harness, "section-projects", cx).len(), 3);
    assert!(!listed(&harness, "project-show-more-docs-site", cx));
}

#[gpui_kit::test]
fn a_page_that_fails_to_load_keeps_the_rows_and_retry_reads_it_again(cx: &mut TestAppContext) {
    let mut routes = hundreds();
    routes[4].1 = "synthetic_502_bad_gateway.http";
    let harness = enter(&routes, "local", cx);
    scroll_to_end(&harness, cx);
    assert_eq!(
        harness.server.requests_to(&synthetic_page(2)).len(),
        3,
        "each automatic load tries again, as the official list does"
    );
    assert_eq!(rows(&harness, "section-sessions", cx).len(), 30);
    reveal(&harness, "sessions-more-error", cx);
    assert_eq!(
        label(&harness, "sessions-more-error", cx).as_deref(),
        Some("Some sessions could not be loaded.")
    );
    assert_retry_follows(&harness, "sessions-more-error", "sessions-more-retry", cx);

    harness
        .server
        .set_route(&synthetic_page(2), &["synthetic_sessions_mine_p2.http"]);
    click(&harness, "sessions-more-retry", cx);
    assert!(!listed(&harness, "sessions-more-error", cx));
    assert_eq!(rows(&harness, "section-sessions", cx).len(), 60);
}

// ---- The filter menu's Display (ticket #60) ----

const SHARED: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&expand_families=true";
const ARCHIVED: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=archived&expand_families=true";

/// A folder's query on Display: Archived sessions.
fn archived_folder(name: &str) -> String {
    format!(
        "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=all&project={name}&expand_families=true&include_archived=true"
    )
}

/// alice's routes with the shared and archived lists and folders too.
fn alice_every_display() -> Vec<(String, &'static str)> {
    let mut routes = alice();
    routes.extend([
        (SHARED.into(), "sessions_shared_p1.http"),
        (ARCHIVED.into(), "sessions_archived_p1.http"),
        (
            archived_folder("docs-site"),
            "sessions_project_docs_site_archived.http",
        ),
        (
            archived_folder("empty-project"),
            "sessions_project_empty_project_archived.http",
        ),
        (
            archived_folder("infra"),
            "sessions_project_infra_archived.http",
        ),
    ]);
    routes
}

/// What the accessibility tree says of `id`.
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

/// Opens the filter menu and its Display submenu.
fn open_display_menu(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "sessions-filter-button", cx);
    click(harness, "filter-display", cx);
}

fn choose_display(harness: &Harness, code: &str, cx: &mut TestAppContext) {
    open_display_menu(harness, cx);
    click(harness, &format!("filter-display-{code}"), cx);
}

#[gpui_kit::test]
fn new_session_is_the_current_row_on_the_landing_and_inbox_is_offered(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    let new_session = snapshot(&harness, "nav-new-session", cx);
    assert_ne!(new_session.disabled(), Some(true));
    assert_eq!(new_session.selected(), Some(true));
    let inbox = snapshot(&harness, "nav-inbox", cx);
    assert_ne!(inbox.disabled(), Some(true));
    assert_ne!(inbox.selected(), Some(true));
}

#[gpui_kit::test]
fn the_filter_menu_offers_display_and_show_and_shows_the_rest_disabled(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    click(&harness, "sessions-filter-button", cx);
    assert_eq!(
        labels_in(&harness, "sessions-filter-menu", Role::MenuItem, cx),
        ["Grouping", "Display", "Ordering", "Show"]
    );
    for id in ["filter-grouping", "filter-ordering"] {
        assert_eq!(snapshot(&harness, id, cx).disabled(), Some(true), "{id}");
    }
    for id in ["filter-display", "filter-show"] {
        assert_ne!(snapshot(&harness, id, cx).disabled(), Some(true), "{id}");
    }

    click(&harness, "filter-display", cx);
    assert_eq!(
        labels_in(&harness, "sessions-display-menu", Role::MenuItemRadio, cx),
        ["All sessions", "My sessions", "Archived sessions"],
        "this server runs on this machine, so Shared with me is not offered"
    );
    assert_eq!(
        snapshot(&harness, "filter-display-mine", cx).checked(),
        Some(true)
    );
    assert_eq!(
        snapshot(&harness, "filter-display-all", cx).checked(),
        Some(false)
    );

    cx.update_window(harness.window, |_, window, cx| {
        window.press("escape", cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!listed(&harness, "sessions-filter-menu", cx));
}

#[gpui_kit::test]
fn all_sessions_lists_shared_with_me_above_sessions_and_restarts_the_list(cx: &mut TestAppContext) {
    let harness = enter(&alice_every_display(), "alice", cx);
    let mine = rows(&harness, "section-sessions", cx);
    assert!(!listed(&harness, "section-shared", cx));
    assert_eq!(harness.server.requests_to(MINE).len(), 1);

    choose_display(&harness, "all", cx);
    assert!(
        !listed(&harness, "sessions-filter-menu", cx),
        "choosing closes the menu"
    );
    assert_eq!(
        harness.server.requests_to(MINE).len(),
        2,
        "from the first page again"
    );
    assert_eq!(harness.server.requests_to(SHARED).len(), 1);
    assert_eq!(
        rows(&harness, "section-shared", cx),
        ["Bob: profile cold start"],
        "bob's pinned session stays under Pinned"
    );
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        mine,
        "Sessions keeps the viewer's own"
    );

    choose_display(&harness, "mine", cx);
    assert!(!listed(&harness, "section-shared", cx));
    assert_eq!(harness.server.requests_to(MINE).len(), 3);
}

#[gpui_kit::test]
fn archived_sessions_lists_archived_rows_and_folders_say_when_they_have_none(
    cx: &mut TestAppContext,
) {
    let harness = enter(&alice_every_display(), "alice", cx);
    let pinned = rows(&harness, "section-pinned", cx);
    choose_display(&harness, "archived", cx);
    assert_eq!(harness.server.requests_to(ARCHIVED).len(), 1);
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        ["Old spike: websocket fan-out"]
    );
    assert_eq!(
        rows(&harness, "section-pinned", cx),
        pinned,
        "pins show on every Display"
    );

    click(&harness, "project-docs-site", cx);
    assert_eq!(
        harness
            .server
            .requests_to(&archived_folder("docs-site"))
            .len(),
        1
    );
    assert_eq!(rows(&harness, "section-projects", cx), ["Old docs draft"]);
    click(&harness, "project-docs-site", cx);
    click(&harness, "project-infra", cx);
    assert_eq!(
        label(&harness, "project-empty-infra", cx).as_deref(),
        Some("No archived sessions")
    );
}

#[gpui_kit::test]
fn the_display_is_kept_per_server(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let server = start(&alice_every_display());
    let harness = enter_with(dir, server, "alice", true, cx);
    choose_display(&harness, "archived", cx);
    let origin = harness.server.origin().to_owned();
    let url = ServerUrl::parse(&origin).unwrap();
    assert_eq!(
        sessions_store::display(&harness.db, &url).unwrap().code(),
        "archived"
    );
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn shared_with_me_is_offered_off_this_machine_and_lists_only_shared_rows(cx: &mut TestAppContext) {
    let owned = alice_every_display();
    let routes: Vec<(&str, &str)> = owned
        .iter()
        .map(|(target, fixture)| (target.as_str(), *fixture))
        .collect();
    // 127.0.0.2 is this machine too, but not one of the hostnames the
    // official app treats as local, so it offers Shared with me.
    let server = FixtureServer::start_on("127.0.0.2:0", &routes);
    let harness = enter_with(TempDir::new().unwrap(), server, "alice", true, cx);
    open_display_menu(&harness, cx);
    assert_eq!(
        labels_in(&harness, "sessions-display-menu", Role::MenuItemRadio, cx),
        [
            "All sessions",
            "My sessions",
            "Shared with me",
            "Archived sessions"
        ]
    );
    click(&harness, "filter-display-shared", cx);
    assert_eq!(harness.server.requests_to(SHARED).len(), 1);
    assert!(!listed(&harness, "section-projects", cx));
    assert!(!listed(&harness, "section-sessions", cx));
    assert_eq!(
        rows(&harness, "section-shared", cx),
        ["Bob: profile cold start"]
    );
    assert!(listed(&harness, "sessions-filter-button", cx));
}

// ---- The search palette (ticket #60, owner decision O3) ----

const RECENT: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=all&expand_families=true&include_archived=true";

/// A palette search group's first page for `text`.
fn search(text: &str, scope: &str) -> String {
    format!(
        "/v1/sessions?order=desc&sort_by=updated_at&limit=8&visibility=all&search_query={}&search_scope={scope}&include_archived=true",
        text.replace(' ', "+")
    )
}

/// alice's routes with the palette's: the server's info, her recent
/// sessions and the searches the tests type.
fn alice_searching() -> Vec<(String, &'static str)> {
    let mut routes = alice();
    routes.extend([
        ("/v1/info".into(), "v1_info_accounts_seeded.http"),
        (RECENT.into(), "palette_recent_alice.http"),
        (search("reconnect", "title"), "search_reconnect_title.http"),
        (search("reconnect", "content"), "search_reconnect_content.http"),
        (search("seventy", "title"), "search_seventy_title.http"),
        (search("seventy", "content"), "search_seventy_content.http"),
        (
            search("unfiled session", "title"),
            "search_unfiled_session_title_p1.http",
        ),
        (
            "/v1/sessions?order=desc&sort_by=updated_at&limit=8&visibility=all&after=b5b05c012a6c41e19d636de76343d77c&search_query=unfiled+session&search_scope=title&include_archived=true"
                .to_string(),
            "search_unfiled_session_title_p2.http",
        ),
        (
            search("unfiled session", "content"),
            "search_unfiled_session_content.http",
        ),
        (search("zzzq-nothing", "title"), "search_no_match_title.http"),
        (search("zzzq-nothing", "content"), "search_no_match_content.http"),
    ]);
    routes
}

fn open_palette(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "sidebar-search-button", cx);
}

/// Types `text` into the palette's field.
fn type_text(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| window.input(&text, cx))
        .unwrap();
}

/// Lets the typing settle for the debounce and the searches finish.
fn settle(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(omnigent_native::sessions::DEBOUNCE);
    cx.run_until_parked();
}

fn key(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| window.press(&key, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The palette's results in `group` (`palette-group-sessions` or
/// `palette-group-messages`), as listed.
fn results(harness: &Harness, prefix: &str, cx: &mut TestAppContext) -> Vec<String> {
    let prefix = prefix.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        match window.try_find("palette-list") {
            None => Vec::new(),
            Some(_) => window
                .within("palette-list")
                .find_all_by_role(Role::ListBoxOption)
                .into_iter()
                .filter(|found| {
                    found
                        .path()
                        .iter()
                        .any(|id| format!("{id:?}").contains(&prefix))
                })
                .filter_map(|found| found.label().map(str::to_owned))
                .collect(),
        }
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_palette_opens_on_the_five_latest_sessions_archived_ones_too(cx: &mut TestAppContext) {
    let harness = enter(&alice_searching(), "alice", cx);
    assert!(!listed(&harness, "search-palette", cx));
    open_palette(&harness, cx);
    assert_eq!(harness.server.requests_to(RECENT).len(), 1);
    assert_eq!(
        results(&harness, "palette-session-", cx),
        [
            "Old spike: websocket fan-out",
            "Old docs draft",
            "Reconnect banner copy",
            "Bob: profile cold start",
            "Rewrite the quickstart for v0.24"
        ]
    );
    assert_eq!(
        label(&harness, "palette-group-sessions", cx).as_deref(),
        Some("Sessions")
    );
    let archived = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("palette-list")
                .find_all_by_label("Archived")
                .len()
        })
        .unwrap();
    assert_eq!(archived, 2, "the two archived sessions carry the badge");

    key(&harness, "escape", cx);
    assert!(!listed(&harness, "search-palette", cx));
}

#[gpui_kit::test]
fn ctrl_k_opens_the_palette(cx: &mut TestAppContext) {
    let harness = enter(&alice_searching(), "alice", cx);
    key(&harness, omnigent_native::app::SEARCH_KEY, cx);
    assert!(listed(&harness, "search-palette", cx));
    assert_eq!(
        snapshot(&harness, "palette-input", cx).label(),
        Some("Search sessions or run a command")
    );
}

#[gpui_kit::test]
fn the_palette_hint_shows_only_while_the_field_is_empty(cx: &mut TestAppContext) {
    let harness = enter(&alice_searching(), "alice", cx);
    open_palette(&harness, cx);
    assert!(visible(&harness, "palette-placeholder", cx));
    type_text(&harness, "reconnect", cx);
    settle(cx);
    assert!(!listed(&harness, "palette-placeholder", cx));
}

#[gpui_kit::test]
fn a_search_waits_for_typing_to_settle_and_finds_a_session_far_down_the_list(
    cx: &mut TestAppContext,
) {
    let harness = enter(&alice_searching(), "alice", cx);
    open_palette(&harness, cx);
    type_text(&harness, "reconnect", cx);
    cx.executor()
        .advance_clock(omnigent_native::sessions::DEBOUNCE - std::time::Duration::from_millis(1));
    cx.run_until_parked();
    assert!(
        harness
            .server
            .requests_to(&search("reconnect", "title"))
            .is_empty(),
        "nothing is searched before the typing settles"
    );
    settle(cx);
    assert_eq!(
        harness
            .server
            .requests_to(&search("reconnect", "title"))
            .len(),
        1
    );
    assert_eq!(
        harness
            .server
            .requests_to(&search("reconnect", "content"))
            .len(),
        1
    );
    assert_eq!(
        results(&harness, "palette-session-", cx),
        [
            "Reconnect banner copy",
            "Bob: reconnect test plan",
            "Fix SSE reconnect after sleep"
        ]
    );
    assert!(
        !rows(&harness, "section-sessions", cx).contains(&"Fix SSE reconnect after sleep".into()),
        "the sidebar has not read that far"
    );
    assert!(!listed(&harness, "palette-group-messages", cx));
    let agents = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("palette-list")
                .find_all_by_label("hello_world")
                .len()
        })
        .unwrap();
    assert_eq!(agents, 3, "each result names its agent");
}

#[gpui_kit::test]
fn a_match_in_messages_shows_where_it_was_found(cx: &mut TestAppContext) {
    let harness = enter(&alice_searching(), "alice", cx);
    open_palette(&harness, cx);
    type_text(&harness, "seventy", cx);
    settle(cx);
    assert!(!listed(&harness, "palette-group-sessions", cx));
    assert_eq!(
        label(&harness, "palette-group-messages", cx).as_deref(),
        Some("In messages")
    );
    assert_eq!(
        results(&harness, "palette-content-", cx),
        ["Unfiled session 275"]
    );
    let snippet = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("palette-list")
                .find_by_label("the watchdog closes the socket after seventy seconds")
                .visible()
        })
        .unwrap();
    assert!(snippet);
}

#[gpui_kit::test]
fn show_more_reads_the_next_eight_matches(cx: &mut TestAppContext) {
    let harness = enter(&alice_searching(), "alice", cx);
    open_palette(&harness, cx);
    type_text(&harness, "unfiled session", cx);
    settle(cx);
    assert_eq!(results(&harness, "palette-session-", cx).len(), 8);
    cx.update_window(harness.window, |_, window, cx| {
        window.scroll(
            "palette-list",
            ScrollDelta::Pixels(point(px(0.), px(-1000.))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "palette-more-title", cx).as_deref(),
        Some("Show more")
    );
    click(&harness, "palette-more-title", cx);
    let found = results(&harness, "palette-session-", cx);
    assert_eq!(found.len(), 16);
    assert_eq!(found[8], "Unfiled session 009");
    assert_eq!(found[15], "Unfiled session 016");
}

#[gpui_kit::test]
fn no_match_says_no_results_found_and_clearing_brings_back_the_recent_sessions(
    cx: &mut TestAppContext,
) {
    let harness = enter(&alice_searching(), "alice", cx);
    open_palette(&harness, cx);
    let recent = results(&harness, "palette-session-", cx);
    type_text(&harness, "zzzq-nothing", cx);
    settle(cx);
    assert_eq!(
        label(&harness, "palette-empty", cx).as_deref(),
        Some("No results found")
    );
    assert!(results(&harness, "palette-session-", cx).is_empty());
    assert!(
        !listed(&harness, "sessions-empty", cx),
        "the sidebar is never filtered by the search"
    );

    for _ in 0.."zzzq-nothing".len() {
        key(&harness, "backspace", cx);
    }
    settle(cx);
    assert_eq!(results(&harness, "palette-session-", cx), recent);
    assert!(!listed(&harness, "palette-empty", cx));
}

#[gpui_kit::test]
fn an_account_with_no_sessions_shows_no_results_in_the_palette(cx: &mut TestAppContext) {
    let mut routes = carol();
    routes.push(("/v1/info".into(), "v1_info_accounts_seeded.http"));
    routes.push((RECENT.into(), "palette_recent_empty.http"));
    let harness = enter(&routes, "carol", cx);
    assert_eq!(
        label(&harness, "sessions-empty", cx).as_deref(),
        Some("No sessions")
    );
    open_palette(&harness, cx);
    assert_eq!(
        label(&harness, "palette-empty", cx).as_deref(),
        Some("No results found")
    );
}

#[gpui_kit::test]
fn a_failed_search_says_so_and_retry_searches_again(cx: &mut TestAppContext) {
    let mut routes = alice_searching();
    for route in &mut routes {
        if route.0 == search("reconnect", "title") {
            route.1 = "synthetic_502_bad_gateway.http";
        }
    }
    let harness = enter(&routes, "alice", cx);
    open_palette(&harness, cx);
    type_text(&harness, "reconnect", cx);
    settle(cx);
    assert_eq!(
        label(&harness, "palette-error", cx).as_deref(),
        Some("Couldn't load sessions.")
    );
    assert!(!listed(&harness, "palette-empty", cx));
    harness.server.set_route(
        &search("reconnect", "title"),
        &["search_reconnect_title.http"],
    );
    click(&harness, "palette-retry", cx);
    assert!(!listed(&harness, "palette-error", cx));
    assert_eq!(results(&harness, "palette-session-", cx).len(), 3);
}

#[gpui_kit::test]
fn arrows_move_the_selection_and_enter_on_a_session_closes_the_palette(cx: &mut TestAppContext) {
    let harness = enter(&alice_searching(), "alice", cx);
    open_palette(&harness, cx);
    let selected = |harness: &Harness, cx: &mut TestAppContext| {
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window
                .within("palette-list")
                .find_all_by_role(Role::ListBoxOption)
                .into_iter()
                .filter(|found| found.selected() == Some(true))
                .filter_map(|found| found.label().map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .unwrap()
    };
    assert_eq!(selected(&harness, cx), ["Old spike: websocket fan-out"]);
    key(&harness, "down", cx);
    key(&harness, "down", cx);
    assert_eq!(selected(&harness, cx), ["Reconnect banner copy"]);
    key(&harness, "up", cx);
    assert_eq!(selected(&harness, cx), ["Old docs draft"]);
    key(&harness, "enter", cx);
    assert!(!listed(&harness, "search-palette", cx));
    assert_eq!(shown_session(&harness, cx).as_deref(), Some(OLD_DOCS));
}

const OLD_DOCS: &str = "ab775f94ab9f45d99396d8aa12ebcdf8";
const RECONNECT_BANNER: &str = "eb83b58f0594484992491937c5d155d5";

/// The session the sidebar selects and the main pane shows, when they agree.
fn shown_session(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        let shell = harness.shell.read(cx);
        let selected = shell.sessions()?.read(cx).selected()?.to_owned();
        let open = shell.transcript()?.read(cx).session_id().to_owned();
        (selected == open).then_some(open)
    })
}

#[gpui_kit::test]
fn choosing_a_session_in_the_palette_opens_it_and_selects_its_row(cx: &mut TestAppContext) {
    let harness = enter(&alice_searching(), "alice", cx);
    key(&harness, omnigent_native::app::SEARCH_KEY, cx);
    type_text(&harness, "unfiled session", cx);
    settle(cx);
    let first = results(&harness, "palette-session-", cx)
        .first()
        .cloned()
        .expect("a title match");
    key(&harness, "enter", cx);
    settle(cx);
    assert!(!listed(&harness, "search-palette", cx));
    assert!(shown_session(&harness, cx).is_some());
    assert_eq!(selected_rows(&harness, cx), [first]);

    open_palette(&harness, cx);
    click(&harness, &format!("palette-session-{RECONNECT_BANNER}"), cx);
    settle(cx);
    assert!(!listed(&harness, "search-palette", cx));
    assert_eq!(
        shown_session(&harness, cx).as_deref(),
        Some(RECONNECT_BANNER)
    );
}

#[gpui_kit::test]
fn the_selection_stays_in_view_below_an_error_line(cx: &mut TestAppContext) {
    let mut routes = alice_searching();
    for route in &mut routes {
        if route.1 == "search_unfiled_session_title_p2.http" {
            route.1 = "synthetic_502_bad_gateway.http";
        }
    }
    let harness = enter(&routes, "alice", cx);
    open_palette(&harness, cx);
    type_text(&harness, "unfiled session", cx);
    settle(cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.scroll(
            "palette-list",
            ScrollDelta::Pixels(point(px(0.), px(-1000.))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    click(&harness, "palette-more-title", cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.scroll(
            "palette-list",
            ScrollDelta::Pixels(point(px(0.), px(1000.))),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        label(&harness, "palette-error", cx).as_deref(),
        Some("Couldn't load more sessions.")
    );

    for _ in 0..7 {
        key(&harness, "down", cx);
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            let list = window.find("palette-list").bounds();
            let selected = window
                .within("palette-list")
                .find_all_by_role(Role::ListBoxOption)
                .into_iter()
                .find(|found| found.selected() == Some(true))
                .expect("a row is selected");
            let row = selected.bounds();
            assert!(
                row.top() >= list.top() && row.bottom() <= list.bottom(),
                "{:?} is out of view in {list:?}",
                selected.label()
            );
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn results_name_their_project_when_the_palette_opens_before_the_list_loads(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter_with(dir, start(&alice_searching()), "alice", false, cx);
    open_palette(&harness, cx);
    cx.run_until_parked();
    assert_eq!(
        label(
            &harness,
            "palette-project-eb83b58f0594484992491937c5d155d5",
            cx
        )
        .as_deref(),
        Some("omnigent-native")
    );
}

#[gpui_kit::test]
fn the_palette_asks_once_whether_the_server_searches_titles_and_messages_apart(
    cx: &mut TestAppContext,
) {
    let harness = enter(&alice_searching(), "alice", cx);
    open_palette(&harness, cx);
    type_text(&harness, "reconnect", cx);
    settle(cx);
    assert_eq!(harness.server.requests_to("/v1/info").len(), 1);
    assert_eq!(
        harness
            .server
            .requests_to(&search("reconnect", "title"))
            .len(),
        1
    );
    assert_eq!(
        harness
            .server
            .requests_to(&search("reconnect", "content"))
            .len(),
        1
    );
}

/// Live A, B and C on a single-user v0.24.0 server, before the captured
/// lifecycle (`ws_single_lifecycle.jsonl`), listed with Turn probe.
const LIVE_A: &str = "d9ffee1a9d8344bfba771bc00b1437f2";
const LIVE_B: &str = "69e4b555a8444d6b94f2a32ce13f02e0";
const LIVE_C: &str = "4d6a4628c9244eda857774cdf4b6b010";
const LIVE_D: &str = "94dc7d94cd3843219b8675e514e4f3ed";
/// "Turn probe", whose two turns `ws_single_turns.jsonl` captured.
const TURN_PROBE: &str = "bb8170ebfc2c4ae9b96c608dbf64acd0";

fn single_user(mine: &'static str) -> Vec<(String, &'static str)> {
    vec![
        (PROJECTS.to_owned(), "sessions_projects_empty.http"),
        (MINE.to_owned(), mine),
        (
            MINE_PINNED.to_owned(),
            "sessions_mine_pinned_single_user_empty.http",
        ),
        (
            SHARED_PINNED.to_owned(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
    ]
}

/// The lifecycle capture's frames: 0 snapshot of A, B, C; 1 A renamed;
/// 2 B archived; 3 B unarchived; 4 A removed; 5 Live D created elsewhere;
/// 6 snapshot of B, C, D; 7 heartbeat.
fn lifecycle() -> Vec<String> {
    support::ws_frames("ws_single_lifecycle.jsonl")
}

/// What the list's live updates show of the socket's thread, if they
/// have started.
fn with_live<R>(
    harness: &Harness,
    cx: &mut TestAppContext,
    read: impl FnOnce(&LiveUpdates) -> R,
) -> Option<R> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .sessions()
            .and_then(|sessions| sessions.read(cx).live().map(read))
    })
}

/// The events the socket's thread reported that the list has not taken.
fn waiting(harness: &Harness, cx: &mut TestAppContext) -> usize {
    with_live(harness, cx, LiveUpdates::waiting).unwrap_or(0)
}

/// Waits in real time, the fake clock still, until the socket's thread has
/// reported on every opening the list asked of it.
fn settle_worker(harness: &Harness, cx: &mut TestAppContext) {
    for _ in 0..5000 {
        cx.run_until_parked();
        if with_live(harness, cx, LiveUpdates::is_settled).unwrap_or(true) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the socket's thread did not settle");
}

/// Waits in real time, the fake clock still, for the socket's thread to
/// report something.
fn await_event(harness: &Harness, cx: &mut TestAppContext) {
    for _ in 0..5000 {
        cx.run_until_parked();
        if waiting(harness, cx) > 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the socket reported nothing");
}

/// Moves the fake clock 1 ms at a time until the list's poll has taken
/// every event waiting, and returns the fake time then: within 1 ms of the
/// poll that took the last of them.
fn take_waiting(harness: &Harness, cx: &mut TestAppContext) -> std::time::Instant {
    while waiting(harness, cx) > 0 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(1));
        cx.run_until_parked();
    }
    now(cx)
}

/// Lets the socket's thread and the stub run in real time, and the list
/// take what they report, until `done` holds. The fake clock moves only to
/// let the list's poll take an event, so no timer of the list's runs out
/// while the test waits on real time.
fn settle_live(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        settle_worker(harness, cx);
        take_waiting(harness, cx);
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the live updates did not settle");
}

/// Waits for the app's watch number `count` (from 1) and returns it.
fn nth_watch(harness: &Harness, count: usize, cx: &mut TestAppContext) -> (usize, Vec<String>) {
    settle_live(harness, cx, |harness, _| {
        harness.server.updates().watches().len() >= count
    });
    harness.server.updates().watches()[count - 1].clone()
}

fn sorted(ids: &[&str]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
    ids.sort();
    ids
}

fn sorted_owned(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

/// Sends `frame` and lets the app poll until `done` holds.
fn push(
    harness: &Harness,
    frame: &str,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    harness.server.updates().send(frame);
    settle_live(harness, cx, done);
}

/// Sends `frame` and lets the list take it: for frames that must change
/// nothing.
fn push_idle(harness: &Harness, frame: &str, cx: &mut TestAppContext) {
    frame_taken(harness, frame, cx);
}

/// Whether the Sessions section lists exactly `titles`, top to bottom.
fn lists(titles: &'static [&'static str]) -> impl Fn(&Harness, &mut TestAppContext) -> bool {
    move |harness, cx| rows(harness, "section-sessions", cx) == titles
}

/// The ids of the rows of a captured `.http` list page.
fn fixture_ids(name: &str) -> Vec<String> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0")
        .join(name);
    let text = std::fs::read_to_string(path).expect("fixture");
    let body = text.lines().last().expect("a body");
    let page: serde_json::Value = serde_json::from_str(body).expect("JSON");
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_str().expect("id").to_owned())
        .collect()
}

#[gpui_kit::test]
fn the_list_opens_the_session_updates_socket_with_no_origin_and_no_auth_on_a_local_server(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let handshakes = harness.server.updates().handshakes();
    assert_eq!(handshakes.len(), 1);
    assert_eq!(handshakes[0].path, "/v1/sessions/updates");
    assert_eq!(handshakes[0].header("origin"), None);
    assert_eq!(handshakes[0].header("authorization"), None);
}

#[gpui_kit::test]
fn the_first_watch_names_exactly_the_listed_sessions(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    let (connection, ids) = nth_watch(&harness, 1, cx);
    assert_eq!(connection, 0);
    assert_eq!(
        sorted_owned(ids),
        sorted(&[LIVE_A, LIVE_B, LIVE_C, TURN_PROBE])
    );
}

#[gpui_kit::test]
fn a_rename_elsewhere_updates_the_row_in_place(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    push(
        &harness,
        &lifecycle()[1],
        cx,
        lists(&["Live A renamed", "Live B", "Live C", "Turn probe"]),
    );
}

#[gpui_kit::test]
fn a_session_created_elsewhere_joins_the_list_and_the_watch(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    push(
        &harness,
        &lifecycle()[5],
        cx,
        lists(&["Live D", "Live A", "Live B", "Live C", "Turn probe"]),
    );
    let (connection, ids) = nth_watch(&harness, 2, cx);
    assert_eq!(connection, 0);
    assert_eq!(
        sorted_owned(ids),
        sorted(&[LIVE_A, LIVE_B, LIVE_C, LIVE_D, TURN_PROBE])
    );
}

#[gpui_kit::test]
fn a_snapshot_and_a_change_of_the_same_session_list_it_once(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    push(
        &harness,
        &lifecycle()[5],
        cx,
        lists(&["Live D", "Live A", "Live B", "Live C", "Turn probe"]),
    );
    let after_snapshot = lists(&["Live D", "Live B", "Live A", "Live C", "Turn probe"]);
    push(&harness, &lifecycle()[6], cx, &after_snapshot);
    push_idle(&harness, &lifecycle()[5], cx);
    assert!(after_snapshot(&harness, cx));
}

#[gpui_kit::test]
fn a_session_removed_elsewhere_leaves_the_list(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    push(
        &harness,
        &lifecycle()[4],
        cx,
        lists(&["Live B", "Live C", "Turn probe"]),
    );
    let (_, ids) = nth_watch(&harness, 2, cx);
    assert_eq!(sorted_owned(ids), sorted(&[LIVE_B, LIVE_C, TURN_PROBE]));
}

#[gpui_kit::test]
fn heartbeats_change_no_row_and_keep_the_socket(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let before = rows(&harness, "section-sessions", cx);
    push_idle(&harness, &lifecycle()[7], cx);
    assert_eq!(rows(&harness, "section-sessions", cx), before);
    assert_eq!(harness.server.updates().watches().len(), 1);
    assert_eq!(harness.server.updates().handshakes().len(), 1);
    assert_eq!(harness.server.updates().open(), 1);
}

#[gpui_kit::test]
fn the_watch_is_sent_again_on_a_new_connection_after_the_server_closes(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let closed = now(cx);
    harness.server.updates().close(1012);
    await_event(&harness, cx);
    let reopened = handshake(&harness, 2, cx);
    assert!(
        reopened - closed
            <= omnigent_native::sessions::RECONNECT_BASE + 3 * omnigent_native::sessions::LIVE_POLL,
        "after the first wait of the ramp: {:?}",
        reopened - closed
    );
    let (connection, ids) = nth_watch(&harness, 2, cx);
    assert_eq!(connection, 1);
    assert_eq!(
        sorted_owned(ids),
        sorted(&[LIVE_A, LIVE_B, LIVE_C, TURN_PROBE])
    );
}

#[gpui_kit::test]
fn the_watch_follows_an_opened_folder_and_a_loaded_page(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    let (_, first) = nth_watch(&harness, 1, cx);
    let infra = fixture_ids("sessions_project_infra_p1.http");
    assert!(!infra.iter().all(|id| first.contains(id)));
    let latest_has = |ids: Vec<String>| {
        move |harness: &Harness, _: &mut TestAppContext| {
            harness
                .server
                .updates()
                .watches()
                .last()
                .is_some_and(|(_, watched)| ids.iter().all(|id| watched.contains(id)))
        }
    };
    click(&harness, "project-infra", cx);
    settle_live(&harness, cx, latest_has(infra));
    scroll_to_end(&harness, cx);
    settle_live(
        &harness,
        cx,
        latest_has(fixture_ids("sessions_mine_p2.http")),
    );
}

#[gpui_kit::test]
fn a_running_turn_shows_the_spinner_until_it_ends(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_turn_after.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let turns = support::ws_frames("ws_single_turns.jsonl");
    let status = format!("session-status-{TURN_PROBE}");
    assert!(!visible(&harness, &status, cx));
    push(&harness, &turns[1], cx, |harness, cx| {
        visible(harness, &format!("session-status-{TURN_PROBE}"), cx)
    });
    assert_eq!(
        label(&harness, &status, cx).as_deref(),
        Some("Session running")
    );
    push(&harness, &turns[2], cx, |harness, cx| {
        !visible(harness, &format!("session-status-{TURN_PROBE}"), cx)
    });
}

#[gpui_kit::test]
fn a_session_working_in_the_background_shows_the_terminal_glyph(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_turn_after.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let frame = turn_probe_changed(|row| row["background_work_running"] = true.into());
    push(&harness, &frame, cx, |harness, cx| {
        visible(harness, &format!("session-status-{TURN_PROBE}"), cx)
    });
    assert_eq!(
        label(&harness, &format!("session-status-{TURN_PROBE}"), cx).as_deref(),
        Some("Working in the background")
    );
}

#[test]
fn the_socket_sends_the_bearer_and_a_refused_bearer_is_unauthorized() {
    let server = FixtureServer::start(&[]);
    let client = Client::new(ServerUrl::parse(server.origin()).expect("server URL"));
    let socket = client.with_bearer("access-1").session_updates();
    assert!(socket.is_ok());
    let handshakes = server.updates().handshakes();
    assert_eq!(
        handshakes[0].header("authorization"),
        Some("Bearer access-1")
    );
    assert_eq!(handshakes[0].header("origin"), None);
    server.updates().refuse(403);
    assert_eq!(
        client.with_bearer("access-1").session_updates().err(),
        Some(RequestError::Unauthorized)
    );
    assert_eq!(
        client.session_updates().err(),
        Some(RequestError::Status("403 Forbidden".into()))
    );
}

/// Waits on the socket's own thread, with no UI, for `done`.
fn wait_for(mut done: impl FnMut() -> bool) {
    for _ in 0..400 {
        if done() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("timed out");
}

#[test]
fn restarting_for_another_server_drops_everything_the_old_socket_sends() {
    let old = FixtureServer::start(&[]);
    let new = FixtureServer::start(&[]);
    let source = |server: &FixtureServer| {
        SessionSource::local(ServerUrl::parse(server.origin()).expect("server URL"))
    };
    let mut live = LiveUpdates::start(source(&old));
    live.watch([LIVE_A.to_owned()]);
    wait_for(|| old.updates().watches().len() == 1);
    let first = live.origin().clone();
    old.updates().send(&lifecycle()[1]);
    wait_for(|| live.waiting() == 2);
    live.restart(source(&new));
    wait_for(|| new.updates().open() == 1);
    let second = live.origin().clone();
    assert_ne!(first.generation, second.generation);
    assert_eq!(second.server.as_str(), format!("{}/", new.origin()));
    assert!(!live.is_current(&first));
    assert!(new.updates().watches().is_empty());
    new.updates().send(&lifecycle()[7]);
    let mut seen = Vec::new();
    wait_for(|| {
        seen.extend(std::iter::from_fn(|| live.try_next()));
        seen.iter()
            .any(|tagged| matches!(tagged.event, LiveEvent::Frame(UpdateFrame::Heartbeat)))
    });
    assert!(matches!(seen[0].event, LiveEvent::Connected));
    assert!(seen.iter().all(|tagged| tagged.origin == second));
    assert!(
        !seen
            .iter()
            .any(|tagged| matches!(tagged.event, LiveEvent::Frame(UpdateFrame::Changed(_))))
    );
    wait_for(|| old.updates().open() == 0);
}

/// Turn probe's last captured change (`ws_single_turns.jsonl`), with `edit`
/// applied to its row.
fn turn_probe_changed(edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut frame: serde_json::Value =
        serde_json::from_str(&support::ws_frames("ws_single_turns.jsonl")[3]).expect("frame");
    edit(&mut frame["items"][0]);
    frame.to_string()
}

#[gpui_kit::test]
fn a_failed_session_shows_that_its_latest_message_is_an_error(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_turn_after.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let failed = turn_probe_changed(|row| row["status"] = "failed".into());
    let status = format!("session-status-{TURN_PROBE}");
    push(&harness, &failed, cx, |harness, cx| {
        visible(harness, &format!("session-status-{TURN_PROBE}"), cx)
    });
    assert_eq!(
        label(&harness, &status, cx).as_deref(),
        Some("Latest message is an error")
    );
}

#[gpui_kit::test]
fn a_status_takes_the_place_of_the_muted_icon(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_turn_after.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let muted = format!("session-muted-{TURN_PROBE}");
    let status = format!("session-status-{TURN_PROBE}");
    push(
        &harness,
        &turn_probe_changed(|row| row["labels"]["omnigent.muted"] = "1".into()),
        cx,
        |harness, cx| visible(harness, &format!("session-muted-{TURN_PROBE}"), cx),
    );
    push(
        &harness,
        &turn_probe_changed(|row| {
            row["labels"]["omnigent.muted"] = "1".into();
            row["status"] = "running".into();
        }),
        cx,
        |harness, cx| visible(harness, &format!("session-status-{TURN_PROBE}"), cx),
    );
    assert!(!visible(&harness, &muted, cx));
    assert_eq!(
        label(&harness, &status, cx).as_deref(),
        Some("Session running")
    );
}

#[gpui_kit::test]
fn a_session_the_list_reads_as_running_shows_the_spinner_before_any_update(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user("ws_single_turn_running.http"), "local", cx);
    assert_eq!(
        label(&harness, &format!("session-status-{TURN_PROBE}"), cx).as_deref(),
        Some("Session running")
    );
}

#[gpui_kit::test]
fn a_running_session_s_spinner_turns_without_drawing_the_window_again(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_turn_running.http"), "local", cx);
    assert_eq!(
        label(&harness, &format!("session-status-{TURN_PROBE}"), cx).as_deref(),
        Some("Session running")
    );
    let frames = cx
        .update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx)
        })
        .expect("window");
    assert_eq!(frames, 0);
}

// ---- Reconnect a silent socket and fall back to polling (ticket #61) ----

/// The fake clock's time now.
fn now(cx: &TestAppContext) -> std::time::Instant {
    cx.executor().now()
}

/// Moves the fake clock to `time`, if it is still ahead, and runs what
/// that makes ready.
fn advance_to(time: std::time::Instant, cx: &mut TestAppContext) {
    let now = now(cx);
    if time > now {
        cx.executor().advance_clock(time - now);
    }
    cx.run_until_parked();
}

/// Waits until a socket is open, has the list's watch and the list took
/// its opening, and returns the fake time then.
fn connected(harness: &Harness, cx: &mut TestAppContext) -> std::time::Instant {
    settle_live(harness, cx, |harness, _| {
        let updates = harness.server.updates();
        updates.open() == 1
            && updates
                .watches()
                .last()
                .is_some_and(|(connection, _)| *connection == updates.handshakes().len() - 1)
    });
    now(cx)
}

/// Lets the socket's thread finish any opening the list asked of it,
/// with the fake clock still.
fn let_the_socket_act(harness: &Harness, cx: &mut TestAppContext) {
    settle_worker(harness, cx);
}

const SECOND: std::time::Duration = std::time::Duration::from_secs(1);

/// Sends `frame` and lets the list take it, returning the fake time then,
/// within 1 ms of the poll that took it: the moment the watchdog starts
/// again.
fn frame_taken(harness: &Harness, frame: &str, cx: &mut TestAppContext) -> std::time::Instant {
    harness.server.updates().send(frame);
    await_event(harness, cx);
    take_waiting(harness, cx)
}

#[gpui_kit::test]
fn a_socket_silent_for_70_seconds_is_opened_again_and_watched_and_not_a_moment_sooner(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    connected(&harness, cx);
    let last = frame_taken(&harness, &lifecycle()[7], cx);
    advance_to(last + 70 * SECOND - std::time::Duration::from_millis(1), cx);
    let_the_socket_act(&harness, cx);
    assert_eq!(harness.server.updates().handshakes().len(), 1);

    advance_to(last + 70 * SECOND, cx);
    let (connection, ids) = nth_watch(&harness, 2, cx);
    assert_eq!(connection, 1, "the watch goes on a new connection");
    assert_eq!(
        sorted_owned(ids),
        sorted(&[LIVE_A, LIVE_B, LIVE_C, TURN_PROBE])
    );
}

#[gpui_kit::test]
fn a_heartbeat_keeps_the_socket_open_past_70_seconds_from_its_opening(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    let opened = connected(&harness, cx);
    advance_to(opened + 40 * SECOND, cx);
    let heartbeat = frame_taken(&harness, &lifecycle()[7], cx);
    advance_to(opened + 75 * SECOND, cx);
    let_the_socket_act(&harness, cx);
    assert_eq!(harness.server.updates().handshakes().len(), 1);
    assert_eq!(harness.server.updates().open(), 1);

    advance_to(heartbeat + 70 * SECOND, cx);
    nth_watch(&harness, 2, cx);
    assert_eq!(harness.server.updates().handshakes().len(), 2);
}

/// Opens the app on a single-user server whose session-updates socket
/// refuses every handshake (HTTP 403) until the test admits it again.
fn enter_refused(mine: &'static str, cx: &mut TestAppContext) -> Harness {
    let server = start(&single_user(mine));
    server.updates().refuse(403);
    enter_with(TempDir::new().expect("temp dir"), server, "local", true, cx)
}

/// Moves the fake clock in 5 ms steps, letting the socket's thread finish
/// each opening in real time with the clock still, until the stub has seen
/// `count` handshakes, and returns the fake time of the step that asked for
/// the last: within 5 ms of the list's reconnect timer. Anything the stub
/// sends must have been taken first (`await_event`).
fn handshake(harness: &Harness, count: usize, cx: &mut TestAppContext) -> std::time::Instant {
    for _ in 0..20_000 {
        settle_worker(harness, cx);
        if harness.server.updates().handshakes().len() >= count {
            return now(cx);
        }
        let step = if waiting(harness, cx) > 0 { 1 } else { 5 };
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(step));
        cx.run_until_parked();
    }
    panic!("no handshake {count}");
}

#[gpui_kit::test]
fn a_refused_socket_is_tried_again_after_250_ms_doubling_up_to_5_seconds(cx: &mut TestAppContext) {
    let harness = enter_refused("ws_single_mine_before.http", cx);
    let mut previous = handshake(&harness, 1, cx);
    // The official ramp, each delay jittered to 50-100 % of it
    // (`reconnectBackoff.ts:5-30`); one poll and the socket's thread add
    // a little on top.
    let slack = 3 * omnigent_native::sessions::LIVE_POLL;
    for (attempt, base_ms) in [250, 500, 1000, 2000, 4000, 5000, 5000]
        .into_iter()
        .enumerate()
    {
        let base = std::time::Duration::from_millis(base_ms);
        let at = handshake(&harness, attempt + 2, cx);
        let gap = at - previous;
        assert!(
            gap >= base / 2 && gap <= base + slack,
            "attempt {}: {gap:?} for {base:?}",
            attempt + 2
        );
        previous = at;
    }
}

/// What `ws_single_mine_after.http` lists: Live A deleted and Live D
/// created since `ws_single_mine_before.http`.
const AFTER: &[&str] = &["Live D", "Live B", "Live C", "Turn probe"];
const BEFORE: &[&str] = &["Live A", "Live B", "Live C", "Turn probe"];

#[gpui_kit::test]
fn while_the_socket_is_refused_the_list_is_read_again_every_45_seconds(cx: &mut TestAppContext) {
    let start = now(cx);
    let harness = enter_refused("ws_single_mine_before.http", cx);
    assert_eq!(rows(&harness, "section-sessions", cx), BEFORE);
    harness
        .server
        .set_route(MINE, &["ws_single_mine_after.http"]);
    advance_to(
        start + 45 * SECOND - std::time::Duration::from_millis(1),
        cx,
    );
    assert_eq!(harness.server.requests_to(MINE).len(), 1);

    advance_to(start + 45 * SECOND, cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 2);
    assert_eq!(rows(&harness, "section-sessions", cx), AFTER);
    advance_to(start + 90 * SECOND, cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 3);
    assert!(
        harness.server.updates().handshakes().len() > 3,
        "the socket is tried meanwhile"
    );
}

#[gpui_kit::test]
fn when_the_socket_opens_again_the_list_is_read_once_and_watches_what_it_read(
    cx: &mut TestAppContext,
) {
    let harness = enter_refused("ws_single_mine_before.http", cx);
    handshake(&harness, 2, cx);
    harness
        .server
        .set_route(MINE, &["ws_single_mine_after.http"]);
    harness.server.updates().admit();
    handshake(&harness, 3, cx);
    settle_live(&harness, cx, lists(AFTER));
    assert_eq!(harness.server.requests_to(MINE).len(), 2);
    settle_live(&harness, cx, |harness, _| {
        harness
            .server
            .updates()
            .watches()
            .last()
            .is_some_and(|(_, ids)| {
                sorted_owned(ids.clone()) == sorted(&[LIVE_B, LIVE_C, LIVE_D, TURN_PROBE])
            })
    });
    assert_eq!(harness.server.requests_to(MINE).len(), 2, "only once");
}

#[gpui_kit::test]
fn a_refresh_that_fails_keeps_the_rows_says_so_and_retry_reads_again(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    let opened = connected(&harness, cx);
    harness
        .server
        .set_route(MINE, &["synthetic_502_bad_gateway.http"]);
    advance_to(opened + 60 * SECOND, cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 2);
    assert_eq!(rows(&harness, "section-sessions", cx), BEFORE);
    assert_eq!(
        label(&harness, "sessions-more-error", cx).as_deref(),
        Some("Some sessions could not be loaded.")
    );
    assert_retry_follows(&harness, "sessions-more-error", "sessions-more-retry", cx);

    harness
        .server
        .set_route(MINE, &["ws_single_mine_after.http"]);
    click(&harness, "sessions-more-retry", cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 3);
    assert!(!listed(&harness, "sessions-more-error", cx));
    assert_eq!(rows(&harness, "section-sessions", cx), AFTER);
}

#[gpui_kit::test]
fn the_failed_refresh_line_goes_when_a_later_refresh_succeeds(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    let opened = connected(&harness, cx);
    harness.server.set_route(
        MINE,
        &[
            "synthetic_502_bad_gateway.http",
            "ws_single_mine_after.http",
        ],
    );
    advance_to(opened + 60 * SECOND, cx);
    assert!(listed(&harness, "sessions-more-error", cx));
    frame_taken(&harness, &lifecycle()[7], cx);
    advance_to(opened + 120 * SECOND, cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 3);
    assert!(!listed(&harness, "sessions-more-error", cx));
    assert_eq!(rows(&harness, "section-sessions", cx), AFTER);
}

#[gpui_kit::test]
fn a_refresh_while_connected_finds_a_session_the_socket_never_sent_and_drops_a_deleted_one(
    cx: &mut TestAppContext,
) {
    let start = now(cx);
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    let opened = connected(&harness, cx);
    harness
        .server
        .set_route(MINE, &["ws_single_mine_after.http"]);
    frame_taken(&harness, &lifecycle()[7], cx);
    advance_to(
        start + 60 * SECOND - std::time::Duration::from_millis(1),
        cx,
    );
    assert_eq!(rows(&harness, "section-sessions", cx), BEFORE);

    advance_to(opened + 60 * SECOND, cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 2);
    assert_eq!(rows(&harness, "section-sessions", cx), AFTER);
    assert_eq!(harness.server.updates().handshakes().len(), 1);
    let (connection, ids) = nth_watch(&harness, 2, cx);
    assert_eq!(connection, 0);
    assert_eq!(
        sorted_owned(ids),
        sorted(&[LIVE_B, LIVE_C, LIVE_D, TURN_PROBE])
    );
}

#[gpui_kit::test]
fn a_run_the_socket_never_reported_ending_ends_on_its_latest_state(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_turn_running.http"), "local", cx);
    let status = format!("session-status-{TURN_PROBE}");
    assert!(visible(&harness, &status, cx));
    let opened = connected(&harness, cx);
    harness
        .server
        .set_route(MINE, &["ws_single_turn_after.http"]);
    advance_to(opened + 60 * SECOND, cx);
    assert!(!visible(&harness, &status, cx));
    assert_eq!(rows(&harness, "section-sessions", cx), ["Turn probe"]);
}

#[gpui_kit::test]
fn after_a_dropped_socket_the_list_converges_on_the_server_and_watches_it(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    connected(&harness, cx);
    harness.server.updates().refuse(403);
    harness.server.updates().close(1012);
    await_event(&harness, cx);
    let dropped = handshake(&harness, 2, cx);
    harness
        .server
        .set_route(MINE, &["ws_single_mine_after.http"]);
    assert_eq!(rows(&harness, "section-sessions", cx), BEFORE);
    advance_to(dropped + 45 * SECOND, cx);
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        AFTER,
        "read again while the socket is down"
    );
    let polled = harness.server.requests_to(MINE).len();

    let tried = harness.server.updates().handshakes().len();
    harness.server.updates().admit();
    handshake(&harness, tried + 1, cx);
    settle_live(&harness, cx, |harness, _| {
        harness.server.updates().open() == 1 && harness.server.requests_to(MINE).len() == polled + 1
    });
    let (connection, ids) = nth_watch(&harness, 2, cx);
    assert!(connection >= 2);
    assert_eq!(
        sorted_owned(ids),
        sorted(&[LIVE_B, LIVE_C, LIVE_D, TURN_PROBE])
    );
    assert_eq!(rows(&harness, "section-sessions", cx), AFTER);
}

#[gpui_kit::test]
fn a_socket_that_stayed_open_5_seconds_is_tried_again_from_the_first_wait(cx: &mut TestAppContext) {
    let harness = enter_refused("ws_single_mine_before.http", cx);
    handshake(&harness, 6, cx);
    harness.server.updates().admit();
    handshake(&harness, 7, cx);
    let opened = connected(&harness, cx);
    advance_to(opened + omnigent_native::sessions::HEALTHY_CONNECTION, cx);
    let count = harness.server.updates().handshakes().len();
    let closed = now(cx);
    harness.server.updates().close(1012);
    await_event(&harness, cx);
    let reopened = handshake(&harness, count + 1, cx);
    assert!(
        reopened - closed
            <= omnigent_native::sessions::RECONNECT_BASE + 3 * omnigent_native::sessions::LIVE_POLL,
        "{:?}",
        reopened - closed
    );
}

#[gpui_kit::test]
fn a_refresh_reads_as_many_rows_as_were_read_and_paging_goes_on_after_it(cx: &mut TestAppContext) {
    let mut routes = hundreds();
    let sixty = MINE.replace("limit=30", "limit=60");
    routes.push((sixty.clone(), "synthetic_sessions_mine_60.http"));
    let harness = enter(&routes, "local", cx);
    scroll_to_end(&harness, cx);
    assert_eq!(rows(&harness, "section-sessions", cx).len(), 60);
    let opened = connected(&harness, cx);
    frame_taken(&harness, r#"{"type":"heartbeat"}"#, cx);
    advance_to(opened + 60 * SECOND, cx);
    assert_eq!(harness.server.requests_to(&sixty).len(), 1);
    assert_eq!(rows(&harness, "section-sessions", cx).len(), 60);
    scroll_to_end(&harness, cx);
    assert_eq!(page_requests(&harness)[2], 1, "the next page is page 3");
    assert_eq!(rows(&harness, "section-sessions", cx).len(), 90);
}

#[gpui_kit::test]
fn a_refresh_reads_the_open_folders_and_pins_again_and_keeps_them(cx: &mut TestAppContext) {
    let mut routes = alice();
    let sixty = MINE.replace("limit=30", "limit=60");
    routes.push((sixty.clone(), "synthetic_sessions_mine_alice_60.http"));
    let harness = enter(&routes, "alice", cx);
    click(&harness, "project-infra", cx);
    let projects = rows(&harness, "section-projects", cx);
    let pinned = rows(&harness, "section-pinned", cx);
    let sessions = rows(&harness, "section-sessions", cx);
    let opened = connected(&harness, cx);
    advance_to(opened + 60 * SECOND, cx);
    assert_eq!(
        harness.server.requests_to(&sixty).len(),
        1,
        "the two pages read, read again in one request"
    );
    for target in [MINE_PINNED, SHARED_PINNED, PROJECTS, &folder("infra")] {
        assert_eq!(harness.server.requests_to(target).len(), 2, "{target}");
    }
    assert_eq!(rows(&harness, "section-projects", cx), projects);
    assert_eq!(rows(&harness, "section-pinned", cx), pinned);
    assert_eq!(rows(&harness, "section-sessions", cx), sessions);
    assert!(!listed(&harness, "sessions-more-error", cx));
}

#[gpui_kit::test]
fn a_refresh_reads_the_list_of_the_display_chosen(cx: &mut TestAppContext) {
    let harness = enter(&alice_every_display(), "alice", cx);
    let opened = connected(&harness, cx);
    choose_display(&harness, "archived", cx);
    let archived = rows(&harness, "section-sessions", cx);
    advance_to(opened + 60 * SECOND, cx);
    assert_eq!(harness.server.requests_to(ARCHIVED).len(), 2);
    assert_eq!(harness.server.requests_to(MINE).len(), 1);
    assert_eq!(rows(&harness, "section-sessions", cx), archived);
}

#[gpui_kit::test]
fn after_the_list_reloads_it_watches_again_for_what_changed_meanwhile(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    let (_, first) = nth_watch(&harness, 1, cx);
    choose_display(&harness, "mine", cx);
    let (connection, again) = nth_watch(&harness, 2, cx);
    assert_eq!(connection, 0);
    assert_eq!(sorted_owned(again), sorted_owned(first));
    push(
        &harness,
        &lifecycle()[1],
        cx,
        lists(&["Live A renamed", "Live B", "Live C", "Turn probe"]),
    );
}

#[gpui_kit::test]
fn a_failed_refresh_of_an_empty_list_says_why(cx: &mut TestAppContext) {
    let harness = enter(&carol(), "carol", cx);
    let opened = connected(&harness, cx);
    harness
        .server
        .set_route(MINE, &["synthetic_502_bad_gateway.http"]);
    advance_to(opened + 60 * SECOND, cx);
    assert_eq!(
        label(&harness, "sessions-more-error", cx).as_deref(),
        Some("Failed to load: 502 Bad Gateway")
    );
}

// ---- Live updates with filters, paging, archive and delete (ticket #62) ----

/// `ws_single_archive_delete.jsonl`: 0 snapshot of B, C, D; 1 D archived;
/// 2 D removed; 3 C removed; 4 snapshot of B (and nothing else).
fn archive_delete() -> Vec<String> {
    support::ws_frames("ws_single_archive_delete.jsonl")
}

/// Live D, B, C and Turn probe, as listed before D was archived.
fn single_user_with_d() -> Vec<(String, &'static str)> {
    let mut routes = single_user("ws_single_mine_after.http");
    routes.push((ARCHIVED.to_owned(), "ws_single_archived_with_d.http"));
    routes
}

/// The row with `id` of a captured `.http` list page.
fn fixture_row(name: &str, id: &str) -> serde_json::Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0")
        .join(name);
    let text = std::fs::read_to_string(path).expect("fixture");
    let page: serde_json::Value =
        serde_json::from_str(text.lines().last().expect("a body")).expect("JSON");
    page["data"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{name} lists {id}"))
        .clone()
}

/// A `changed` frame of the row `id` of the list page `name`, with `edit`
/// applied to it.
fn changed_in(name: &str, id: &str, edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut row = fixture_row(name, id);
    edit(&mut row);
    serde_json::json!({"type": "changed", "items": [row]}).to_string()
}

/// A captured frame with `edit` applied to its first row.
fn edited(frame: &str, edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut frame: serde_json::Value = serde_json::from_str(frame).expect("frame");
    edit(&mut frame["items"][0]);
    frame.to_string()
}

fn removed(ids: &[&str]) -> String {
    serde_json::json!({"type": "removed", "ids": ids}).to_string()
}

/// The session the list has selected, through its public API.
fn selection(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .sessions()
            .and_then(|sessions| sessions.read(cx).selected().map(str::to_owned))
    })
}

/// The labels of the rows drawn as selected.
fn selected_rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("session-list")
            .find_all_by_role(Role::ListItem)
            .into_iter()
            .filter(|found| found.selected() == Some(true))
            .filter_map(|found| found.label().map(str::to_owned))
            .collect()
    })
    .unwrap()
}

fn row_id(id: &str) -> String {
    format!("session-row-{id}")
}

fn watched_last(harness: &Harness) -> Vec<String> {
    harness
        .server
        .updates()
        .watches()
        .last()
        .map(|(_, ids)| ids.clone())
        .unwrap_or_default()
}

const OMNIGENT_NATIVE: &str = "sessions_project_omnigent_native_p1.http";
const RELEASE_CHECKLIST: &str = "ef3734b2ddef44faa99911cb68635137";
const NATIVE_TASK_01: &str = "07c7d82aff754e799a90ead81dc74580";
const NATIVE_TASK_05: &str = "f8311216e1214925ac1edd4a1068d330";
const LEDGER_TASK_01: &str = "97fdb0f5baa7454ab9fa3fc6a04b857b";

#[gpui_kit::test]
fn clicking_a_row_selects_it_alone_and_new_session_stays_not_current(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    assert_eq!(selection(&harness, cx), None);
    assert!(selected_rows(&harness, cx).is_empty());
    click(&harness, &row_id(LIVE_B), cx);
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_B));
    assert_eq!(selected_rows(&harness, cx), ["Live B"]);
    click(&harness, &row_id(LIVE_C), cx);
    assert_eq!(selected_rows(&harness, cx), ["Live C"]);
    for id in ["nav-new-session", "nav-inbox"] {
        assert_ne!(snapshot(&harness, id, cx).selected(), Some(true), "{id}");
    }
}

#[gpui_kit::test]
fn selecting_a_row_from_about_shows_the_session_list_page(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    cx.update_window(harness.window, |_, window, cx| {
        harness.shell.update(cx, |shell, cx| {
            shell.show(omnigent_native::app::Page::About, window, cx)
        })
    })
    .unwrap();
    click(&harness, &row_id(LIVE_A), cx);
    cx.update(|cx| {
        assert_eq!(
            harness.shell.read(cx).page(),
            omnigent_native::app::Page::Sessions
        )
    });
}

#[gpui_kit::test]
fn tab_reaches_the_rows_and_enter_selects_the_focused_one(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    let rows_in_order = rows(&harness, "section-sessions", cx);
    let mut focused = None;
    for _ in 0..20 {
        cx.update_window(harness.window, |_, window, cx| window.press("tab", cx))
            .unwrap();
        cx.run_until_parked();
        if snapshot(&harness, &row_id(LIVE_C), cx).focused() == Some(true) {
            focused = Some(LIVE_C);
            break;
        }
    }
    assert_eq!(
        focused,
        Some(LIVE_C),
        "rows are Tab stops: {rows_in_order:?}"
    );
    cx.update_window(harness.window, |_, window, cx| window.press("enter", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_C));
    cx.update_window(harness.window, |_, window, cx| window.press("tab", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        snapshot(&harness, &format!("session-actions-{LIVE_C}"), cx).focused(),
        Some(true),
        "the row's actions button comes next, as in the official sidebar"
    );
    cx.update_window(harness.window, |_, window, cx| window.press("tab", cx))
        .unwrap();
    cx.update_window(harness.window, |_, window, cx| window.press("space", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(selection(&harness, cx).as_deref(), Some(TURN_PROBE));
}

#[gpui_kit::test]
fn a_session_archived_elsewhere_leaves_sessions_and_shows_on_archived(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    nth_watch(&harness, 1, cx);
    push(
        &harness,
        &archive_delete()[1],
        cx,
        lists(&["Live B", "Live C", "Turn probe"]),
    );
    settle_live(&harness, cx, |harness, _| {
        !watched_last(harness).contains(&LIVE_D.to_owned())
    });
    choose_display(&harness, "archived", cx);
    assert_eq!(rows(&harness, "section-sessions", cx), ["Live D"]);
}

#[gpui_kit::test]
fn a_session_deleted_elsewhere_disappears(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    nth_watch(&harness, 1, cx);
    push(
        &harness,
        &archive_delete()[3],
        cx,
        lists(&["Live D", "Live B", "Turn probe"]),
    );
}

#[gpui_kit::test]
fn an_archived_session_the_list_does_not_hold_is_not_added(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    nth_watch(&harness, 1, cx);
    let before = rows(&harness, "section-sessions", cx);
    push_idle(&harness, &archive_delete()[1], cx);
    assert_eq!(rows(&harness, "section-sessions", cx), before);
}

#[gpui_kit::test]
fn the_selected_session_archived_elsewhere_clears_the_selection_and_keeps_the_list(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user_with_d(), "local", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, &row_id(LIVE_D), cx);
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_D));
    push(&harness, &archive_delete()[1], cx, |harness, cx| {
        selection(harness, cx).is_none()
    });
    assert!(selected_rows(&harness, cx).is_empty());
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        ["Live B", "Live C", "Turn probe"]
    );
    cx.update(|cx| {
        assert_eq!(
            harness.shell.read(cx).page(),
            omnigent_native::app::Page::Sessions
        )
    });
}

#[gpui_kit::test]
fn the_selected_session_deleted_elsewhere_clears_the_selection(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, &row_id(LIVE_C), cx);
    push(&harness, &archive_delete()[3], cx, |harness, cx| {
        selection(harness, cx).is_none()
    });
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        ["Live D", "Live B", "Turn probe"]
    );
}

#[gpui_kit::test]
fn a_change_to_another_session_keeps_the_selection(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, &row_id(LIVE_B), cx);
    push(&harness, &archive_delete()[1], cx, |harness, cx| {
        !rows(harness, "section-sessions", cx).contains(&"Live D".to_owned())
    });
    push(&harness, &archive_delete()[3], cx, |harness, cx| {
        !rows(harness, "section-sessions", cx).contains(&"Live C".to_owned())
    });
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_B));
    assert_eq!(selected_rows(&harness, cx), ["Live B"]);
}

#[gpui_kit::test]
fn a_selection_filtered_out_by_display_is_kept_and_watched(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, &row_id(LIVE_B), cx);
    choose_display(&harness, "archived", cx);
    assert!(!listed(&harness, &row_id(LIVE_B), cx));
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_B));
    settle_live(&harness, cx, |harness, _| {
        watched_last(harness) == [LIVE_B.to_owned()]
    });
    let renamed = edited(&archive_delete()[0], |row| {
        row["title"] = "Live B renamed".into()
    });
    push_idle(&harness, &renamed, cx);
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_B));
    choose_display(&harness, "mine", cx);
    assert_eq!(selected_rows(&harness, cx), ["Live B"]);
}

#[gpui_kit::test]
fn a_selection_filtered_out_and_then_archived_elsewhere_clears(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, &row_id(LIVE_D), cx);
    choose_display(&harness, "archived", cx);
    push(&harness, &removed(&[LIVE_D]), cx, |harness, cx| {
        selection(harness, cx).is_none()
    });
    assert!(rows(&harness, "section-sessions", cx).is_empty());
}

#[gpui_kit::test]
fn on_archived_a_session_taken_out_of_the_archive_leaves_and_stays_selected(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user_with_d(), "local", cx);
    choose_display(&harness, "archived", cx);
    click(&harness, &row_id(LIVE_D), cx);
    settle_live(&harness, cx, |harness, _| {
        watched_last(harness).contains(&LIVE_D.to_owned())
    });
    let unarchived = edited(&archive_delete()[1], |row| {
        row["archived"] = false.into();
        row["labels"]
            .as_object_mut()
            .expect("labels")
            .remove("omnigent.archived_at");
    });
    push(&harness, &unarchived, cx, |harness, cx| {
        rows(harness, "section-sessions", cx).is_empty()
    });
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_D));
    choose_display(&harness, "mine", cx);
    assert_eq!(selected_rows(&harness, cx), ["Live D"]);
}

#[gpui_kit::test]
fn an_archived_or_deleted_pin_leaves_pinned(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    nth_watch(&harness, 1, cx);
    assert!(rows(&harness, "section-pinned", cx).contains(&"Release checklist v0.3".to_owned()));
    let archived = changed_in("sessions_mine_pinned.http", RELEASE_CHECKLIST, |row| {
        row["archived"] = true.into()
    });
    push(&harness, &archived, cx, |harness, cx| {
        !rows(harness, "section-pinned", cx).contains(&"Release checklist v0.3".to_owned())
    });
    push(
        &harness,
        &removed(&["f568b66f4c6949318627eeafe867906b"]),
        cx,
        |harness, cx| rows(harness, "section-pinned", cx) == ["Bob: reconnect test plan"],
    );
}

#[gpui_kit::test]
fn an_archived_session_leaves_its_folder_and_show_more_still_counts_right(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, "project-omnigent-native", cx);
    let before = rows(&harness, "section-projects", cx);
    assert_eq!(before.len(), 5);
    assert!(before.contains(&"Native task 01".to_owned()));
    let archived = changed_in(OMNIGENT_NATIVE, NATIVE_TASK_01, |row| {
        row["archived"] = true.into()
    });
    push(&harness, &archived, cx, |harness, cx| {
        !rows(harness, "section-projects", cx).contains(&"Native task 01".to_owned())
    });
    let after = rows(&harness, "section-projects", cx);
    assert_eq!(after.len(), 5, "the next row moves up: {after:?}");
    assert_eq!(
        label(&harness, "project-show-more-omnigent-native", cx).as_deref(),
        Some("Show more")
    );
    reveal(&harness, "project-show-more-omnigent-native", cx);
    click(&harness, "project-show-more-omnigent-native", cx);
    let more = rows(&harness, "section-projects", cx);
    assert_eq!(more.len(), 10);
    let mut unique = more.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), more.len(), "{more:?}");
}

#[gpui_kit::test]
fn a_session_moved_to_another_project_moves_between_folders_and_sessions(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, "project-infra", cx);
    click(&harness, "project-ledger-api", cx);
    let in_folders =
        |harness: &Harness, cx: &mut TestAppContext| rows(harness, "section-projects", cx);
    assert!(in_folders(&harness, cx).contains(&"Ledger task 01".to_owned()));
    let to_infra = changed_in(
        "sessions_project_ledger_api_p1.http",
        LEDGER_TASK_01,
        |row| {
            row["project_id"] = serde_json::Value::Null;
            row["labels"]["omni_project"] = "infra".into();
        },
    );
    push(&harness, &to_infra, cx, |harness, cx| {
        rows(harness, "section-projects", cx)
            == [
                "Bump runner image to Debian 13",
                "Ledger task 01",
                "Rotate staging TLS certificates",
                "Ledger task 02",
                "Ledger task 03",
                "Ledger task 04",
                "Ledger task 05",
                "Ledger task 06",
            ]
    });
    assert!(!rows(&harness, "section-sessions", cx).contains(&"Ledger task 01".to_owned()));
    let unfiled = changed_in(
        "sessions_project_ledger_api_p1.http",
        LEDGER_TASK_01,
        |row| {
            row["project_id"] = serde_json::Value::Null;
        },
    );
    push(&harness, &unfiled, cx, |harness, cx| {
        rows(harness, "section-sessions", cx).contains(&"Ledger task 01".to_owned())
    });
    assert!(!in_folders(&harness, cx).contains(&"Ledger task 01".to_owned()));
}

#[gpui_kit::test]
fn a_selection_in_a_closed_folder_or_past_show_more_is_kept(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    nth_watch(&harness, 1, cx);
    click(&harness, "project-omnigent-native", cx);
    click(&harness, &row_id(NATIVE_TASK_05), cx);
    assert_eq!(selected_rows(&harness, cx), ["Native task 05"]);
    click(&harness, "project-omnigent-native", cx);
    assert!(!listed(&harness, &row_id(NATIVE_TASK_05), cx));
    assert_eq!(selection(&harness, cx).as_deref(), Some(NATIVE_TASK_05));
    click(&harness, "project-omnigent-native", cx);
    assert_eq!(selected_rows(&harness, cx), ["Native task 05"]);

    let created = changed_in(OMNIGENT_NATIVE, NATIVE_TASK_01, |row| {
        row["id"] = "0aa0000000000000000000000000000a".into();
        row["title"] = "Created elsewhere".into();
        row["updated_at"] = 1797020000.into();
    });
    push(&harness, &created, cx, |harness, cx| {
        rows(harness, "section-projects", cx)
            .first()
            .map(String::as_str)
            == Some("Created elsewhere")
    });
    assert!(
        !listed(&harness, &row_id(NATIVE_TASK_05), cx),
        "pushed past Show more"
    );
    assert_eq!(selection(&harness, cx).as_deref(), Some(NATIVE_TASK_05));
    reveal(&harness, "project-show-more-omnigent-native", cx);
    click(&harness, "project-show-more-omnigent-native", cx);
    assert_eq!(selected_rows(&harness, cx), ["Native task 05"]);
}

#[gpui_kit::test]
fn updates_add_no_row_past_the_pages_read_and_load_more_lists_each_row_once(
    cx: &mut TestAppContext,
) {
    let harness = enter(&hundreds(), "local", cx);
    nth_watch(&harness, 1, cx);
    let second = fixture_ids("synthetic_sessions_mine_p2.http");
    let moved_id = second[0].clone();
    let moved_up = changed_in("synthetic_sessions_mine_p2.http", &moved_id, |row| {
        row["updated_at"] = 1797020000.into();
    });
    let older = changed_in(
        "synthetic_sessions_mine_p2.http",
        second.last().unwrap(),
        |row| row["title"] = "Renamed on a later page".into(),
    );
    let moved_title = fixture_row("synthetic_sessions_mine_p2.http", &moved_id)["title"]
        .as_str()
        .unwrap()
        .to_owned();
    push(&harness, &moved_up, cx, move |harness, cx| {
        listed(harness, &row_id(&moved_id), cx)
    });
    let next = synthetic_page(2);
    assert!(harness.server.requests_to(&next).is_empty());
    push_idle(&harness, &older, cx);
    assert!(
        harness.server.requests_to(&next).is_empty(),
        "updates read no page"
    );
    assert!(
        !listed(&harness, &row_id(second.last().unwrap()), cx),
        "a session older than the rows read waits for its page"
    );
    scroll_to_end(&harness, cx);
    let all = [
        rows(&harness, "section-sessions", cx),
        rows(&harness, "section-projects", cx),
        rows(&harness, "section-pinned", cx),
    ]
    .concat();
    let count = |title: &str| all.iter().filter(|row| *row == title).count();
    assert_eq!(count(&moved_title), 1, "{moved_title}");
    assert_eq!(count("Renamed on a later page"), 0, "the page read wins");
    let mut unique = all.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), all.len());
}

#[gpui_kit::test]
fn a_selection_not_yet_paged_in_is_kept(cx: &mut TestAppContext) {
    let harness = enter(&alice_every_display(), "alice", cx);
    nth_watch(&harness, 1, cx);
    let far = fixture_ids("sessions_mine_p2.http")
        .into_iter()
        .find(|id| {
            let row = fixture_row("sessions_mine_p2.http", id);
            row["project_id"].is_null() && row["labels"].get("omni_project").is_none()
        })
        .expect("an unfiled session on the second page");
    scroll_to_end(&harness, cx);
    reveal(&harness, &row_id(&far), cx);
    click(&harness, &row_id(&far), cx);
    assert_eq!(selection(&harness, cx).as_deref(), Some(far.as_str()));

    scroll_by(&harness, -100_000., cx);
    open_display_menu(&harness, cx);
    press(&harness, "filter-display-all", cx);
    assert!(
        !listed(&harness, &row_id(&far), cx),
        "the list reads its pages again"
    );
    assert_eq!(selection(&harness, cx).as_deref(), Some(far.as_str()));
    cx.run_until_parked();
    scroll_to_end(&harness, cx);
    assert!(listed(&harness, &row_id(&far), cx));
    assert_eq!(snapshot(&harness, &row_id(&far), cx).selected(), Some(true));
}

#[gpui_kit::test]
fn a_display_chosen_from_the_keyboard_gives_focus_back_to_the_filter_button(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user_with_d(), "local", cx);
    click(&harness, &row_id(LIVE_B), cx);
    let keys = |harness: &Harness, cx: &mut TestAppContext, keys: &[&str]| {
        for key in keys {
            cx.update_window(harness.window, |_, window, cx| window.press(key, cx))
                .unwrap();
            cx.run_until_parked();
        }
    };
    keys(&harness, cx, &["shift-tab"]);
    for _ in 0..20 {
        if snapshot(&harness, "sessions-filter-button", cx).focused() == Some(true) {
            break;
        }
        keys(&harness, cx, &["shift-tab"]);
    }
    keys(
        &harness,
        cx,
        &["enter", "enter", "down", "down", "down", "enter"],
    );
    assert_eq!(rows(&harness, "section-sessions", cx), ["Live D"]);
    assert_eq!(
        snapshot(&harness, "sessions-filter-button", cx).focused(),
        Some(true)
    );
    keys(&harness, cx, &["enter", "enter", "down", "down", "enter"]);
    assert_eq!(selected_rows(&harness, cx), ["Live B"]);
    keys(&harness, cx, &["enter", "escape", "escape"]);
    assert!(!listed(&harness, "sessions-filter-menu", cx));
    assert_eq!(
        snapshot(&harness, "sessions-filter-button", cx).focused(),
        Some(true)
    );
}

// ---- Refreshes keep to the membership and selection rules (tickets #61 and #62) ----

#[gpui_kit::test]
fn a_refresh_read_before_an_archive_does_not_bring_the_session_back(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    let start = connected(&harness, cx);
    push(
        &harness,
        &archive_delete()[1],
        cx,
        lists(&["Live B", "Live C", "Turn probe"]),
    );
    let reads = harness.server.requests_to(MINE).len();
    advance_to(start + 60 * SECOND, cx);
    assert!(harness.server.requests_to(MINE).len() > reads, "refreshed");
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        ["Live B", "Live C", "Turn probe"]
    );
}

#[gpui_kit::test]
fn a_refresh_lists_no_archived_session_and_clears_its_selection(cx: &mut TestAppContext) {
    let harness = enter(&single_user_with_d(), "local", cx);
    let start = connected(&harness, cx);
    click(&harness, &row_id(LIVE_D), cx);
    harness
        .server
        .set_route(MINE, &["synthetic_single_mine_d_archived.http"]);
    advance_to(start + 60 * SECOND, cx);
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        ["Live B", "Live C", "Turn probe"]
    );
    assert_eq!(selection(&harness, cx), None);
}

#[gpui_kit::test]
fn a_refresh_that_leaves_the_selected_session_out_keeps_the_selection(cx: &mut TestAppContext) {
    for answer in [
        "synthetic_session_live_c.http",
        "synthetic_502_bad_gateway.http",
    ] {
        let harness = enter(&single_user_with_d(), "local", cx);
        let start = connected(&harness, cx);
        click(&harness, &row_id(LIVE_C), cx);
        harness
            .server
            .set_route(MINE, &["ws_single_mine_final.http"]);
        harness.server.set_route(&session(LIVE_C), &[answer]);
        advance_to(start + 60 * SECOND, cx);
        assert_eq!(
            rows(&harness, "section-sessions", cx),
            ["Live B", "Turn probe"]
        );
        assert_eq!(
            harness.server.requests_to(&session(LIVE_C)).len(),
            1,
            "the list asks for the session it left out"
        );
        assert_eq!(
            selection(&harness, cx).as_deref(),
            Some(LIVE_C),
            "{answer}: the server does not say it is gone"
        );
    }
}

/// `GET /v1/sessions/<id>` as the list asks for one session.
fn session(id: &str) -> String {
    format!(
        "/v1/sessions/{id}?include_items=false&include_liveness=false&include_live_status=false&include_usage=false"
    )
}

#[gpui_kit::test]
fn a_selected_session_deleted_while_the_socket_was_down_clears_once_the_server_says_so(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user_with_d(), "local", cx);
    connected(&harness, cx);
    click(&harness, &row_id(LIVE_C), cx);
    harness.server.updates().refuse(403);
    harness.server.updates().close(1012);
    await_event(&harness, cx);
    handshake(&harness, 2, cx);
    harness
        .server
        .set_route(MINE, &["ws_single_mine_final.http"]);
    harness
        .server
        .set_route(&session(LIVE_C), &["session_not_found.http"]);
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_C));
    harness.server.updates().admit();
    handshake(&harness, tried_after(&harness), cx);
    settle_live(&harness, cx, |harness, cx| selection(harness, cx).is_none());
    assert_eq!(harness.server.requests_to(&session(LIVE_C)).len(), 1);
    assert!(selected_rows(&harness, cx).is_empty());
}

/// The handshake after the ones the stub has seen.
fn tried_after(harness: &Harness) -> usize {
    harness.server.updates().handshakes().len() + 1
}

#[gpui_kit::test]
fn a_selected_session_a_refresh_leaves_out_and_the_server_has_archived_clears(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user_with_d(), "local", cx);
    let start = connected(&harness, cx);
    click(&harness, &row_id(LIVE_D), cx);
    harness
        .server
        .set_route(MINE, &["ws_single_mine_final.http"]);
    harness.server.set_route(
        &session(LIVE_D),
        &["synthetic_session_live_d_archived.http"],
    );
    advance_to(start + 60 * SECOND, cx);
    assert_eq!(selection(&harness, cx), None);
}

// ---- Review fixes: page loads, refills, restarts and the socket's sign-in ----

#[gpui_kit::test]
fn a_page_read_after_a_removal_does_not_bring_the_session_back(cx: &mut TestAppContext) {
    let harness = enter(&hundreds(), "local", cx);
    nth_watch(&harness, 1, cx);
    let second = fixture_ids("synthetic_sessions_mine_p2.http");
    push_idle(&harness, &removed(&[&second[0]]), cx);
    scroll_to_end(&harness, cx);
    assert!(listed(&harness, &row_id(&second[1]), cx), "page 2 loaded");
    assert!(!listed(&harness, &row_id(&second[0]), cx));
}

#[gpui_kit::test]
fn a_folder_opened_after_an_archive_does_not_list_the_session(cx: &mut TestAppContext) {
    let harness = enter(&alice(), "alice", cx);
    nth_watch(&harness, 1, cx);
    let archived = changed_in(OMNIGENT_NATIVE, NATIVE_TASK_01, |row| {
        row["archived"] = true.into();
        row["updated_at"] = (row["updated_at"].as_i64().unwrap() + 10).into();
    });
    push_idle(&harness, &archived, cx);
    click(&harness, "project-omnigent-native", cx);
    let folder = rows(&harness, "section-projects", cx);
    assert_eq!(folder.len(), 5, "{folder:?}");
    assert!(!folder.contains(&"Native task 01".to_owned()));
}

#[gpui_kit::test]
fn clicking_the_selected_row_again_shows_its_session(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    click(&harness, &row_id(LIVE_A), cx);
    cx.update_window(harness.window, |_, window, cx| {
        harness.shell.update(cx, |shell, cx| {
            shell.show(omnigent_native::app::Page::About, window, cx)
        })
    })
    .unwrap();
    click(&harness, &row_id(LIVE_A), cx);
    cx.update(|cx| {
        assert_eq!(
            harness.shell.read(cx).page(),
            omnigent_native::app::Page::Sessions
        )
    });
    assert_eq!(selection(&harness, cx).as_deref(), Some(LIVE_A));
}

#[gpui_kit::test]
fn rows_leaving_the_list_read_it_again_to_fill_the_gap(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    connected(&harness, cx);
    let removal = frame_taken(&harness, &removed(&[LIVE_A]), cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 1);
    advance_to(
        removal + omnigent_native::sessions::REFILL_DEBOUNCE - std::time::Duration::from_millis(2),
        cx,
    );
    assert_eq!(harness.server.requests_to(MINE).len(), 1);
    advance_to(removal + omnigent_native::sessions::REFILL_DEBOUNCE, cx);
    assert_eq!(harness.server.requests_to(MINE).len(), 2, "read again");

    let second = frame_taken(&harness, &removed(&[LIVE_B]), cx);
    advance_to(second + SECOND, cx);
    assert_eq!(
        harness.server.requests_to(MINE).len(),
        2,
        "two seconds at least between reads"
    );
    advance_to(
        removal + omnigent_native::sessions::REFILL_DEBOUNCE + 2 * SECOND,
        cx,
    );
    assert_eq!(harness.server.requests_to(MINE).len(), 3);
}

#[gpui_kit::test]
fn restarting_the_list_for_another_server_drops_everything_started_for_the_first(
    cx: &mut TestAppContext,
) {
    let harness = enter(&single_user_with_d(), "local", cx);
    connected(&harness, cx);
    click(&harness, &row_id(LIVE_C), cx);
    push_idle(&harness, &removed(&[LIVE_B]), cx);
    harness.server.updates().refuse(403);
    harness.server.updates().close(1012);
    await_event(&harness, cx);
    take_waiting(&harness, cx);
    let first_origin = with_live(&harness, cx, |live| live.origin().clone()).expect("live");
    let first_handshakes = harness.server.updates().handshakes().len();

    let other = start(&single_user("ws_single_mine_before.http"));
    let url = ServerUrl::parse(other.origin()).expect("server URL");
    let selected = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sidebar = cx
        .update(|cx| harness.shell.read(cx).sessions().cloned())
        .expect("the list");
    let _subscription = cx.update(|cx| {
        let selected = selected.clone();
        cx.subscribe(&sidebar, move |_, event, _| {
            if let omnigent_native::sessions::SessionSidebarEvent::Selected(id) = event {
                selected.borrow_mut().push(id.clone());
            }
        })
    });
    cx.update_window(harness.window, |_, window, cx| {
        sidebar.update(cx, |sidebar, cx| {
            sidebar.load(window, cx);
            sidebar.restart(
                EnteredServer::new(url.clone(), "local"),
                SessionSource::local(url.clone()),
                window,
                cx,
            );
        })
    })
    .unwrap();
    assert_eq!(*selected.borrow(), [None]);
    cx.run_until_parked();

    for _ in 0..5000 {
        cx.run_until_parked();
        if other.updates().watches().len() == 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    settle_worker(&harness, cx);
    take_waiting(&harness, cx);
    let second_origin = with_live(&harness, cx, |live| live.origin().clone()).expect("live");
    assert_ne!(first_origin, second_origin);
    assert_eq!(second_origin.server, url);
    advance_to(now(cx) + 30 * SECOND, cx);
    settle_worker(&harness, cx);

    assert_eq!(selection(&harness, cx), None);
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        BEFORE,
        "the load started for the first server, Live D's, did not land"
    );
    assert_eq!(
        harness.server.updates().handshakes().len(),
        first_handshakes,
        "its reconnect timer does not open a socket"
    );
    assert_eq!(
        other.updates().handshakes().len(),
        1,
        "and it does not reopen the new server's"
    );
    assert_eq!(other.requests_to(MINE).len(), 1);
    assert_eq!(
        sorted_owned(other.updates().watches()[0].1.clone()),
        sorted(&[LIVE_A, LIVE_B, LIVE_C, TURN_PROBE]),
        "the first server's departures do not hold Live B back"
    );
}

#[test]
fn a_socket_refused_for_its_bearer_neither_renews_nor_ends_the_sign_in() {
    let server = FixtureServer::start(&[]);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let keychain = MemoryKeychain::shared();
    let credentials = omnigent_native::sign_in::Credentials::new(
        url.clone(),
        "access-1".into(),
        std::time::Duration::from_secs(3600),
        Some("grant-1".into()),
        keychain.clone(),
    );
    credentials.keep().expect("kept");
    server.updates().refuse(403);
    let source = SessionSource::SignedIn(credentials.clone());
    assert!(matches!(
        source.session_updates().err(),
        Some(omnigent_native::sessions::LoadError::Request(
            RequestError::Unauthorized
        ))
    ));
    assert_eq!(
        server.updates().handshakes()[0].header("authorization"),
        Some("Bearer access-1")
    );
    assert!(server.requests_to("/oauth/token").is_empty(), "no renewal");
    assert!(credentials.has_grant());
    assert_eq!(keychain.stored(&url).as_deref(), Some("grant-1"));
}

/// The routes of a single-user v0.24.0 server that Connect enters, with
/// its session list's `routes`.
fn enterable(mut routes: Vec<(String, &'static str)>) -> FixtureServer {
    routes.extend([
        (
            "/.well-known/omnigent.json".to_owned(),
            "well_known_header_single_user.http",
        ),
        ("/v1/info".to_owned(), "v1_info_single_user.http"),
        ("/v1/me".to_owned(), "v1_me_single_user.http"),
    ]);
    start(&routes)
}

/// Switches to `server` through the shell, as every surface does, and lets
/// the switch run.
fn switch_to(harness: &Harness, server: &FixtureServer, cx: &mut TestAppContext) {
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    cx.update_window(harness.window, |_, window, cx| {
        harness
            .shell
            .update(cx, |shell, cx| shell.switch_to(url, window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    let entered = cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .entered_server()
            .map(|server| server.url().as_str().to_owned())
    });
    assert_eq!(entered, Some(format!("{}/", server.origin())));
}

/// Lets `server`'s socket open and get the list's watch, in real time.
fn connected_to(server: &FixtureServer, harness: &Harness, cx: &mut TestAppContext) {
    settle_live(harness, cx, |_, _| {
        server.updates().open() == 1 && !server.updates().watches().is_empty()
    });
}

/// Waits in real time until the first server has no socket open.
fn first_socket_closed(harness: &Harness, cx: &mut TestAppContext) -> bool {
    for _ in 0..5000 {
        cx.run_until_parked();
        if harness.server.updates().open() == 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

#[gpui_kit::test]
fn a_list_the_first_server_answers_after_a_switch_is_not_shown(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter_with(
        dir,
        start(&single_user("ws_single_mine_before.http")),
        "local",
        false,
        cx,
    );
    while cx.dispatcher.tick(true) {}
    assert_eq!(
        harness.server.requests_to(MINE).len(),
        1,
        "the first server has answered, and the list has not taken it"
    );
    assert_eq!(
        label(&harness, "sessions-loading", cx).as_deref(),
        Some("Loading sessions…")
    );

    let other = enterable(single_user("sessions_mine_single_user.http"));
    switch_to(&harness, &other, cx);
    connected_to(&other, &harness, cx);

    assert_eq!(
        rows(&harness, "section-sessions", cx),
        ["Single-user unfiled session", "Single-user filed session"]
    );
    for id in [LIVE_A, LIVE_B, LIVE_C, TURN_PROBE] {
        assert!(
            !listed(&harness, &row_id(id), cx),
            "{id} is the first server's"
        );
    }
    assert!(
        harness.server.updates().handshakes().is_empty(),
        "the first server's late list starts no socket there"
    );
    assert_eq!(other.requests_to(MINE).len(), 1);
}

#[gpui_kit::test]
fn an_update_the_first_server_sent_before_a_switch_is_not_applied(cx: &mut TestAppContext) {
    let harness = enter(&single_user("ws_single_mine_before.http"), "local", cx);
    connected(&harness, cx);
    harness.server.updates().send(&lifecycle()[1]);
    await_event(&harness, cx);
    assert_eq!(
        rows(&harness, "section-sessions", cx),
        BEFORE,
        "not taken yet"
    );

    let other = enterable(single_user("ws_single_mine_before.http"));
    switch_to(&harness, &other, cx);
    connected_to(&other, &harness, cx);
    assert!(
        first_socket_closed(&harness, cx),
        "the first server's socket closes with the switch"
    );
    advance_to(now(cx) + 30 * SECOND, cx);

    assert_eq!(
        rows(&harness, "section-sessions", cx),
        BEFORE,
        "Live A keeps the destination's title, not the first server's rename"
    );
    assert_eq!(harness.server.updates().handshakes().len(), 1);
    assert_eq!(other.updates().handshakes().len(), 1);
    assert_eq!(
        with_live(&harness, cx, |live| live.origin().server.clone()),
        Some(ServerUrl::parse(other.origin()).expect("server URL"))
    );
}

fn bounds_in_list(
    harness: &Harness,
    id: &str,
    cx: &mut TestAppContext,
) -> (
    gpui_kit::Bounds<gpui_kit::Pixels>,
    gpui_kit::Bounds<gpui_kit::Pixels>,
) {
    let id = SharedString::from(id.to_owned());
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        (
            window.find(id.clone()).bounds(),
            window.find("session-list").bounds(),
        )
    })
    .unwrap()
}

fn select_row(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    harness.shell.update(cx, |shell, cx| {
        let sessions = shell.sessions().expect("the list").clone();
        sessions.update(cx, |sessions, cx| sessions.select(Some(id.to_owned()), cx));
    });
    for _ in 0..3 {
        cx.update_window(harness.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn a_row_that_becomes_the_selected_one_off_screen_is_brought_into_view(cx: &mut TestAppContext) {
    let harness = enter(&hundreds(), "local", cx);
    let far = format!("session-row-{}", synthetic_id(25));
    let (row, list) = bounds_in_list(&harness, &far, cx);
    assert!(row.top() > list.bottom(), "off screen at first");

    select_row(&harness, &synthetic_id(25), cx);
    let (row, list) = bounds_in_list(&harness, &far, cx);
    assert!(
        row.top() >= list.top() && row.bottom() <= list.bottom(),
        "brought into view, as near the middle as the list scrolls: {row:?} in {list:?}"
    );

    let near = format!("session-row-{}", synthetic_id(24));
    let (before, _) = bounds_in_list(&harness, &near, cx);
    select_row(&harness, &synthetic_id(24), cx);
    let (after, _) = bounds_in_list(&harness, &near, cx);
    assert_eq!(before, after, "a row in view stays put");
}
