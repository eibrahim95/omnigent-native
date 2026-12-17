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

/// The spec #30 v0.24.0 stack: a delegator root with `lint` (done) and
/// `tests`, whose own sub-agent `replay` waits on an approval mirrored
/// to the root.
const ROOT: &str = "96e35b6f40c6444b8bc0e4106c3f8b72";
const LINT: &str = "5f1b77f93cd54e05a8bc4beb7b852692";
const TESTS: &str = "313438c7eeba4797a6bf74a4cc254337";
const REPLAY: &str = "f425965cdc8a49fa9348cd744d651123";
const EID: &str = "elicit_7c02466b5d478885caf9f9937dbc5b79";

const HEAD: &str = "subagents_sse_root_resolve.http";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

fn stream_path(id: &str) -> String {
    format!("/v1/sessions/{id}/stream")
}

fn tree_path(id: &str) -> String {
    format!("/v1/sessions/{id}/child_sessions?descendants=true&max_depth=3&limit=1000")
}

fn resolve_path(id: &str) -> String {
    format!("/v1/sessions/{id}/elicitations/{EID}/resolve")
}

#[derive(Clone, Copy)]
enum Tree {
    Captured,
    Empty,
    Missing,
}

/// The local single-user server listing the root, with each session's
/// slim snapshot, newest page and sub-agent tree as captured, and the
/// root open.
fn enter(tree: Tree, cx: &mut TestAppContext) -> Harness {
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
        (
            resolve_path(REPLAY),
            "subagents_resolve_grandchild_accept.http".into(),
        ),
    ];
    for (id, name) in [(ROOT, "root"), (TESTS, "tests"), (REPLAY, "replay")] {
        routes.push((
            support::slim_path(id),
            format!("subagents_pending_slim_{name}.http"),
        ));
        routes.push((
            support::newest_page_path(id),
            format!("subagents_pending_items_{name}.http"),
        ));
        match tree {
            Tree::Captured => routes.push((
                tree_path(id),
                format!("subagents_pending_child_sessions_{name}_descendants.http"),
            )),
            Tree::Empty => routes.push((
                tree_path(id),
                "subagents_child_sessions_replay_empty.http".into(),
            )),
            Tree::Missing => {}
        }
    }
    let borrowed: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), fixture.as_str()))
        .collect();
    let server = FixtureServer::start(&borrowed);
    for id in [ROOT, TESTS, REPLAY] {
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
        harness.server.streams().open(&stream_path(ROOT)) == 1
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

fn labelled(
    id: &'static str,
    text: &'static str,
) -> impl Fn(&Harness, &mut TestAppContext) -> bool {
    move |harness, cx| label(harness, id, cx).as_deref() == Some(text)
}

fn appears(id: String) -> impl Fn(&Harness, &mut TestAppContext) -> bool {
    move |harness, cx| shown(harness, &id, cx)
}

fn send(harness: &Harness, session: &str, event: &str, data: serde_json::Value) {
    harness.server.streams().send(
        &stream_path(session),
        &format!("event: {event}\ndata: {data}\n\n"),
    );
}

fn open_panel(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "transcript-side-panel", cx);
    settle(harness, cx, appears("panel-tab-agents".into()));
    click(harness, "panel-tab-agents", cx);
    settle(harness, cx, appears("agents-panel".into()));
}

fn status(id: &str) -> String {
    format!("agents-row-{id}-status")
}

#[gpui_kit::test]
fn a_mirrored_approval_names_its_sub_agent_and_resolves_on_it(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    let line = format!("approval-{EID}-requester");
    settle(&harness, cx, move |harness, cx| {
        label(harness, &line, cx).as_deref() == Some("Requested by sub-agent replay")
    });
    click(&harness, &format!("approval-{EID}-approve"), cx);
    settle(&harness, cx, |harness, _| {
        !harness.server.requests_to(&resolve_path(REPLAY)).is_empty()
    });
    assert!(harness.server.requests_to(&resolve_path(ROOT)).is_empty());
    let body: serde_json::Value =
        serde_json::from_str(&harness.server.requests_to(&resolve_path(REPLAY))[0].body)
            .expect("a JSON body");
    assert_eq!(body["action"], "accept");
}

#[gpui_kit::test]
fn the_requester_link_opens_the_sub_agent_and_the_breadcrumb_climbs_back(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    let link = format!("approval-{EID}-requester-link");
    settle(&harness, cx, appears(link.clone()));
    click(&harness, &link, cx);
    settle(&harness, cx, labelled("transcript-title", "replay"));
    assert!(shown(&harness, "composer-subagent-tray", cx));
    assert_eq!(
        label(&harness, "composer-subagent-tray", cx).as_deref(),
        Some("Chatting with sub-agent replay")
    );
    click(&harness, "transcript-parent-link", cx);
    settle(&harness, cx, labelled("transcript-title", "tests"));
    click(&harness, "transcript-parent-link", cx);
    settle(&harness, cx, |harness, cx| {
        !shown(harness, "transcript-parent-link", cx)
            && !shown(harness, "composer-subagent-tray", cx)
    });
}

#[gpui_kit::test]
fn the_agents_panel_nests_each_sub_agent_under_its_parent(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    open_panel(&harness, cx);
    settle(&harness, cx, appears(status(REPLAY)));
    assert_eq!(label(&harness, &status(LINT), cx).as_deref(), Some("Done"));
    assert_eq!(
        label(&harness, &status(TESTS), cx).as_deref(),
        Some("Needs response")
    );
    assert_eq!(
        label(&harness, &status(REPLAY), cx).as_deref(),
        Some("Needs response")
    );
    assert!(shown(&harness, "agents-main-row", cx));
    assert_eq!(
        label(&harness, "transcript-side-panel", cx).as_deref(),
        Some("Collapse right panel")
    );

    click(&harness, &format!("agents-row-{TESTS}-toggle"), cx);
    settle(&harness, cx, |harness, cx| {
        !shown(harness, &status(REPLAY), cx)
    });
    assert!(shown(&harness, &status(TESTS), cx));
    assert!(!shown(&harness, "transcript-parent-link", cx));
    click(&harness, &format!("agents-row-{TESTS}-toggle"), cx);
    settle(&harness, cx, appears(status(REPLAY)));

    click(&harness, &format!("agents-row-{TESTS}"), cx);
    settle(&harness, cx, labelled("transcript-title", "tests"));
    assert!(shown(&harness, "agents-panel", cx));

    click(&harness, "panel-collapse", cx);
    settle(&harness, cx, |harness, cx| {
        !shown(harness, "agents-panel", cx)
    });
}

#[gpui_kit::test]
fn a_child_update_on_the_parent_stream_changes_its_row(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    open_panel(&harness, cx);
    settle(&harness, cx, appears(status(LINT)));
    send(
        &harness,
        ROOT,
        "session.child_session.updated",
        serde_json::json!({
            "type": "session.child_session.updated",
            "conversation_id": ROOT,
            "child_session_id": LINT,
            "child": {"id": LINT, "parent_session_id": ROOT, "busy": true},
        }),
    );
    let lint = status(LINT);
    settle(&harness, cx, move |harness, cx| {
        label(harness, &lint, cx).as_deref() == Some("Working")
    });
}

#[gpui_kit::test]
fn a_created_sub_agent_reads_the_tree_again(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    open_panel(&harness, cx);
    settle(&harness, cx, appears(status(LINT)));
    let reads = harness.server.requests_to(&tree_path(ROOT)).len();
    send(
        &harness,
        ROOT,
        "session.created",
        serde_json::json!({
            "type": "session.created",
            "conversation_id": ROOT,
            "child_session_id": LINT,
        }),
    );
    settle(&harness, cx, move |harness, _| {
        harness.server.requests_to(&tree_path(ROOT)).len() > reads
    });
}

#[gpui_kit::test]
fn the_composer_pill_counts_sub_agents_awaiting_input(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    settle(&harness, cx, appears("composer-subagents".into()));
    assert_eq!(
        label(&harness, "composer-subagents", cx).as_deref(),
        Some("1 sub-agent: 1 awaiting input")
    );
    click(&harness, "composer-subagents", cx);
    let row = format!("composer-subagent-{TESTS}");
    settle(&harness, cx, appears(row.clone()));
    click(&harness, &row, cx);
    settle(&harness, cx, labelled("transcript-title", "tests"));
}

#[gpui_kit::test]
fn a_session_without_sub_agents_says_so(cx: &mut TestAppContext) {
    let harness = enter(Tree::Empty, cx);
    open_panel(&harness, cx);
    settle(&harness, cx, appears("agents-empty".into()));
    assert_eq!(
        label(&harness, "agents-empty", cx).as_deref(),
        Some("This session has no sub-agents.")
    );
    assert!(!shown(&harness, "composer-subagents", cx));
}

#[gpui_kit::test]
fn a_tree_that_cannot_be_read_says_so(cx: &mut TestAppContext) {
    let harness = enter(Tree::Missing, cx);
    open_panel(&harness, cx);
    settle(&harness, cx, appears("agents-failed".into()));
}

#[gpui_kit::test]
fn sub_agents_stay_out_of_the_session_list(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    assert!(shown(&harness, &format!("session-row-{ROOT}"), cx));
    for child in [LINT, TESTS, REPLAY] {
        assert!(!shown(&harness, &format!("session-row-{child}"), cx));
    }
}

fn node(id: &str) -> String {
    format!("agents-graph-node-{id}")
}

fn open_graph(harness: &Harness, cx: &mut TestAppContext) {
    open_panel(harness, cx);
    click(harness, "agents-graph-view", cx);
    settle(harness, cx, appears("agents-graph".into()));
}

fn bounds(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Bounds<gpui_kit::Pixels> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).bounds()
    })
    .unwrap()
}

/// Whether `child` hangs from `parent`: named so, one level below it.
fn hangs_from(
    harness: &Harness,
    child: &str,
    parent: &str,
    parent_name: &str,
    cx: &mut TestAppContext,
) -> bool {
    let named = label(harness, &node(child), cx)
        .is_some_and(|label| label.ends_with(&format!("delegated by {parent_name}")));
    let (child, parent) = (
        bounds(harness, &node(child), cx),
        bounds(harness, &node(parent), cx),
    );
    named && child.origin.y > parent.origin.y + parent.size.height
}

#[gpui_kit::test]
fn the_graph_shows_the_whole_tree_with_each_sub_agent_under_its_own_parent(
    cx: &mut TestAppContext,
) {
    let harness = enter(Tree::Captured, cx);
    open_graph(&harness, cx);
    settle(&harness, cx, appears(node(REPLAY)));
    assert_eq!(
        label(&harness, &node(ROOT), cx).as_deref(),
        Some("delegator, Idle")
    );
    assert!(hangs_from(&harness, LINT, ROOT, "delegator", cx));
    assert!(hangs_from(&harness, TESTS, ROOT, "delegator", cx));
    assert!(hangs_from(&harness, REPLAY, TESTS, "tests", cx));
    assert_eq!(
        bounds(&harness, &node(LINT), cx).origin.y,
        bounds(&harness, &node(TESTS), cx).origin.y
    );
    assert!(!shown(&harness, "agents-graph-empty", cx));
    assert!(!shown(&harness, "agents-main-row", cx));

    click(&harness, "agents-list-view", cx);
    settle(&harness, cx, appears("agents-main-row".into()));
    assert!(!shown(&harness, "agents-graph", cx));
}

#[gpui_kit::test]
fn a_node_opens_its_session_and_the_breadcrumb_climbs_back_to_the_root(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    open_graph(&harness, cx);
    settle(&harness, cx, appears(node(REPLAY)));
    click(&harness, &node(REPLAY), cx);
    settle(&harness, cx, labelled("transcript-title", "replay"));
    settle(&harness, cx, appears(node(REPLAY)));
    assert!(hangs_from(&harness, REPLAY, TESTS, "tests", cx));
    assert!(hangs_from(&harness, TESTS, ROOT, "delegator", cx));
    assert!(
        shown(&harness, &node(LINT), cx),
        "the whole tree, from a nested session"
    );
    click(&harness, "transcript-parent-link", cx);
    settle(&harness, cx, labelled("transcript-title", "tests"));
    click(&harness, "transcript-parent-link", cx);
    settle(&harness, cx, |harness, cx| {
        !shown(harness, "transcript-parent-link", cx)
    });
    assert!(shown(&harness, &node(REPLAY), cx));
}

#[gpui_kit::test]
fn a_root_without_sub_agents_shows_alone_and_says_so(cx: &mut TestAppContext) {
    let harness = enter(Tree::Empty, cx);
    open_graph(&harness, cx);
    settle(&harness, cx, appears("agents-graph-empty".into()));
    assert_eq!(
        label(&harness, "agents-graph-empty", cx).as_deref(),
        Some("This session has no sub-agents.")
    );
    assert!(shown(&harness, &node(ROOT), cx));
    assert!(!shown(&harness, &node(LINT), cx));
}

#[gpui_kit::test]
fn the_graph_follows_live_changes_and_new_sub_agents(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    open_graph(&harness, cx);
    settle(&harness, cx, appears(node(LINT)));
    send(
        &harness,
        ROOT,
        "session.child_session.updated",
        serde_json::json!({
            "type": "session.child_session.updated",
            "conversation_id": ROOT,
            "child_session_id": LINT,
            "child": {"id": LINT, "parent_session_id": ROOT, "busy": true},
        }),
    );
    let lint = node(LINT);
    settle(&harness, cx, move |harness, cx| {
        label(harness, &lint, cx).is_some_and(|label| label.starts_with("lint, Working"))
    });
    const DOCS: &str = "0000000000000000000000000000d0c5";
    send(
        &harness,
        ROOT,
        "session.child_session.updated",
        serde_json::json!({
            "type": "session.child_session.updated",
            "conversation_id": ROOT,
            "child_session_id": DOCS,
            "child": {"id": DOCS, "parent_session_id": ROOT, "title": "docs", "task_summary": "docs"},
        }),
    );
    settle(&harness, cx, appears(node(DOCS)));
    assert!(hangs_from(&harness, DOCS, ROOT, "delegator", cx));
}

#[gpui_kit::test]
fn zoom_in_zoom_out_and_fit_resize_the_graph(cx: &mut TestAppContext) {
    let harness = enter(Tree::Captured, cx);
    open_graph(&harness, cx);
    settle(&harness, cx, appears(node(REPLAY)));
    let fitted = bounds(&harness, &node(ROOT), cx).size.width;
    click(&harness, "agents-graph-zoom-in", cx);
    let larger = bounds(&harness, &node(ROOT), cx).size.width;
    assert!(larger > fitted * 1.1, "{larger} after {fitted}");
    click(&harness, "agents-graph-zoom-out", cx);
    click(&harness, "agents-graph-zoom-out", cx);
    assert!(bounds(&harness, &node(ROOT), cx).size.width < fitted);
    click(&harness, "agents-graph-fit", cx);
    assert_eq!(bounds(&harness, &node(ROOT), cx).size.width, fitted);
}
