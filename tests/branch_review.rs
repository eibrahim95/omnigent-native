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

/// The spec #30 v0.24.0 stack's root, here answering with the spec #39
/// stack's Git workspace: on `feat/reconnect`, two commits since it left
/// `origin/main`, `README.md` edited and `NOTES.md` new since `HEAD`.
const ROOT: &str = "96e35b6f40c6444b8bc0e4106c3f8b72";
const WORKTREES: &str = "/v1/hosts/ac9b598d3a054a8a9797ad2e33e5480c/worktrees?path=%2Fhome%2Fuser%2Flive%2Fs30%2Frun%2Fworkspace";
const HEAD: &str = "subagents_sse_root_resolve.http";

const README: &str = "README.md";
const NOTES: &str = "NOTES.md";
const APP: &str = "src/app.py";
const TEST_APP: &str = "src/test_app.py";
/// The branch's two commits, newest first.
const NEWEST: &str = "b1da9e0b40690e7bfd2be816d13f12c92b4d6d71";
const OLDER: &str = "c650e1741850ccd3b057e89f9e58853a721d6d4e";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

fn stream_path() -> String {
    format!("/v1/sessions/{ROOT}/stream")
}

fn list_path() -> String {
    format!("/v1/sessions/{ROOT}/resources/environments/default/changes")
}

fn workspace(method: &str) -> String {
    format!(
        "/v1/sessions/{ROOT}/workspace/omnigent.api.workspace.v1alpha1.WorkspaceService/{method}"
    )
}

/// How the server and the session's host serve the workspace API.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Api {
    /// A stock server: the flag is off.
    Off,
    /// The flag is on, but the host does not answer `GetCapabilities`.
    Unsupported,
    /// The flag is on and the host compares.
    On,
}

/// The local single-user server with the root open, serving the workspace
/// API as `api` says.
fn enter(api: Api, cx: &mut TestAppContext) -> Harness {
    let routes: Vec<(String, String)> = vec![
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
            support::slim_path(ROOT),
            "subagents_pending_slim_root.http".into(),
        ),
        (
            support::newest_page_path(ROOT),
            "subagents_pending_items_root.http".into(),
        ),
        (list_path(), "workspace_rest_changes.http".into()),
        (WORKTREES.into(), "changes_host_worktrees_git.http".into()),
        (
            "/v1/info".into(),
            if api == Api::Off {
                "v1_info_single_user.http".into()
            } else {
                "v1_info_workspace_api.http".into()
            },
        ),
        (
            workspace("GetCapabilities"),
            match api {
                Api::On => "workspace_capabilities.http".into(),
                Api::Unsupported => "workspace_unknown_method_404.http".into(),
                Api::Off => "workspace_disabled_404.http".into(),
            },
        ),
        (
            workspace("ListWorkingCopyChanges"),
            "workspace_changes_branch_point.http".into(),
        ),
        (
            workspace("ResolveWorkingCopyBase"),
            "workspace_resolve_branch_point.http".into(),
        ),
        (
            workspace("ListBranchCommits"),
            "workspace_branch_commits.http".into(),
        ),
        (
            workspace("ReadFile"),
            "workspace_read_file_readme.http".into(),
        ),
        (
            workspace("ReadBaseFile"),
            "workspace_read_base_readme.http".into(),
        ),
    ];
    let borrowed: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), fixture.as_str()))
        .collect();
    let server = FixtureServer::start(&borrowed);
    server.streams().serve(&stream_path(), HEAD);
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
    click(&harness, &format!("session-row-{ROOT}"), cx);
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
    panic!("did not settle");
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

fn appears(id: String) -> impl Fn(&Harness, &mut TestAppContext) -> bool {
    move |harness, cx| shown(harness, &id, cx)
}

fn row(path: &str) -> String {
    format!("changes-file-{path}")
}

fn open_changes(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "transcript-side-panel", cx);
    settle(harness, cx, appears(row(README)));
}

/// Opens the comparison picker and chooses its `index`th choice.
fn choose_scope(harness: &Harness, index: usize, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("changes-scope", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    [README, NOTES, APP, TEST_APP]
        .into_iter()
        .filter(|path| shown(harness, &row(path), cx))
        .map(str::to_owned)
        .collect()
}

fn workspace_calls(harness: &Harness) -> usize {
    harness
        .server
        .requests()
        .iter()
        .filter(|request| request.path.contains("/workspace/"))
        .count()
}

/// The bodies sent to the workspace method `method`.
fn bodies(harness: &Harness, method: &str) -> Vec<String> {
    harness
        .server
        .requests_to(&workspace(method))
        .into_iter()
        .map(|request| request.body)
        .collect()
}

#[gpui_kit::test]
fn a_stock_server_keeps_the_usual_review_against_head(cx: &mut TestAppContext) {
    let harness = enter(Api::Off, cx);
    open_changes(&harness, cx);
    assert_eq!(rows(&harness, cx), [README, NOTES]);
    assert_eq!(
        label(&harness, "changes-scope", cx).as_deref(),
        Some("Uncommitted changes")
    );
    assert!(!shown(&harness, "changes-tab-commits", cx));
    assert_eq!(
        workspace_calls(&harness),
        0,
        "a stock server is never asked"
    );
}

#[gpui_kit::test]
fn a_host_without_the_workspace_api_offers_no_other_comparison(cx: &mut TestAppContext) {
    let harness = enter(Api::Unsupported, cx);
    open_changes(&harness, cx);
    settle(&harness, cx, |harness, _| {
        !harness
            .server
            .requests_to(&workspace("GetCapabilities"))
            .is_empty()
    });
    assert_eq!(rows(&harness, cx), [README, NOTES]);
    assert!(!shown(&harness, "changes-tab-commits", cx));
    assert!(
        harness
            .server
            .requests_to(&workspace("ListWorkingCopyChanges"))
            .is_empty()
    );
}

#[gpui_kit::test]
fn all_branch_changes_add_the_committed_files_and_uncommitted_comes_back(cx: &mut TestAppContext) {
    let harness = enter(Api::On, cx);
    open_changes(&harness, cx);
    settle(&harness, cx, appears("changes-tab-commits".into()));
    assert_eq!(
        rows(&harness, cx),
        [README, NOTES],
        "it opens on uncommitted changes"
    );

    choose_scope(&harness, 1, cx);
    settle(&harness, cx, appears(row(APP)));
    assert_eq!(rows(&harness, cx), [README, NOTES, APP, TEST_APP]);
    assert_eq!(
        label(&harness, "changes-scope", cx).as_deref(),
        Some("All branch changes")
    );
    assert!(bodies(&harness, "ListWorkingCopyChanges")[0].contains("COMPARISON_KIND_BRANCH_POINT"));

    click(&harness, &row(README), cx);
    settle(&harness, cx, appears("changes-diff".into()));
    let base = bodies(&harness, "ReadBaseFile");
    assert_eq!(base.len(), 1);
    assert!(base[0].contains("cc6d1f60f17f69537f4f5406d530192775e12283"));
    assert!(base[0].contains("0805455a24b6c68fbc38d0fa5d121f735984285d"));
    assert!(bodies(&harness, "ReadFile")[0].contains(README));

    click(&harness, "panel-tab-changes", cx);
    choose_scope(&harness, 0, cx);
    settle(&harness, cx, |harness, cx| !shown(harness, &row(APP), cx));
    assert_eq!(rows(&harness, cx), [README, NOTES]);
    assert_eq!(
        label(&harness, "changes-scope", cx).as_deref(),
        Some("Uncommitted changes")
    );
}

#[gpui_kit::test]
fn a_commit_shows_only_its_own_files_read_at_its_revisions(cx: &mut TestAppContext) {
    let harness = enter(Api::On, cx);
    harness.server.set_route(
        &workspace("ListWorkingCopyChanges"),
        &["workspace_changes_commit.http"],
    );
    harness.server.set_route(
        &workspace("ReadBaseFile"),
        &[
            "workspace_read_base_app.http",
            "workspace_read_commit_app.http",
        ],
    );
    open_changes(&harness, cx);
    settle(&harness, cx, appears("changes-tab-commits".into()));
    click(&harness, "changes-tab-commits", cx);
    settle(&harness, cx, appears(format!("changes-commit-{NEWEST}")));
    assert!(shown(&harness, &format!("changes-commit-{OLDER}"), cx));
    assert!(
        label(&harness, &format!("changes-commit-{OLDER}"), cx)
            .is_some_and(|label| label.starts_with("Add reconnect helper, c650e17 · Dev Example"))
    );

    click(&harness, &format!("changes-commit-{OLDER}"), cx);
    settle(&harness, cx, appears(row(APP)));
    assert_eq!(rows(&harness, cx), [APP], "no uncommitted edit shows");
    assert_eq!(
        label(&harness, "changes-commit-heading", cx).as_deref(),
        Some("Add reconnect helper")
    );
    let listed = &bodies(&harness, "ListWorkingCopyChanges")[0];
    assert!(listed.contains(&format!("{OLDER}~1")));
    assert!(listed.contains("COMPARISON_KIND_REVISIONS"));

    click(&harness, &row(APP), cx);
    settle(&harness, cx, appears("changes-diff".into()));
    let reads = bodies(&harness, "ReadBaseFile");
    assert_eq!(reads.len(), 2, "both sides come from the repository");
    assert!(reads[0].contains("2bb6a021b836c95ebaa7c1da96cfdbbbf0c9eb5e"));
    assert!(
        reads[1].contains(OLDER) && reads[1].contains("baf754e90d59697a2107245707a4a2f8545d9887")
    );
    assert!(
        bodies(&harness, "ReadFile").is_empty(),
        "the working copy is never read for a commit"
    );

    click(&harness, "panel-tab-changes", cx);
    click(&harness, "changes-back-to-commits", cx);
    settle(&harness, cx, appears(format!("changes-commit-{NEWEST}")));
}

#[gpui_kit::test]
fn a_folder_outside_git_says_the_comparison_is_unavailable_not_empty(cx: &mut TestAppContext) {
    let harness = enter(Api::On, cx);
    harness.server.set_route(
        &workspace("ListWorkingCopyChanges"),
        &["workspace_changes_not_a_repository.http"],
    );
    harness.server.set_route(
        &workspace("ListBranchCommits"),
        &["workspace_commits_not_a_repository.http"],
    );
    open_changes(&harness, cx);
    settle(&harness, cx, appears("changes-tab-commits".into()));
    choose_scope(&harness, 1, cx);
    settle(&harness, cx, appears("changes-scope-unavailable".into()));
    assert_eq!(
        label(&harness, "changes-scope-unavailable", cx).as_deref(),
        Some("Comparison Unavailable This workspace isn't a Git repository.")
    );
    assert!(!shown(&harness, "changes-empty", cx));

    click(&harness, "changes-tab-commits", cx);
    settle(&harness, cx, appears("changes-commits-unavailable".into()));
    assert_eq!(
        label(&harness, "changes-commits-unavailable", cx).as_deref(),
        Some("This workspace isn't a Git repository.")
    );
}

#[gpui_kit::test]
fn a_file_whose_base_moved_asks_for_a_refresh(cx: &mut TestAppContext) {
    let harness = enter(Api::On, cx);
    harness.server.set_route(
        &workspace("ReadBaseFile"),
        &["workspace_read_base_moved.http"],
    );
    open_changes(&harness, cx);
    settle(&harness, cx, appears("changes-tab-commits".into()));
    choose_scope(&harness, 1, cx);
    settle(&harness, cx, appears(row(APP)));
    click(&harness, &row(README), cx);
    settle(&harness, cx, appears("changes-diff-failed".into()));
    assert_eq!(
        label(&harness, "changes-diff-failed", cx).as_deref(),
        Some("Failed to load: This comparison changed. Refresh to compare it again.")
    );
}
