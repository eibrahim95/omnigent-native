mod support;

use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::Theme;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::browser_sign_in::{CALLBACK_POLL, RECEIVED_PAGE};
use omnigent_native::connect::store as server_store;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::{self, MemoryKeychain, SharedKeychain};
use sha2::{Digest as _, Sha256};
use support::{BrowserAct, FakeBrowser, FixtureServer};
use tempfile::TempDir;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

/// The values the v0.24.0 OIDC server issued in the fixtures.
const USER: &str = "probe@example.com";
const CODE: &str = "redactedCode1000000000000000000000000000000";
const GRANT: &str = "redactedGrant100000000000000000000000000000";
const NATIVE_TOKEN_START: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJwcm9iZUBleGFtcGxlLmNvbSIsImlhdCI6MTc5NzAwMzk3MiwiZXhwIjoxNzk3MDMyNzcy";
const REFRESHED_TOKEN_START: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJwcm9iZUBleGFtcGxlLmNvbSIsImlhdCI6MTc5NzAwMzk3MiwiZXhwIjoxNzk3MDA3NTcy";

const OIDC: &[(&str, &str)] = &[
    ("/.well-known/omnigent.json", "well_known_oidc.http"),
    ("/v1/info", "v1_info_oidc.http"),
    ("/auth/native-token", "auth_native_token_success.http"),
    ("/v1/me", "v1_me_bearer_oidc_native_token.http"),
    ("/oauth/token", "oauth_token_refresh_oidc_success.http"),
];

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    keychain: Arc<MemoryKeychain>,
    browser: Arc<FakeBrowser>,
    server: FixtureServer,
    url: ServerUrl,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

#[derive(Default)]
struct Setup {
    /// A browser sign-in recorded for the server, with its grant stored.
    signed_in_before: bool,
    language: Option<Language>,
}

fn launch(setup: Setup, cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let server = FixtureServer::start(OIDC);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let keychain = MemoryKeychain::shared();
    if setup.signed_in_before {
        server_store::save_entered(&db, &url).expect("save");
        sign_in::store::remember(&db, &url, USER, true).expect("remember");
        keychain.put(&url, GRANT);
    }
    let browser = FakeBrowser::shared();
    let (window, shell) = open(&db, &keychain, &browser, setup.language, cx);
    Harness {
        dir,
        _locale: locale,
        db,
        keychain,
        browser,
        server,
        url,
        window,
        shell,
    }
}

/// Opens the app's window on `db`, as a launch does.
fn open(
    db: &Db,
    keychain: &Arc<MemoryKeychain>,
    browser: &Arc<FakeBrowser>,
    language: Option<Language>,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<AppShell>) {
    let saved = server_store::current(db).expect("saved server loads");
    let language = language.unwrap_or(ENGLISH);
    cx.update(|cx| {
        gpui_kit::init(cx);
        language.apply(cx);
        Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());
    });
    let (db, keychain, browser) = (
        db.clone(),
        keychain.clone() as SharedKeychain,
        browser.clone() as omnigent_native::browser_sign_in::SharedBrowser,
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
                    db,
                    Settings::default(),
                    saved,
                    keychain,
                    browser,
                    window,
                    cx,
                )
            })
        })
    });
    let opened = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens");
    cx.run_until_parked();
    opened
}

fn connect(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("server-url", cx);
        window.press(SELECT_ALL, cx);
        window.input(harness.server.origin(), cx);
        window.click("connect", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(harness: &Harness, id: &'static str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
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

fn label_of(harness: &Harness, id: &'static str, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .and_then(|found| found.label().map(str::to_owned))
    })
    .unwrap()
}

fn visible(harness: &Harness, id: &'static str, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some_and(|found| found.visible())
    })
    .unwrap()
}

/// Types into the address field and reports whether the text changed.
fn field_takes_typing(harness: &Harness, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let before = window.find("server-url").value().map(str::to_owned);
        window.click("server-url", cx);
        window.press(SELECT_ALL, cx);
        window.press("backspace", cx);
        window.input("x", cx);
        window.render_frame(cx);
        window.find("server-url").value().map(str::to_owned) != before
    })
    .unwrap()
}

/// Plays the user's browser coming back with the fixture code, then lets
/// the app notice it.
fn come_back(harness: &Harness, cx: &mut TestAppContext) -> String {
    let answer = harness.browser.come_back_with_code(CODE).expect("answered");
    cx.executor().advance_clock(CALLBACK_POLL);
    cx.run_until_parked();
    answer
}

fn grant_flag(harness: &Harness) -> bool {
    server_store::find(&harness.db, &harness.url)
        .expect("load")
        .is_some_and(|saved| saved.grant_in_keychain())
}

/// The paths the sign-in requested, without those of the session list that
/// opens once the server is entered.
fn paths(harness: &Harness) -> Vec<String> {
    harness
        .server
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

fn form(body: &str) -> Vec<(String, String)> {
    url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect()
}

fn url_safe(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn body(answer: &str) -> &str {
    answer.split_once("\r\n\r\n").map_or("", |(_, body)| body)
}

/// Whether the attempt's loopback listener still takes connections.
fn listening(redirect_uri: &str) -> bool {
    let url = url::Url::parse(redirect_uri).expect("redirect URI");
    let addr = url.socket_addrs(|| None).expect("address")[0];
    std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_ok()
}

#[gpui_kit::test]
fn connect_to_an_oidc_server_opens_the_browser_at_its_sign_in_page(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);

    let opened = harness.browser.opened();
    assert_eq!(opened.len(), 1, "the browser opens once");
    let login = &opened[0];
    assert!(
        login
            .url
            .starts_with(&format!("{}/auth/login?", harness.server.origin())),
        "{}",
        login.url
    );
    assert_eq!(
        login.param_names(),
        [
            "native_redirect_uri",
            "native_state",
            "code_challenge",
            "code_challenge_method"
        ]
    );
    let redirect = url::Url::parse(&login.redirect_uri()).expect("redirect URI");
    assert_eq!(redirect.scheme(), "http");
    assert_eq!(redirect.host_str(), Some("127.0.0.1"));
    assert_eq!(redirect.path(), "/callback");
    assert!(redirect.port().is_some_and(|port| port != 0));
    assert!(
        login.redirect_listening,
        "the listener is bound before the browser opens"
    );
    let state = login.state();
    assert_eq!(state.len(), 32);
    assert!(url_safe(&state), "{state}");
    let challenge = login.param("code_challenge").expect("challenge");
    assert_eq!(challenge.len(), 43);
    assert!(url_safe(&challenge), "{challenge}");
    assert_eq!(
        login.param("code_challenge_method").as_deref(),
        Some("S256")
    );

    assert_eq!(
        paths(&harness),
        ["/.well-known/omnigent.json", "/v1/info"],
        "nothing is exchanged yet"
    );
    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Authenticating…")
    );
    assert!(visible(&harness, "cancel-sign-in", cx));
    assert_eq!(
        label_of(&harness, "cancel-sign-in", cx).as_deref(),
        Some("Cancel sign-in")
    );
    assert!(
        !field_takes_typing(&harness, cx),
        "the address is fixed for the attempt"
    );
    assert!(!visible(&harness, "connect-error", cx), "no dead end");
}

#[gpui_kit::test]
fn the_matching_callback_is_exchanged_once_verified_and_enters_the_server(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let login = harness.browser.last();

    let answer = come_back(&harness, cx);

    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    assert_eq!(
        body(&answer),
        RECEIVED_PAGE,
        "the pinned page, byte for byte"
    );
    assert_eq!(
        paths(&harness),
        [
            "/.well-known/omnigent.json",
            "/v1/info",
            "/auth/native-token",
            "/v1/me"
        ]
    );
    let exchange = &harness.server.requests_to("/auth/native-token")[0];
    assert_eq!(exchange.method, "POST");
    assert_eq!(
        exchange.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    let fields = form(&exchange.body);
    let names: Vec<_> = fields.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["code", "code_verifier", "redirect_uri"]);
    assert_eq!(fields[0].1, CODE);
    let verifier = &fields[1].1;
    assert_eq!(verifier.len(), 86);
    assert_eq!(
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        login.param("code_challenge").unwrap(),
        "the verifier proves the challenge the browser carried"
    );
    assert_eq!(fields[2].1, login.redirect_uri());
    let me = &harness.server.requests_to("/v1/me")[0];
    let bearer = me.header("authorization").expect("bearer sent");
    assert!(
        bearer.starts_with(&format!("Bearer {NATIVE_TOKEN_START}")),
        "{bearer}"
    );
    assert_eq!(me.header("cookie"), None);

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
    assert!(visible(&harness, "sessions-page", cx));
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT)
    );
    assert!(grant_flag(&harness));
    assert!(
        harness.browser.come_back_with_code(CODE).is_err(),
        "a second callback is refused"
    );
    assert_eq!(harness.server.requests_to("/auth/native-token").len(), 1);
}

#[gpui_kit::test]
fn a_browser_sign_in_keeps_no_token_on_disk(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness.browser.act(BrowserAct::ReturnCode(CODE.into()));
    connect(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));

    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(harness.dir.path())
        .expect("read dir")
        .flatten()
    {
        bytes.extend(std::fs::read(entry.path()).unwrap_or_default());
    }
    assert!(!bytes.is_empty());
    for secret in [CODE, GRANT, NATIVE_TOKEN_START] {
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "{secret} was written to the data folder"
        );
    }
}

#[gpui_kit::test]
fn the_grant_is_not_kept_when_the_server_refuses_the_new_token(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness
        .server
        .set_route("/v1/me", &["v1_me_oidc_signed_out.http"]);
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_oidc_unknown.http"]);
    harness.browser.act(BrowserAct::ReturnCode(CODE.into()));
    connect(&harness, cx);

    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(harness.keychain.stored(&harness.url), None);
    assert!(!grant_flag(&harness));
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Connect")
    );
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "{} didn't accept the session. Select Connect to sign in again in your browser.",
            harness.server.authority()
        ))
    );
    nothing_kept(&harness);
}

#[gpui_kit::test]
fn a_browser_that_cannot_open_ends_the_attempt_and_closes_the_listener(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness
        .browser
        .act(BrowserAct::Fail("no browser found".into()));
    connect(&harness, cx);

    let login = harness.browser.last();
    assert!(!listening(&login.redirect_uri()));
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Connect")
    );
    assert!(!visible(&harness, "cancel-sign-in", cx));
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't open your browser to sign in to {}.",
            harness.server.authority()
        ))
    );
    assert_eq!(paths(&harness), ["/.well-known/omnigent.json", "/v1/info"]);
    assert!(
        harness.browser.come_back_with_code(CODE).is_err(),
        "a callback after the attempt ended is refused"
    );
    poll(cx);
    assert_eq!(paths(&harness), ["/.well-known/omnigent.json", "/v1/info"]);
    nothing_kept(&harness);
    assert!(
        field_takes_typing(&harness, cx),
        "the address is editable again"
    );
}

#[gpui_kit::test]
fn a_retry_after_a_browser_that_could_not_open_signs_in(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness
        .browser
        .act(BrowserAct::Fail("no browser found".into()));
    connect(&harness, cx);
    harness.browser.act(BrowserAct::Wait);

    click(&harness, "connect", cx);
    come_back(&harness, cx);

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
    assert_eq!(harness.browser.opened().len(), 2);
}

#[gpui_kit::test]
fn cancel_returns_to_connect_releases_the_listener_and_a_retry_starts_afresh(
    cx: &mut TestAppContext,
) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let first = harness.browser.last();
    assert!(listening(&first.redirect_uri()));

    click(&harness, "cancel-sign-in", cx);

    assert!(
        !listening(&first.redirect_uri()),
        "the listener is released"
    );
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Connect")
    );
    assert!(!visible(&harness, "cancel-sign-in", cx));
    assert_eq!(
        label_of(&harness, "connect-error", cx).as_deref(),
        Some("Login cancelled")
    );
    assert!(harness.browser.come_back_with_code(CODE).is_err());
    cx.executor().advance_clock(CALLBACK_POLL);
    cx.run_until_parked();
    assert_eq!(entered_user(&harness, cx), None);

    click(&harness, "connect", cx);

    let opened = harness.browser.opened();
    assert_eq!(opened.len(), 2);
    let second = &opened[1];
    assert_ne!(second.state(), first.state());
    assert_ne!(
        second.param("code_challenge"),
        first.param("code_challenge")
    );
    assert_ne!(second.redirect_uri(), first.redirect_uri());
    come_back(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
    assert_eq!(harness.server.requests_to("/auth/native-token").len(), 1);
}

#[gpui_kit::test]
fn launch_restores_a_browser_sign_in_from_its_grant_without_the_browser(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            signed_in_before: true,
            ..Default::default()
        },
        cx,
    );

    assert!(harness.browser.opened().is_empty());
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
    assert_eq!(
        paths(&harness),
        [
            "/.well-known/omnigent.json",
            "/v1/info",
            "/oauth/token",
            "/v1/me"
        ]
    );
    let me = &harness.server.requests_to("/v1/me")[0];
    let bearer = me.header("authorization").expect("bearer sent");
    assert!(
        bearer.starts_with(&format!("Bearer {REFRESHED_TOKEN_START}")),
        "{bearer}"
    );
}

#[gpui_kit::test]
fn launch_never_opens_the_browser_when_the_grant_is_ended(cx: &mut TestAppContext) {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let server = FixtureServer::start(OIDC);
    server.set_route("/oauth/token", &["oauth_token_refresh_oidc_unknown.http"]);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let keychain = MemoryKeychain::shared();
    server_store::save_entered(&db, &url).expect("save");
    sign_in::store::remember(&db, &url, USER, true).expect("remember");
    keychain.put(&url, GRANT);
    let browser = FakeBrowser::shared();
    let (window, shell) = open(&db, &keychain, &browser, None, cx);
    let harness = Harness {
        dir,
        _locale: locale,
        db,
        keychain,
        browser,
        server,
        url,
        window,
        shell,
    };

    assert!(
        harness.browser.opened().is_empty(),
        "a launch never opens the browser"
    );
    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Connect")
    );
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "{} ended your session. Select Connect to sign in again.",
            harness.server.authority()
        ))
    );
    assert_eq!(harness.keychain.stored(&harness.url), None);

    click(&harness, "connect", cx);

    assert_eq!(harness.browser.opened().len(), 1, "Connect opens it");
}

#[gpui_kit::test]
fn launch_without_a_stored_grant_asks_for_connect_instead_of_opening_the_browser(
    cx: &mut TestAppContext,
) {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let server = FixtureServer::start(OIDC);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    server_store::save_entered(&db, &url).expect("save");
    sign_in::store::remember(&db, &url, USER, true).expect("remember");
    let keychain = MemoryKeychain::shared();
    let browser = FakeBrowser::shared();
    let (window, _shell) = open(&db, &keychain, &browser, None, cx);
    drop(locale);

    assert!(browser.opened().is_empty());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("connect-error").label(),
            Some(
                format!(
                    "Sign in to {} to continue. Select Connect to open your browser.",
                    server.authority()
                )
                .as_str()
            )
        );
    })
    .unwrap();
    assert_eq!(server.requests_to("/oauth/token").len(), 0);
}

#[gpui_kit::test]
fn a_relaunch_after_a_browser_sign_in_restores_it_silently(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness.browser.act(BrowserAct::ReturnCode(CODE.into()));
    connect(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
    cx.update_window(harness.window, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    let relaunched = FakeBrowser::shared();
    let (_, shell) = open(&harness.db, &harness.keychain, &relaunched, None, cx);

    assert!(relaunched.opened().is_empty());
    let user = cx.update(|cx| {
        shell
            .read(cx)
            .entered_server()
            .map(|server| server.user_id().to_owned())
    });
    assert_eq!(user.as_deref(), Some(USER));
    assert_eq!(harness.server.requests_to("/auth/native-token").len(), 1);
}

#[gpui_kit::test]
fn the_waiting_state_reads_in_arabic(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            language: Some(ARABIC),
            ..Default::default()
        },
        cx,
    );
    connect(&harness, cx);

    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("جارٍ المصادقة…")
    );
    assert_eq!(
        label_of(&harness, "cancel-sign-in", cx).as_deref(),
        Some("إلغاء تسجيل الدخول")
    );
    come_back(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
}

#[gpui_kit::test]
fn a_browser_sign_in_that_cannot_be_renewed_returns_to_connect_not_to_a_password_form(
    cx: &mut TestAppContext,
) {
    let harness = launch(Setup::default(), cx);
    harness.browser.act(BrowserAct::ReturnCode(CODE.into()));
    connect(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
    harness
        .server
        .set_route("/oauth/token", &["synthetic_502_bad_gateway.http"]);

    for _ in 0..(8 * 60 + 5) {
        cx.executor().advance_clock(Duration::from_secs(60));
        cx.run_until_parked();
    }

    assert_eq!(entered_user(&harness, cx), None);
    assert!(!visible(&harness, "sign-in-page", cx));
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Sign in to {} to continue. Select Connect to open your browser.",
            harness.server.authority()
        ))
    );
    assert_eq!(
        harness.browser.opened().len(),
        1,
        "no browser opens by itself"
    );
}

/// The loopback pages of the official desktop at v0.24.0
/// (`oidc-credentials.js:116-129`), byte for byte.
const PINNED_NOT_COMPLETED_PAGE: &str = "<html><body style=\"font-family:system-ui;text-align:center;padding:60px\"><h2>Sign-in was not completed</h2><p>Close this tab and try connecting again in Omnigent.</p></body></html>";
const PINNED_COULD_NOT_BE_COMPLETED_PAGE: &str = "<html><body style=\"font-family:system-ui;text-align:center;padding:60px\"><h2>Sign-in could not be completed</h2><p>Close this tab and try connecting again in Omnigent.</p></body></html>";
const MISMATCH_ANSWER: &str = "This callback does not match the current sign-in.";
/// What the v0.24.0 server sends the browser back with when the user
/// declines at the identity provider (`auth_callback_native_denied.http`).
const DENIAL: &str = "Sign-in was cancelled or declined at the identity provider.";

/// Lets the app notice what the listener received.
fn poll(cx: &mut TestAppContext) {
    cx.executor().advance_clock(CALLBACK_POLL);
    cx.run_until_parked();
}

/// Nothing from a failed attempt was kept: no grant in the keychain, no
/// server saved, no account recorded.
fn nothing_kept(harness: &Harness) {
    assert_eq!(harness.keychain.stored(&harness.url), None);
    assert_eq!(
        server_store::find(&harness.db, &harness.url).expect("load"),
        None
    );
    assert_eq!(server_store::current(&harness.db).expect("load"), None);
}

/// The Connect form is back and usable: Connect, no cancel, an editable address.
fn connect_is_usable(harness: &Harness, cx: &mut TestAppContext) {
    assert_eq!(label_of(harness, "connect", cx).as_deref(), Some("Connect"));
    assert!(!visible(harness, "cancel-sign-in", cx));
    assert_eq!(entered_user(harness, cx), None);
}

#[gpui_kit::test]
fn a_provider_denial_ends_the_attempt_without_an_exchange(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let login = harness.browser.last();

    let answer = harness
        .browser
        .come_back(&[
            ("error", "access_denied"),
            ("error_description", DENIAL),
            ("state", &login.state()),
        ])
        .expect("answered");
    poll(cx);

    assert!(
        answer.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{answer}"
    );
    assert!(answer.contains("Content-Type: text/html\r\n"), "{answer}");
    assert_eq!(body(&answer), PINNED_NOT_COMPLETED_PAGE);
    assert_eq!(
        paths(&harness),
        ["/.well-known/omnigent.json", "/v1/info"],
        "nothing is exchanged"
    );
    assert!(!listening(&login.redirect_uri()), "the attempt ended");
    connect_is_usable(&harness, cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't sign in to {}: {DENIAL}",
            harness.server.authority()
        ))
    );
    nothing_kept(&harness);
    assert!(field_takes_typing(&harness, cx));
}

#[gpui_kit::test]
fn a_rejected_code_is_a_retryable_failure_that_keeps_nothing(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness
        .server
        .set_route("/auth/native-token", &["auth_native_token_bad_code.http"]);
    connect(&harness, cx);
    let login = harness.browser.last();

    let answer = come_back(&harness, cx);

    assert_eq!(body(&answer), RECEIVED_PAGE);
    assert_eq!(
        paths(&harness),
        [
            "/.well-known/omnigent.json",
            "/v1/info",
            "/auth/native-token"
        ],
        "exchanged once, never verified"
    );
    assert!(!listening(&login.redirect_uri()));
    connect_is_usable(&harness, cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't sign in to {}. Select Connect to try again.",
            harness.server.authority()
        ))
    );
    nothing_kept(&harness);

    harness
        .server
        .set_route("/auth/native-token", &["auth_native_token_success.http"]);
    click(&harness, "connect", cx);
    let retry = harness.browser.last();
    assert_ne!(retry.state(), login.state(), "a retry is a new attempt");
    come_back(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
}

#[gpui_kit::test]
fn a_server_failing_after_the_exchange_says_it_could_not_be_reached(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness
        .server
        .set_route("/v1/me", &["synthetic_502_bad_gateway.http"]);
    connect(&harness, cx);

    come_back(&harness, cx);

    assert_eq!(
        paths(&harness),
        [
            "/.well-known/omnigent.json",
            "/v1/info",
            "/auth/native-token",
            "/v1/me"
        ]
    );

    connect_is_usable(&harness, cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't reach {}. Check your connection and try again.",
            harness.server.authority()
        ))
    );
    nothing_kept(&harness);
}

#[gpui_kit::test]
fn stale_and_malformed_callbacks_are_never_exchanged_and_the_attempt_waits(
    cx: &mut TestAppContext,
) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let login = harness.browser.last();
    let redirect = login.redirect_uri();
    let state = login.state();

    let mismatched = harness
        .browser
        .come_back(&[("code", CODE), ("state", "an-older-attempt")])
        .expect("answered");
    let missing = harness
        .browser
        .come_back(&[("code", CODE)])
        .expect("answered");
    let empty = harness
        .browser
        .come_back(&[("code", CODE), ("state", "")])
        .expect("answered");
    let other_path = support::request(&redirect, &format!("/other?code={CODE}&state={state}"))
        .expect("answered");
    let not_http = support::send(&redirect, b"\x16\x03\x01 garbage\r\n\r\n").expect("answered");
    poll(cx);

    for answer in [&mismatched, &missing, &empty] {
        assert!(
            answer.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{answer}"
        );
        assert!(answer.contains("Content-Type: text/plain\r\n"), "{answer}");
        assert_eq!(body(answer), MISMATCH_ANSWER);
    }
    for answer in [&other_path, &not_http] {
        assert!(answer.starts_with("HTTP/1.1 404 Not Found\r\n"), "{answer}");
        assert_eq!(body(answer), "");
    }
    assert_eq!(
        paths(&harness),
        ["/.well-known/omnigent.json", "/v1/info"],
        "nothing is exchanged"
    );
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Authenticating…"),
        "the attempt keeps waiting"
    );
    assert!(!visible(&harness, "connect-error", cx));
    assert!(listening(&redirect));

    come_back(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
    assert_eq!(harness.server.requests_to("/auth/native-token").len(), 1);
}

#[gpui_kit::test]
fn a_callback_without_a_code_gets_the_pinned_page_and_ends_the_attempt(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let login = harness.browser.last();

    let answer = harness
        .browser
        .come_back(&[("state", &login.state())])
        .expect("answered");
    poll(cx);

    assert!(
        answer.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{answer}"
    );
    assert!(answer.contains("Content-Type: text/html\r\n"), "{answer}");
    assert_eq!(body(&answer), PINNED_COULD_NOT_BE_COMPLETED_PAGE);
    assert_eq!(paths(&harness), ["/.well-known/omnigent.json", "/v1/info"]);
    connect_is_usable(&harness, cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't sign in to {}. Select Connect to try again.",
            harness.server.authority()
        ))
    );
    assert!(
        harness.browser.come_back_with_code(CODE).is_err(),
        "a late code for the ended attempt is refused"
    );
    poll(cx);
    assert_eq!(paths(&harness), ["/.well-known/omnigent.json", "/v1/info"]);
    nothing_kept(&harness);
}

#[gpui_kit::test]
fn a_duplicate_callback_while_the_code_is_exchanged_is_refused(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let login = harness.browser.last();

    harness.browser.come_back_with_code(CODE).expect("answered");
    let duplicate = support::callback(
        &login.redirect_uri(),
        &[("code", "anotherCode"), ("state", &login.state())],
    );
    poll(cx);

    assert!(duplicate.is_err(), "{duplicate:?}");
    assert_eq!(harness.server.requests_to("/auth/native-token").len(), 1);
    let fields = form(&harness.server.requests_to("/auth/native-token")[0].body);
    assert_eq!(fields[0].1, CODE);
}

#[gpui_kit::test]
fn a_long_provider_reason_is_cut_to_two_hundred_characters(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let reason = format!("  {}  ", "x".repeat(250));

    harness
        .browser
        .come_back(&[
            ("error", "access_denied"),
            ("error_description", &reason),
            ("state", &harness.browser.last().state()),
        ])
        .expect("answered");
    poll(cx);

    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't sign in to {}: {}",
            harness.server.authority(),
            "x".repeat(200)
        ))
    );
}

#[gpui_kit::test]
fn a_provider_error_without_a_reason_reads_as_a_plain_failure(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);

    let answer = harness
        .browser
        .come_back(&[
            ("error", "server_error"),
            ("error_description", "   "),
            ("state", &harness.browser.last().state()),
        ])
        .expect("answered");
    poll(cx);

    assert_eq!(body(&answer), PINNED_NOT_COMPLETED_PAGE);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "Couldn't sign in to {}. Select Connect to try again.",
            harness.server.authority()
        ))
    );
    assert_eq!(paths(&harness), ["/.well-known/omnigent.json", "/v1/info"]);
}

fn arabic(cx: &mut TestAppContext) -> Harness {
    launch(
        Setup {
            language: Some(ARABIC),
            ..Default::default()
        },
        cx,
    )
}

#[gpui_kit::test]
fn the_failures_read_in_arabic(cx: &mut TestAppContext) {
    let harness = arabic(cx);
    let server = harness.server.authority().to_owned();
    harness
        .browser
        .act(BrowserAct::Fail("no browser found".into()));
    connect(&harness, cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!("تعذّر فتح المتصفح لتسجيل الدخول إلى {server}."))
    );

    harness.browser.act(BrowserAct::Wait);
    click(&harness, "connect", cx);
    harness
        .browser
        .come_back(&[
            ("error", "access_denied"),
            ("error_description", DENIAL),
            ("state", &harness.browser.last().state()),
        ])
        .expect("answered");
    poll(cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!("تعذّر تسجيل الدخول إلى {server}:\n{DENIAL}"))
    );

    harness
        .server
        .set_route("/auth/native-token", &["auth_native_token_bad_code.http"]);
    click(&harness, "connect", cx);
    come_back(&harness, cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "تعذّر تسجيل الدخول إلى {server}.\nاضغط «اتصال» للمحاولة مجددًا."
        ))
    );

    harness
        .server
        .set_route("/auth/native-token", &["auth_native_token_success.http"]);
    harness
        .server
        .set_route("/v1/me", &["v1_me_oidc_signed_out.http"]);
    click(&harness, "connect", cx);
    come_back(&harness, cx);
    assert_eq!(
        label_of(&harness, "connect-error", cx),
        Some(format!(
            "لم يقبل {server} الجلسة.\nاضغط «اتصال» لتسجيل الدخول مجددًا في المتصفح."
        ))
    );
    assert_eq!(label_of(&harness, "connect", cx).as_deref(), Some("اتصال"));
    nothing_kept(&harness);
}

const SIGN_IN_WAIT: Duration = Duration::from_secs(5 * 60);

fn error_of(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    label_of(harness, "connect-error", cx)
}

#[gpui_kit::test]
fn five_minutes_without_a_callback_time_the_attempt_out_with_a_retry(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let first = harness.browser.last();

    cx.executor()
        .advance_clock(SIGN_IN_WAIT - Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Authenticating…")
    );
    assert!(listening(&first.redirect_uri()));

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Connect")
    );
    assert!(!visible(&harness, "cancel-sign-in", cx));
    assert_eq!(
        error_of(&harness, cx),
        Some(format!(
            "Sign-in to {} timed out. Select Connect to try again.",
            harness.server.authority()
        ))
    );
    assert!(
        !listening(&first.redirect_uri()),
        "the listener is released"
    );
    assert!(
        harness.browser.come_back_with_code(CODE).is_err(),
        "a late callback is refused"
    );
    cx.executor().advance_clock(CALLBACK_POLL);
    cx.run_until_parked();
    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        paths(&harness),
        ["/.well-known/omnigent.json", "/v1/info"],
        "nothing is exchanged"
    );
    assert!(field_takes_typing(&harness, cx), "the address is editable");

    harness.browser.act(BrowserAct::ReturnCode(CODE.into()));
    let retry = harness.browser.opened().len();
    connect(&harness, cx);

    let opened = harness.browser.opened();
    assert_eq!(opened.len(), retry + 1, "Connect opens the browser again");
    let second = opened.last().unwrap();
    assert_ne!(second.state(), first.state());
    assert_ne!(
        second.param("code_challenge"),
        first.param("code_challenge")
    );
    assert_ne!(second.redirect_uri(), first.redirect_uri());
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USER));
}

#[gpui_kit::test]
fn cancel_shows_login_cancelled_and_a_late_callback_does_not_sign_in(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    let login = harness.browser.last();

    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("cancel-sign-in", cx);
    })
    .unwrap();

    assert!(
        !listening(&login.redirect_uri()),
        "the listener is released before anything else runs"
    );
    cx.run_until_parked();
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Connect")
    );
    assert_eq!(error_of(&harness, cx).as_deref(), Some("Login cancelled"));
    assert!(harness.browser.come_back_with_code(CODE).is_err());
    cx.executor().advance_clock(SIGN_IN_WAIT);
    cx.run_until_parked();
    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        error_of(&harness, cx).as_deref(),
        Some("Login cancelled"),
        "the cancelled attempt never times out later"
    );
    assert_eq!(paths(&harness), ["/.well-known/omnigent.json", "/v1/info"]);

    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        harness.browser.opened().len(),
        2,
        "Connect has the focus, so Enter tries again"
    );
}

#[gpui_kit::test]
fn a_callback_that_came_before_the_cancel_was_noticed_is_dropped(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    harness
        .browser
        .come_back_with_code(CODE)
        .expect("the browser came back");

    click(&harness, "cancel-sign-in", cx);
    cx.executor().advance_clock(CALLBACK_POLL);
    cx.run_until_parked();

    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        paths(&harness),
        ["/.well-known/omnigent.json", "/v1/info"],
        "the code is never exchanged"
    );
    assert_eq!(harness.keychain.stored(&harness.url), None);
    assert_eq!(error_of(&harness, cx).as_deref(), Some("Login cancelled"));
}

#[gpui_kit::test]
fn cancel_while_the_exchange_is_in_flight_keeps_nothing(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness.browser.act(BrowserAct::ReturnCode(CODE.into()));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("server-url", cx);
        window.press(SELECT_ALL, cx);
        window.input(harness.server.origin(), cx);
        window.click("connect", cx);
    })
    .unwrap();
    let mut ticks = 0;
    while harness.server.requests_to("/v1/me").is_empty() {
        assert!(cx.executor().tick(), "the exchange runs");
        ticks += 1;
        assert!(ticks < 10_000);
    }
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Authenticating…"),
        "the exchange and /v1/me answered, and the app has not used them yet"
    );

    click(&harness, "cancel-sign-in", cx);

    assert_eq!(
        paths(&harness),
        [
            "/.well-known/omnigent.json",
            "/v1/info",
            "/auth/native-token",
            "/v1/me"
        ]
    );
    assert_eq!(entered_user(&harness, cx), None);
    assert!(!visible(&harness, "sessions-page", cx));
    assert_eq!(harness.keychain.stored(&harness.url), None);
    assert_eq!(
        server_store::current(&harness.db).expect("load"),
        None,
        "the server is not saved"
    );
    assert_eq!(error_of(&harness, cx).as_deref(), Some("Login cancelled"));
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("Connect")
    );
}

#[gpui_kit::test]
fn cancel_and_time_out_read_in_arabic(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            language: Some(ARABIC),
            ..Default::default()
        },
        cx,
    );
    connect(&harness, cx);
    click(&harness, "cancel-sign-in", cx);
    assert_eq!(error_of(&harness, cx).as_deref(), Some("أُلغي تسجيل الدخول"));

    click(&harness, "connect", cx);
    assert_eq!(
        label_of(&harness, "connect", cx).as_deref(),
        Some("جارٍ المصادقة…")
    );
    assert!(!visible(&harness, "connect-error", cx));
    cx.executor().advance_clock(SIGN_IN_WAIT);
    cx.run_until_parked();
    assert_eq!(
        error_of(&harness, cx),
        Some(format!(
            "انتهت مهلة تسجيل الدخول إلى {}.\nاضغط «اتصال» للمحاولة مجددًا.",
            harness.server.authority()
        ))
    );
}
