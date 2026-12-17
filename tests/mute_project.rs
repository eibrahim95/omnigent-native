mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Point, Role, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::server::{Client, ServerUrl};
use omnigent_native::sessions::{LiveUpdates, MUTE_GRACE};
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use serde_json::json;
use support::FixtureServer;
use tempfile::TempDir;

const INFO: &str = "/v1/info";
const PROJECTS: &str = "/v1/sessions/projects";
const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const NATIVE_FOLDER: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=mine&project=omnigent-native&expand_families=true";
const INFRA_FOLDER: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=mine&project=infra&expand_families=true";

/// The design's omnigent-native project, and two of its sessions: "Fix SSE
/// reconnect after sleep" and "Profile cold start of the session list".
const NATIVE: &str = "omnigent-native";
const NATIVE_PROJECT: &str = "/v1/projects/6f6d6e6967656e742d6e617469766500";
const FIX_SSE: &str = "00000000000000000000000000000009";
const PROFILE: &str = "0000000000000000000000000000000b";
/// "Render diffs with the GPUI Kit diff view": idle, nothing pending, so
/// its end shows the muted bell once muted.
const RENDER_DIFFS: &str = "0000000000000000000000000000000c";
const RENDER_DIFFS_READ_STATE: &str = "/v1/sessions/0000000000000000000000000000000c/read-state";
/// The id the server gives the label-only docs-site when it is made a
/// project (`synthetic_design_project_post_docs_site.http`).
const DOCS_PROJECT: &str = "/v1/projects/d0c5d0c5d0c5d0c5d0c5d0c5d0c5d0c5";

const WINDOW: (f32, f32) = (1440., 900.);

/// The design's sessions on a single-user v0.24.0 server, which can mute
/// projects, with the omnigent-native project's stored config.
fn design() -> Vec<(String, &'static str)> {
    vec![
        (INFO.into(), "v1_info_single_user.http"),
        (PROJECTS.into(), "synthetic_design_projects.http"),
        (MINE.into(), "synthetic_design_live_mine.http"),
        (MINE_PINNED.into(), "synthetic_design_mine_pinned.http"),
        (
            SHARED_PINNED.into(),
            "sessions_shared_pinned_single_user_empty.http",
        ),
        (
            NATIVE_FOLDER.into(),
            "synthetic_design_live_project_omnigent_native.http",
        ),
        (
            INFRA_FOLDER.into(),
            "synthetic_design_live_project_infra.http",
        ),
        (
            NATIVE_PROJECT.into(),
            "synthetic_design_project_get_omnigent_native.http",
        ),
    ]
}

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    shell: gpui_kit::Entity<AppShell>,
}

fn enter(routes: &[(String, &'static str)], cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(target, fixture)| (target.as_str(), *fixture))
        .collect();
    let server = FixtureServer::start(&routes);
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

fn key(harness: &Harness, key: &str, cx: &mut TestAppContext) {
    let key = key.to_owned();
    cx.update_window(harness.window, move |_, window, cx| window.press(&key, cx))
        .unwrap();
    cx.run_until_parked();
}

fn snapshot(
    harness: &Harness,
    id: &str,
    cx: &mut TestAppContext,
) -> Option<gpui_kit::test::ElementSnapshot> {
    let id = id.to_owned();
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        window.try_find(SharedString::from(id.clone()))
    })
    .unwrap()
}

fn shown(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    snapshot(harness, id, cx).is_some_and(|found| found.visible())
}

/// The open menu `menu`'s items, top to bottom, as `(label, disabled)`.
fn items(harness: &Harness, menu: &'static str, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    cx.update_window(harness.window, move |_, window, cx| {
        window.render_frame(cx);
        match window.try_find(menu) {
            None => Vec::new(),
            Some(_) => window
                .within(menu)
                .find_all_by_role(Role::MenuItem)
                .into_iter()
                .filter_map(|found| {
                    let label = found.label()?.to_owned();
                    Some((label, found.disabled() == Some(true)))
                })
                .collect(),
        }
    })
    .unwrap()
}

fn project_menu(harness: &Harness, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    items(harness, "project-menu", cx)
}

/// The mute item of the session `id`'s row menu, which is then closed.
fn row_mute_item(harness: &Harness, id: &str, cx: &mut TestAppContext) -> (String, bool) {
    click(harness, &format!("session-actions-{id}"), cx);
    let item = items(harness, "session-menu", cx)
        .into_iter()
        .find(|(label, _)| label.contains("ute"))
        .expect("a mute item");
    key(harness, "escape", cx);
    item
}

fn open_project_menu(harness: &Harness, name: &str, cx: &mut TestAppContext) {
    click(harness, &format!("project-actions-{name}"), cx);
}

/// Whether the row `id` shows the muted bell, the pointer moved off the
/// list so no row shows its buttons in its place.
fn muted(harness: &Harness, id: &str, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.pointer_move(gpui_kit::point(px(1000.), px(800.)), None, cx);
    })
    .unwrap();
    cx.run_until_parked();
    shown(harness, &format!("session-muted-{id}"), cx)
}

/// The text of the toasts on screen.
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

fn sent(harness: &Harness, method: &str) -> Vec<(String, serde_json::Value)> {
    harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method == method)
        .map(|request| {
            let body = serde_json::from_str(&request.body).expect("a JSON body");
            (request.path, body)
        })
        .collect()
}

fn config(muted: bool) -> serde_json::Value {
    let mut config =
        json!({"default_agent": "hello_world", "workspace": "/home/dev/omnigent-native"});
    if muted {
        config["muted"] = json!(true);
    }
    json!({ "config": config })
}

#[test]
fn the_client_reads_creates_and_stores_a_projects_config() {
    let alpha = "/v1/projects/63233ebf2e0a4fb09543bc9c04d9b4ce";
    let server = FixtureServer::start(&[
        (alpha, "project_get_alpha.http"),
        ("/v1/projects", "project_post_legacy2.http"),
    ]);
    let client = Client::new(ServerUrl::parse(server.origin()).unwrap());

    let project = client
        .project("63233ebf2e0a4fb09543bc9c04d9b4ce")
        .expect("read");
    assert_eq!(project.name, "Alpha");
    assert_eq!(
        serde_json::Value::Object(project.config.clone()),
        json!({"icon": "🚀", "default_agent": "hello_world"})
    );
    assert!(!project.summary().muted);

    server.set_route(alpha, &["project_patch_alpha_muted.http"]);
    let mut config = project.config;
    config.insert("muted".into(), json!(true));
    let saved = client
        .set_project_config("63233ebf2e0a4fb09543bc9c04d9b4ce", &config)
        .expect("stored");
    let summary = saved.summary();
    assert!(summary.muted);
    assert_eq!(
        summary.id.as_deref(),
        Some("63233ebf2e0a4fb09543bc9c04d9b4ce")
    );
    assert_eq!(summary.icon.as_deref(), Some("🚀"));

    let made = client.create_project("Legacy2").expect("made");
    assert_eq!(made.id, "38ab0947274144eaafb0c7d52ecb7689");
    assert!(made.config.is_empty());

    let requests = server.requests();
    let bodies: Vec<(&str, &str, serde_json::Value)> = requests
        .iter()
        .filter(|request| request.method != "GET")
        .map(|request| {
            (
                request.method.as_str(),
                request.path.as_str(),
                serde_json::from_str(&request.body).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        bodies,
        [
            (
                "PATCH",
                alpha,
                json!({"config": {"icon": "🚀", "default_agent": "hello_world", "muted": true}})
            ),
            ("POST", "/v1/projects", json!({"name": "Legacy2"})),
        ]
    );
    assert!(
        requests
            .iter()
            .filter(|request| request.method != "GET")
            .all(|request| request.header("content-type") == Some("application/json"))
    );
}

#[test]
fn the_client_reports_a_project_it_cannot_store_or_make() {
    let server = FixtureServer::start(&[
        ("/v1/projects/dead", "project_patch_unknown.http"),
        ("/v1/projects", "project_post_legacy2_duplicate.http"),
    ]);
    let client = Client::new(ServerUrl::parse(server.origin()).unwrap());
    let error = client
        .set_project_config("dead", &serde_json::Map::new())
        .expect_err("refused");
    assert!(error.is_not_found(), "{error:?}");
    assert!(client.create_project("Legacy2").is_err());
}

#[gpui_kit::test]
fn the_folder_header_offers_its_actions_and_new_session_in_the_project(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    let trigger = snapshot(&harness, &format!("project-actions-{NATIVE}"), cx).expect("trigger");
    assert_eq!(trigger.label(), Some("Project actions for omnigent-native"));
    assert_eq!(trigger.expanded(), Some(false));
    let new_session =
        snapshot(&harness, &format!("project-new-session-{NATIVE}"), cx).expect("new session");
    assert_eq!(new_session.label(), Some("New session in omnigent-native"));
    assert_ne!(new_session.disabled(), Some(true), "decision O16-6");
    assert_eq!(
        snapshot(&harness, &format!("project-{NATIVE}"), cx)
            .unwrap()
            .expanded(),
        Some(false)
    );

    open_project_menu(&harness, NATIVE, cx);
    assert_eq!(
        snapshot(&harness, &format!("project-{NATIVE}"), cx)
            .unwrap()
            .expanded(),
        Some(false),
        "the actions button does not open the folder"
    );
    assert_eq!(
        snapshot(&harness, &format!("project-actions-{NATIVE}"), cx)
            .unwrap()
            .expanded(),
        Some(true)
    );
    assert_eq!(
        project_menu(&harness, cx),
        [("Mute project".to_owned(), false)]
    );
    assert_eq!(
        harness.server.requests_to(NATIVE_PROJECT).len(),
        1,
        "the menu reads the project's config"
    );

    click(&harness, &format!("project-new-session-{NATIVE}"), cx);
    assert_eq!(
        snapshot(&harness, &format!("project-{NATIVE}"), cx)
            .unwrap()
            .expanded(),
        Some(false),
        "New session in the project leaves the folder as it is"
    );
    key(&harness, "escape", cx);
    assert!(!shown(&harness, "project-menu", cx));
}

#[gpui_kit::test]
fn a_server_without_project_mute_offers_no_project_menu(cx: &mut TestAppContext) {
    let mut routes = design();
    routes[0].1 = "synthetic_v1_info_without_mute.http";
    let harness = enter(&routes, cx);
    assert!(snapshot(&harness, &format!("project-actions-{NATIVE}"), cx).is_none());
    assert!(snapshot(&harness, &format!("project-new-session-{NATIVE}"), cx).is_some());
}

#[gpui_kit::test]
fn the_mute_waits_for_the_projects_config(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    press(&harness, &format!("project-actions-{NATIVE}"), cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Mute project".to_owned(), true)]
    );
    cx.run_until_parked();
    assert_eq!(
        project_menu(&harness, cx),
        [("Mute project".to_owned(), false)]
    );
    key(&harness, "escape", cx);

    harness
        .server
        .set_route(NATIVE_PROJECT, &["project_patch_unknown.http"]);
    open_project_menu(&harness, NATIVE, cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Mute project".to_owned(), true)],
        "without its config the mute would drop the project's other defaults"
    );
    click(&harness, "project-menu-mute", cx);
    assert!(sent(&harness, "PATCH").is_empty());
}

#[gpui_kit::test]
fn muting_a_project_keeps_its_config_and_mutes_every_member(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    click(&harness, &format!("project-{NATIVE}"), cx);
    assert!(!muted(&harness, RENDER_DIFFS, cx));
    assert_eq!(
        row_mute_item(&harness, FIX_SSE, cx),
        ("Mute".to_owned(), false)
    );

    open_project_menu(&harness, NATIVE, cx);
    harness.server.set_route(
        NATIVE_PROJECT,
        &["synthetic_design_project_patch_omnigent_native_muted.http"],
    );
    press(&harness, "project-menu-mute", cx);
    assert!(
        !shown(&harness, &format!("session-muted-{PROFILE}"), cx),
        "nothing changes before the server answers"
    );
    cx.run_until_parked();

    assert_eq!(
        sent(&harness, "PATCH"),
        [(NATIVE_PROJECT.to_owned(), config(true))]
    );
    assert!(muted(&harness, RENDER_DIFFS, cx));
    assert!(muted(&harness, PROFILE, cx));
    assert_eq!(
        row_mute_item(&harness, FIX_SSE, cx),
        ("Muted with project".to_owned(), true)
    );
    assert!(
        sent(&harness, "PATCH")
            .iter()
            .all(|(path, _)| path.starts_with("/v1/projects/")),
        "no session's label is written"
    );
    harness.server.set_route(
        NATIVE_PROJECT,
        &["synthetic_design_project_get_omnigent_native_muted.http"],
    );
    open_project_menu(&harness, NATIVE, cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Unmute project".to_owned(), false)]
    );
    assert!(toasts(&harness, cx).is_empty());
}

#[gpui_kit::test]
fn a_project_mute_trades_an_unread_members_dot_for_the_bell_and_keeps_needs_response(
    cx: &mut TestAppContext,
) {
    let mut routes = design();
    routes.push((RENDER_DIFFS_READ_STATE.into(), "read_state_put_unread.http"));
    let harness = enter(&routes, cx);
    click(&harness, &format!("project-{NATIVE}"), cx);
    let dot = format!("session-unread-{RENDER_DIFFS}");
    let pill = format!("session-status-{FIX_SSE}");
    click(&harness, &format!("session-actions-{RENDER_DIFFS}"), cx);
    click(&harness, "session-menu-mark-unread", cx);
    assert!(!muted(&harness, RENDER_DIFFS, cx));
    assert!(shown(&harness, &dot, cx));
    assert!(shown(&harness, &pill, cx));

    open_project_menu(&harness, NATIVE, cx);
    harness.server.set_route(
        NATIVE_PROJECT,
        &["synthetic_design_project_patch_omnigent_native_muted.http"],
    );
    click(&harness, "project-menu-mute", cx);
    assert!(muted(&harness, RENDER_DIFFS, cx));
    assert!(!shown(&harness, &dot, cx));
    assert!(shown(&harness, &pill, cx), "Needs response stays");

    harness.server.set_route(
        NATIVE_PROJECT,
        &[
            "synthetic_design_project_get_omnigent_native_muted.http",
            "synthetic_design_project_patch_omnigent_native_unmuted.http",
        ],
    );
    open_project_menu(&harness, NATIVE, cx);
    click(&harness, "project-menu-mute", cx);
    assert!(!muted(&harness, RENDER_DIFFS, cx));
    assert!(shown(&harness, &dot, cx));
    assert!(shown(&harness, &pill, cx));
}

#[gpui_kit::test]
fn unmuting_a_project_keeps_a_sessions_own_mute(cx: &mut TestAppContext) {
    let mut routes = design();
    routes.push((
        format!("/v1/sessions/{PROFILE}"),
        "session_mute_patch_muted.http",
    ));
    let harness = enter(&routes, cx);
    click(&harness, &format!("project-{NATIVE}"), cx);
    click(&harness, &format!("session-actions-{PROFILE}"), cx);
    click(&harness, "session-menu-mute", cx);
    assert!(muted(&harness, PROFILE, cx));

    harness.server.set_route(
        NATIVE_PROJECT,
        &[
            "synthetic_design_project_get_omnigent_native.http",
            "synthetic_design_project_patch_omnigent_native_muted.http",
        ],
    );
    open_project_menu(&harness, NATIVE, cx);
    click(&harness, "project-menu-mute", cx);
    assert_eq!(
        row_mute_item(&harness, PROFILE, cx),
        ("Muted with project".to_owned(), true)
    );

    harness.server.set_route(
        NATIVE_PROJECT,
        &[
            "synthetic_design_project_get_omnigent_native_muted.http",
            "synthetic_design_project_patch_omnigent_native_unmuted.http",
        ],
    );
    open_project_menu(&harness, NATIVE, cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Unmute project".to_owned(), false)]
    );
    click(&harness, "project-menu-mute", cx);

    let patches = sent(&harness, "PATCH");
    assert_eq!(
        patches[1..],
        [
            (NATIVE_PROJECT.to_owned(), config(true)),
            (NATIVE_PROJECT.to_owned(), config(false)),
        ]
    );
    assert!(muted(&harness, PROFILE, cx), "its own mute stays");
    assert!(!muted(&harness, RENDER_DIFFS, cx));
    assert_eq!(
        row_mute_item(&harness, PROFILE, cx),
        ("Unmute".to_owned(), false)
    );
    assert_eq!(
        row_mute_item(&harness, FIX_SSE, cx),
        ("Mute".to_owned(), false)
    );
}

#[gpui_kit::test]
fn a_mute_the_server_refuses_changes_nothing_and_is_said(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    click(&harness, &format!("project-{NATIVE}"), cx);
    open_project_menu(&harness, NATIVE, cx);
    harness
        .server
        .set_route(NATIVE_PROJECT, &["project_patch_unknown.http"]);
    click(&harness, "project-menu-mute", cx);

    assert_eq!(toasts(&harness, cx), ["Couldn't mute the project."]);
    assert!(!muted(&harness, RENDER_DIFFS, cx));
    harness.server.set_route(
        NATIVE_PROJECT,
        &["synthetic_design_project_get_omnigent_native.http"],
    );
    open_project_menu(&harness, NATIVE, cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Mute project".to_owned(), false)]
    );
}

#[gpui_kit::test]
fn an_unmute_the_server_refuses_is_said(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    click(&harness, &format!("project-{NATIVE}"), cx);
    harness.server.set_route(
        NATIVE_PROJECT,
        &[
            "synthetic_design_project_get_omnigent_native.http",
            "synthetic_design_project_patch_omnigent_native_muted.http",
            "synthetic_design_project_get_omnigent_native_muted.http",
            "project_patch_unknown.http",
        ],
    );
    open_project_menu(&harness, NATIVE, cx);
    click(&harness, "project-menu-mute", cx);
    open_project_menu(&harness, NATIVE, cx);
    click(&harness, "project-menu-mute", cx);
    assert_eq!(toasts(&harness, cx), ["Couldn't unmute the project."]);
    assert!(muted(&harness, RENDER_DIFFS, cx), "the project stays muted");
}

#[gpui_kit::test]
fn a_label_only_project_is_made_a_project_then_muted(cx: &mut TestAppContext) {
    let mut routes = design();
    routes[1].1 = "synthetic_design_projects_docs_site_label_only.http";
    routes.push((
        "/v1/projects".into(),
        "synthetic_design_project_post_docs_site.http",
    ));
    routes.push((
        DOCS_PROJECT.into(),
        "synthetic_design_project_patch_docs_site_muted.http",
    ));
    let harness = enter(&routes, cx);
    open_project_menu(&harness, "docs-site", cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Mute project".to_owned(), false)],
        "a label has no config to wait for"
    );
    click(&harness, "project-menu-mute", cx);

    let requests: Vec<(String, String, serde_json::Value)> = harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method != "GET")
        .map(|request| {
            (
                request.method,
                request.path,
                serde_json::from_str(&request.body).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        requests,
        [
            (
                "POST".to_owned(),
                "/v1/projects".to_owned(),
                json!({"name": "docs-site"})
            ),
            (
                "PATCH".to_owned(),
                DOCS_PROJECT.to_owned(),
                json!({"config": {"muted": true}})
            ),
        ]
    );
    harness.server.set_route(
        DOCS_PROJECT,
        &["synthetic_design_project_patch_docs_site_muted.http"],
    );
    open_project_menu(&harness, "docs-site", cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Unmute project".to_owned(), false)]
    );
    assert_eq!(
        harness.server.requests_to(DOCS_PROJECT).len(),
        2,
        "the folder now reads the config of the project it became"
    );
}

#[gpui_kit::test]
fn the_project_menu_works_from_the_keyboard(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    let trigger = format!("project-actions-{NATIVE}");
    click(&harness, &format!("project-{NATIVE}"), cx);
    click(&harness, &format!("session-row-{FIX_SSE}"), cx);
    key(&harness, "shift-tab", cx);
    assert_eq!(
        snapshot(&harness, &trigger, cx).unwrap().focused(),
        Some(true),
        "the folder's actions button is the Tab stop before its first row"
    );

    key(&harness, "enter", cx);
    assert!(shown(&harness, "project-menu", cx));
    assert_eq!(
        snapshot(&harness, "project-menu-mute", cx)
            .unwrap()
            .selected(),
        Some(false),
        "the menu opens with nothing highlighted, as the design shows it"
    );
    key(&harness, "escape", cx);
    assert!(!shown(&harness, "project-menu", cx));
    assert_eq!(
        snapshot(&harness, &trigger, cx).unwrap().focused(),
        Some(true)
    );

    key(&harness, "enter", cx);
    key(&harness, "down", cx);
    assert_eq!(
        snapshot(&harness, "project-menu-mute", cx)
            .unwrap()
            .selected(),
        Some(true)
    );
    harness.server.set_route(
        NATIVE_PROJECT,
        &["synthetic_design_project_patch_omnigent_native_muted.http"],
    );
    key(&harness, "enter", cx);
    assert!(!shown(&harness, "project-menu", cx));
    assert_eq!(
        sent(&harness, "PATCH"),
        [(NATIVE_PROJECT.to_owned(), config(true))]
    );
}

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

fn waiting(harness: &Harness, cx: &mut TestAppContext) -> usize {
    with_live(harness, cx, LiveUpdates::waiting).unwrap_or(0)
}

/// Waits in real time, the fake clock still, for the socket's thread to
/// settle, then lets the list take what it reported.
fn settle_live(
    harness: &Harness,
    cx: &mut TestAppContext,
    done: impl Fn(&Harness, &mut TestAppContext) -> bool,
) {
    for _ in 0..5000 {
        cx.run_until_parked();
        while waiting(harness, cx) > 0 {
            cx.executor().advance_clock(Duration::from_millis(1));
            cx.run_until_parked();
        }
        if with_live(harness, cx, LiveUpdates::is_settled).unwrap_or(true) && done(harness, cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the live updates did not settle");
}

/// A session filed in omnigent-native after the project was muted: the
/// design's "Fix SSE reconnect after sleep" row under a new id and title,
/// updated later than every row read and with nothing pending.
fn late_member() -> (String, String) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0/synthetic_design_live_project_omnigent_native.http");
    let text = std::fs::read_to_string(path).expect("fixture");
    let page: serde_json::Value =
        serde_json::from_str(text.lines().last().expect("a body")).expect("JSON");
    let mut row = page["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == FIX_SSE)
        .expect("Fix SSE reconnect after sleep")
        .clone();
    let id = "000000000000000000000000000000f1".to_owned();
    row["id"] = json!(id);
    row["title"] = json!("Late member");
    row["created_at"] = json!(1_900_000_000);
    row["updated_at"] = json!(1_900_000_000);
    row["pending_elicitations_count"] = json!(0);
    (id, json!({"type": "changed", "items": [row]}).to_string())
}

#[gpui_kit::test]
fn a_session_filed_later_in_a_muted_project_is_muted(cx: &mut TestAppContext) {
    let harness = enter(&design(), cx);
    click(&harness, &format!("project-{NATIVE}"), cx);
    settle_live(&harness, cx, |harness, _| {
        harness.server.updates().open() == 1 && !harness.server.updates().watches().is_empty()
    });
    open_project_menu(&harness, NATIVE, cx);
    harness.server.set_route(
        NATIVE_PROJECT,
        &["synthetic_design_project_patch_omnigent_native_muted.http"],
    );
    click(&harness, "project-menu-mute", cx);

    let (id, frame) = late_member();
    harness.server.updates().send(&frame);
    for _ in 0..5000 {
        cx.run_until_parked();
        if waiting(&harness, cx) > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    settle_live(&harness, cx, |harness, cx| {
        snapshot(harness, &format!("session-row-{id}"), cx).is_some()
    });
    assert!(muted(&harness, &id, cx));
    assert_eq!(
        row_mute_item(&harness, &id, cx),
        ("Muted with project".to_owned(), true)
    );
    assert_eq!(
        sent(&harness, "PATCH").len(),
        1,
        "the new session's label is not written"
    );
}

/// The design with docs-site only a label, which the server makes a
/// project when it is muted.
fn label_only() -> Vec<(String, &'static str)> {
    let mut routes = design();
    routes[1].1 = "synthetic_design_projects_docs_site_label_only.http";
    routes.push((
        "/v1/projects".into(),
        "synthetic_design_project_post_docs_site.http",
    ));
    routes.push((
        DOCS_PROJECT.into(),
        "synthetic_design_project_patch_docs_site_muted.http",
    ));
    routes
}

fn writes(harness: &Harness) -> Vec<(String, String)> {
    harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method != "GET")
        .map(|request| (request.method, request.path))
        .collect()
}

#[gpui_kit::test]
fn a_second_project_mute_while_the_first_saves_is_refused(cx: &mut TestAppContext) {
    let harness = enter(&label_only(), cx);
    press(&harness, "project-actions-docs-site", cx);
    press(&harness, "project-menu-mute", cx);
    press(&harness, "project-actions-docs-site", cx);
    press(&harness, "project-menu-mute", cx);
    assert_eq!(
        toasts(&harness, cx),
        ["Still saving. Try again in a moment."]
    );
    cx.run_until_parked();

    assert_eq!(
        writes(&harness),
        [
            ("POST".to_owned(), "/v1/projects".to_owned()),
            ("PATCH".to_owned(), DOCS_PROJECT.to_owned()),
        ],
        "the first save runs to its end"
    );
    assert_eq!(
        toasts(&harness, cx),
        ["Still saving. Try again in a moment."]
    );
    open_project_menu(&harness, "docs-site", cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Unmute project".to_owned(), false)]
    );
}

fn write_bodies(harness: &Harness) -> Vec<(String, String, serde_json::Value)> {
    harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method != "GET")
        .map(|request| {
            (
                request.method,
                request.path,
                serde_json::from_str(&request.body).unwrap(),
            )
        })
        .collect()
}

#[gpui_kit::test]
fn a_label_only_project_made_but_not_muted_keeps_its_id_for_the_next_try(cx: &mut TestAppContext) {
    let harness = enter(&label_only(), cx);
    harness
        .server
        .set_route(DOCS_PROJECT, &["project_patch_unknown.http"]);
    open_project_menu(&harness, "docs-site", cx);
    click(&harness, "project-menu-mute", cx);
    assert_eq!(toasts(&harness, cx), ["Couldn't mute the project."]);

    harness.server.set_route(
        DOCS_PROJECT,
        &[
            "synthetic_design_project_get_docs_site.http",
            "synthetic_design_project_patch_docs_site_muted.http",
        ],
    );
    open_project_menu(&harness, "docs-site", cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Mute project".to_owned(), false)]
    );
    click(&harness, "project-menu-mute", cx);

    assert_eq!(
        write_bodies(&harness),
        [
            (
                "POST".to_owned(),
                "/v1/projects".to_owned(),
                json!({"name": "docs-site"})
            ),
            (
                "PATCH".to_owned(),
                DOCS_PROJECT.to_owned(),
                json!({"config": {"muted": true}})
            ),
            (
                "PATCH".to_owned(),
                DOCS_PROJECT.to_owned(),
                json!({"config": {"default_agent": "hello_world", "muted": true}})
            ),
        ],
        "the second try stores the config of the project the first made"
    );
    open_project_menu(&harness, "docs-site", cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Unmute project".to_owned(), false)]
    );
}

#[gpui_kit::test]
fn a_label_only_project_that_exists_already_is_found_and_muted(cx: &mut TestAppContext) {
    let mut routes = label_only();
    routes.retain(|(path, _)| path != "/v1/projects" && path != DOCS_PROJECT);
    routes.push((
        "/v1/projects".into(),
        "synthetic_design_project_post_docs_site_duplicate.http",
    ));
    let harness = enter(&routes, cx);
    harness.server.set_route(
        PROJECTS,
        &["synthetic_design_projects_docs_site_promoted.http"],
    );
    harness.server.set_route(
        DOCS_PROJECT,
        &[
            "synthetic_design_project_get_docs_site.http",
            "synthetic_design_project_patch_docs_site_muted.http",
        ],
    );
    open_project_menu(&harness, "docs-site", cx);
    click(&harness, "project-menu-mute", cx);

    assert_eq!(
        write_bodies(&harness),
        [
            (
                "POST".to_owned(),
                "/v1/projects".to_owned(),
                json!({"name": "docs-site"})
            ),
            (
                "PATCH".to_owned(),
                DOCS_PROJECT.to_owned(),
                json!({"config": {"default_agent": "hello_world", "muted": true}})
            ),
        ],
        "the project of that name keeps its stored config"
    );
    assert!(toasts(&harness, cx).is_empty());
    open_project_menu(&harness, "docs-site", cx);
    assert_eq!(
        project_menu(&harness, cx),
        [("Unmute project".to_owned(), false)]
    );
}

#[gpui_kit::test]
fn a_stale_folder_list_does_not_undo_a_project_mute_until_the_server_is_asked_again(
    cx: &mut TestAppContext,
) {
    let harness = enter(&design(), cx);
    click(&harness, &format!("project-{NATIVE}"), cx);
    settle_live(&harness, cx, |harness, _| {
        harness.server.updates().open() == 1 && !harness.server.updates().watches().is_empty()
    });
    cx.executor().advance_clock(Duration::from_secs(30));
    cx.run_until_parked();
    open_project_menu(&harness, NATIVE, cx);
    harness.server.set_route(
        NATIVE_PROJECT,
        &["synthetic_design_project_patch_omnigent_native_muted.http"],
    );
    click(&harness, "project-menu-mute", cx);
    let saved = cx.executor().now();
    assert!(muted(&harness, RENDER_DIFFS, cx));

    let reads = harness.server.requests_to(PROJECTS).len();
    cx.executor()
        .advance_clock(saved + MUTE_GRACE - cx.executor().now() - Duration::from_secs(5));
    settle_live(&harness, cx, |harness, _| {
        let updates = harness.server.updates();
        updates.handshakes().len() == 2 && updates.open() == 1
    });
    cx.executor()
        .advance_clock(saved + MUTE_GRACE - cx.executor().now() - Duration::from_millis(1));
    cx.run_until_parked();
    assert!(
        harness.server.requests_to(PROJECTS).len() > reads,
        "the list is read during the grace"
    );
    assert!(
        muted(&harness, RENDER_DIFFS, cx),
        "folders read during the save's grace keep the saved mute"
    );

    let reads = harness.server.requests_to(PROJECTS).len();
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(
        harness.server.requests_to(PROJECTS).len(),
        reads + 1,
        "the list is read again once the grace ends"
    );
    assert!(!muted(&harness, RENDER_DIFFS, cx));
}
