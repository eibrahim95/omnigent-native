//! New session on a managed sandbox over a controlled v0.24.0 server: the
//! Cloud rows, the repository chip, the one create that carries the first
//! message, the launch stages, and the copy back after a failed launch.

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
const INFO: &str = "/v1/info";
const AGENTS: &str = "/v1/agents";
const HOSTS: &str = "/v1/hosts";
const CREATE: &str = "/v1/sessions";
const HOST: &str = "ad3cc3b10fb0407b9e267291f1753715";
const POLLY: &str = "057995d1517418e6839f51d340785dd6";
const WINDOW: (f32, f32) = (1440., 900.);
const START: &str = "composer-start";

/// The captured launches: one that reached ready, one whose clone failed.
const LAUNCHED: &str = "8e01d618235f484fa185e5595720f7e3";
const LAUNCHED_PENDING: &str = "pending_f074d433f8635b2588f161fc64d7ee19";
const FAILED: &str = "a9a2b55b864148f9a5571e50fdb70dfb";
const FAILED_PENDING: &str = "pending_5723414ea5925680b6c70741eb35d5ed";
const REPO: &str = "https://git.example.test/demo.git";
const PROMPT: &str = "Summarise the attached notes.";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
    _shell: Entity<AppShell>,
}

fn stream_path(id: &str) -> String {
    format!("/v1/sessions/{id}/stream")
}

/// The captured stack with `info` as `/v1/info`, `create` answering
/// `POST /v1/sessions`, and `snapshot` opening the created session `id`.
fn routes(info: &str, create: &str, id: &str, snapshot: &str) -> Vec<(String, String)> {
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
        (INFO.into(), info.into()),
        (AGENTS.into(), "agents_list.http".into()),
        (HOSTS.into(), "hosts_list.http".into()),
        (
            format!("/v1/hosts/{HOST}/filesystem?limit=1000"),
            "host_filesystem_home.http".into(),
        ),
        (CREATE.into(), create.into()),
    ];
    routes.extend(support::session_routes(id, snapshot));
    routes
}

fn enter(language: Language, routes: Vec<(String, String)>, cx: &mut TestAppContext) -> Harness {
    let routes: Vec<(&str, &str)> = routes
        .iter()
        .map(|(p, f)| (p.as_str(), f.as_str()))
        .collect();
    let server = FixtureServer::start(&routes);
    server
        .streams()
        .serve(&stream_path(LAUNCHED), "sse_sandbox_ready.http");
    server
        .streams()
        .serve(&stream_path(FAILED), "sse_sandbox_clone_failed.http");
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let url = ServerUrl::parse(server.origin()).expect("server URL");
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
    let harness = Harness {
        _dir: dir,
        _locale: locale,
        server,
        window,
        _shell: shell,
    };
    settle(&harness, cx, |harness, cx| {
        shown(harness, "new-session-host", cx)
    });
    harness
}

fn sandbox_stack(create: &str, id: &str, snapshot: &str) -> Vec<(String, String)> {
    routes("v1_info_managed_sandbox.http", create, id, snapshot)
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

/// The metadata of each create: the JSON body, or the `metadata` part of a
/// multipart one.
fn creates(harness: &Harness) -> Vec<serde_json::Value> {
    harness
        .server
        .requests_to(CREATE)
        .into_iter()
        .filter(|request| request.method == "POST")
        .map(|request| {
            let body = match request.body.split_once("name=\"metadata\"") {
                Some((_, part)) => {
                    let start = part.find("\r\n\r\n").expect("part head") + 4;
                    let end = part[start..].find("\r\n--").expect("part end");
                    part[start..start + end].to_owned()
                }
                None => request.body.clone(),
            };
            serde_json::from_str(&body).expect("JSON metadata")
        })
        .collect()
}

fn create_request(harness: &Harness) -> support::Request {
    let posts: Vec<_> = harness
        .server
        .requests_to(CREATE)
        .into_iter()
        .filter(|request| request.method == "POST")
        .collect();
    assert_eq!(posts.len(), 1, "{posts:?}");
    posts[0].clone()
}

/// Nothing went to the session's events: the create carried the message.
fn no_events_posted(harness: &Harness, id: &str) {
    assert!(
        harness
            .server
            .requests_to(&format!("/v1/sessions/{id}/events"))
            .is_empty()
    );
}

/// Opens the host menu and picks the server's Local sandbox.
fn pick_sandbox(harness: &Harness, cx: &mut TestAppContext) {
    click(harness, "new-session-host", cx);
    click(harness, "new-session-sandbox-local", cx);
}

/// Adds `url` through the repository chip's popover.
fn add_repo(harness: &Harness, url: &str, cx: &mut TestAppContext) {
    click(harness, "new-session-repo", cx);
    click(harness, "new-session-repo-url", cx);
    type_text(harness, url, cx);
    click(harness, "new-session-repo-add", cx);
    click(harness, "new-session-repo", cx);
}

fn type_message(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    click(harness, "composer-input", cx);
    type_text(harness, text, cx);
}

/// Sends events `range` of the captured stream `fixture` on `id`'s stream.
fn send_events(
    harness: &Harness,
    id: &str,
    fixture: &str,
    range: std::ops::Range<usize>,
    cx: &mut TestAppContext,
) {
    settle(harness, cx, |harness, _| {
        harness.server.streams().open(&stream_path(id)) > 0
    });
    for event in &support::sse_events(fixture)[range] {
        harness.server.streams().send(&stream_path(id), event);
    }
}

fn stage(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    label(harness, "transcript-sandbox-stage", cx)
}

#[gpui_kit::test]
fn a_server_without_sandboxes_offers_no_cloud_rows(cx: &mut TestAppContext) {
    let harness = enter(
        ENGLISH,
        routes(
            "v1_info_single_user.http",
            "sandbox_create_201.http",
            LAUNCHED,
            "sandbox_snapshot_launching.http",
        ),
        cx,
    );
    click(&harness, "new-session-host", cx);
    assert!(shown(&harness, &format!("new-session-host-{HOST}"), cx));
    assert!(!shown(&harness, "new-session-sandbox-local", cx));
    assert!(!shown(&harness, "new-session-repo", cx));
}

#[gpui_kit::test]
fn the_host_menu_offers_the_servers_sandbox_with_a_repository_chip(cx: &mut TestAppContext) {
    let harness = enter(
        ENGLISH,
        sandbox_stack(
            "sandbox_create_201.http",
            LAUNCHED,
            "sandbox_snapshot_launching.http",
        ),
        cx,
    );
    click(&harness, "new-session-host", cx);
    assert_eq!(
        label(&harness, "new-session-sandbox-local", cx).as_deref(),
        Some("Local Sandbox")
    );
    click(&harness, "new-session-sandbox-local", cx);
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("Host: Local Sandbox")
    );
    assert!(shown(&harness, "new-session-repo", cx));
    assert!(!shown(&harness, "new-session-workspace", cx));

    type_message(&harness, PROMPT, cx);
    click(&harness, "new-session-repo", cx);
    click(&harness, "new-session-repo-url", cx);
    type_text(&harness, "https://git.example.test", cx);
    assert_eq!(
        hint(&harness, cx).as_deref(),
        Some("Finish or clear the repository URL before starting")
    );
    assert_eq!(
        label(&harness, "new-session-repo-url-problem", cx).as_deref(),
        Some("Enter an HTTPS or SSH URL ending in a repository name.")
    );
    type_text(&harness, "/demo.git", cx);
    click(&harness, "new-session-repo-add", cx);
    assert!(shown(&harness, "new-session-repo-row-0", cx));
    assert_eq!(
        label(&harness, "new-session-repo", cx).as_deref(),
        Some("Sandbox repositories: demo")
    );
    assert_eq!(hint(&harness, cx).as_deref(), Some("Start session"));
}

#[gpui_kit::test]
fn start_on_a_sandbox_creates_once_with_the_message_and_follows_the_launch(
    cx: &mut TestAppContext,
) {
    let harness = enter(
        ENGLISH,
        sandbox_stack(
            "sandbox_create_201.http",
            LAUNCHED,
            "sandbox_snapshot_launching.http",
        ),
        cx,
    );
    pick_sandbox(&harness, cx);
    add_repo(&harness, REPO, cx);
    type_message(&harness, PROMPT, cx);
    click(&harness, START, cx);
    settle(&harness, cx, |harness, cx| {
        selected(harness, &format!("session-row-{LAUNCHED}"), cx)
    });

    let sent = &creates(&harness)[0];
    assert_eq!(creates(&harness).len(), 1);
    assert_eq!(sent["agent_id"], POLLY);
    assert_eq!(sent["host_type"], "managed");
    assert_eq!(sent["sandbox_provider"], "local");
    assert_eq!(sent["workspaces"], serde_json::json!([REPO]));
    assert!(sent.get("workspace").is_none());
    let host_id = sent["host_id"].as_str().expect("a requested host id");
    assert_eq!(host_id.len(), 32);
    assert!(host_id.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(sent["initial_input"]["type"], "message");
    assert_eq!(sent["initial_input"]["data"]["role"], "user");
    assert_eq!(
        sent["initial_input"]["data"]["content"],
        serde_json::json!([{"type": "input_text", "text": PROMPT}])
    );
    assert!(
        create_request(&harness)
            .header("content-type")
            .is_some_and(|kind| kind.starts_with("application/json"))
    );

    let pending = format!("transcript-row-{LAUNCHED_PENDING}");
    assert_eq!(
        label(&harness, &pending, cx).as_deref(),
        Some(PROMPT),
        "the message waits on screen while the sandbox launches"
    );
    assert_eq!(
        stage(&harness, cx).as_deref(),
        Some("Provisioning sandbox…")
    );

    let ready = "sse_sandbox_ready.http";
    send_events(&harness, LAUNCHED, ready, 0..4, cx);
    settle(&harness, cx, |harness, cx| {
        stage(harness, cx).as_deref() == Some("Cloning repository…")
    });
    send_events(&harness, LAUNCHED, ready, 4..5, cx);
    settle(&harness, cx, |harness, cx| {
        stage(harness, cx).as_deref() == Some("Connecting host…")
    });
    send_events(&harness, LAUNCHED, ready, 5..6, cx);
    settle(&harness, cx, |harness, cx| {
        stage(harness, cx).as_deref() == Some("Starting agent…")
    });
    send_events(&harness, LAUNCHED, ready, 6..8, cx);
    settle(&harness, cx, |harness, cx| stage(harness, cx).is_none());
    assert!(shown(&harness, &pending, cx));

    // session.input.consumed can arrive in a later frame than sandbox readiness.
    send_events(&harness, LAUNCHED, ready, 8..9, cx);
    settle(&harness, cx, |harness, cx| !shown(harness, &pending, cx));
    assert!(!shown(&harness, "transcript-sandbox-failed", cx));
    no_events_posted(&harness, LAUNCHED);
    assert_eq!(creates(&harness).len(), 1);
}

#[gpui_kit::test]
fn a_file_goes_with_the_create_as_multipart(cx: &mut TestAppContext) {
    let harness = enter(
        ENGLISH,
        sandbox_stack(
            "sandbox_create_201.http",
            LAUNCHED,
            "sandbox_snapshot_launching.http",
        ),
        cx,
    );
    let dir = TempDir::new().expect("temp dir");
    let notes = dir.path().join("notes.txt");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/files/notes.txt"),
        &notes,
    )
    .expect("copy a test file");
    pick_sandbox(&harness, cx);
    type_message(&harness, PROMPT, cx);
    click(&harness, "composer-add", cx);
    click(&harness, "composer-add-files", cx);
    assert!(cx.did_prompt_for_paths(), "the file chooser opened");
    cx.simulate_path_prompt_response(move |_| Some(vec![notes]));
    cx.run_until_parked();
    click(&harness, START, cx);
    settle(&harness, cx, |harness, _| !creates(harness).is_empty());

    let request = create_request(&harness);
    assert!(
        request
            .header("content-type")
            .is_some_and(|kind| kind.starts_with("multipart/form-data; boundary="))
    );
    assert!(
        request
            .body
            .contains("name=\"initial_files\"; filename=\"notes.txt\"")
    );
    let sent = &creates(&harness)[0];
    assert_eq!(sent["workspaces"], serde_json::json!([]));
    assert_eq!(
        sent["initial_input"]["data"]["content"],
        serde_json::json!([{"type": "input_text", "text": PROMPT}])
    );
    no_events_posted(&harness, LAUNCHED);
}

#[gpui_kit::test]
fn a_failed_launch_marks_the_message_and_copies_it_to_a_new_session(cx: &mut TestAppContext) {
    let harness = enter(
        ENGLISH,
        sandbox_stack(
            "sandbox_clone_fail_create_201.http",
            FAILED,
            "sandbox_clone_fail_snapshot_launching.http",
        ),
        cx,
    );
    let missing = "https://git.example.test/missing.git";
    pick_sandbox(&harness, cx);
    add_repo(&harness, missing, cx);
    type_message(&harness, PROMPT, cx);
    click(&harness, START, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, &format!("transcript-row-{FAILED_PENDING}"), cx)
    });

    send_events(&harness, FAILED, "sse_sandbox_clone_failed.http", 0..7, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "transcript-sandbox-failed", cx)
    });
    assert!(stage(&harness, cx).is_none());
    assert_eq!(
        label(
            &harness,
            &format!("transcript-undelivered-{FAILED_PENDING}"),
            cx
        )
        .as_deref(),
        Some("Not delivered")
    );

    click(
        &harness,
        &format!("transcript-copy-to-new-{FAILED_PENDING}"),
        cx,
    );
    assert!(shown(&harness, "new-session", cx));
    assert_eq!(draft(&harness, cx), PROMPT);
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("Host: Local Sandbox")
    );
    assert_eq!(
        label(&harness, "new-session-repo", cx).as_deref(),
        Some("Sandbox repositories: missing")
    );
    assert!(toasts(&harness, cx).is_empty());
    no_events_posted(&harness, FAILED);
}

#[gpui_kit::test]
fn a_refused_sandbox_start_gives_the_draft_back(cx: &mut TestAppContext) {
    let harness = enter(
        ENGLISH,
        sandbox_stack(
            "sandbox_create_unknown_provider_400.http",
            LAUNCHED,
            "sandbox_snapshot_launching.http",
        ),
        cx,
    );
    pick_sandbox(&harness, cx);
    type_message(&harness, PROMPT, cx);
    click(&harness, START, cx);
    settle(&harness, cx, |harness, cx| {
        shown(harness, "new-session", cx) && !toasts(harness, cx).is_empty()
    });
    assert_eq!(
        toasts(&harness, cx),
        ["sandbox provider 'modal' is not configured on this server — available: local"]
    );
    assert_eq!(draft(&harness, cx), PROMPT);
    assert_eq!(
        label(&harness, "new-session-host", cx).as_deref(),
        Some("Host: Local Sandbox")
    );
    assert_eq!(creates(&harness).len(), 1);
}

#[gpui_kit::test]
fn the_sandbox_rows_read_in_arabic(cx: &mut TestAppContext) {
    let harness = enter(
        ARABIC,
        sandbox_stack(
            "sandbox_create_201.http",
            LAUNCHED,
            "sandbox_snapshot_launching.http",
        ),
        cx,
    );
    pick_sandbox(&harness, cx);
    assert!(shown(&harness, "new-session-repo", cx));
    assert!(
        label(&harness, "new-session-host", cx).is_some_and(|host| !host.contains("Host")),
        "{:?}",
        label(&harness, "new-session-host", cx)
    );
}
