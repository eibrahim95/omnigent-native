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

/// The spec #30 v0.24.0 stack's root, whose workspace was made a Git
/// repository for spec #31: four files changed, one binary, one added
/// over a megabyte and one deleted.
const ROOT: &str = "96e35b6f40c6444b8bc0e4106c3f8b72";
const WORKTREES: &str = "/v1/hosts/ac9b598d3a054a8a9797ad2e33e5480c/worktrees?path=%2Fhome%2Fuser%2Flive%2Fs30%2Frun%2Fworkspace";
const HEAD: &str = "subagents_sse_root_resolve.http";

const STREAM_RS: &str = "crates/live_sync/src/stream.rs";
const LIB_RS: &str = "crates/live_sync/src/lib.rs";
const GUARD_RS: &str = "crates/live_sync/src/stall_guard.rs";
const BINARY: &str = "assets/icons/reconnect.bin";
const NOTES: &str = "docs/old-reconnect-notes.md";
const LARGE: &str = "tests/fixtures/transcript_5k.json";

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

fn diff_path(path: &str) -> String {
    format!("/v1/sessions/{ROOT}/resources/environments/default/diff/{path}")
}

/// The local single-user server with the root open, its changed files
/// listed as `list` answers, and its workspace a Git repository or not.
fn enter(list: &str, git: bool, cx: &mut TestAppContext) -> Harness {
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
        (list_path(), list.into()),
        (
            WORKTREES.into(),
            if git {
                "changes_host_worktrees_git.http".into()
            } else {
                "host_worktrees_not_git_400.http".into()
            },
        ),
        (
            diff_path(STREAM_RS),
            "changes_git_diff_modified.http".into(),
        ),
        (diff_path(GUARD_RS), "changes_git_diff_added.http".into()),
        (diff_path(NOTES), "changes_git_diff_deleted.http".into()),
        (diff_path(BINARY), "changes_git_diff_binary.http".into()),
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
    settle(harness, cx, appears(row(STREAM_RS)));
}

fn type_search(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from("changes-search"), cx);
        window.input(&text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_changes_tab_lists_each_file_with_its_status_lines_and_size(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    open_changes(&harness, cx);
    assert_eq!(
        label(&harness, "panel-tab-changes", cx).as_deref(),
        Some("Changes 6 changed")
    );
    assert_eq!(
        label(&harness, &row(STREAM_RS), cx).as_deref(),
        Some("crates/live_sync/src/stream.rs Modified, 7 added, 8 removed")
    );
    assert_eq!(
        label(&harness, &row(GUARD_RS), cx).as_deref(),
        Some("crates/live_sync/src/stall_guard.rs Added")
    );
    assert_eq!(
        label(&harness, &row(NOTES), cx).as_deref(),
        Some("docs/old-reconnect-notes.md Deleted, 0 added, 31 removed")
    );
    assert!(shown(&harness, &format!("changes-stat-{STREAM_RS}"), cx));
    assert!(
        !shown(&harness, &format!("changes-stat-{GUARD_RS}"), cx),
        "an untracked file has no counts"
    );
    settle(&harness, cx, |harness, _| {
        !harness.server.requests_to(WORKTREES).is_empty()
    });
    assert!(!shown(&harness, "changes-not-git", cx));
    assert!(!shown(&harness, "changes-empty", cx));
    assert_eq!(
        label(&harness, "changes-sort", cx).as_deref(),
        Some("Sort: Filename")
    );
}

#[gpui_kit::test]
fn a_modified_file_opens_as_a_line_diff_and_steps_through_the_list(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    open_changes(&harness, cx);
    click(&harness, &row(STREAM_RS), cx);
    settle(&harness, cx, appears("changes-diff".into()));
    assert_eq!(
        label(&harness, "changes-path", cx).as_deref(),
        Some(STREAM_RS)
    );
    assert_eq!(label(&harness, "changes-index", cx).as_deref(), Some("4/6"));
    assert_eq!(
        label(&harness, "panel-file-tab", cx).as_deref(),
        Some("stream.rs")
    );
    click(&harness, "changes-next", cx);
    settle(&harness, cx, appears("changes-diff".into()));
    assert_eq!(label(&harness, "changes-path", cx).as_deref(), Some(NOTES));
    click(&harness, "changes-previous", cx);
    click(&harness, "changes-previous", cx);
    settle(&harness, cx, appears("changes-diff".into()));
    assert_eq!(
        label(&harness, "changes-path", cx).as_deref(),
        Some(GUARD_RS)
    );
    click(&harness, "panel-tab-changes", cx);
    settle(&harness, cx, appears(row(STREAM_RS)));
    assert!(!shown(&harness, "panel-file-tab", cx));
}

#[gpui_kit::test]
fn a_binary_or_oversized_file_shows_a_summary_instead_of_a_diff(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    open_changes(&harness, cx);
    click(&harness, &row(BINARY), cx);
    settle(&harness, cx, appears("changes-binary".into()));
    assert_eq!(
        label(&harness, "changes-binary", cx).as_deref(),
        Some("Preview not available for binary files.")
    );
    assert!(!shown(&harness, "changes-diff", cx));

    click(&harness, "panel-tab-changes", cx);
    click(&harness, &row(LARGE), cx);
    settle(&harness, cx, appears("changes-too-large".into()));
    assert_eq!(
        label(&harness, "changes-too-large", cx).as_deref(),
        Some("Too large to compare")
    );
    assert!(
        harness.server.requests_to(&diff_path(LARGE)).is_empty(),
        "a file listed over the limit is never fetched"
    );
}

#[gpui_kit::test]
fn a_file_no_longer_in_the_registry_says_so_until_the_list_drops_it(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    harness.server.set_route(
        &diff_path(STREAM_RS),
        &["changes_git_diff_not_changed.http"],
    );
    open_changes(&harness, cx);
    click(&harness, &row(STREAM_RS), cx);
    settle(&harness, cx, appears("changes-diff-failed".into()));
    assert_eq!(
        label(&harness, "changes-diff-failed", cx).as_deref(),
        Some(
            "Failed to load: Path 'README.md' is not in the changed-files registry for this session"
        )
    );
    harness.server.set_json(
        &list_path(),
        r#"{"object":"list","data":[{"path":"crates/live_sync/src/lib.rs","name":"lib.rs","status":"modified","bytes":37,"lines_added":1,"lines_removed":0}],"has_more":false}"#,
    );
    harness
        .server
        .streams()
        .send(&stream_path(), &invalidated());
    settle(&harness, cx, appears(row(LIB_RS)));
    assert!(!shown(&harness, "changes-file", cx));
}

#[gpui_kit::test]
fn a_selection_changed_during_a_read_keeps_the_newer_file(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    open_changes(&harness, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(row(STREAM_RS)), cx);
        window.render_frame(cx);
        window.click(SharedString::from("changes-next"), cx);
    })
    .unwrap();
    settle(&harness, cx, appears("changes-diff".into()));
    for _ in 0..20 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
    }
    assert_eq!(label(&harness, "changes-path", cx).as_deref(), Some(NOTES));
}

fn invalidated() -> String {
    format!(
        "event: session.changed_files.invalidated\ndata: {{\"session_id\":\"{ROOT}\",\"environment_id\":\"default\"}}\n\n"
    )
}

fn status(status: &str) -> String {
    format!(
        "event: session.status\ndata: {{\"type\":\"session.status\",\"status\":\"{status}\"}}\n\n"
    )
}

#[gpui_kit::test]
fn the_list_is_read_again_when_the_agent_settles_and_never_on_a_timer(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    open_changes(&harness, cx);
    let reads = harness.server.requests_to(&list_path()).len();
    for _ in 0..400 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
    }
    assert_eq!(
        harness.server.requests_to(&list_path()).len(),
        reads,
        "time alone reads nothing"
    );
    harness
        .server
        .streams()
        .send(&stream_path(), &status("running"));
    settle(&harness, cx, appears("transcript-working".into()));
    harness
        .server
        .streams()
        .send(&stream_path(), &status("idle"));
    settle(&harness, cx, |harness, _| {
        harness.server.requests_to(&list_path()).len() == reads + 1
    });
}

#[gpui_kit::test]
fn news_of_changed_files_reads_the_list_once_it_has_been_quiet(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    open_changes(&harness, cx);
    let reads = harness.server.requests_to(&list_path()).len();
    harness.server.set_json(
        &list_path(),
        r#"{"object":"list","data":[{"path":"crates/live_sync/src/lib.rs","name":"lib.rs","status":"modified","bytes":37,"lines_added":1,"lines_removed":0}],"has_more":false}"#,
    );
    let event = invalidated();
    for _ in 0..3 {
        harness.server.streams().send(&stream_path(), &event);
    }
    settle(&harness, cx, |harness, cx| {
        !shown(harness, &row(STREAM_RS), cx)
    });
    assert_eq!(
        harness.server.requests_to(&list_path()).len(),
        reads + 1,
        "a burst of news reads the list once"
    );
    assert!(shown(&harness, &row(LIB_RS), cx));
    assert_eq!(
        label(&harness, "panel-tab-changes", cx).as_deref(),
        Some("Changes 1 changed")
    );
}

#[gpui_kit::test]
fn an_asleep_machine_keeps_the_last_list_with_a_notice(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    open_changes(&harness, cx);
    harness
        .server
        .set_route(&list_path(), &["send_runner_unavailable_503.http"]);
    click(&harness, "changes-refresh", cx);
    settle(&harness, cx, appears("changes-offline".into()));
    assert!(shown(&harness, "changes-asleep", cx));
    assert!(shown(&harness, &row(STREAM_RS), cx));
    assert!(!shown(&harness, "changes-failed", cx));
}

#[gpui_kit::test]
fn an_unreachable_list_with_nothing_shown_offers_to_try_again(cx: &mut TestAppContext) {
    let harness = enter("host_worktrees_not_git_400.http", true, cx);
    click(&harness, "transcript-side-panel", cx);
    settle(&harness, cx, appears("changes-failed".into()));
    assert_eq!(
        label(&harness, "changes-failed", cx).as_deref(),
        Some("Diff Unavailable Couldn't load the changed files.")
    );
    harness
        .server
        .set_route(&list_path(), &["changes_git_list.http"]);
    click(&harness, "changes-retry", cx);
    settle(&harness, cx, appears(row(STREAM_RS)));
    assert!(!shown(&harness, "changes-failed", cx));
}

#[gpui_kit::test]
fn a_workspace_outside_git_says_what_the_list_covers(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", false, cx);
    open_changes(&harness, cx);
    settle(&harness, cx, appears("changes-not-git".into()));
}

#[gpui_kit::test]
fn search_and_hidden_files_narrow_the_list(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    harness.server.set_json(
        &list_path(),
        r#"{"object":"list","data":[{"path":".github/ci.yml","name":"ci.yml","status":"modified","bytes":20,"lines_added":1,"lines_removed":1},{"path":"src/main.rs","name":"main.rs","status":"modified","bytes":40,"lines_added":2,"lines_removed":0}],"has_more":false}"#,
    );
    open_changes(&harness, cx);
    click(&harness, "changes-refresh", cx);
    settle(&harness, cx, appears(row("src/main.rs")));
    assert!(!shown(&harness, &row(".github/ci.yml"), cx));
    assert!(shown(&harness, "changes-some-hidden", cx));
    click(&harness, "changes-show-hidden", cx);
    settle(&harness, cx, appears(row(".github/ci.yml")));

    type_search(&harness, "nothing", cx);
    settle(&harness, cx, appears("changes-no-match".into()));
    assert_eq!(
        label(&harness, "changes-no-match", cx).as_deref(),
        Some("No changed files match \"nothing\"")
    );
}

#[gpui_kit::test]
fn nothing_changed_yet_says_so(cx: &mut TestAppContext) {
    let harness = enter("changes_git_list.http", true, cx);
    harness.server.set_json(
        &list_path(),
        r#"{"object":"list","data":[],"has_more":false}"#,
    );
    open_changes(&harness, cx);
    click(&harness, "changes-refresh", cx);
    settle(&harness, cx, appears("changes-empty".into()));
    assert_eq!(
        label(&harness, "panel-tab-changes", cx).as_deref(),
        Some("Changes")
    );
}

const API_MAIN: &str = "api/src/main.rs";

#[gpui_kit::test]
fn a_workspace_of_several_repositories_groups_its_files_by_repository(cx: &mut TestAppContext) {
    let harness = enter("changes_multi_repo_list.http", false, cx);
    harness.server.set_route(
        &diff_path(API_MAIN),
        &["changes_multi_repo_diff_api_main.http"],
    );
    click(&harness, "transcript-side-panel", cx);
    settle(&harness, cx, appears("changes-group-api".into()));
    assert_eq!(
        label(&harness, "changes-group-api", cx).as_deref(),
        Some("api, 2 changed files")
    );
    assert_eq!(
        label(&harness, "changes-group-web", cx).as_deref(),
        Some("web, 2 changed files")
    );
    assert_eq!(
        label(&harness, "changes-group-other", cx).as_deref(),
        Some("Other files, 1 changed files")
    );
    assert!(shown(&harness, &row("PLAN.md"), cx));
    click(&harness, "changes-group-web", cx);
    assert!(!shown(&harness, &row("web/src/app.ts"), cx));
    assert!(shown(&harness, &row(API_MAIN), cx));
    click(&harness, "changes-group-web", cx);
    assert!(shown(&harness, &row("web/src/app.ts"), cx));
    click(&harness, &row(API_MAIN), cx);
    settle(&harness, cx, appears("changes-diff".into()));
    assert_eq!(label(&harness, "changes-index", cx).as_deref(), Some("2/5"));
    click(&harness, "changes-next", cx);
    assert_eq!(
        label(&harness, "changes-path", cx).as_deref(),
        Some("web/src/app.css")
    );
}
