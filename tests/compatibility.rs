mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::store as server_store;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::MemoryKeychain;
use serde_json::{Value, json};
use support::{FakeBrowser, FixtureServer};
use tempfile::TempDir;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const SINGLE_USER: &[(&str, &str)] = &[
    (
        "/.well-known/omnigent.json",
        "well_known_header_single_user.http",
    ),
    ("/v1/info", "v1_info_single_user.http"),
    ("/v1/me", "v1_me_single_user.http"),
];

const ACCOUNTS: &[(&str, &str)] = &[
    ("/.well-known/omnigent.json", "well_known_accounts.http"),
    ("/v1/info", "v1_info_accounts.http"),
];

const OIDC: &[(&str, &str)] = &[
    ("/.well-known/omnigent.json", "well_known_oidc.http"),
    ("/v1/info", "v1_info_oidc.http"),
];

const VERSION_WARNING: &str = "Warning: this server reports Omnigent 0.25.0, but this app is \
                               built for 0.24.0. Some features may not work.";
const FEATURES_WARNING: &str = "Warning: this server reports features that differ from Omnigent \
                                0.24.0, which this app is built for. Some features may not work.";
const VERSION_SUMMARY: &str = "Omnigent 0.25.0 (this app is built for 0.24.0)";
const FEATURES_SUMMARY: &str = "Different features (this app is built for 0.24.0)";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

/// The recorded v0.24.0 `GET /v1/info` answer named by `fixture`, changed
/// by `edit`.
fn info(fixture: &str, edit: impl FnOnce(&mut Value)) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0")
        .join(fixture);
    let raw = std::fs::read_to_string(&path).expect("fixture");
    let body = &raw[raw.find("\n{").expect("JSON body") + 1..];
    let mut value: Value = serde_json::from_str(body.trim()).expect("JSON");
    edit(&mut value);
    value.to_string()
}

/// A server answering `routes`, with `/v1/info` from `fixture` changed by
/// `edit`.
fn server(routes: &[(&str, &str)], fixture: &str, edit: impl FnOnce(&mut Value)) -> FixtureServer {
    let server = FixtureServer::start(routes);
    server.set_json("/v1/info", &info(fixture, edit));
    server
}

fn launch(language: Language, cx: &mut TestAppContext) -> Harness {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let current = server_store::current(&db).expect("saved server loads");
    cx.update(|cx| {
        gpui_kit::init(cx);
        language.apply(cx);
    });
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
                AppShell::new(
                    db,
                    Settings::default(),
                    current,
                    MemoryKeychain::shared(),
                    FakeBrowser::shared(),
                    window,
                    cx,
                )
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
        window,
        shell,
    }
}

fn connect_to(harness: &Harness, origin: &str, cx: &mut TestAppContext) {
    type_url(harness, origin, cx);
    click(harness, "connect", cx);
}

fn type_url(harness: &Harness, text: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("server-url", cx);
        window.press(SELECT_ALL, cx);
        window.input(text, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(harness: &Harness, id: impl Into<SharedString>, cx: &mut TestAppContext) {
    let id = id.into();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn entered(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .entered_server()
            .map(|server| server.url().as_str().to_owned())
    })
}

/// The text of the advisory `id`, if it is shown.
fn advisory(
    harness: &Harness,
    id: impl Into<SharedString>,
    cx: &mut TestAppContext,
) -> Option<String> {
    let id = id.into();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .filter(|advisory| advisory.visible())
            .and_then(|advisory| advisory.label().map(str::to_owned))
    })
    .unwrap()
}

fn open_servers(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-alt-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
    click(harness, "settings-nav-servers", cx);
}

fn row_advisory(origin: &str) -> SharedString {
    let url = ServerUrl::parse(origin).expect("server URL");
    SharedString::from(format!("server-meta:{url}"))
}

#[gpui_kit::test]
fn a_v0_24_0_server_is_entered_with_no_warning(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, server.origin(), cx);
    assert!(entered(&harness, cx).is_some());

    open_servers(&harness, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("server-connected").visible());
    })
    .unwrap();
    assert_eq!(advisory(&harness, row_advisory(server.origin()), cx), None);
}

#[gpui_kit::test]
fn another_version_warns_beside_the_sign_in_form_which_still_works(cx: &mut TestAppContext) {
    let server = server(ACCOUNTS, "v1_info_accounts.http", |info| {
        info["server_version"] = json!("0.25.0");
    });
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, server.origin(), cx);

    assert_eq!(
        advisory(&harness, "sign-in-compatibility", cx).as_deref(),
        Some(VERSION_WARNING)
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("username").visible());
        assert!(window.find("password").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_different_capability_on_v0_24_0_warns_in_servers_settings(cx: &mut TestAppContext) {
    let server = server(SINGLE_USER, "v1_info_single_user.http", |info| {
        info["session_rewind"] = json!(false);
    });
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, server.origin(), cx);
    assert!(
        entered(&harness, cx).is_some(),
        "the warning does not stop entry"
    );

    open_servers(&harness, cx);
    assert_eq!(
        advisory(&harness, row_advisory(server.origin()), cx).as_deref(),
        Some(FEATURES_SUMMARY)
    );
}

#[gpui_kit::test]
fn missing_or_unrecognised_metadata_is_not_a_mismatch(cx: &mut TestAppContext) {
    let server = server(SINGLE_USER, "v1_info_single_user.http", |info| {
        let info = info.as_object_mut().unwrap();
        info.insert("server_version".into(), json!(null));
        info.remove("session_rewind");
        info.insert("project_mute".into(), json!("off"));
        info.insert("session_event_types".into(), json!({"message": true}));
        info.insert("a_capability_from_later".into(), json!(false));
    });
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, server.origin(), cx);
    assert!(entered(&harness, cx).is_some());

    open_servers(&harness, cx);
    assert_eq!(advisory(&harness, row_advisory(server.origin()), cx), None);
}

#[gpui_kit::test]
fn unknown_metadata_does_not_hide_a_proven_difference(cx: &mut TestAppContext) {
    let server = server(SINGLE_USER, "v1_info_single_user.http", |info| {
        info["server_version"] = json!(["0", "25"]);
        info["session_mute"] = json!(false);
    });
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, server.origin(), cx);

    open_servers(&harness, cx);
    assert_eq!(
        advisory(&harness, row_advisory(server.origin()), cx).as_deref(),
        Some(FEATURES_SUMMARY)
    );
}

#[gpui_kit::test]
fn the_connect_page_warns_while_the_browser_signs_in_and_forgets_it_for_another_address(
    cx: &mut TestAppContext,
) {
    let oidc = server(OIDC, "v1_info_oidc.http", |info| {
        info["server_version"] = json!("0.25.0");
    });
    let failing = FixtureServer::start(&[]);
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, oidc.origin(), cx);

    assert_eq!(
        advisory(&harness, "connect-compatibility", cx).as_deref(),
        Some(VERSION_WARNING)
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("Authenticating…"));
        assert!(window.find("cancel-sign-in").visible());
    })
    .unwrap();

    click(&harness, "cancel-sign-in", cx);
    assert_eq!(
        advisory(&harness, "connect-compatibility", cx).as_deref(),
        Some(VERSION_WARNING),
        "it stays beside the cancelled sign-in's message"
    );

    connect_to(&harness, failing.origin(), cx);
    assert_eq!(advisory(&harness, "connect-compatibility", cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("connect-error").visible(),
            "the failure keeps its own error"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn editing_the_address_drops_the_warning(cx: &mut TestAppContext) {
    let oidc = server(OIDC, "v1_info_oidc.http", |info| {
        info["session_mute"] = json!(false);
    });
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, oidc.origin(), cx);
    click(&harness, "cancel-sign-in", cx);
    assert_eq!(
        advisory(&harness, "connect-compatibility", cx).as_deref(),
        Some(FEATURES_WARNING)
    );

    type_url(&harness, "http://localhost:6767", cx);
    assert_eq!(advisory(&harness, "connect-compatibility", cx), None);
}

#[gpui_kit::test]
fn each_server_keeps_its_own_warning_when_switching(cx: &mut TestAppContext) {
    let newer = server(SINGLE_USER, "v1_info_single_user.http", |info| {
        info["server_version"] = json!("0.25.0");
    });
    let baseline = FixtureServer::start(SINGLE_USER);
    let harness = launch(ENGLISH, cx);
    connect_to(&harness, newer.origin(), cx);
    open_servers(&harness, cx);
    click(&harness, "connect-to-new-server", cx);
    connect_to(&harness, baseline.origin(), cx);
    assert_eq!(
        entered(&harness, cx),
        Some(format!("{}/", baseline.origin()))
    );

    open_servers(&harness, cx);
    assert_eq!(
        advisory(&harness, row_advisory(baseline.origin()), cx),
        None
    );
    assert_eq!(
        advisory(&harness, row_advisory(newer.origin()), cx).as_deref(),
        Some(VERSION_SUMMARY)
    );
}

#[gpui_kit::test]
fn the_warning_reads_in_arabic(cx: &mut TestAppContext) {
    let server = server(ACCOUNTS, "v1_info_accounts.http", |info| {
        info["server_version"] = json!("0.25.0");
    });
    let harness = launch(ARABIC, cx);
    connect_to(&harness, server.origin(), cx);
    assert_eq!(
        advisory(&harness, "sign-in-compatibility", cx).as_deref(),
        Some(
            "تحذير: يعمل هذا الخادم بالإصدار 0.25.0،\nوهذا التطبيق مبني للإصدار 0.24.0.\nقد لا تعمل بعض الميزات."
        )
    );
}
