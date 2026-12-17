//! Starting a session in a Git worktree (spec #28): the branch chip and
//! its popover over a controlled v0.24.0 server, what the create sends,
//! and what a refusal leaves behind.

mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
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
const AGENTS: &str = "/v1/agents";
const HOSTS: &str = "/v1/hosts";
const WINDOW: (f32, f32) = (1440., 900.);

/// The captured stack's one host and the agents it ships.
const HOST: &str = "ad3cc3b10fb0407b9e267291f1753715";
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
    _shell: Entity<AppShell>,
}

fn home_listing() -> String {
    format!("/v1/hosts/{HOST}/filesystem?limit=1000")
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
        _shell: shell,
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

/// Nothing was created or sent on the server.
fn nothing_posted(harness: &Harness) {
    for request in harness.server.requests() {
        assert_eq!(request.method, "GET", "{request:?}");
    }
}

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

/// The home folder's repository and its linked worktrees, as listed.
const LINKED: [&str; 4] = [
    "existing-one",
    "feature-login-redirect",
    "worktree-1a2b3c4d",
    "worktree-5e6f7a8b",
];
const CHIP: &str = "new-session-branch";
const NAME: &str = "new-session-branch-input";
const BASE: &str = "new-session-base-input";

fn worktrees_path(path: &str) -> String {
    let query: String = url::form_urlencoded::byte_serialize(path.as_bytes()).collect();
    format!("/v1/hosts/{HOST}/worktrees?path={query}")
}

fn linked(name: &str) -> String {
    format!("{HOME}-worktrees/{name}")
}

/// The create stack with the home folder a Git repository.
fn git_stack(create: &'static str) -> Vec<(String, &'static str)> {
    let mut routes = create_stack(create);
    routes.push((worktrees_path(HOME), "synthetic_host_worktrees_home.http"));
    // A linked worktree lists its whole repository too
    // (host_worktrees_linked.http).
    for name in LINKED {
        routes.push((
            worktrees_path(&linked(name)),
            "synthetic_host_worktrees_home.http",
        ));
    }
    routes
}

fn enter_git(create: &'static str, cx: &mut TestAppContext) -> Harness {
    let harness = enter(&git_stack(create), cx);
    harness.server.streams().serve(
        &format!("/v1/sessions/{CREATED}/stream"),
        "sse_text_turn.http",
    );
    harness
}

fn value(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .and_then(|found| found.value().map(str::to_owned))
    })
    .unwrap()
}

fn description(harness: &Harness, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window
            .find(SharedString::from(id.clone()))
            .description()
            .map(str::to_owned)
    })
    .unwrap()
}

fn checked(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.find(SharedString::from(id.clone())).checked() == Some(true)
    })
    .unwrap()
}

/// Lets the worktree listing come in.
fn listed(harness: &Harness, cx: &mut TestAppContext) {
    settle(harness, cx, |harness, cx| !disabled(harness, CHIP, cx));
}

/// Types `text` into the field `id` of the open popover.
fn fill(harness: &Harness, id: &str, text: &str, cx: &mut TestAppContext) {
    click(harness, id, cx);
    type_text(harness, text, cx);
}

/// Writes the message, then closes any menu over the page.
fn write(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "composer-input", cx);
    type_text(harness, PROMPT, cx);
}

/// Start, with the popover closed first by a click outside it.
fn start_now(harness: &Harness, cx: &mut TestAppContext) {
    if shown(harness, "new-session-worktree-menu", cx) {
        click(harness, START, cx);
    }
    click(harness, START, cx);
    settle(harness, cx, |harness, _| !creates(harness).is_empty());
}

fn git(harness: &Harness) -> serde_json::Value {
    let creates = creates(harness);
    assert_eq!(creates.len(), 1, "{creates:?}");
    creates[0]
        .get("git")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

#[gpui_kit::test]
fn a_git_folder_offers_no_worktree_its_linked_worktrees_and_new(cx: &mut TestAppContext) {
    let harness = enter_git("create_personal_host_201.http", cx);
    listed(&harness, cx);
    assert_eq!(
        label(&harness, CHIP, cx).as_deref(),
        Some("Create or select a worktree from main repository branch: main")
    );
    click(&harness, CHIP, cx);
    assert!(shown(&harness, "new-session-worktree-menu", cx));
    assert!(checked(&harness, "new-session-no-worktree-radio", cx));
    for (at, name) in LINKED.iter().enumerate() {
        assert_eq!(
            label(&harness, &format!("new-session-worktree-{at}-radio"), cx),
            Some(format!("Use worktree {name}"))
        );
        assert!(!checked(
            &harness,
            &format!("new-session-worktree-{at}-radio"),
            cx
        ));
    }
    assert!(
        !shown(&harness, "new-session-worktree-4", cx),
        "the main checkout is not listed"
    );
    assert!(shown(&harness, NAME, cx));
    assert!(!shown(&harness, BASE, cx), "the base waits for a name");
    assert!(!shown(&harness, "new-session-existing-branch", cx));
}

#[gpui_kit::test]
fn a_generated_name_is_editable_and_starts_a_new_worktree_without_a_base(cx: &mut TestAppContext) {
    let harness = enter_git("create_personal_host_201.http", cx);
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    click(&harness, "new-session-branch-generate", cx);
    let generated = value(&harness, NAME, cx).expect("a generated name");
    let hex = generated
        .strip_prefix("worktree-")
        .expect("worktree- prefix");
    assert_eq!(hex.len(), 8);
    assert!(
        hex.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert_eq!(
        label(&harness, CHIP, cx),
        Some(format!("New auto-generated worktree branch: {generated}"))
    );
    assert!(shown(&harness, BASE, cx));

    type_text(&harness, "-login", cx);
    let edited = format!("{generated}-login");
    assert_eq!(value(&harness, NAME, cx), Some(edited.clone()));
    assert_eq!(
        label(&harness, CHIP, cx),
        Some(format!("New worktree branch: {edited}"))
    );
    start_now(&harness, cx);
    assert_eq!(git(&harness), serde_json::json!({ "branch_name": edited }));
    assert_eq!(creates(&harness)[0]["workspace"], HOME);
}

#[gpui_kit::test]
fn a_base_goes_with_the_new_branch(cx: &mut TestAppContext) {
    let harness = enter_git("create_personal_host_201.http", cx);
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    fill(&harness, NAME, "feature/login", cx);
    fill(&harness, BASE, "main", cx);
    start_now(&harness, cx);
    assert_eq!(
        git(&harness),
        serde_json::json!({ "branch_name": "feature/login", "base_branch": "main" })
    );
}

#[gpui_kit::test]
fn an_existing_branch_is_checked_out_without_a_base(cx: &mut TestAppContext) {
    let harness = enter_git("create_personal_host_201.http", cx);
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    fill(&harness, NAME, "existing-one", cx);
    fill(&harness, BASE, "main", cx);
    click(&harness, "new-session-existing-branch", cx);
    assert!(checked(&harness, "new-session-existing-branch", cx));
    assert!(
        !shown(&harness, BASE, cx),
        "an existing branch takes no base"
    );
    assert_eq!(
        label(&harness, CHIP, cx).as_deref(),
        Some("Existing branch in a new worktree: existing-one")
    );
    start_now(&harness, cx);
    assert_eq!(
        git(&harness),
        serde_json::json!({ "branch_name": "existing-one", "existing_branch": true })
    );
}

#[gpui_kit::test]
fn a_linked_worktree_starts_in_its_reported_path_on_its_branch(cx: &mut TestAppContext) {
    let harness = enter_git("create_personal_host_201.http", cx);
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    click(&harness, "new-session-worktree-1", cx);
    assert!(!shown(&harness, "new-session-worktree-menu", cx));
    assert_eq!(
        label(&harness, CHIP, cx).as_deref(),
        Some("Existing worktree branch: renamed-by-hand"),
        "the branch the host reported, not one made from the folder's name"
    );
    assert_eq!(
        label(&harness, "new-session-workspace", cx),
        Some(format!(
            "Working directory: {}",
            linked("feature-login-redirect")
        ))
    );
    click(&harness, CHIP, cx);
    assert!(checked(&harness, "new-session-worktree-1-radio", cx));
    assert!(!checked(&harness, "new-session-no-worktree-radio", cx));
    start_now(&harness, cx);
    let sent = &creates(&harness)[0];
    assert_eq!(sent["workspace"], linked("feature-login-redirect"));
    assert_eq!(
        sent["git"],
        serde_json::json!({ "branch_name": "renamed-by-hand", "existing_worktree": true })
    );
}

#[gpui_kit::test]
fn no_worktree_goes_back_to_the_main_checkout_and_asks_for_none(cx: &mut TestAppContext) {
    let harness = enter_git("create_personal_host_201.http", cx);
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    click(&harness, "new-session-worktree-0", cx);
    click(&harness, CHIP, cx);
    fill(&harness, NAME, "throwaway", cx);
    click(&harness, "new-session-no-worktree", cx);
    assert_eq!(
        label(&harness, "new-session-workspace", cx),
        Some(format!("Working directory: {HOME}"))
    );
    click(&harness, CHIP, cx);
    assert!(checked(&harness, "new-session-no-worktree-radio", cx));
    assert_eq!(
        value(&harness, NAME, cx).as_deref(),
        Some(""),
        "New is cleared"
    );
    start_now(&harness, cx);
    let sent = &creates(&harness)[0];
    assert_eq!(sent["workspace"], HOME);
    assert!(sent.get("git").is_none(), "{sent}");
}

#[gpui_kit::test]
fn a_folder_outside_git_turns_the_chip_off(cx: &mut TestAppContext) {
    let mut routes = create_stack("create_personal_host_201.http");
    routes.push((
        worktrees_path(HOME),
        "synthetic_host_worktrees_home_not_git_400.http",
    ));
    let harness = enter(&routes, cx);
    settle(&harness, cx, |harness, _| {
        !harness.server.requests_to(&worktrees_path(HOME)).is_empty()
    });
    for _ in 0..20 {
        settle(&harness, cx, |_, _| true);
    }
    assert!(disabled(&harness, CHIP, cx));
    assert_eq!(
        description(&harness, CHIP, cx).as_deref(),
        Some("Choose a Git working directory to use worktrees")
    );
    write(&harness, cx);
    click(&harness, CHIP, cx);
    assert!(!shown(&harness, "new-session-worktree-menu", cx));
    assert!(!disabled(&harness, START, cx), "No worktree still starts");
    start_now(&harness, cx);
    assert!(creates(&harness)[0].get("git").is_none());
}

#[gpui_kit::test]
fn an_offline_host_turns_the_chip_off_and_says_why(cx: &mut TestAppContext) {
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
    assert!(disabled(&harness, CHIP, cx));
    assert_eq!(
        description(&harness, CHIP, cx).as_deref(),
        Some("Worktrees are unavailable while the host is offline.")
    );
    assert!(
        harness
            .server
            .requests_to(&worktrees_path(WORKSPACE))
            .is_empty(),
        "an offline host is not asked"
    );
}

#[gpui_kit::test]
fn a_host_lost_before_start_holds_the_worktree_and_start(cx: &mut TestAppContext) {
    let harness = enter_git("create_personal_host_201.http", cx);
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    fill(&harness, NAME, "feature/login", cx);
    click(&harness, START, cx);
    harness
        .server
        .set_route(HOSTS, &["hosts_list_offline.http"]);
    settle(&harness, cx, |harness, _| {
        harness.server.updates().open() == 1
    });
    harness
        .server
        .updates()
        .send(r#"{"type": "hosts_changed"}"#);
    settle(&harness, cx, |harness, cx| disabled(harness, CHIP, cx));
    assert_eq!(
        description(&harness, CHIP, cx).as_deref(),
        Some("Worktrees are unavailable while the host is offline.")
    );
    assert!(disabled(&harness, START, cx));
    assert_eq!(
        hint(&harness, cx).as_deref(),
        Some("Selected host is unavailable. Reconnect it or choose another host.")
    );
    assert_eq!(
        label(&harness, CHIP, cx).as_deref(),
        Some("New worktree branch: feature/login"),
        "the branch is kept"
    );
    nothing_posted(&harness);
}

/// A worktree start the server refuses with `fixture`: its words show,
/// the draft and the branch come back, and no session is left.
fn refused(
    fixture: &'static str,
    name: &str,
    base: Option<&str>,
    existing: bool,
    said: &str,
    cx: &mut TestAppContext,
) {
    let harness = enter_git(fixture, cx);
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    fill(&harness, NAME, name, cx);
    if let Some(base) = base {
        fill(&harness, BASE, base, cx);
    }
    if existing {
        click(&harness, "new-session-existing-branch", cx);
    }
    start_now(&harness, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "new-session", cx)
    });
    let token = token(&harness);
    assert!(!shown(&harness, &format!("session-row-temp:{token}"), cx));
    assert!(!shown(&harness, &format!("session-row-{CREATED}"), cx));
    assert_eq!(toasts(&harness, cx), [said]);
    assert_eq!(draft(&harness, cx), PROMPT);
    click(&harness, CHIP, cx);
    assert_eq!(value(&harness, NAME, cx).as_deref(), Some(name));
    if let Some(base) = base {
        assert_eq!(value(&harness, BASE, cx).as_deref(), Some(base));
    }
    assert_eq!(
        checked(&harness, "new-session-existing-branch", cx),
        existing
    );
    assert!(first_messages(&harness).is_empty());
}

#[gpui_kit::test]
fn an_invalid_name_shows_the_servers_words_and_keeps_the_draft(cx: &mut TestAppContext) {
    refused(
        "create_worktree_invalid_name_400.http",
        "bad..name",
        None,
        false,
        "branch name must not contain '..': 'bad..name'",
        cx,
    );
}

#[gpui_kit::test]
fn a_taken_name_is_refused_not_turned_into_the_existing_branch(cx: &mut TestAppContext) {
    refused(
        "create_worktree_duplicate_400.http",
        "feature/login-redirect",
        None,
        false,
        "worktree creation failed: a branch named 'feature/login-redirect' already exists; choose a different branch name",
        cx,
    );
}

#[gpui_kit::test]
fn a_missing_base_is_refused_with_the_branch_kept(cx: &mut TestAppContext) {
    refused(
        "create_worktree_missing_base_400.http",
        "feature/new",
        Some("no-such-base"),
        false,
        "worktree creation failed: base branch does not exist: no-such-base",
        cx,
    );
}

#[gpui_kit::test]
fn a_missing_existing_branch_is_refused(cx: &mut TestAppContext) {
    refused(
        "create_worktree_existing_missing_400.http",
        "no-such-branch",
        None,
        true,
        "worktree creation failed: branch 'no-such-branch' does not exist; cannot recreate its worktree",
        cx,
    );
}

#[gpui_kit::test]
fn a_started_worktree_session_opens_in_the_servers_workspace(cx: &mut TestAppContext) {
    let mut routes = git_stack("synthetic_create_worktree_201.http");
    for (path, fixture) in &mut routes {
        if *path == support::slim_path(CREATED) {
            *fixture = "synthetic_slim_session_snapshot_worktree.http";
        }
    }
    let harness = enter(&routes, cx);
    harness.server.streams().serve(
        &format!("/v1/sessions/{CREATED}/stream"),
        "sse_text_turn.http",
    );
    listed(&harness, cx);
    write(&harness, cx);
    click(&harness, CHIP, cx);
    fill(&harness, NAME, "worktree-1a2b3c4d", cx);
    start_now(&harness, cx);
    settle(&harness, cx, |harness, _| {
        !first_messages(harness).is_empty()
    });
    assert!(selected(&harness, &format!("session-row-{CREATED}"), cx));
    assert_eq!(
        label(&harness, "composer-workspace-dir", cx),
        Some(format!(
            "Working directory: {}",
            linked("worktree-1a2b3c4d")
        )),
        "the workspace the server made, not the folder picked"
    );
    assert_eq!(
        label(&harness, "transcript-branch", cx).as_deref(),
        Some("Branch: worktree-1a2b3c4d")
    );
}

#[gpui_kit::test]
fn the_worktree_popover_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = enter_with(
        ARABIC,
        &git_stack("create_personal_host_201.http"),
        |_, _| {},
        cx,
    );
    listed(&harness, cx);
    click(&harness, CHIP, cx);
    assert_eq!(
        label(&harness, "new-session-no-worktree-radio", cx).as_deref(),
        Some("بلا شجرة عمل")
    );
    assert_eq!(
        label(&harness, "new-session-worktree-0-radio", cx).as_deref(),
        Some("استخدام شجرة العمل existing-one")
    );
}
