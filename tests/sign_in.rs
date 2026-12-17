mod support;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::{Theme, WindowExt as _};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::{self, store as server_store};
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::{Client, LoginError, RequestError, ServerUrl};
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::{
    self, Credentials, KeychainError, KeychainOperation, MemoryKeychain, SharedKeychain,
};
use support::FixtureServer;
use tempfile::TempDir;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

/// The fixtures' account and the values the v0.24.0 server issued for it.
const USERNAME: &str = "probe";
const PASSWORD: &str = "sample-password-not-real";
const GRANT: &str = "czYbCEMh-imLMn86IGmhgalDWz9yYQE08aUrCUq_aE4";
const ROTATED_GRANT: &str = "rotatedGrant-000000000000000000000000000000";
const LOGIN_TOKEN_START: &str =
    "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJwcm9iZSIsImlhdCI6MTc5Njk4NjM1OC";
const LOGIN_LIFETIME: Duration = Duration::from_secs(28800);
const REFRESHED_LIFETIME: Duration = Duration::from_secs(3600);

const ACCOUNTS: &[(&str, &str)] = &[
    ("/.well-known/omnigent.json", "well_known_accounts.http"),
    ("/v1/info", "v1_info_accounts.http"),
    ("/auth/login", "auth_login_success.http"),
    ("/v1/me", "v1_me_bearer_login_token.http"),
    ("/oauth/token", "oauth_token_refresh_success.http"),
];

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    keychain: Arc<MemoryKeychain>,
    server: FixtureServer,
    url: ServerUrl,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

struct Setup {
    keychain: Arc<MemoryKeychain>,
    /// A previous sign-in recorded for the server, with its grant stored.
    signed_in_before: bool,
    /// The server's answer to a refresh from launch on.
    refresh: &'static str,
    language: Language,
    /// Where the fixture server listens, as `"127.0.0.1:0"`.
    address: &'static str,
    /// Runs on the database before the app launches.
    before_launch: Option<fn(&Db)>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            keychain: MemoryKeychain::shared(),
            signed_in_before: false,
            refresh: "oauth_token_refresh_success.http",
            language: ENGLISH,
            address: "127.0.0.1:0",
            before_launch: None,
        }
    }
}

fn launch(setup: Setup, cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let server = FixtureServer::start_on(setup.address, ACCOUNTS);
    server.set_route("/oauth/token", &[setup.refresh]);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    if setup.signed_in_before {
        server_store::save_entered(&db, &url).expect("save");
        sign_in::store::remember(&db, &url, USERNAME, true).expect("remember");
        setup.keychain.put(&url, GRANT);
    }
    if let Some(before_launch) = setup.before_launch {
        before_launch(&db);
    }
    let saved = server_store::current(&db).expect("saved server loads");
    let language = setup.language;
    cx.update(|cx| {
        gpui_kit::init(cx);
        language.apply(cx);
        Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());
    });
    let (shell_db, keychain) = (db.clone(), setup.keychain.clone() as SharedKeychain);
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
                    keychain,
                    support::FakeBrowser::shared(),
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
        dir,
        _locale: locale,
        db,
        keychain: setup.keychain,
        server,
        url,
        window,
        shell,
    }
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

fn fill(harness: &Harness, id: &'static str, text: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
        window.press(SELECT_ALL, cx);
        window.input(text, cx);
    })
    .unwrap();
}

fn submit(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("sign-in", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn sign_in_with(harness: &Harness, username: &str, password: &str, cx: &mut TestAppContext) {
    fill(harness, "username", username, cx);
    fill(harness, "password", password, cx);
    submit(harness, cx);
}

/// Connects to the accounts server and signs in with the fixture account.
fn signed_in(setup: Setup, cx: &mut TestAppContext) -> Harness {
    let harness = launch(setup, cx);
    connect(&harness, cx);
    sign_in_with(&harness, USERNAME, PASSWORD, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    harness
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

fn credentials(harness: &Harness, cx: &mut TestAppContext) -> Credentials {
    cx.update(|cx| harness.shell.read(cx).credentials().cloned())
        .expect("signed in with credentials")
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

fn grant_flag(harness: &Harness) -> bool {
    server_store::find(&harness.db, &harness.url)
        .expect("load")
        .is_some_and(|saved| saved.grant_in_keychain())
}

/// Every byte the app wrote under its data folder.
fn data_folder_bytes(dir: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            bytes.extend(data_folder_bytes(&path));
        } else {
            bytes.extend(std::fs::read(&path).unwrap_or_default());
        }
    }
    bytes
}

#[track_caller]
fn assert_not_on_disk(harness: &Harness, secrets: &[&str]) {
    let bytes = data_folder_bytes(harness.dir.path());
    assert!(!bytes.is_empty(), "the database was written");
    for secret in secrets {
        assert!(
            !bytes
                .windows(secret.len())
                .any(|window| window == secret.as_bytes()),
            "{secret} was written to the data folder"
        );
    }
}

fn advance(cx: &mut TestAppContext, by: Duration) {
    cx.executor().advance_clock(by);
    cx.run_until_parked();
}

// #45: sign in with username and password

#[gpui_kit::test]
fn connecting_to_an_accounts_server_opens_the_sign_in_form(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);

    assert_eq!(entered_user(&harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("sign-in-page").visible());
        assert_eq!(window.find("username").focused(), Some(true));
        assert_eq!(window.find("username").value(), Some(""));
        assert_eq!(
            window.find("password").value(),
            None,
            "the password field is masked"
        );
        assert_eq!(window.find("sign-in").label(), Some("Sign in"));
        assert_eq!(window.find("sign-in").disabled(), Some(true));
        assert!(window.try_find("sign-in-error").is_none());
    })
    .unwrap();
    let paths: Vec<_> = harness
        .server
        .requests()
        .into_iter()
        .map(|r| r.path)
        .collect();
    assert_eq!(
        paths,
        ["/.well-known/omnigent.json", "/v1/info"],
        "nothing is sent before the form is submitted"
    );
}

#[gpui_kit::test]
fn signing_in_enters_the_server_and_sends_the_token_as_a_bearer(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);

    let login = harness.server.requests_to("/auth/login");
    assert_eq!(login.len(), 1);
    assert_eq!(login[0].method, "POST");
    assert_eq!(login[0].header("content-type"), Some("application/json"));
    let body: serde_json::Value = serde_json::from_str(&login[0].body).expect("JSON body");
    assert_eq!(
        body,
        serde_json::json!({"username": USERNAME, "password": PASSWORD, "issue_refresh": true})
    );
    let me = harness.server.requests_to("/v1/me");
    assert_eq!(me.len(), 1);
    let bearer = me[0].header("authorization").expect("bearer sent");
    assert!(
        bearer.starts_with(&format!("Bearer {LOGIN_TOKEN_START}")),
        "{bearer}"
    );
    for request in harness.server.requests() {
        assert_eq!(
            request.header("cookie"),
            None,
            "{} sent a cookie",
            request.path
        );
    }
    assert!(visible(&harness, "sessions-page", cx));
    assert!(!visible(&harness, "keychain-warning", cx));
    assert_eq!(
        server_store::current(&harness.db)
            .expect("load")
            .map(|s| s.url().clone()),
        Some(harness.url.clone())
    );

    let me = credentials(&harness, cx)
        .authorized(|client| client.me())
        .expect("an authenticated request succeeds");
    assert_eq!(me.user_id.as_deref(), Some(USERNAME));
    let last = harness.server.requests_to("/v1/me").pop().expect("request");
    assert!(
        last.header("authorization")
            .is_some_and(|value| value.starts_with("Bearer "))
    );
}

#[gpui_kit::test]
fn the_session_list_is_read_with_the_sign_in_token(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    const MINE: &str =
        "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
    const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
    const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
    for (target, fixture) in [
        ("/v1/sessions/projects", "sessions_projects_empty.http"),
        (MINE, "sessions_mine_p1.http"),
        (MINE_PINNED, "sessions_mine_pinned_empty.http"),
        (SHARED_PINNED, "sessions_shared_pinned_empty.http"),
    ] {
        harness.server.set_route(target, &[fixture]);
    }
    assert_eq!(
        label_of(&harness, "sessions-error", cx).as_deref(),
        Some("Failed to load: 404 Not Found")
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("sessions-retry", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert!(visible(&harness, "section-sessions", cx));
    for target in ["/v1/sessions/projects", MINE, MINE_PINNED, SHARED_PINNED] {
        let requests = harness.server.requests_to(target);
        let bearer = requests
            .last()
            .and_then(|request| request.header("authorization"))
            .unwrap_or_else(|| panic!("{target} sent without a bearer"));
        assert!(
            bearer.starts_with(&format!("Bearer {LOGIN_TOKEN_START}")),
            "{bearer}"
        );
    }
}

#[gpui_kit::test]
fn a_sign_in_the_server_ends_while_searching_returns_to_connect(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    const RECENT: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=all&expand_families=true&include_archived=true";
    harness
        .server
        .set_route(RECENT, &["sessions_mine_no_bearer.http"]);
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_revoked.http"]);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("sidebar-search-button", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(entered_user(&harness, cx), None);
    let expected = format!(
        "{} ended your session. Select Connect to sign in again.",
        harness.url.authority()
    );
    assert_eq!(label_of(&harness, "connect-error", cx), Some(expected));
    assert!(!visible(&harness, "search-palette", cx));
}

#[gpui_kit::test]
fn a_wrong_password_and_an_unknown_user_show_the_same_server_message(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);

    harness
        .server
        .set_route("/auth/login", &["auth_login_wrong_password.http"]);
    sign_in_with(&harness, USERNAME, "not-the-password", cx);
    let wrong_password = label_of(&harness, "sign-in-error", cx);
    assert_eq!(
        wrong_password.as_deref(),
        Some("invalid username or password")
    );

    harness
        .server
        .set_route("/auth/login", &["auth_login_unknown_user.http"]);
    sign_in_with(&harness, "nobody", PASSWORD, cx);
    assert_eq!(label_of(&harness, "sign-in-error", cx), wrong_password);
    assert_eq!(entered_user(&harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("username").value(), Some("nobody"));
        assert_eq!(window.find("sign-in").label(), Some("Sign in"));
        assert_eq!(window.find("sign-in").disabled(), None);
    })
    .unwrap();
    assert_eq!(harness.keychain.stored(&harness.url), None);

    harness
        .server
        .set_route("/auth/login", &["auth_login_unknown_user.http"]);
    submit(&harness, cx);
    let retries = harness.server.requests_to("/auth/login");
    assert_eq!(retries.len(), 3, "the same values can be sent again");
    let body: serde_json::Value = serde_json::from_str(&retries[2].body).expect("JSON body");
    assert_eq!(
        body,
        serde_json::json!({"username": "nobody", "password": PASSWORD, "issue_refresh": true})
    );
    assert_eq!(label_of(&harness, "sign-in-error", cx), wrong_password);

    harness
        .server
        .set_route("/auth/login", &["auth_login_success.http"]);
    sign_in_with(&harness, USERNAME, PASSWORD, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn the_form_shows_progress_and_sends_one_request_per_submit(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    fill(&harness, "username", USERNAME, cx);
    fill(&harness, "password", PASSWORD, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("sign-in", cx);
        window.render_frame(cx);
        assert_eq!(window.find("sign-in").label(), Some("Signing in…"));
        assert_eq!(window.find("sign-in").disabled(), Some(true));
        window.click("sign-in", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(harness.server.requests_to("/auth/login").len(), 1);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn the_password_and_tokens_are_never_written_to_the_data_folder(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
    assert_not_on_disk(
        &harness,
        &[PASSWORD, GRANT, LOGIN_TOKEN_START, "eyJhbGciOiJIUzI1NiIs"],
    );
}

#[gpui_kit::test]
fn change_server_returns_to_connect_for_the_same_address(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("change-server", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let expected = format!("{}/", harness.server.origin());
        assert_eq!(window.find("server-url").value(), Some(expected.as_str()));
        assert!(window.try_find("sign-in-page").is_none());
    })
    .unwrap();
}

// #46: keep the refresh grant in the keychain and renew silently

#[gpui_kit::test]
fn the_refresh_grant_is_kept_in_the_keychain_under_the_server(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT)
    );
    let other = ServerUrl::parse("http://localhost:6767").expect("url");
    assert_eq!(harness.keychain.stored(&other), None);
    assert!(grant_flag(&harness));
}

#[gpui_kit::test]
fn a_rejected_token_is_renewed_and_the_request_retried(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness.server.set_route(
        "/v1/me",
        &[
            "v1_me_bearer_expired.http",
            "v1_me_bearer_refreshed_access_token.http",
        ],
    );

    let me = credentials(&harness, cx)
        .authorized(|client| client.me())
        .expect("the request succeeds after a silent renewal");
    assert_eq!(me.user_id.as_deref(), Some(USERNAME));

    let refresh = harness.server.requests_to("/oauth/token");
    assert_eq!(refresh.len(), 1);
    assert_eq!(refresh[0].method, "POST");
    assert_eq!(
        refresh[0].header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        refresh[0].body,
        format!("grant_type=refresh_token&refresh_token={GRANT}")
    );
    let me = harness.server.requests_to("/v1/me");
    let (rejected, retried) = (&me[me.len() - 2], &me[me.len() - 1]);
    assert_ne!(
        rejected.header("authorization"),
        retried.header("authorization")
    );
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(visible(&harness, "sessions-page", cx));
}

#[gpui_kit::test]
fn the_access_token_is_renewed_before_it_expires(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    advance(
        cx,
        Credentials::renew_after(LOGIN_LIFETIME) - Duration::from_secs(1),
    );
    assert!(harness.server.requests_to("/oauth/token").is_empty());
    advance(cx, Duration::from_secs(1));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
    advance(cx, Credentials::renew_after(REFRESHED_LIFETIME));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 2);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT)
    );
}

#[gpui_kit::test]
fn relaunching_restores_the_sign_in_without_the_password(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            signed_in_before: true,
            ..Setup::default()
        },
        cx,
    );
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(visible(&harness, "sessions-page", cx));
    assert!(harness.server.requests_to("/auth/login").is_empty());
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
    let me = harness.server.requests_to("/v1/me");
    assert!(
        me[0]
            .header("authorization")
            .is_some_and(|value| value.starts_with("Bearer "))
    );
    assert!(credentials(&harness, cx).has_grant());
    assert_eq!(cx.opened_url(), None);
}

#[gpui_kit::test]
fn a_rotated_grant_replaces_the_stored_one(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness.server.set_route(
        "/oauth/token",
        &["synthetic_oauth_token_refresh_rotated.http"],
    );
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(ROTATED_GRANT)
    );

    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_success.http"]);
    advance(cx, Credentials::renew_after(REFRESHED_LIFETIME));
    let last = harness
        .server
        .requests_to("/oauth/token")
        .pop()
        .expect("request");
    assert!(last.body.ends_with(ROTATED_GRANT), "{}", last.body);
}

#[gpui_kit::test]
fn a_grant_rotated_while_signing_in_is_the_one_kept(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    harness.server.set_route(
        "/v1/me",
        &[
            "v1_me_bearer_expired.http",
            "v1_me_bearer_refreshed_access_token.http",
        ],
    );
    harness.server.set_route(
        "/oauth/token",
        &["synthetic_oauth_token_refresh_rotated.http"],
    );
    sign_in_with(&harness, USERNAME, PASSWORD, cx);

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(ROTATED_GRANT)
    );
    assert!(grant_flag(&harness));
    assert!(!visible(&harness, "keychain-warning", cx));
}

#[gpui_kit::test]
fn requests_rejected_together_share_one_renewal(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness.server.set_route(
        "/v1/me",
        &[
            "v1_me_bearer_expired.http",
            "v1_me_bearer_expired.http",
            "v1_me_bearer_refreshed_access_token.http",
        ],
    );
    let credentials = credentials(&harness, cx);
    let both_sent = Arc::new(std::sync::Barrier::new(2));
    let requests: Vec<_> = (0..2)
        .map(|_| {
            let (credentials, both_sent) = (credentials.clone(), both_sent.clone());
            std::thread::spawn(move || {
                let first = std::sync::atomic::AtomicBool::new(true);
                credentials.authorized(|client| {
                    let me = client.me();
                    if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                        both_sent.wait();
                    }
                    me
                })
            })
        })
        .collect();
    for request in requests {
        let me = request
            .join()
            .expect("thread")
            .expect("the request succeeds");
        assert_eq!(me.user_id.as_deref(), Some(USERNAME));
    }

    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT)
    );
}

// #47: return to Connect when the grant is rejected or expired

#[gpui_kit::test]
fn a_revoked_grant_is_removed_and_returns_to_connect(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_revoked.http"]);
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));

    assert_eq!(entered_user(&harness, cx), None);
    let expected = format!(
        "{} ended your session. Select Connect to sign in again.",
        harness.url.authority()
    );
    assert_eq!(label_of(&harness, "connect-error", cx), Some(expected));
    assert_eq!(label_of(&harness, "connect-error-detail", cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let typed = format!("{}/", harness.server.origin());
        assert_eq!(window.find("server-url").value(), Some(typed.as_str()));
    })
    .unwrap();
    assert_eq!(harness.keychain.stored(&harness.url), None);
    assert!(!grant_flag(&harness));
    assert_eq!(cx.opened_url(), None);

    advance(cx, Duration::from_secs(24 * 60 * 60));
    assert_eq!(
        harness.server.requests_to("/oauth/token").len(),
        1,
        "the dead grant is not tried again"
    );

    connect(&harness, cx);
    assert!(visible(&harness, "sign-in-page", cx));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("username").value(), Some(USERNAME));
        assert_eq!(window.find("password").focused(), Some(true));
    })
    .unwrap();
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
}

#[gpui_kit::test]
fn an_expired_grant_at_relaunch_returns_to_connect(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    let harness = launch(
        Setup {
            keychain: keychain.clone(),
            signed_in_before: true,
            refresh: "oauth_token_refresh_expired_grant.http",
            ..Setup::default()
        },
        cx,
    );

    let expected = format!(
        "Your sign-in to {} has expired. Select Connect to sign in again.",
        harness.url.authority()
    );
    assert_eq!(label_of(&harness, "connect-error", cx), Some(expected));
    assert_eq!(keychain.stored(&harness.url), None);
    assert!(!grant_flag(&harness));
    assert!(harness.server.requests_to("/auth/login").is_empty());
    assert_eq!(cx.opened_url(), None);
}

#[gpui_kit::test]
fn a_network_failure_during_renewal_keeps_the_grant_and_the_sign_in(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness.server.set_route(
        "/oauth/token",
        &[
            "synthetic_502_bad_gateway.http",
            "oauth_token_refresh_success.http",
        ],
    );
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));

    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT)
    );
    assert!(grant_flag(&harness));
    assert!(credentials(&harness, cx).has_grant());

    advance(cx, Duration::from_secs(30));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 2);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn an_expired_grant_during_renewal_returns_to_connect(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_expired_grant.http"]);
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));

    assert_eq!(entered_user(&harness, cx), None);
    let expected = format!(
        "Your sign-in to {} has expired. Select Connect to sign in again.",
        harness.url.authority()
    );
    assert_eq!(label_of(&harness, "connect-error", cx), Some(expected));
    assert_eq!(harness.keychain.stored(&harness.url), None);
    assert!(!grant_flag(&harness));
    assert_eq!(cx.opened_url(), None);
    advance(cx, Credentials::renew_after(REFRESHED_LIFETIME));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
}

#[gpui_kit::test]
fn a_network_failure_at_relaunch_keeps_the_grant(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            signed_in_before: true,
            refresh: "synthetic_not_http.http",
            ..Setup::default()
        },
        cx,
    );

    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "connect-error", cx).as_deref(),
        Some("Couldn't connect to the server.")
    );
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT)
    );
    assert!(grant_flag(&harness));
    assert_eq!(cx.opened_url(), None);

    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_success.http"]);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("connect", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(harness.server.requests_to("/auth/login").is_empty());
}

#[gpui_kit::test]
fn a_network_failure_while_renewing_for_a_request_keeps_the_sign_in(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness
        .server
        .set_route("/v1/me", &["v1_me_bearer_expired.http"]);
    harness
        .server
        .set_route("/oauth/token", &["synthetic_502_bad_gateway.http"]);

    let result = credentials(&harness, cx).authorized(|client| client.me());
    assert!(
        matches!(result, Err(sign_in::AuthorizedError::Request(_))),
        "{result:?}"
    );
    assert!(credentials(&harness, cx).has_grant());
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT)
    );
    assert!(grant_flag(&harness));
    cx.run_until_parked();
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn a_rejected_grant_during_a_request_ends_the_sign_in(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness
        .server
        .set_route("/v1/me", &["v1_me_bearer_expired.http"]);
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_unknown_token.http"]);

    let result = credentials(&harness, cx).authorized(|client| client.me());
    let Err(sign_in::AuthorizedError::Ended(ended)) = result else {
        panic!("the sign-in ends");
    };
    assert_eq!(ended.reason, sign_in::EndReason::Ended);
    assert_eq!(ended.removal, Ok(()));
    assert_eq!(harness.keychain.stored(&harness.url), None);
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
}

// #48: explain when the keychain is unavailable or denies access

#[gpui_kit::test]
fn a_keychain_that_refuses_the_grant_is_explained_and_the_sign_in_continues(
    cx: &mut TestAppContext,
) {
    let keychain = MemoryKeychain::shared();
    keychain.fail_with(Some(KeychainError::Denied("the keyring is locked".into())));
    let harness = signed_in(
        Setup {
            keychain: keychain.clone(),
            ..Setup::default()
        },
        cx,
    );

    assert_eq!(
        label_of(&harness, "keychain-warning", cx).as_deref(),
        Some(
            "The OS keychain is unavailable or access was denied. Omnigent cannot keep your \
             sign-in across restarts, so you will be asked to sign in again after you quit."
        )
    );
    assert!(visible(&harness, "sessions-page", cx));
    assert!(!grant_flag(&harness), "the grant is not claimed as saved");
    keychain.fail_with(None);
    assert_eq!(keychain.stored(&harness.url), None);
    assert_not_on_disk(&harness, &[PASSWORD, GRANT, LOGIN_TOKEN_START]);

    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn an_unreadable_keychain_at_relaunch_asks_to_sign_in_again(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    keychain.fail_with(Some(KeychainError::Unavailable(
        "org.freedesktop.secrets was not provided".into(),
    )));
    let harness = launch(
        Setup {
            keychain: keychain.clone(),
            signed_in_before: true,
            ..Setup::default()
        },
        cx,
    );

    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "sign-in-notice", cx).as_deref(),
        Some("Your saved sign-in could not be read from the OS keychain. Sign in again.")
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("username").value(), Some(USERNAME));
    })
    .unwrap();
    assert!(harness.server.requests_to("/oauth/token").is_empty());

    fill(&harness, "password", PASSWORD, cx);
    submit(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(visible(&harness, "keychain-warning", cx));
}

#[gpui_kit::test]
fn a_grant_the_keychain_cannot_remove_is_not_reported_removed(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    let harness = signed_in(
        Setup {
            keychain: keychain.clone(),
            ..Setup::default()
        },
        cx,
    );
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_revoked.http"]);
    keychain.fail_with(Some(KeychainError::Denied("access denied".into())));
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));

    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "connect-error-detail", cx).as_deref(),
        Some("The old sign-in could not be removed from the OS keychain: access denied")
    );
    keychain.fail_with(None);
    assert_eq!(keychain.stored(&harness.url).as_deref(), Some(GRANT));
    assert!(!grant_flag(&harness), "the dead grant is not used again");
    advance(cx, Duration::from_secs(24 * 60 * 60));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);

    connect(&harness, cx);
    assert!(visible(&harness, "sign-in-page", cx));
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 1);
}

#[gpui_kit::test]
fn a_rotated_grant_the_keychain_refuses_is_not_claimed_kept(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    let harness = signed_in(
        Setup {
            keychain: keychain.clone(),
            ..Setup::default()
        },
        cx,
    );
    harness.server.set_route(
        "/oauth/token",
        &["synthetic_oauth_token_refresh_rotated.http"],
    );
    keychain.fail_on(
        KeychainOperation::Save,
        Some(KeychainError::Denied("access denied".into())),
    );
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(visible(&harness, "keychain-warning", cx));
    assert!(
        !grant_flag(&harness),
        "the superseded grant in the keychain is not claimed as the kept one"
    );
    assert_eq!(keychain.stored(&harness.url).as_deref(), Some(GRANT));
    assert_not_on_disk(&harness, &[GRANT, ROTATED_GRANT]);

    advance(cx, Credentials::renew_after(REFRESHED_LIFETIME));
    let last = harness
        .server
        .requests_to("/oauth/token")
        .pop()
        .expect("request");
    assert!(last.body.ends_with(ROTATED_GRANT), "{}", last.body);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn a_grant_rotated_during_a_request_and_refused_is_reported(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    let harness = signed_in(
        Setup {
            keychain: keychain.clone(),
            ..Setup::default()
        },
        cx,
    );
    harness.server.set_route(
        "/v1/me",
        &[
            "v1_me_bearer_expired.http",
            "v1_me_bearer_refreshed_access_token.http",
        ],
    );
    harness.server.set_route(
        "/oauth/token",
        &["synthetic_oauth_token_refresh_rotated.http"],
    );
    keychain.fail_on(
        KeychainOperation::Save,
        Some(KeychainError::Unavailable("no secret service".into())),
    );

    assert!(grant_flag(&harness));
    let credentials = credentials(&harness, cx);
    credentials
        .authorized(|client| client.me())
        .expect("the request succeeds after a silent renewal");
    assert_eq!(
        credentials.kept(),
        Err(KeychainError::Unavailable("no secret service".into()))
    );
    cx.run_until_parked();
    assert!(
        !grant_flag(&harness),
        "the superseded grant is no longer claimed as kept"
    );
    assert!(cx.update(|cx| harness.shell.read(cx).sign_in_not_kept()));
    assert!(visible(&harness, "keychain-warning", cx));
}

#[gpui_kit::test]
fn a_relaunch_whose_rotated_grant_the_keychain_refuses_warns_and_continues(
    cx: &mut TestAppContext,
) {
    let keychain = MemoryKeychain::shared();
    keychain.fail_on(
        KeychainOperation::Save,
        Some(KeychainError::Denied("access denied".into())),
    );
    let harness = launch(
        Setup {
            keychain: keychain.clone(),
            signed_in_before: true,
            refresh: "synthetic_oauth_token_refresh_rotated.http",
            ..Setup::default()
        },
        cx,
    );

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(visible(&harness, "keychain-warning", cx));
    assert!(!grant_flag(&harness));
    assert!(harness.server.requests_to("/auth/login").is_empty());
}

#[gpui_kit::test]
fn a_grant_that_ends_at_relaunch_and_cannot_be_removed_says_so(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    keychain.fail_on(
        KeychainOperation::Delete,
        Some(KeychainError::Denied("access denied".into())),
    );
    let harness = launch(
        Setup {
            keychain: keychain.clone(),
            signed_in_before: true,
            refresh: "oauth_token_refresh_revoked.http",
            ..Setup::default()
        },
        cx,
    );

    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "connect-error-detail", cx).as_deref(),
        Some("The old sign-in could not be removed from the OS keychain: access denied")
    );
    assert_eq!(keychain.stored(&harness.url).as_deref(), Some(GRANT));
    assert!(!grant_flag(&harness));
}

#[gpui_kit::test]
fn keychain_failures_are_explained_in_arabic(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    keychain.fail_with(Some(KeychainError::Unavailable("no secret service".into())));
    let harness = launch(
        Setup {
            keychain: keychain.clone(),
            signed_in_before: true,
            language: ARABIC,
            ..Setup::default()
        },
        cx,
    );
    assert_eq!(
        label_of(&harness, "sign-in-notice", cx).as_deref(),
        Some("تعذّرت قراءة دخولك المحفوظ من سلسلة مفاتيح النظام.\nسجّل الدخول مجددًا.")
    );

    fill(&harness, "password", PASSWORD, cx);
    submit(&harness, cx);
    assert_eq!(
        label_of(&harness, "keychain-warning", cx).as_deref(),
        Some(
            "سلسلة مفاتيح النظام غير متاحة أو رُفض الوصول إليها.\n\
             لا يستطيع Omnigent حفظ دخولك بعد إعادة التشغيل،\n\
             لذا ستُطالب بتسجيل الدخول مجددًا بعد الإغلاق."
        )
    );

    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_revoked.http"]);
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));
    assert_eq!(
        label_of(&harness, "connect-error-detail", cx).as_deref(),
        Some("تعذّر حذف الدخول القديم من سلسلة مفاتيح النظام:\nno secret service")
    );
}

// Review fixes

#[gpui_kit::test]
fn a_renewal_the_server_refuses_at_relaunch_offers_the_sign_in_form(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            signed_in_before: true,
            refresh: "synthetic_502_bad_gateway.http",
            ..Setup::default()
        },
        cx,
    );

    assert_eq!(entered_user(&harness, cx), None);
    assert!(visible(&harness, "sign-in-page", cx));
    let expected = format!(
        "Your sign-in to {} could not be renewed. Sign in again.",
        harness.url.authority()
    );
    assert_eq!(label_of(&harness, "sign-in-notice", cx), Some(expected));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("username").value(), Some(USERNAME));
    })
    .unwrap();
    assert_eq!(
        harness.keychain.stored(&harness.url).as_deref(),
        Some(GRANT),
        "a server error does not throw the grant away"
    );
    assert!(harness.server.requests_to("/auth/login").is_empty());

    fill(&harness, "password", PASSWORD, cx);
    submit(&harness, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn a_renewal_the_server_keeps_refusing_asks_to_sign_in_when_the_token_expires(
    cx: &mut TestAppContext,
) {
    let harness = signed_in(Setup::default(), cx);
    harness
        .server
        .set_route("/oauth/token", &["synthetic_502_bad_gateway.http"]);
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    advance(cx, Duration::from_secs(30));
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    advance(cx, Duration::from_secs(30));

    assert_eq!(harness.server.requests_to("/oauth/token").len(), 3);
    assert_eq!(entered_user(&harness, cx), None);
    let expected = format!(
        "Your sign-in to {} could not be renewed. Sign in again.",
        harness.url.authority()
    );
    assert_eq!(label_of(&harness, "sign-in-notice", cx), Some(expected));
    advance(cx, Duration::from_secs(60 * 60));
    assert_eq!(
        harness.server.requests_to("/oauth/token").len(),
        3,
        "no renewal runs behind the form"
    );
}

#[gpui_kit::test]
fn a_network_failure_during_renewal_keeps_retrying(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    harness
        .server
        .set_route("/oauth/token", &["synthetic_not_http.http"]);
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));
    for _ in 0..4 {
        advance(cx, Duration::from_secs(30));
    }
    assert_eq!(harness.server.requests_to("/oauth/token").len(), 5);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(grant_flag(&harness));
}

#[gpui_kit::test]
fn a_sign_in_without_a_refresh_grant_asks_again_when_it_expires(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness.keychain.put(&harness.url, "an-earlier-grant");
    connect(&harness, cx);
    harness
        .server
        .set_route("/auth/login", &["auth_login_success_no_refresh.http"]);
    sign_in_with(&harness, USERNAME, PASSWORD, cx);

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(!visible(&harness, "keychain-warning", cx));
    assert_eq!(
        harness.keychain.stored(&harness.url),
        None,
        "no earlier grant stays behind"
    );
    assert!(!grant_flag(&harness));

    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));
    assert!(harness.server.requests_to("/oauth/token").is_empty());
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));

    advance(
        cx,
        LOGIN_LIFETIME - Credentials::renew_after(LOGIN_LIFETIME),
    );
    assert_eq!(entered_user(&harness, cx), None);
    assert!(harness.server.requests_to("/oauth/token").is_empty());
    let expected = format!(
        "Your sign-in to {} has expired. Sign in again.",
        harness.url.authority()
    );
    assert_eq!(label_of(&harness, "sign-in-notice", cx), Some(expected));
    assert_eq!(label_of(&harness, "connect-error", cx), None);
}

#[gpui_kit::test]
fn a_grant_the_keychain_refuses_leaves_no_earlier_grant_behind(cx: &mut TestAppContext) {
    let keychain = MemoryKeychain::shared();
    let harness = launch(
        Setup {
            keychain: keychain.clone(),
            ..Setup::default()
        },
        cx,
    );
    keychain.put(&harness.url, "an-earlier-grant");
    keychain.fail_on(
        KeychainOperation::Save,
        Some(KeychainError::Denied("access denied".into())),
    );
    connect(&harness, cx);
    sign_in_with(&harness, USERNAME, PASSWORD, cx);

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    assert!(visible(&harness, "keychain-warning", cx));
    assert_eq!(keychain.stored(&harness.url), None);
}

#[gpui_kit::test]
fn a_restored_sign_in_that_cannot_be_recorded_is_notified(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            signed_in_before: true,
            before_launch: Some(|db| {
                db.connect()
                    .expect("connect")
                    .execute_batch(
                        "CREATE TRIGGER no_writes BEFORE UPDATE ON server
                         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;",
                    )
                    .expect("trigger");
            }),
            ..Setup::default()
        },
        cx,
    );

    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
    let notifications = cx
        .update_window(harness.window, |_, window, cx| {
            window.notifications(cx).len()
        })
        .unwrap();
    assert_eq!(notifications, 1);
}

#[gpui_kit::test]
fn a_sign_in_the_server_does_not_accept_says_so_on_the_form(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    harness
        .server
        .set_route("/v1/me", &["v1_me_bearer_expired.http"]);
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_unknown_token.http"]);
    sign_in_with(&harness, USERNAME, PASSWORD, cx);

    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "sign-in-error", cx).as_deref(),
        Some("The server did not accept the sign-in. Try again.")
    );

    harness
        .server
        .set_route("/v1/me", &["v1_me_header_multi_user.http"]);
    submit(&harness, cx);
    assert_eq!(entered_user(&harness, cx), None);
    assert_eq!(
        label_of(&harness, "sign-in-error", cx).as_deref(),
        Some("The server did not accept the sign-in. Try again.")
    );
}

#[gpui_kit::test]
fn change_server_waits_for_a_sign_in_in_progress(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    fill(&harness, "username", USERNAME, cx);
    fill(&harness, "password", PASSWORD, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("change-server").disabled(), None);
        window.click("sign-in", cx);
        window.render_frame(cx);
        assert_eq!(window.find("change-server").disabled(), Some(true));
        window.click("change-server", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn a_cancelled_sign_in_writes_nothing(cx: &mut TestAppContext) {
    let _ = cx;
    let server = FixtureServer::start(ACCOUNTS);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let keychain = MemoryKeychain::shared();
    let cancelled = AtomicBool::new(true);

    let result = sign_in::sign_in(
        &db,
        keychain.clone(),
        url.clone(),
        USERNAME,
        PASSWORD,
        &cancelled,
    );
    assert!(matches!(result, Ok(None)));
    assert_eq!(keychain.stored(&url), None);
    assert_eq!(server_store::current(&db).expect("load"), None);
}

#[gpui_kit::test]
fn relaunching_a_plain_http_remote_server_does_not_warn_again(cx: &mut TestAppContext) {
    let harness = launch(
        Setup {
            signed_in_before: true,
            address: "127.0.0.2:0",
            ..Setup::default()
        },
        cx,
    );
    assert!(harness.url.is_plain_http_remote());
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

#[gpui_kit::test]
fn an_accounts_server_without_an_admin_explains_it_must_be_set_up(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    harness
        .server
        .set_route("/v1/info", &["v1_info_accounts_needs_setup.http"]);
    connect(&harness, cx);

    assert!(!visible(&harness, "sign-in-page", cx));
    assert_eq!(
        label_of(&harness, "connect-error", cx).as_deref(),
        Some(
            "This server has no admin account yet. Create it in the server's web \
             interface, then connect again."
        )
    );
}

#[test]
fn an_error_status_is_reported_even_when_its_body_cannot_be_read() {
    let server = FixtureServer::start(&[
        ("/v1/info", "synthetic_502_unreadable_body.http"),
        ("/auth/login", "synthetic_502_unreadable_body.http"),
    ]);
    let client = Client::new(ServerUrl::parse(server.origin()).expect("server URL"));
    assert_eq!(
        client.info(),
        Err(RequestError::Status("502 Bad Gateway".into()))
    );
    assert_eq!(
        client.login(USERNAME, PASSWORD),
        Err(LoginError::Request(RequestError::Status(
            "502 Bad Gateway".into()
        )))
    );
}

#[test]
fn renewal_never_waits_less_than_the_retry_delay() {
    assert_eq!(
        Credentials::renew_after(Duration::ZERO),
        Duration::from_secs(30)
    );
    assert_eq!(
        Credentials::renew_after(Duration::from_secs(10)),
        Duration::from_secs(30)
    );
    assert_eq!(
        Credentials::renew_after(LOGIN_LIFETIME),
        LOGIN_LIFETIME - Duration::from_secs(60)
    );
}

/// Connect's background step only finds where an attempt leads and writes
/// nothing, so a Cancel that lands at any moment of it leaves no trace. The
/// stored sign-in is recorded only by the step the page runs while the
/// attempt is still current.
#[gpui_kit::test]
fn finding_a_stored_sign_in_records_nothing_until_it_is_kept(cx: &mut TestAppContext) {
    let _ = cx;
    let server = FixtureServer::start(ACCOUNTS);
    server.set_route(
        "/oauth/token",
        &["synthetic_oauth_token_refresh_rotated.http"],
    );
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let other = ServerUrl::parse("http://127.0.0.1:9/").expect("other URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    server_store::save_entered(&db, &url).expect("save");
    sign_in::store::remember(&db, &url, USERNAME, true).expect("remember");
    server_store::save_entered(&db, &other).expect("save the later server");
    let keychain = MemoryKeychain::shared();
    keychain.put(&url, GRANT);
    let current = |db: &Db| {
        server_store::current(db)
            .expect("load")
            .map(|saved| saved.url().clone())
    };

    let found = connect::enter(&db, keychain.clone(), url.clone(), false).expect("found");
    assert_eq!(current(&db), Some(other), "the server is not recorded");
    assert_eq!(
        keychain.stored(&url).as_deref(),
        Some(GRANT),
        "the rotated grant is not stored"
    );

    let entry = found.keep(&db).expect("kept");
    assert!(matches!(entry, connect::Entry::SignedIn(_)));
    assert_eq!(current(&db), Some(url.clone()));
    assert_eq!(keychain.stored(&url).as_deref(), Some(ROTATED_GRANT));
}

/// A grant the server rejects is removed only when the attempt is kept.
#[gpui_kit::test]
fn finding_a_rejected_grant_removes_nothing_until_it_is_kept(cx: &mut TestAppContext) {
    let _ = cx;
    let server = FixtureServer::start(ACCOUNTS);
    server.set_route("/oauth/token", &["oauth_token_refresh_revoked.http"]);
    let url = ServerUrl::parse(server.origin()).expect("server URL");
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    server_store::save_entered(&db, &url).expect("save");
    sign_in::store::remember(&db, &url, USERNAME, true).expect("remember");
    let keychain = MemoryKeychain::shared();
    keychain.put(&url, GRANT);
    let grant_flag = |db: &Db| {
        server_store::find(db, &url)
            .expect("load")
            .is_some_and(|saved| saved.grant_in_keychain())
    };

    let found = connect::enter(&db, keychain.clone(), url.clone(), false).expect("found");
    assert_eq!(keychain.stored(&url).as_deref(), Some(GRANT));
    assert!(grant_flag(&db));

    assert!(matches!(
        found.keep(&db),
        Err(connect::ConnectProblem::SignInEnded(_))
    ));
    assert_eq!(keychain.stored(&url), None);
    assert!(!grant_flag(&db));
}

// About Omnigent from the sign-in form

#[gpui_kit::test]
fn about_omnigent_opens_from_the_sign_in_form_and_back_keeps_what_was_typed(
    cx: &mut TestAppContext,
) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    fill(&harness, "username", "someone", cx);

    support::choose_about(harness.window, cx);
    assert!(visible(&harness, "about-page", cx));
    assert!(!visible(&harness, "username", cx));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("about-back", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert!(!visible(&harness, "about-page", cx));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("username").value(), Some("someone"));
    })
    .unwrap();
    sign_in_with(&harness, USERNAME, PASSWORD, cx);
    assert_eq!(entered_user(&harness, cx).as_deref(), Some(USERNAME));
}

// Leaving a server closes what belongs to it

fn open_search(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("sidebar-search-button", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(visible(harness, "search-palette", cx));
}

/// Lets a closing dialog play its exit out.
fn settle_exit(harness: &Harness, cx: &mut TestAppContext) {
    for _ in 0..2 {
        visible(harness, "search-palette", cx);
        advance(cx, Duration::from_millis(300));
    }
}

fn dialog_open(harness: &Harness, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| window.has_active_dialog(cx))
        .unwrap()
}

#[gpui_kit::test]
fn a_sign_in_that_ends_on_its_own_while_searching_closes_the_search(cx: &mut TestAppContext) {
    let harness = signed_in(Setup::default(), cx);
    open_search(&harness, cx);
    harness
        .server
        .set_route("/oauth/token", &["oauth_token_refresh_expired_grant.http"]);
    advance(cx, Credentials::renew_after(LOGIN_LIFETIME));

    assert_eq!(entered_user(&harness, cx), None);
    assert!(visible(&harness, "connect-error", cx));
    assert!(!dialog_open(&harness, cx));
    settle_exit(&harness, cx);
    assert!(!visible(&harness, "search-palette", cx));
}

#[gpui_kit::test]
fn a_sign_in_that_lapses_while_searching_closes_the_search(cx: &mut TestAppContext) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    harness
        .server
        .set_route("/auth/login", &["auth_login_success_no_refresh.http"]);
    sign_in_with(&harness, USERNAME, PASSWORD, cx);
    open_search(&harness, cx);
    advance(cx, LOGIN_LIFETIME);

    assert_eq!(entered_user(&harness, cx), None);
    assert!(visible(&harness, "sign-in-notice", cx));
    assert!(!dialog_open(&harness, cx));
    settle_exit(&harness, cx);
    assert!(!visible(&harness, "search-palette", cx));
}

#[gpui_kit::test]
fn server_change_server_in_the_menu_bar_returns_to_connect_for_the_same_address(
    cx: &mut TestAppContext,
) {
    let harness = launch(Setup::default(), cx);
    connect(&harness, cx);
    support::click_menu(harness.window, "File", cx);
    let settings = support::open_menu_items(harness.window, cx)
        .into_iter()
        .find(|(label, _)| label == "Settings…");
    assert_eq!(settings, Some(("Settings…".to_owned(), false)));
    cx.update_window(harness.window, |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();

    support::choose_menu_item(harness.window, "Server", "Change Server…", cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let expected = format!("{}/", harness.server.origin());
        assert_eq!(window.find("server-url").value(), Some(expected.as_str()));
        assert!(window.try_find("sign-in-page").is_none());
    })
    .unwrap();
}
