//! New session: the agent, host and workspace pickers over a controlled
//! v0.24.0 server, and what holds Start back.

mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::new_session::store;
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
/// The design's omnigent-native project and its stored defaults.
const PROJECT: &str = "/v1/projects/6f6d6e6967656e742d6e617469766500";
const AGENTS: &str = "/v1/agents";
const HOSTS: &str = "/v1/hosts";
const WINDOW: (f32, f32) = (1440., 900.);

/// The captured stack's one host and the agents it ships.
const HOST: &str = "ad3cc3b10fb0407b9e267291f1753715";
const POLLY: &str = "057995d1517418e6839f51d340785dd6";
const DEBBY: &str = "eac9e787e68ae6774d77e618031c287a";
const REVIEWER: &str = "357a1b2228bb40bda21d5589c0c59d00";
const HELLO_WORLD: &str = "12f3aa5213c344c9aa2ee7671f03e410";
/// The host's home folder and the workspace beside it, as captured.
const HOME: &str = "/home/user/fixtures/spec16/home";
const WORKSPACE: &str = "/home/user/fixtures/spec16/workspace";
/// A session of the spec #10 stack, to leave New session for.
const POPULATED: &str = "e47ccd861bde40f4b722586bf3790866";

const START: &str = "composer-start";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

fn home_listing() -> String {
    format!("/v1/hosts/{HOST}/filesystem?limit=1000")
}

fn listing(path: &str) -> String {
    format!("/v1/hosts/{HOST}/filesystem{path}?limit=1000")
}

/// The captured stack: its agents, its one online host and its home.
fn stack() -> Vec<(String, &'static str)> {
    vec![
        (AGENTS.into(), "agents_list.http"),
        (HOSTS.into(), "hosts_list.http"),
        (home_listing(), "host_filesystem_home.http"),
    ]
}

fn enter(routes: &[(String, &str)], cx: &mut TestAppContext) -> Harness {
    enter_with(ENGLISH, routes, |_, _| {}, cx)
}

/// The local single-user server with the spec #10 sessions and `extra`,
/// `seed` writing to the database before the window opens.
fn enter_with(
    language: Language,
    extra: &[(String, &str)],
    seed: impl FnOnce(&Db, &ServerUrl),
    cx: &mut TestAppContext,
) -> Harness {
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
    ];
    routes.extend(support::session_routes(
        POPULATED,
        "session_snapshot_populated.http",
    ));
    routes.extend(
        extra
            .iter()
            .map(|(path, fixture)| (path.clone(), (*fixture).to_owned())),
    );
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(p, f)| (p.as_str(), f.as_str()))
        .collect();
    let server = FixtureServer::start(&routes);
    server.streams().serve(
        &format!("/v1/sessions/{POPULATED}/stream"),
        "sse_text_turn.http",
    );
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    seed(&db, &url);
    cx.update(|cx| {
        gpui_kit::init(cx);
        language.apply(cx);
    });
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

fn click(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn type_text(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    let text = text.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.input(&text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn press(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.press(&key, cx);
    })
    .unwrap();
    cx.run_until_parked();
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

fn disabled(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).disabled() == Some(true)
    })
    .unwrap()
}

fn selected(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).selected() == Some(true)
    })
    .unwrap()
}

/// What Start's tooltip says, read as assistive technology reads it.
fn hint(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.find(START).description().map(str::to_owned)
    })
    .unwrap()
}

fn draft_focused(harness: &Harness, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.find_by_label("Message the agent").focused() == Some(true)
    })
    .unwrap()
}

/// Nothing was created or sent on the server.
fn nothing_posted(harness: &Harness) {
    for request in harness.server.requests() {
        assert_eq!(request.method, "GET", "{request:?}");
    }
}

#[gpui_kit::test]
fn the_pickers_offer_the_servers_agents_and_this_machine(cx: &mut TestAppContext) {
    let harness = enter(&stack(), cx);
    assert!(
        shown(&harness, "new-session", cx),
        "New session is the landing"
    );
    assert!(selected(&harness, "nav-new-session", cx));
    assert!(!disabled(&harness, "nav-new-session", cx));

    assert_eq!(
        label(&harness, "new-session-agent", cx).as_deref(),
        Some("Polly Claude SDK")
    );
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("Host: This machine, Online")
    );
    assert_eq!(
        label(&harness, "new-session-workspace", cx),
        Some(format!("Working directory: {HOME}")),
        "a host with no recent workspace starts in its home folder"
    );

    click(&harness, "new-session-agent", cx);
    assert_eq!(
        label(&harness, &format!("new-session-agent-{POLLY}"), cx).as_deref(),
        Some("Polly")
    );
    assert_eq!(
        label(&harness, &format!("new-session-agent-{DEBBY}"), cx).as_deref(),
        Some("Debby")
    );
    assert!(selected(
        &harness,
        &format!("new-session-agent-{POLLY}"),
        cx
    ));
    assert!(
        !shown(&harness, &format!("new-session-agent-{REVIEWER}"), cx),
        "custom agents wait under Other…"
    );
    click(&harness, "new-session-agent-other", cx);
    assert_eq!(
        label(&harness, &format!("new-session-agent-{REVIEWER}"), cx).as_deref(),
        Some("Reviewer")
    );
    assert_eq!(
        label(&harness, &format!("new-session-agent-{HELLO_WORLD}"), cx).as_deref(),
        Some("Hello_world")
    );
    click(&harness, &format!("new-session-agent-{HELLO_WORLD}"), cx);
    assert!(!shown(&harness, "new-session-agent-menu", cx));
    assert_eq!(
        label(&harness, "new-session-agent", cx).as_deref(),
        Some("Hello_world")
    );

    click(&harness, "new-session-host", cx);
    assert_eq!(
        label(&harness, &format!("new-session-host-{HOST}"), cx).as_deref(),
        Some("This machine")
    );
    assert!(selected(&harness, &format!("new-session-host-{HOST}"), cx));
    assert!(!shown(&harness, "new-session-no-hosts", cx));
    nothing_posted(&harness);
}

#[gpui_kit::test]
fn start_waits_for_a_message_and_says_so(cx: &mut TestAppContext) {
    let harness = enter(&stack(), cx);
    assert!(disabled(&harness, START, cx));
    assert_eq!(
        hint(&harness, cx).as_deref(),
        Some("Enter a message to get started")
    );
    click(&harness, "composer-input", cx);
    type_text(&harness, "   ", cx);
    assert!(disabled(&harness, START, cx), "whitespace is not a message");
    type_text(&harness, "Add a stall guard", cx);
    assert!(!disabled(&harness, START, cx));
    assert_eq!(hint(&harness, cx).as_deref(), Some("Start session"));
    nothing_posted(&harness);
}

#[gpui_kit::test]
fn a_server_with_no_agents_offers_none_and_holds_start(cx: &mut TestAppContext) {
    let mut routes = stack();
    routes.retain(|(path, _)| path != AGENTS);
    let harness = enter(&routes, cx);
    harness.server.set_json(
        AGENTS,
        r#"{"object":"list","data":[],"has_more":false,"last_id":null}"#,
    );
    click(&harness, "nav-new-session", cx);
    assert_eq!(
        label(&harness, "new-session-agent", cx).as_deref(),
        Some("No agents")
    );
    click(&harness, "new-session-agent", cx);
    assert_eq!(
        label(&harness, "new-session-no-agents", cx).as_deref(),
        Some("No agents are available here.")
    );
    click(&harness, "composer-input", cx);
    type_text(&harness, "Hello", cx);
    assert!(disabled(&harness, START, cx));
    assert_eq!(
        hint(&harness, cx),
        None,
        "no agent holds Start with nothing to say"
    );
}

#[gpui_kit::test]
fn a_server_with_no_hosts_asks_for_one(cx: &mut TestAppContext) {
    let mut routes = stack();
    routes.retain(|(path, _)| path != HOSTS);
    let harness = enter(&routes, cx);
    harness.server.set_json(HOSTS, r#"{"hosts":[]}"#);
    click(&harness, "nav-new-session", cx);
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("No host selected")
    );
    assert!(disabled(&harness, "new-session-workspace", cx));
    click(&harness, "new-session-host", cx);
    assert_eq!(
        label(&harness, "new-session-no-hosts", cx).as_deref(),
        Some("No hosts connected yet.")
    );
    press(&harness, "escape", cx);
    click(&harness, "composer-input", cx);
    type_text(&harness, "Hello", cx);
    assert!(disabled(&harness, START, cx));
    assert_eq!(
        hint(&harness, cx).as_deref(),
        Some("Please choose a host and working directory")
    );
}

#[gpui_kit::test]
fn connect_new_host_shows_the_command_for_this_server(cx: &mut TestAppContext) {
    let mut routes = stack();
    routes.retain(|(path, _)| path != HOSTS);
    let harness = enter(&routes, cx);
    harness.server.set_json(HOSTS, r#"{"hosts":[]}"#);
    click(&harness, "nav-new-session", cx);
    click(&harness, "new-session-host", cx);
    assert_eq!(
        label(&harness, "new-session-connect-host", cx).as_deref(),
        Some("Connect new host")
    );
    click(&harness, "new-session-connect-host", cx);
    assert!(
        !shown(&harness, "new-session-connect-host", cx),
        "the menu closes"
    );
    let command = format!("omni host --server '{}'", harness.server.origin());
    assert_eq!(
        label(&harness, "connect-host-command", cx).as_deref(),
        Some(command.as_str())
    );
    assert_eq!(
        label(&harness, "connect-host-copy", cx).as_deref(),
        Some("Copy command")
    );
    click(&harness, "connect-host-copy", cx);
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(command.as_str()));
    assert_eq!(
        label(&harness, "connect-host-copy", cx).as_deref(),
        Some("Copied")
    );
    click(&harness, "connect-host-close", cx);
    assert!(!shown(&harness, "connect-host-command", cx));
}

#[gpui_kit::test]
fn an_offline_host_holds_start(cx: &mut TestAppContext) {
    let routes = vec![
        (AGENTS.to_owned(), "agents_list.http"),
        (HOSTS.to_owned(), "hosts_list_offline.http"),
    ];
    let harness = enter_with(
        ENGLISH,
        &routes,
        |db, server| {
            store::set_last_host(db, server, HOST).unwrap();
            store::add_recent(db, server, HOST, WORKSPACE).unwrap();
        },
        cx,
    );
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("Host: linux, Offline"),
        "the host picked last stays picked while it is offline"
    );
    click(&harness, "composer-input", cx);
    type_text(&harness, "Hello", cx);
    assert!(disabled(&harness, START, cx));
    assert_eq!(
        hint(&harness, cx).as_deref(),
        Some("Selected host is unavailable. Reconnect it or choose another host.")
    );
    click(&harness, "new-session-host", cx);
    assert!(disabled(&harness, &format!("new-session-host-{HOST}"), cx));
    assert!(!shown(&harness, "new-session-no-hosts", cx));
}

#[gpui_kit::test]
fn with_no_host_picked_an_offline_one_folds_under_its_toggle(cx: &mut TestAppContext) {
    let routes = vec![
        (AGENTS.to_owned(), "agents_list.http"),
        (HOSTS.to_owned(), "hosts_list_offline.http"),
    ];
    let harness = enter(&routes, cx);
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("No host selected")
    );
    click(&harness, "new-session-host", cx);
    assert_eq!(
        label(&harness, "new-session-no-hosts", cx).as_deref(),
        Some("No hosts online.")
    );
    assert_eq!(
        label(&harness, "new-session-offline-hosts", cx).as_deref(),
        Some("Offline hosts (1)")
    );
    assert!(!shown(&harness, &format!("new-session-host-{HOST}"), cx));
    click(&harness, "new-session-offline-hosts", cx);
    assert!(shown(&harness, &format!("new-session-host-{HOST}"), cx));
}

#[gpui_kit::test]
fn a_host_coming_back_is_read_again(cx: &mut TestAppContext) {
    let harness = enter(&stack(), cx);
    harness
        .server
        .set_route(HOSTS, &["hosts_list_offline.http"]);
    for _ in 0..5000 {
        cx.run_until_parked();
        if harness.server.updates().open() == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    harness
        .server
        .updates()
        .send(r#"{"type": "hosts_changed"}"#);
    for _ in 0..5000 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        if label(&harness, "new-session-host", cx).as_deref() == Some("Host: linux, Offline") {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!(
        "the hosts were not read again: {:?}",
        label(&harness, "new-session-host", cx)
    );
}

#[gpui_kit::test]
fn a_folder_confirmed_in_the_dialog_becomes_the_workspace_but_not_a_recent(
    cx: &mut TestAppContext,
) {
    let mut routes = stack();
    routes.push((listing(HOME), "host_filesystem_home.http"));
    routes.push((listing(WORKSPACE), "host_filesystem_workspace.http"));
    let harness = enter(&routes, cx);
    click(&harness, "new-session-workspace", cx);
    assert!(
        !shown(&harness, "new-session-recent-0", cx),
        "no recent workspace yet"
    );
    click(&harness, "new-session-open-folder", cx);
    assert!(shown(&harness, "folder-picker", cx));
    assert!(
        !shown(&harness, "folder-entry-.git", cx),
        "dot entries stay hidden"
    );
    click(&harness, "folder-search", cx);
    type_text(&harness, WORKSPACE, cx);
    press(&harness, "enter", cx);
    assert!(!shown(&harness, "folder-error", cx));
    click(&harness, "folder-confirm", cx);
    assert!(!shown(&harness, "folder-picker", cx));
    assert_eq!(
        label(&harness, "new-session-workspace", cx),
        Some(format!("Working directory: {WORKSPACE}"))
    );
    click(&harness, "new-session-workspace", cx);
    assert!(
        !shown(&harness, "new-session-recent-0", cx),
        "only a started session joins Recents (decision O16-3)"
    );
    click(&harness, "new-session-workspace", cx);

    // #80 records the workspace once its create succeeds.
    record_created(&harness, WORKSPACE, cx);
    click(&harness, "new-session-workspace", cx);
    assert_eq!(
        label(&harness, "new-session-recent-0", cx).as_deref(),
        Some(WORKSPACE)
    );
    assert!(selected(&harness, "new-session-recent-0", cx));
}

/// What #80 does once a session started: records its workspace.
fn record_created(harness: &Harness, path: &str, cx: &mut TestAppContext) {
    harness.shell.update(cx, |shell, cx| {
        let page = shell.new_session_page().expect("New session").clone();
        page.update(cx, |page, cx| page.record_created_workspace(HOST, path, cx));
    });
    cx.run_until_parked();
}

/// The message box's placeholder, as assistive technology reads it.
fn placeholder(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|found| found.visible())
            .find_map(|found| found.placeholder().map(str::to_owned))
    })
    .unwrap()
}

#[gpui_kit::test]
fn new_session_in_a_project_seeds_its_defaults_and_names_it(cx: &mut TestAppContext) {
    let mut routes = stack();
    routes.push((PROJECTS.into(), "synthetic_design_projects.http"));
    routes.push((
        PROJECT.into(),
        "synthetic_new_session_project_captured_host.http",
    ));
    routes.push((listing(WORKSPACE), "host_filesystem_workspace.http"));
    let harness = enter(&routes, cx);
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some("Describe a task to start a new session…")
    );
    assert_eq!(
        label(&harness, "new-session-agent", cx).as_deref(),
        Some("Polly Claude SDK")
    );

    click(&harness, "project-new-session-omnigent-native", cx);
    assert!(shown(&harness, "new-session", cx));
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some("Start a new session in omnigent-native")
    );
    assert_eq!(
        label(&harness, "new-session-workspace", cx),
        Some(format!("Working directory: {WORKSPACE}"))
    );
    assert_eq!(
        label(&harness, "new-session-agent", cx).as_deref(),
        Some("Debby Claude SDK")
    );
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("Host: This machine, Online")
    );
    assert_eq!(harness.server.requests_to(PROJECT).len(), 1);

    // Plain New session leaves the project.
    click(&harness, "nav-new-session", cx);
    assert_eq!(
        placeholder(&harness, cx).as_deref(),
        Some("Describe a task to start a new session…")
    );
}

#[gpui_kit::test]
fn a_missing_folder_says_so(cx: &mut TestAppContext) {
    let mut routes = stack();
    routes.push((listing(HOME), "host_filesystem_home.http"));
    routes.push((listing("/nonexistent/dir"), "host_filesystem_missing.http"));
    let harness = enter(&routes, cx);
    click(&harness, "new-session-workspace", cx);
    click(&harness, "new-session-open-folder", cx);
    click(&harness, "folder-search", cx);
    type_text(&harness, "/nonexistent/dir", cx);
    press(&harness, "enter", cx);
    assert_eq!(
        label(&harness, "folder-error", cx).as_deref(),
        Some("/nonexistent/dir doesn't exist on this host (or isn't a directory).")
    );
    assert!(disabled(&harness, "folder-confirm", cx));
}

#[gpui_kit::test]
fn new_session_comes_back_from_an_open_session(cx: &mut TestAppContext) {
    let harness = enter(&stack(), cx);
    click(&harness, &format!("session-row-{POPULATED}"), cx);
    assert!(!shown(&harness, "new-session", cx));
    assert!(!selected(&harness, "nav-new-session", cx));
    click(&harness, "nav-new-session", cx);
    assert!(shown(&harness, "new-session", cx));
    assert!(selected(&harness, "nav-new-session", cx));
    assert!(draft_focused(&harness, cx));

    click(&harness, &format!("session-row-{POPULATED}"), cx);
    press(&harness, "ctrl-n", cx);
    assert!(shown(&harness, "new-session", cx), "File > New Session");
}

#[gpui_kit::test]
fn new_session_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_with(ARABIC, &stack(), |_, _| {}, cx);
    assert_eq!(hint(&harness, cx).as_deref(), Some("اكتب رسالة للبدء"));
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("المضيف: هذا الجهاز، متصل")
    );
}

/// The session the captured create named.
const CREATED: &str = "1416087220204eeaa035c217528b8919";
const CREATE: &str = "/v1/sessions";
const PROMPT: &str = "Summarize the notes folder";

fn events_path(id: &str) -> String {
    format!("/v1/sessions/{id}/events")
}

/// The stack, with `create` answering `POST /v1/sessions` and the created
/// session ready to open and take its first message.
fn create_stack(create: &'static str) -> Vec<(String, &'static str)> {
    let mut routes = stack();
    routes.push((CREATE.into(), create));
    routes.push((
        support::slim_path(CREATED),
        "synthetic_slim_session_snapshot_empty.http",
    ));
    routes.push((
        support::newest_page_path(CREATED),
        "synthetic_items_session_snapshot_empty.http",
    ));
    routes.push((events_path(CREATED), "first_message_202.http"));
    routes
}

fn enter_creating(create: &'static str, cx: &mut TestAppContext) -> Harness {
    let harness = enter(&create_stack(create), cx);
    harness.server.streams().serve(
        &format!("/v1/sessions/{CREATED}/stream"),
        "sse_text_turn.http",
    );
    harness
}

/// Lets the server threads run in real time until `done` holds.
fn settle(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..4000 {
        cx.executor()
            .advance_clock(omnigent_native::sessions::LIVE_POLL);
        cx.run_until_parked();
        if done(harness, cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("did not settle");
}

fn creates(harness: &Harness) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(CREATE)
        .into_iter()
        .filter(|request| request.method == "POST")
        .map(|request| serde_json::from_str(&request.body).expect("JSON body"))
        .collect()
}

fn first_messages(harness: &Harness) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(&events_path(CREATED))
        .into_iter()
        .map(|request| serde_json::from_str(&request.body).expect("JSON body"))
        .collect()
}

/// The token the one create sent.
fn token(harness: &Harness) -> String {
    let creates = creates(harness);
    assert_eq!(creates.len(), 1, "{creates:?}");
    creates[0]["labels"]["omnigent.client_create_token"]
        .as_str()
        .expect("token label")
        .to_owned()
}

/// The captured push of the created row, carrying `token` and naming `id`.
fn pushed_row(token: &str, id: &str) -> String {
    let frame = &support::ws_frames("ws_create_ok.jsonl")[0];
    let mut frame: serde_json::Value = serde_json::from_str(frame).expect("frame");
    let row = &mut frame["items"][0];
    row["id"] = id.into();
    row["labels"]["omnigent.client_create_token"] = token.into();
    frame.to_string()
}

/// The visible message box's text.
fn draft(harness: &Harness, cx: &mut TestAppContext) -> String {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|found| found.visible() && found.label() == Some("Message the agent"))
            .find_map(|found| found.value().map(str::to_owned))
            .unwrap_or_default()
    })
    .unwrap()
}

fn toasts(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| {
                text.path()
                    .iter()
                    .any(|id| format!("{id:?}").contains("session-toast"))
            })
            .map(|text| text.text().to_owned())
            .collect()
    })
    .unwrap()
}

fn start(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    click(harness, "composer-input", cx);
    type_text(harness, text, cx);
    click(harness, START, cx);
}

#[gpui_kit::test]
fn start_shows_the_session_at_once_then_opens_it_and_sends_the_message(cx: &mut TestAppContext) {
    let harness = enter_creating("create_personal_host_201.http", cx);
    let gate = harness.server.hold(CREATE);
    start(&harness, PROMPT, cx);
    press(&harness, "enter", cx);
    settle(&harness, cx, |harness, _| {
        gate.waiting() && !creates(harness).is_empty()
    });

    let token = token(&harness);
    let sent = &creates(&harness)[0];
    assert_eq!(sent["agent_id"], POLLY);
    assert_eq!(sent["host_id"], HOST);
    assert_eq!(sent["workspace"], HOME);
    assert_eq!(token.len(), 32);
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));

    let temp = format!("session-row-temp:{token}");
    assert!(!shown(&harness, "new-session", cx));
    assert!(shown(&harness, &temp, cx), "the italic row shows at once");
    assert!(selected(&harness, &temp, cx));
    assert!(!selected(&harness, "nav-new-session", cx));
    assert!(shown(&harness, "composer-workspace", cx));
    assert_eq!(
        label(&harness, "composer-workspace-dir", cx),
        Some(format!("Working directory: {HOME}"))
    );
    assert_eq!(
        label(&harness, "pending-prompt", cx).as_deref(),
        Some(PROMPT)
    );
    assert!(shown(&harness, "transcript-working", cx));
    assert!(disabled(&harness, "transcript-actions", cx));
    assert!(first_messages(&harness).is_empty());

    gate.release();
    settle(&harness, cx, |harness, _| {
        !first_messages(harness).is_empty()
    });
    let message = &first_messages(&harness)[0];
    assert_eq!(message["type"], "message");
    assert_eq!(message["data"]["content"][0]["text"], PROMPT);
    assert!(message["data"]["stable_id"].as_str().is_some());
    assert!(!shown(&harness, &temp, cx));
    assert!(selected(&harness, &format!("session-row-{CREATED}"), cx));
    assert!(!shown(&harness, "transcript-pending", cx));
    assert_eq!(
        label(&harness, &format!("session-row-{CREATED}"), cx).as_deref(),
        Some(PROMPT),
        "the prompt names the session until the server does"
    );
    assert_eq!(
        label(&harness, "transcript-title", cx).as_deref(),
        Some(PROMPT)
    );
    assert_eq!(creates(&harness).len(), 1, "one create for two Starts");

    click(&harness, "nav-new-session", cx);
    assert_eq!(draft(&harness, cx), "");
    click(&harness, "new-session-workspace", cx);
    assert_eq!(
        label(&harness, "new-session-recent-0", cx).as_deref(),
        Some(HOME),
        "a started session's workspace joins Recents"
    );
}

#[gpui_kit::test]
fn a_pushed_row_with_the_token_opens_the_session_before_the_answer(cx: &mut TestAppContext) {
    let harness = enter_creating("create_personal_host_201.http", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.updates().open() > 0
    });
    let gate = harness.server.hold(CREATE);
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, _| {
        gate.waiting() && !creates(harness).is_empty()
    });
    let token = token(&harness);

    harness.server.updates().send(&pushed_row(&token, CREATED));
    settle(&harness, cx, |harness, _| {
        !first_messages(harness).is_empty()
    });
    assert!(gate.waiting(), "the answer is still on its way");
    assert!(!shown(&harness, &format!("session-row-temp:{token}"), cx));
    assert!(selected(&harness, &format!("session-row-{CREATED}"), cx));

    gate.release();
    settle(&harness, cx, |_, _| !gate.waiting());
    for _ in 0..20 {
        settle(&harness, cx, |_, _| true);
    }
    assert_eq!(
        first_messages(&harness).len(),
        1,
        "the late answer sends nothing"
    );
    assert_eq!(creates(&harness).len(), 1);
}

#[gpui_kit::test]
fn a_refused_start_gives_the_draft_back_and_shows_the_servers_words(cx: &mut TestAppContext) {
    let harness = enter_creating("create_workspace_missing_400.http", cx);
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "new-session", cx)
    });
    let token = token(&harness);
    assert!(!shown(&harness, &format!("session-row-temp:{token}"), cx));
    assert_eq!(draft(&harness, cx), PROMPT);
    assert!(!disabled(&harness, START, cx));
    assert_eq!(
        toasts(&harness, cx),
        [
            "workspace path does not exist on host 'linux': /home/user/fixtures/spec16/workspace/no-such-folder"
        ]
    );
    assert!(first_messages(&harness).is_empty());
}

#[gpui_kit::test]
fn a_refusal_without_a_message_names_its_status(cx: &mut TestAppContext) {
    let harness = enter_creating("synthetic_502_unreadable_body.http", cx);
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "new-session", cx)
    });
    assert_eq!(
        toasts(&harness, cx),
        ["Couldn't create the session (HTTP 502)."]
    );
    assert_eq!(draft(&harness, cx), PROMPT);
}

#[gpui_kit::test]
fn a_lost_answer_keeps_the_session_waiting_and_never_asks_again(cx: &mut TestAppContext) {
    let harness = enter_creating("synthetic_not_http.http", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.updates().open() > 0
    });
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "pending-unconfirmed", cx)
    });
    let token = token(&harness);
    let temp = format!("session-row-temp:{token}");
    assert!(selected(&harness, &temp, cx));
    assert!(toasts(&harness, cx).is_empty());

    harness.server.updates().send(&pushed_row(&token, CREATED));
    settle(&harness, cx, |harness, _| {
        !first_messages(harness).is_empty()
    });
    assert!(!shown(&harness, &temp, cx));
    assert!(selected(&harness, &format!("session-row-{CREATED}"), cx));
    assert_eq!(creates(&harness).len(), 1, "never sent again");
}

#[gpui_kit::test]
fn a_start_left_unconfirmed_can_be_given_up(cx: &mut TestAppContext) {
    let harness = enter_creating("synthetic_not_http.http", cx);
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "pending-unconfirmed", cx)
    });
    let token = token(&harness);
    click(&harness, "pending-discard", cx);
    assert!(shown(&harness, "new-session", cx));
    assert!(!shown(&harness, &format!("session-row-temp:{token}"), cx));
    assert_eq!(draft(&harness, cx), PROMPT);
    assert_eq!(creates(&harness).len(), 1);
}

/// The captured mine listing with a row carrying `token` and naming `id`
/// on top, as a list read after the session was created.
fn listing_with_created(token: &str, id: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0/sessions_mine_transcripts.http");
    let raw = std::fs::read_to_string(path).expect("listing fixture");
    let body = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"));
    let mut page: serde_json::Value =
        serde_json::from_str(body.expect("a head and a body").1).expect("listing JSON");
    let frame: serde_json::Value = serde_json::from_str(&pushed_row(token, id)).expect("frame");
    let rows = page["data"].as_array_mut().expect("listed rows");
    rows.insert(0, frame["items"][0].clone());
    page.to_string()
}

#[gpui_kit::test]
fn a_second_start_while_one_is_unresolved_creates_nothing(cx: &mut TestAppContext) {
    let harness = enter_creating("create_personal_host_201.http", cx);
    let gate = harness.server.hold(CREATE);
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, _| {
        gate.waiting() && !creates(harness).is_empty()
    });
    click(&harness, "nav-new-session", cx);
    start(&harness, "A second task", cx);
    assert!(shown(&harness, "new-session", cx));
    assert_eq!(draft(&harness, cx), "A second task", "the draft stays");
    gate.release();
    settle(&harness, cx, |harness, _| {
        !first_messages(harness).is_empty()
    });
    assert_eq!(creates(&harness).len(), 1);
}

#[gpui_kit::test]
fn a_list_read_after_reconnecting_finds_an_unconfirmed_start(cx: &mut TestAppContext) {
    let harness = enter_creating("synthetic_not_http.http", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.updates().open() > 0
    });
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "pending-unconfirmed", cx)
    });
    let token = token(&harness);
    harness
        .server
        .set_json(MINE, &listing_with_created(&token, CREATED));
    harness.server.updates().close(1012);
    settle(&harness, cx, |harness, _| {
        !first_messages(harness).is_empty()
    });
    assert!(selected(&harness, &format!("session-row-{CREATED}"), cx));
    assert!(!shown(&harness, &format!("session-row-temp:{token}"), cx));
    assert_eq!(creates(&harness).len(), 1, "never sent again");
}

#[gpui_kit::test]
fn a_first_message_that_fails_keeps_the_started_session(cx: &mut TestAppContext) {
    let mut routes = create_stack("create_personal_host_201.http");
    routes.retain(|(path, _)| *path != events_path(CREATED));
    routes.push((events_path(CREATED), "send_runner_unavailable_503.http"));
    let harness = enter(&routes, cx);
    harness.server.streams().serve(
        &format!("/v1/sessions/{CREATED}/stream"),
        "sse_text_turn.http",
    );
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "transcript-send-failed-0", cx)
    });
    assert_eq!(
        label(&harness, "transcript-send-failed-0", cx).as_deref(),
        Some("The session's runner isn't connected to the server.")
    );
    assert!(selected(&harness, &format!("session-row-{CREATED}"), cx));
    assert!(!shown(&harness, "new-session", cx));
    assert_eq!(creates(&harness).len(), 1);
}

#[gpui_kit::test]
fn the_header_takes_the_title_the_server_gives_the_new_session(cx: &mut TestAppContext) {
    let harness = enter_creating("create_personal_host_201.http", cx);
    settle(&harness, cx, |harness, _| {
        harness.server.updates().open() > 0
    });
    start(&harness, PROMPT, cx);
    settle(&harness, cx, |harness, _| {
        !first_messages(harness).is_empty()
    });
    let token = token(&harness);
    let mut frame: serde_json::Value =
        serde_json::from_str(&pushed_row(&token, CREATED)).expect("frame");
    frame["items"][0]["title"] = "Notes folder summary".into();
    frame["items"][0]["updated_at"] = 1_897_269_999.into();
    harness.server.updates().send(&frame.to_string());
    settle(&harness, cx, |harness, cx| {
        label(harness, "transcript-title", cx).as_deref() == Some("Notes folder summary")
    });
}
