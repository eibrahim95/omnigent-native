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
const WINDOW: (f32, f32) = (1440., 900.);
/// Created on a new worktree branch, `feature/login-redirect`, whose
/// checkout was then switched by hand to `renamed-by-hand`.
const BRANCHED: &str = "2c9a762a2fa6493181c6306447828ef1";
/// Created in a repository on `main` with no worktree: the server records
/// no branch, though the checkout has one.
const PLAIN: &str = "adfe11f86fb1441394b6bab28ffc7930";
const STARTED_ON: &str = "Branch: feature/login-redirect";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

/// The local single-user server listing the two sessions.
fn server() -> FixtureServer {
    let routes = [
        (PROJECTS.to_owned(), "sessions_projects_empty.http"),
        (MINE.to_owned(), "sessions_mine_branches.http"),
        (
            MINE_PINNED.to_owned(),
            "sessions_mine_pinned_single_user_empty.http",
        ),
        (
            SHARED_PINNED.to_owned(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
        (support::slim_path(BRANCHED), "session_slim_branch.http"),
        (
            support::newest_page_path(BRANCHED),
            "session_items_branch.http",
        ),
        (support::slim_path(PLAIN), "session_slim_no_branch.http"),
        (
            support::newest_page_path(PLAIN),
            "session_items_no_branch.http",
        ),
    ];
    let routes: Vec<(&str, &str)> = routes.iter().map(|(p, f)| (p.as_str(), *f)).collect();
    FixtureServer::start(&routes)
}

/// The app entered into a fresh [`server`], on a profile kept in `dir`.
fn enter(dir: &TempDir, cx: &mut TestAppContext) -> Harness {
    enter_into(dir, server(), cx)
}

fn enter_into(dir: &TempDir, server: FixtureServer, cx: &mut TestAppContext) -> Harness {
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
                size: size(px(WINDOW.0), px(WINDOW.1)),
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
    Harness {
        _locale: locale,
        server,
        window,
    }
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

fn listed(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.try_find(SharedString::from(id.clone())).is_some()
    })
    .unwrap()
}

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

fn click(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn keys(harness: &Harness, keys: &[&str], cx: &mut TestAppContext) {
    for key in keys {
        cx.update_window(harness.window, |_, window, cx| window.press(key, cx))
            .unwrap();
        cx.run_until_parked();
    }
}

fn row(id: &str) -> String {
    format!("session-row-{id}")
}

fn row_branch(id: &str) -> String {
    format!("session-branch-{id}")
}

/// The header's branch, or `None` when it shows none.
fn header_branch(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    listed(harness, "transcript-branch", cx).then(|| {
        snapshot(harness, "transcript-branch", cx)
            .label()
            .map(str::to_owned)
            .unwrap_or_default()
    })
}

fn toggle_branch(harness: &Harness, cx: &mut TestAppContext) {
    if !listed(harness, "sessions-filter-menu", cx) {
        click(harness, "sessions-filter-button", cx);
    }
    click(harness, "filter-show", cx);
    click(harness, "filter-show-branch", cx);
}

#[gpui_kit::test]
fn a_fresh_profile_shows_no_row_branch_but_the_header_shows_the_stored_one(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter(&dir, cx);
    assert!(listed(&harness, &row(BRANCHED), cx));
    assert!(!listed(&harness, &row_branch(BRANCHED), cx));
    assert!(!listed(&harness, &row_branch(PLAIN), cx));

    click(&harness, &row(BRANCHED), cx);
    assert_eq!(
        header_branch(&harness, cx).as_deref(),
        Some(STARTED_ON),
        "the branch it was created on, not the checkout it moved to"
    );
}

#[gpui_kit::test]
fn a_session_with_no_recorded_branch_shows_none_in_the_header(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter(&dir, cx);
    click(&harness, &row(PLAIN), cx);
    assert!(listed(&harness, "transcript-title", cx));
    assert_eq!(
        header_branch(&harness, cx),
        None,
        "its checkout is on main, but the server recorded no branch"
    );
}

#[gpui_kit::test]
fn show_offers_branch_unchecked_and_the_other_details_disabled(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter(&dir, cx);
    click(&harness, "sessions-filter-button", cx);
    assert_ne!(snapshot(&harness, "filter-show", cx).disabled(), Some(true));
    click(&harness, "filter-show", cx);
    assert_eq!(
        labels_in(&harness, "sessions-show-menu", Role::MenuItemCheckBox, cx),
        [
            "Harness",
            "Project",
            "Updated",
            "Environment",
            "Repo",
            "Branch"
        ]
    );
    for field in ["harness", "project", "updated", "environment", "repo"] {
        let id = format!("filter-show-{field}");
        assert_eq!(snapshot(&harness, &id, cx).disabled(), Some(true), "{id}");
    }
    let branch = snapshot(&harness, "filter-show-branch", cx);
    assert_ne!(branch.disabled(), Some(true));
    assert_eq!(branch.checked(), Some(false));
}

#[gpui_kit::test]
fn branch_shows_only_recorded_branches_on_rows_and_leaves_the_header_alone(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter(&dir, cx);
    click(&harness, &row(BRANCHED), cx);
    toggle_branch(&harness, cx);
    assert!(
        listed(&harness, "sessions-show-menu", cx),
        "the menu stays open after a toggle"
    );
    assert_eq!(
        snapshot(&harness, "filter-show-branch", cx).checked(),
        Some(true)
    );
    assert_eq!(
        snapshot(&harness, &row_branch(BRANCHED), cx)
            .label()
            .map(str::to_owned),
        Some(STARTED_ON.to_owned())
    );
    assert!(
        !listed(&harness, &row_branch(PLAIN), cx),
        "no branch, icon or gap for a session with none recorded"
    );
    assert_eq!(header_branch(&harness, cx).as_deref(), Some(STARTED_ON));

    toggle_branch(&harness, cx);
    assert_eq!(
        snapshot(&harness, "filter-show-branch", cx).checked(),
        Some(false)
    );
    assert!(!listed(&harness, &row_branch(BRANCHED), cx));
    assert_eq!(
        header_branch(&harness, cx).as_deref(),
        Some(STARTED_ON),
        "the option does not reach the header"
    );
}

#[gpui_kit::test]
fn the_branch_choice_is_kept_when_the_app_opens_again(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let server = {
        let harness = enter(&dir, cx);
        toggle_branch(&harness, cx);
        assert!(listed(&harness, &row_branch(BRANCHED), cx));
        cx.update_window(harness.window, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        let Harness { server, .. } = harness;
        server
    };
    let harness = enter_into(&dir, server, cx);
    assert!(listed(&harness, &row_branch(BRANCHED), cx));
    assert!(!listed(&harness, &row_branch(PLAIN), cx));
    click(&harness, "sessions-filter-button", cx);
    click(&harness, "filter-show", cx);
    assert_eq!(
        snapshot(&harness, "filter-show-branch", cx).checked(),
        Some(true)
    );
}

#[gpui_kit::test]
fn branch_can_be_turned_on_from_the_keyboard(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("temp dir");
    let harness = enter(&dir, cx);
    click(&harness, "sessions-filter-button", cx);
    keys(&harness, &["down", "down", "enter", "down", "enter"], cx);
    assert!(listed(&harness, &row_branch(BRANCHED), cx));
    assert!(listed(&harness, "sessions-show-menu", cx));
    keys(&harness, &["escape", "escape"], cx);
    assert!(!listed(&harness, "sessions-filter-menu", cx));
    assert!(listed(&harness, &row_branch(BRANCHED), cx));
}
