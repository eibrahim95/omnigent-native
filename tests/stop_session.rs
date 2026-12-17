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
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::{ApiError, Client, RequestError, ServerUrl};
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use support::FixtureServer;
use tempfile::TempDir;

const INFO: &str = "/v1/info";
const PROJECTS: &str = "/v1/sessions/projects";
const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";

/// A host-spawned session of the viewer's whose runner is online.
const HOSTED: &str = "00000000000000000000000000000021";
/// A session of the viewer's on a local in-process runner, with no host.
const IN_PROCESS: &str = "00000000000000000000000000000022";
/// A host-spawned session of the viewer's whose runner is known offline.
const OFFLINE: &str = "00000000000000000000000000000023";
/// A Claude native session of the viewer's, with no host.
const NATIVE: &str = "00000000000000000000000000000024";
/// Alice's host-spawned session, shared with the viewer and pinned.
const ALICES: &str = "00000000000000000000000000000025";

const WINDOW: (f32, f32) = (1440., 900.);

fn events(id: &str) -> String {
    format!("/v1/sessions/{id}/events")
}

fn routes() -> Vec<(String, &'static str)> {
    vec![
        (INFO.into(), "v1_info_single_user.http"),
        (PROJECTS.into(), "sessions_projects_empty.http"),
        (MINE.into(), "synthetic_stop_mine.http"),
        (
            MINE_PINNED.into(),
            "sessions_mine_pinned_single_user_empty.http",
        ),
        (SHARED_PINNED.into(), "synthetic_stop_shared_pinned.http"),
    ]
}

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    server: FixtureServer,
    window: AnyWindowHandle,
}

fn enter(routes: &[(String, &'static str)], cx: &mut TestAppContext) -> Harness {
    enter_in(ENGLISH, routes, cx)
}

fn enter_in(
    language: Language,
    routes: &[(String, &'static str)],
    cx: &mut TestAppContext,
) -> Harness {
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
        language.apply(cx);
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
        _dir: dir,
        _locale: locale,
        server,
        window,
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

fn open_menu(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    click(harness, &format!("session-actions-{id}"), cx);
}

fn stop_item(harness: &Harness, cx: &mut TestAppContext) -> Option<(String, bool)> {
    snapshot(harness, "session-menu-stop", cx)
        .filter(|found| found.visible())
        .map(|found| {
            (
                found.label().unwrap_or_default().to_owned(),
                found.disabled() == Some(true),
            )
        })
}

#[gpui_kit::test]
fn the_owner_is_offered_stop_only_where_the_runner_can_be_stopped(cx: &mut TestAppContext) {
    let harness = enter(&routes(), cx);
    for (id, offered) in [
        (HOSTED, true),
        (NATIVE, true),
        (IN_PROCESS, false),
        (OFFLINE, false),
    ] {
        open_menu(&harness, id, cx);
        assert_eq!(
            stop_item(&harness, cx),
            offered.then(|| ("Stop session".to_owned(), false)),
            "{id}"
        );
        key(&harness, "escape", cx);
    }
}

fn posted_events(harness: &Harness) -> Vec<(String, serde_json::Value)> {
    harness
        .server
        .requests()
        .into_iter()
        .filter(|request| request.method == "POST" && request.path.ends_with("/events"))
        .map(|request| {
            let body = serde_json::from_str(&request.body).expect("a JSON body");
            (request.path, body)
        })
        .collect()
}

const NOT_OWNER: &str = "Only the session owner can stop this session";

#[gpui_kit::test]
fn a_non_owner_sees_stop_disabled_with_why_and_cannot_send_it(cx: &mut TestAppContext) {
    let harness = enter(&routes(), cx);
    open_menu(&harness, ALICES, cx);
    assert_eq!(
        stop_item(&harness, cx),
        Some(("Stop session".to_owned(), true))
    );
    let item = snapshot(&harness, "session-menu-stop", cx).expect("the item");
    assert_eq!(item.description(), Some(NOT_OWNER));

    click(&harness, "session-menu-stop", cx);
    for _ in 0..8 {
        key(&harness, "down", cx);
        key(&harness, "enter", cx);
        if !shown(&harness, "session-menu", cx) {
            open_menu(&harness, ALICES, cx);
        }
    }
    assert!(!shown(&harness, "stop-session-dialog", cx));
    assert!(posted_events(&harness).is_empty());
}

/// "Stop probe", a host-spawned session captured on a v0.24.0 server.
const PROBE: &str = "ffc485be51be4ecf85dd0c0e8967ef9f";

#[test]
fn the_list_carries_the_runner_and_host_of_each_session() {
    let server = FixtureServer::start(&[(MINE, "sessions_stoppable_owner.http")]);
    let client = Client::new(ServerUrl::parse(server.origin()).unwrap());
    let page = client
        .sessions(&omnigent_native::server::SessionsQuery::page(
            omnigent_native::server::Visibility::Mine,
            30,
        ))
        .expect("a page");
    let probe = page
        .data
        .iter()
        .find(|row| row.id == PROBE)
        .expect("the probe");
    assert_eq!(
        probe.host_id.as_deref(),
        Some("3c37cebd84144df5ab7451a7331c74ee")
    );
    assert_eq!(
        probe.runner_id.as_deref(),
        Some("runner_token_fd978c8cc2fd0c09bf8ae16b28e560cd")
    );
    assert_eq!(probe.runner_online, None);
}

#[test]
fn the_client_sends_stop_session_and_reads_a_refusal() {
    let server = FixtureServer::start(&[(&events(PROBE), "stop_session_accepted.http")]);
    let client = Client::new(ServerUrl::parse(server.origin()).unwrap());
    client.stop_session(PROBE).expect("accepted");
    let sent = server.requests_to(&events(PROBE));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "POST");
    assert_eq!(sent[0].header("content-type"), Some("application/json"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&sent[0].body).unwrap(),
        serde_json::json!({"type": "stop_session", "data": {}})
    );

    server.set_route(
        &events(PROBE),
        &["stop_session_runner_unavailable_503.http"],
    );
    assert_eq!(
        client.stop_session(PROBE),
        Err(RequestError::Api(ApiError {
            status: "503 Service Unavailable".into(),
            code: "runner_unavailable".into(),
            message: "Couldn't confirm the session's runner stopped. Please try again.".into(),
        }))
    );
}

fn stop_from_menu(harness: &Harness, id: &str, cx: &mut TestAppContext) {
    open_menu(harness, id, cx);
    click(harness, "session-menu-stop", cx);
}

fn dialog_text(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    snapshot(harness, "stop-session-body", cx)
        .filter(|found| found.visible())
        .and_then(|found| found.label().map(str::to_owned))
}

#[gpui_kit::test]
fn the_owner_confirms_in_a_dialog_naming_the_session_and_cancel_sends_nothing(
    cx: &mut TestAppContext,
) {
    let mut routes = routes();
    routes.push((events(HOSTED), "stop_session_accepted.http"));
    let harness = enter(&routes, cx);

    stop_from_menu(&harness, HOSTED, cx);
    assert!(!shown(&harness, "session-menu", cx));
    assert_eq!(
        snapshot(&harness, "stop-session-cancel", cx).and_then(|found| found.focused()),
        Some(true),
        "Cancel takes the focus"
    );
    assert_eq!(
        dialog_text(&harness, cx).as_deref(),
        Some(
            "This terminates the running session for Hosted running session and stops its \
             runner, including side chats running on it. Conversation histories are kept."
        )
    );
    assert!(shown(&harness, "stop-session-title", cx));
    click(&harness, "stop-session-cancel", cx);
    assert_eq!(dialog_text(&harness, cx), None);

    stop_from_menu(&harness, HOSTED, cx);
    key(&harness, "escape", cx);
    assert_eq!(dialog_text(&harness, cx), None);
    stop_from_menu(&harness, HOSTED, cx);
    click(&harness, "stop-session-close", cx);
    assert_eq!(dialog_text(&harness, cx), None);
    open_menu(&harness, HOSTED, cx);
    key(&harness, "end", cx);
    key(&harness, "enter", cx);
    assert!(
        dialog_text(&harness, cx).is_some(),
        "the keyboard reaches it"
    );
    key(&harness, "escape", cx);
    assert!(posted_events(&harness).is_empty());

    stop_from_menu(&harness, NATIVE, cx);
    assert_eq!(
        dialog_text(&harness, cx).as_deref(),
        Some(
            "This terminates the running session for Claude native session. \
             Conversation histories are kept."
        )
    );
    key(&harness, "escape", cx);
    assert!(posted_events(&harness).is_empty());
}

/// GPUI breaks a wrapped Arabic paragraph (AGENTS.md, Known limits), so the
/// Arabic body is drawn as short lines that each stay on one line, the
/// session's name on a line of its own. Lines start at the right edge and
/// the close button moves to the left.
#[gpui_kit::test]
fn the_arabic_confirmation_draws_its_body_as_lines_that_never_wrap(cx: &mut TestAppContext) {
    let harness = enter_in(ARABIC, &routes(), cx);

    stop_from_menu(&harness, HOSTED, cx);
    assert_eq!(
        dialog_text(&harness, cx).as_deref(),
        Some(
            "يُنهي هذا الإجراء الجلسة الجارية لـ \u{200F}Hosted running session ويوقف مشغّلها \
             والمحادثات الجانبية العاملة عليه. تبقى سجلات المحادثات محفوظة."
        )
    );
    let heights: Vec<f32> = (0..5)
        .filter_map(|line| snapshot(&harness, &format!("stop-session-line-{line}"), cx))
        .map(|found| f32::from(found.bounds().size.height))
        .collect();
    assert_eq!(heights.len(), 4, "four lines: {heights:?}");
    assert!(
        heights.iter().all(|height| (height - 22.4).abs() < 1.),
        "each line is one line tall: {heights:?}"
    );
    let right = |id: &str, cx: &mut TestAppContext| {
        let bounds = snapshot(&harness, id, cx).expect(id).bounds();
        f32::from(bounds.origin.x + bounds.size.width)
    };
    let body = right("stop-session-body", cx);
    for line in 0..4 {
        let edge = right(&format!("stop-session-line-{line}"), cx);
        assert!(
            (edge - body).abs() < 1.,
            "line {line} ends at the right edge"
        );
    }
    let left = |id: &str, cx: &mut TestAppContext| {
        f32::from(snapshot(&harness, id, cx).expect(id).bounds().origin.x)
    };
    assert!(
        left("stop-session-line-1", cx) > left("stop-session-body", cx) + 50.,
        "the short name line hugs the right edge, not the left"
    );
    assert!(
        right("stop-session-close", cx) < right("stop-session-title", cx) - 100.,
        "the close button sits at the start of the mirrored title row"
    );
}

#[gpui_kit::test]
fn confirming_sends_stop_session_for_that_session_and_keeps_it_listed(cx: &mut TestAppContext) {
    let mut routes = routes();
    routes.push((events(HOSTED), "stop_session_accepted.http"));
    let harness = enter(&routes, cx);
    let reads = harness.server.requests_to(MINE).len();

    stop_from_menu(&harness, HOSTED, cx);
    click(&harness, "stop-session-confirm", cx);

    assert_eq!(dialog_text(&harness, cx), None);
    assert_eq!(
        posted_events(&harness),
        [(
            events(HOSTED),
            serde_json::json!({"type": "stop_session", "data": {}})
        )]
    );
    assert!(toasts(&harness, cx).is_empty(), "no success message");
    assert!(
        harness.server.requests_to(MINE).len() > reads,
        "the list is read again"
    );
    assert!(shown(&harness, &format!("session-row-{HOSTED}"), cx));
    open_menu(&harness, HOSTED, cx);
    assert_eq!(
        stop_item(&harness, cx),
        None,
        "its runner is known offline now"
    );
}

#[gpui_kit::test]
fn a_failed_stop_shows_the_servers_reason_never_success(cx: &mut TestAppContext) {
    let mut routes = routes();
    routes.push((events(HOSTED), "stop_session_runner_unavailable_503.http"));
    routes.push((events(NATIVE), "stop_session_not_owner_403.http"));
    let harness = enter(&routes, cx);

    stop_from_menu(&harness, HOSTED, cx);
    click(&harness, "stop-session-confirm", cx);
    assert_eq!(
        toasts(&harness, cx),
        [
            "Couldn't stop the session: Couldn't confirm the session's runner stopped. Please try again."
        ]
    );
    assert!(shown(&harness, &format!("session-row-{HOSTED}"), cx));

    stop_from_menu(&harness, NATIVE, cx);
    click(&harness, "stop-session-confirm", cx);
    assert!(
        toasts(&harness, cx).contains(
            &"Couldn't stop the session: 'bob@example.com' needs owner permission on session \
          '7865f904f07f4e2981f965a6e0e7c944'"
                .to_owned()
        )
    );
}

/// The captured mine listing with `id`'s runner reported as `online`.
fn mine_with_runner(id: &str, online: bool) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0/synthetic_stop_mine.http");
    let raw = std::fs::read_to_string(path).expect("listing fixture");
    let body = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .expect("a head and a body")
        .1;
    let mut page: serde_json::Value = serde_json::from_str(body).expect("listing JSON");
    for row in page["data"].as_array_mut().expect("rows") {
        if row["id"] == id {
            row["runner_online"] = online.into();
        }
    }
    page.to_string()
}

#[gpui_kit::test]
fn a_failed_stop_reads_the_list_again_and_offers_stop_only_while_it_can(cx: &mut TestAppContext) {
    let mut routes = routes();
    routes.push((events(HOSTED), "stop_session_runner_unavailable_503.http"));
    let harness = enter(&routes, cx);
    let reads = harness.server.requests_to(MINE).len();

    stop_from_menu(&harness, HOSTED, cx);
    click(&harness, "stop-session-confirm", cx);
    assert!(
        harness.server.requests_to(MINE).len() > reads,
        "the list is read again after the failure"
    );
    open_menu(&harness, HOSTED, cx);
    assert!(
        stop_item(&harness, cx).is_some(),
        "the server still says the runner is online"
    );

    harness
        .server
        .set_json(MINE, &mine_with_runner(HOSTED, false));
    click(&harness, "session-menu-stop", cx);
    click(&harness, "stop-session-confirm", cx);
    open_menu(&harness, HOSTED, cx);
    assert_eq!(
        stop_item(&harness, cx),
        None,
        "the refreshed row's runner is offline"
    );
}

/// The failure toast is translated around the server's own reason, which
/// stays as the server wrote it.
#[gpui_kit::test]
fn an_arabic_failure_keeps_the_servers_reason(cx: &mut TestAppContext) {
    let mut routes = routes();
    routes.push((events(HOSTED), "stop_session_runner_unavailable_503.http"));
    let harness = enter_in(ARABIC, &routes, cx);

    stop_from_menu(&harness, HOSTED, cx);
    click(&harness, "stop-session-confirm", cx);
    assert_eq!(
        toasts(&harness, cx),
        ["تعذّر إيقاف الجلسة:\nCouldn't confirm the session's runner stopped. Please try again."]
    );
}

#[gpui_kit::test]
fn a_stop_that_gets_no_answer_says_so(cx: &mut TestAppContext) {
    let harness = enter(&routes(), cx);
    harness
        .server
        .set_route(&events(HOSTED), &["synthetic_not_http.http"]);
    stop_from_menu(&harness, HOSTED, cx);
    click(&harness, "stop-session-confirm", cx);
    assert_eq!(
        toasts(&harness, cx),
        ["Couldn't stop the session: Failed to fetch"]
    );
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

#[gpui_kit::test]
fn a_stop_on_its_way_cannot_be_sent_again_and_its_answer_still_shows(cx: &mut TestAppContext) {
    let mut routes = routes();
    routes.push((events(HOSTED), "stop_session_runner_unavailable_503.http"));
    let harness = enter(&routes, cx);
    let actions = format!("session-actions-{HOSTED}");
    let pending = cx
        .update_window(harness.window, move |_, window, cx| {
            window.render_frame(cx);
            window.click(SharedString::from(actions.clone()), cx);
            window.render_frame(cx);
            window.click("session-menu-stop", cx);
            window.render_frame(cx);
            window.click("stop-session-confirm", cx);
            window.render_frame(cx);
            window.click(SharedString::from(actions.clone()), cx);
            window.render_frame(cx);
            let item = window.try_find("session-menu-stop");
            window.click("session-menu-stop", cx);
            window.render_frame(cx);
            if window.try_find("stop-session-confirm").is_some() {
                window.click("stop-session-confirm", cx);
            }
            item.map(|item| item.disabled() == Some(true))
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        pending,
        Some(true),
        "Stop session waits for the first answer"
    );
    assert_eq!(posted_events(&harness).len(), 1, "sent once");
    assert_eq!(
        toasts(&harness, cx),
        [
            "Couldn't stop the session: Couldn't confirm the session's runner stopped. Please try again."
        ],
        "the first answer is shown"
    );
    if !shown(&harness, "session-menu", cx) {
        open_menu(&harness, HOSTED, cx);
    }
    assert_eq!(
        stop_item(&harness, cx),
        Some(("Stop session".to_owned(), false)),
        "answered, it can be sent again"
    );
}
