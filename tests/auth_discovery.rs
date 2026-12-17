//! Connect discovers the server's sign-in mode from its manifest and takes
//! the matching path: the no-sign-in entry, the accounts form or the browser.

mod support;

use std::sync::{Arc, Mutex, MutexGuard, Once};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::browser_sign_in::SharedBrowser;
use omnigent_native::connect::store as server_store;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::{self, MemoryKeychain, SharedKeychain};
use support::{FakeBrowser, FixtureServer, closed_origin};
use tempfile::TempDir;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const MANIFEST: &str = "/.well-known/omnigent.json";

const SINGLE_USER: &[(&str, &str)] = &[
    (MANIFEST, "well_known_header_single_user.http"),
    ("/v1/info", "v1_info_single_user.http"),
    ("/v1/me", "v1_me_single_user.http"),
];

const ACCOUNTS: &[(&str, &str)] = &[
    (MANIFEST, "well_known_accounts.http"),
    ("/v1/info", "v1_info_accounts.http"),
    ("/v1/me", "v1_me_accounts_signed_out.http"),
];

const OIDC: &[(&str, &str)] = &[
    (MANIFEST, "well_known_oidc.http"),
    ("/v1/info", "v1_info_oidc.http"),
    ("/v1/me", "v1_me_oidc_signed_out.http"),
];

const HEADER_MULTI_USER: &[(&str, &str)] = &[
    (MANIFEST, "well_known_header_multi_user.http"),
    ("/v1/info", "v1_info_header_multi_user.http"),
    ("/v1/me", "v1_me_header_multi_user.http"),
];

/// The multi-user header server of `HEADER_MULTI_USER` reached through a
/// trusted proxy that injects `X-Forwarded-Email: proxy-user@example.com`.
const TRUSTED_PROXY: &[(&str, &str)] = &[
    (MANIFEST, "well_known_header_trusted_proxy.http"),
    ("/v1/info", "v1_info_header_trusted_proxy.http"),
    ("/v1/me", "v1_me_header_trusted_proxy.http"),
];

/// The headers the app may send on discovery: none of them names a user.
const DISCOVERY_HEADERS: &[&str] = &[
    "host",
    "accept",
    "accept-encoding",
    "user-agent",
    "connection",
];

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    browser: Arc<FakeBrowser>,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

fn launch(cx: &mut TestAppContext) -> Harness {
    launch_in(ENGLISH, cx)
}

fn launch_in(language: Language, cx: &mut TestAppContext) -> Harness {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    open(dir, db, MemoryKeychain::shared(), language, cx)
}

fn open(
    dir: TempDir,
    db: Db,
    keychain: Arc<MemoryKeychain>,
    language: Language,
    cx: &mut TestAppContext,
) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let saved = server_store::current(&db).expect("saved server loads");
    cx.update(|cx| {
        gpui_kit::init(cx);
        language.apply(cx);
    });
    let browser = FakeBrowser::shared();
    let (shell_db, shell_keychain, shell_browser) = (
        db.clone(),
        keychain as SharedKeychain,
        browser.clone() as SharedBrowser,
    );
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1024.), px(720.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                AppShell::new(
                    shell_db,
                    Settings::default(),
                    saved,
                    shell_keychain,
                    shell_browser,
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
        db,
        browser,
        window,
        shell,
    }
}

/// Types `url` and selects Connect, leaving the attempt waiting for its
/// answer.
fn start_connect(harness: &Harness, url: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("server-url", cx);
        window.press(SELECT_ALL, cx);
        window.input(url, cx);
        window.click("connect", cx);
    })
    .unwrap();
}

fn connect(harness: &Harness, url: &str, cx: &mut TestAppContext) {
    start_connect(harness, url, cx);
    cx.run_until_parked();
}

fn paths(server: &FixtureServer) -> Vec<String> {
    server
        .requests()
        .into_iter()
        .map(|request| request.path)
        // The entered landing's own reads (sessions, agents, hosts).
        .filter(|path| {
            !path.starts_with("/v1/sessions")
                && !matches!(path.as_str(), "/v1/agents" | "/v1/hosts")
        })
        .collect()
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

fn entered_user(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .entered_server()
            .map(|server| server.user_id().to_owned())
    })
}

fn header_mode_message(server: &FixtureServer) -> String {
    format!(
        "{} runs in header mode, but it is not a single-user server and no trusted proxy sits \
         in front of it, so it cannot tell who you are. Ask its administrator to put it behind \
         a trusted proxy, then select Connect to try again.",
        server.authority()
    )
}

fn header_mode_message_ar(server: &FixtureServer) -> String {
    format!(
        "لا يعرف {} هويتك، إذ لا وكيل موثوق أمامه.\n\
         اطلب من مسؤوله وضعه خلف وكيل موثوق، ثم اضغط «اتصال».",
        server.authority()
    )
}

/// Every request carried only the headers any HTTP client sends: no
/// identity header, cookie or token of any name.
#[track_caller]
fn assert_sent_no_identity(server: &FixtureServer) {
    for request in server.requests() {
        assert_eq!(request.method, "GET");
        for (name, _) in &request.headers {
            assert!(
                DISCOVERY_HEADERS.contains(&name.to_ascii_lowercase().as_str()),
                "{} sent {name}",
                request.path
            );
        }
    }
}

fn saved(harness: &Harness) -> Option<String> {
    server_store::current(&harness.db)
        .expect("saved server loads")
        .map(|saved| saved.url().as_str().to_owned())
}

fn shows(harness: &Harness, id: &'static str, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some_and(|found| found.visible())
    })
    .unwrap()
}

fn label(harness: &Harness, id: &'static str, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .and_then(|found| found.label().map(str::to_owned))
    })
    .unwrap()
}

/// Connect is ready again with `typed` in the field and `error` under it,
/// and the attempt went nowhere: nothing entered, saved or opened.
#[track_caller]
fn assert_stayed_on_connect(harness: &Harness, typed: &str, error: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(typed));
        assert_eq!(window.find("connect").label(), Some("Connect"));
        assert_eq!(window.find("connect-error").label(), Some(error));
        assert!(window.try_find("cancel-connection").is_none());
        assert!(window.try_find("sign-in-page").is_none());
    })
    .unwrap();
    assert_eq!(entered(harness, cx), None);
    assert_eq!(saved(harness), None);
    assert!(
        harness.browser.opened().is_empty(),
        "the browser stays shut"
    );
}

#[gpui_kit::test]
fn a_single_user_header_server_is_entered_without_sign_in(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let harness = launch(cx);
    connect(&harness, server.origin(), cx);

    let expected = format!("{}/", server.origin());
    assert_eq!(entered(&harness, cx), Some(expected.clone()));
    assert_eq!(saved(&harness), Some(expected));
    assert_eq!(paths(&server), [MANIFEST, "/v1/info", "/v1/me"]);
    assert!(harness.browser.opened().is_empty());
    for request in server.requests() {
        assert_eq!(request.method, "GET");
        for header in ["authorization", "cookie", "x-forwarded-email"] {
            assert_eq!(
                request.header(header),
                None,
                "{} sent {header}",
                request.path
            );
        }
    }
}

#[gpui_kit::test]
fn an_accounts_server_opens_the_sign_in_form_and_never_the_browser(cx: &mut TestAppContext) {
    let server = FixtureServer::start(ACCOUNTS);
    let harness = launch(cx);
    connect(&harness, server.origin(), cx);

    assert!(shows(&harness, "sign-in-page", cx));
    assert!(
        harness.browser.opened().is_empty(),
        "accounts never opens the browser"
    );
    assert_eq!(paths(&server), [MANIFEST, "/v1/info"]);
    assert_eq!(entered(&harness, cx), None);
    assert_eq!(saved(&harness), None);
}

#[gpui_kit::test]
fn an_oidc_server_opens_the_browser_sign_in(cx: &mut TestAppContext) {
    let server = FixtureServer::start(OIDC);
    let harness = launch(cx);
    connect(&harness, server.origin(), cx);

    let opened = harness.browser.opened();
    assert_eq!(opened.len(), 1);
    assert!(
        opened[0]
            .url
            .starts_with(&format!("{}/auth/login?", server.origin())),
        "{}",
        opened[0].url
    );
    assert_eq!(
        label(&harness, "connect", cx).as_deref(),
        Some("Authenticating…")
    );
    assert_eq!(
        paths(&server),
        [MANIFEST, "/v1/info"],
        "/v1/info confirms the manifest before the browser opens"
    );
    assert!(!shows(&harness, "sign-in-page", cx));
    assert_eq!(saved(&harness), None);
}

#[gpui_kit::test]
fn a_header_server_behind_a_trusted_proxy_is_entered_as_the_proxied_user(cx: &mut TestAppContext) {
    let server = FixtureServer::start(TRUSTED_PROXY);
    let harness = launch(cx);
    connect(&harness, server.origin(), cx);

    let expected = format!("{}/", server.origin());
    assert_eq!(entered(&harness, cx), Some(expected.clone()));
    assert_eq!(
        entered_user(&harness, cx).as_deref(),
        Some("proxy-user@example.com")
    );
    assert_eq!(saved(&harness), Some(expected));
    assert_eq!(paths(&server), [MANIFEST, "/v1/info", "/v1/me"]);
    assert!(harness.browser.opened().is_empty());
    assert!(!shows(&harness, "sign-in-page", cx));
    assert_sent_no_identity(&server);
}

#[gpui_kit::test]
fn a_multi_user_header_server_without_a_trusted_proxy_is_explained(cx: &mut TestAppContext) {
    let server = FixtureServer::start(HEADER_MULTI_USER);
    let harness = launch(cx);
    connect(&harness, server.origin(), cx);

    assert_stayed_on_connect(&harness, server.origin(), &header_mode_message(&server), cx);
    assert_eq!(paths(&server), [MANIFEST, "/v1/info", "/v1/me"]);
    assert_sent_no_identity(&server);
}

#[gpui_kit::test]
fn a_header_server_without_a_trusted_proxy_is_explained_in_arabic(cx: &mut TestAppContext) {
    let server = FixtureServer::start(HEADER_MULTI_USER);
    let harness = launch_in(ARABIC, cx);
    connect(&harness, server.origin(), cx);

    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(server.origin()));
        assert_eq!(window.find("connect").label(), Some("اتصال"));
        assert_eq!(
            window.find("connect-error").label(),
            Some(header_mode_message_ar(&server).as_str())
        );
        assert!(window.try_find("sign-in-page").is_none());
    })
    .unwrap();
    assert_eq!(entered(&harness, cx), None);
    assert_eq!(saved(&harness), None);
    assert!(harness.browser.opened().is_empty());
}

#[gpui_kit::test]
fn single_user_is_never_inferred_from_an_empty_identity(cx: &mut TestAppContext) {
    let server = FixtureServer::start(&[
        (MANIFEST, "well_known_header_single_user.http"),
        ("/v1/info", "v1_info_single_user.http"),
        ("/v1/me", "v1_me_header_multi_user.http"),
    ]);
    let harness = launch(cx);
    connect(&harness, server.origin(), cx);

    assert_stayed_on_connect(&harness, server.origin(), &header_mode_message(&server), cx);
}

/// A relaunch, like any launch without a stored grant, only prefills the
/// saved server; its Connect runs the same discovery, so the server is
/// entered again only while the proxy still names the user.
#[gpui_kit::test]
fn a_saved_trusted_proxy_server_is_entered_again_only_while_the_proxy_names_the_user(
    cx: &mut TestAppContext,
) {
    let server = FixtureServer::start(TRUSTED_PROXY);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let relaunch = |cx: &mut TestAppContext| {
        let dir = TempDir::new().expect("temp dir");
        let db = Db::open_in(dir.path()).expect("database opens");
        server_store::save_entered(&db, &url).expect("save");
        open(dir, db, MemoryKeychain::shared(), ENGLISH, cx)
    };

    let harness = relaunch(cx);
    assert!(paths(&server).is_empty(), "a launch asks nothing");
    connect(&harness, url.as_str(), cx);
    assert_eq!(
        entered_user(&harness, cx).as_deref(),
        Some("proxy-user@example.com")
    );
    assert_sent_no_identity(&server);
    drop(harness);

    server.set_route("/v1/me", &["v1_me_header_multi_user.http"]);
    let harness = relaunch(cx);
    connect(&harness, url.as_str(), cx);
    assert_eq!(entered(&harness, cx), None);
    assert!(harness.browser.opened().is_empty());
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(url.as_str()));
        assert_eq!(
            window.find("connect-error").label(),
            Some(header_mode_message(&server).as_str())
        );
    })
    .unwrap();
    assert_eq!(saved(&harness), Some(url.as_str().to_owned()));
}

#[gpui_kit::test]
fn a_mode_the_app_does_not_offer_is_reported_and_not_guessed(cx: &mut TestAppContext) {
    for manifest in [
        "well_known_custom.http",
        "well_known_none.http",
        "synthetic_well_known_nomode.http",
        "synthetic_well_known_auth_empty.http",
        "synthetic_well_known_mode_null.http",
        "synthetic_well_known_mode_number.http",
        "synthetic_well_known_auth_string.http",
    ] {
        let server = FixtureServer::start(&[
            (MANIFEST, manifest),
            ("/v1/info", "v1_info_single_user.http"),
            ("/v1/me", "v1_me_single_user.http"),
        ]);
        let harness = launch(cx);
        connect(&harness, server.origin(), cx);

        assert_stayed_on_connect(
            &harness,
            server.origin(),
            &format!(
                "{} uses a sign-in method this app doesn't support.",
                server.authority()
            ),
            cx,
        );
        assert_eq!(paths(&server), [MANIFEST], "{manifest}");
    }
}

/// A manifest that `/v1/info` contradicts is a gateway misconfigured or
/// not Omnigent, never a mode to guess: v0.24.0 derives both from one
/// helper (`app.py:4094-4096`), so the browser never opens at a sign-in
/// that is not there.
#[gpui_kit::test]
fn a_manifest_that_v1_info_contradicts_is_not_routed(cx: &mut TestAppContext) {
    for (manifest, info) in [
        ("well_known_accounts.http", "v1_info_oidc.http"),
        ("well_known_accounts.http", "v1_info_single_user.http"),
        ("well_known_oidc.http", "v1_info_single_user.http"),
        ("well_known_oidc.http", "v1_info_accounts.http"),
        (
            "well_known_header_single_user.http",
            "v1_info_accounts.http",
        ),
    ] {
        let server = FixtureServer::start(&[
            (MANIFEST, manifest),
            ("/v1/info", info),
            ("/v1/me", "v1_me_single_user.http"),
        ]);
        let harness = launch(cx);
        connect(&harness, server.origin(), cx);

        assert_stayed_on_connect(
            &harness,
            server.origin(),
            "This address did not answer as an Omnigent server.",
            cx,
        );
        assert_eq!(
            paths(&server),
            [MANIFEST, "/v1/info"],
            "{manifest} with {info}"
        );
    }
}

#[gpui_kit::test]
fn a_server_without_a_usable_manifest_is_not_routed(cx: &mut TestAppContext) {
    for manifest in [
        "well_known_not_found.http",
        "synthetic_well_known_html.http",
        "synthetic_well_known_redirect.http",
        "synthetic_well_known_badjson.http",
        "synthetic_ok_json.http",
    ] {
        let server = FixtureServer::start(&[
            (MANIFEST, manifest),
            ("/v1/info", "v1_info_single_user.http"),
            ("/v1/me", "v1_me_single_user.http"),
        ]);
        let harness = launch(cx);
        connect(&harness, server.origin(), cx);

        assert_stayed_on_connect(
            &harness,
            server.origin(),
            &format!(
                "Couldn't find out how to sign in to {}. Check that it runs Omnigent 0.24.0, \
                 then select Connect to try again.",
                server.authority()
            ),
            cx,
        );
        assert_eq!(paths(&server), [MANIFEST], "{manifest}");
    }
}

#[gpui_kit::test]
fn a_server_that_cannot_be_reached_keeps_the_url_with_its_error(cx: &mut TestAppContext) {
    let harness = launch(cx);
    let closed = closed_origin();
    connect(&harness, &closed, cx);
    assert_stayed_on_connect(
        &harness,
        &closed,
        "Connection refused. Check that the server is running.",
        cx,
    );

    for (manifest, error) in [
        ("synthetic_502_bad_gateway.http", "502 Bad Gateway"),
        ("synthetic_well_known_forbidden.http", "403 Forbidden"),
    ] {
        let server = FixtureServer::start(&[(MANIFEST, manifest)]);
        connect(&harness, server.origin(), cx);
        assert_stayed_on_connect(&harness, server.origin(), error, cx);
        assert_eq!(paths(&server), [MANIFEST]);
    }
}

#[gpui_kit::test]
fn connecting_shows_progress_with_a_cancel_connection_button(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let harness = launch(cx);
    start_connect(&harness, server.origin(), cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("Connecting…"));
        let cancel = window.find("cancel-connection");
        assert!(cancel.visible());
        assert_eq!(cancel.label(), Some("Cancel connection"));
        assert!(window.try_find("cancel-sign-in").is_none());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!shows(&harness, "cancel-connection", cx));
}

/// Cancels the attempt Connect started, then lets everything it was waiting
/// for arrive.
fn cancel_while_connecting(harness: &Harness, url: &str, cx: &mut TestAppContext) {
    start_connect(harness, url, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("cancel-connection", cx);
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("Connect"));
        assert_eq!(window.find("connect").focused(), Some(true));
        assert!(window.try_find("cancel-connection").is_none());
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_cancelled_attempt_never_hands_off(cx: &mut TestAppContext) {
    for routes in [SINGLE_USER, ACCOUNTS, OIDC] {
        let server = FixtureServer::start(routes);
        let harness = launch(cx);
        cancel_while_connecting(&harness, server.origin(), cx);

        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("server-url").value(), Some(server.origin()));
            assert_eq!(window.find("connect").label(), Some("Connect"));
            assert!(window.try_find("connect-error").is_none(), "no message");
            assert!(window.try_find("sign-in-page").is_none(), "no form");
        })
        .unwrap();
        assert_eq!(entered(&harness, cx), None, "nothing entered");
        assert_eq!(saved(&harness), None, "nothing saved");
        assert!(
            harness.browser.opened().is_empty(),
            "no late browser launch"
        );
    }
}

#[gpui_kit::test]
fn the_next_connect_supersedes_a_cancelled_attempt(cx: &mut TestAppContext) {
    let oidc = FixtureServer::start(OIDC);
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch(cx);
    cancel_while_connecting(&harness, oidc.origin(), cx);
    connect(&harness, local.origin(), cx);

    let expected = format!("{}/", local.origin());
    assert_eq!(entered(&harness, cx), Some(expected.clone()));
    assert_eq!(saved(&harness), Some(expected));
    assert!(
        harness.browser.opened().is_empty(),
        "the cancelled OIDC attempt stays shut"
    );
}

#[gpui_kit::test]
fn a_relaunch_routes_the_saved_server_by_its_manifest(cx: &mut TestAppContext) {
    let server = FixtureServer::start(&[
        (MANIFEST, "well_known_not_found.http"),
        ("/v1/info", "v1_info_oidc.http"),
        ("/oauth/token", "oauth_token_refresh_oidc_success.http"),
        ("/v1/me", "v1_me_bearer_oidc_native_token.http"),
    ]);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    server_store::save_entered(&db, &url).expect("save");
    sign_in::store::remember(&db, &url, "probe@example.com", true).expect("remember");
    let keychain = MemoryKeychain::shared();
    keychain.put(&url, "redactedGrant100000000000000000000000000000");
    let harness = open(dir, db, keychain, ENGLISH, cx);

    assert_eq!(
        paths(&server),
        [MANIFEST],
        "no grant is used without a route"
    );
    assert_eq!(entered(&harness, cx), None);
    assert!(harness.browser.opened().is_empty());
    assert_eq!(
        label(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't find out how to sign in to {}. Check that it runs Omnigent 0.24.0, \
             then select Connect to try again.",
            server.authority()
        ))
    );
}

#[gpui_kit::test]
fn discovery_reads_in_arabic(cx: &mut TestAppContext) {
    let server = FixtureServer::start(HEADER_MULTI_USER);
    let harness = launch_in(ARABIC, cx);
    start_connect(&harness, server.origin(), cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("جارٍ الاتصال…"));
        assert_eq!(
            window.find("cancel-connection").label(),
            Some("إلغاء الاتصال")
        );
    })
    .unwrap();
    cx.run_until_parked();

    let absent = FixtureServer::start(&[(MANIFEST, "well_known_not_found.http")]);
    connect(&harness, absent.origin(), cx);
    assert_eq!(
        label(&harness, "connect-error", cx),
        Some(format!(
            "تعذّر معرفة طريقة الدخول إلى {}.\nتأكد أنه يشغّل Omnigent 0.24.0 ثم اضغط «اتصال».",
            absent.authority()
        ))
    );

    let custom = FixtureServer::start(&[(MANIFEST, "well_known_custom.http")]);
    connect(&harness, custom.origin(), cx);
    assert_eq!(
        label(&harness, "connect-error", cx),
        Some(format!(
            "لا يدعم التطبيق طريقة الدخول إلى {}.",
            custom.authority()
        ))
    );
}

#[gpui_kit::test]
fn a_manifest_that_never_comes_times_out_after_five_seconds(cx: &mut TestAppContext) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let origin = format!("http://{}", listener.local_addr().expect("local address"));
    let held = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("the manifest is asked for");
        std::thread::sleep(std::time::Duration::from_secs(7));
        drop(stream);
    });
    let harness = launch(cx);
    let started = std::time::Instant::now();
    connect(&harness, &origin, cx);

    assert!(started.elapsed() < std::time::Duration::from_secs(7));
    assert_stayed_on_connect(&harness, &origin, "The server did not answer in time.", cx);
    held.join().unwrap();
}
