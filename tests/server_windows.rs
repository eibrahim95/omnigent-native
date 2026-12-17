mod support;

use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::base::input::CursorBlink;
use gpui_kit::component::Theme;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Action, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::{AppShell, Screen};
use omnigent_native::connect::{EnteredServer, store as server_store};
use omnigent_native::db::Db;
use omnigent_native::l10n::ENGLISH;
use omnigent_native::menu_bar::{
    ChangeServer, NewWindow, NewWindowOnDifferentServer, SignOutOfServer,
};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
use omnigent_native::sign_in::{
    Credentials, KeychainError, KeychainOperation, MemoryKeychain, RenewError, SharedKeychain,
};
use support::FixtureServer;
use tempfile::TempDir;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const MINE: &str =
    "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true";
const MINE_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true";
const SHARED_PINNED: &str = "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true";
const PROJECTS: &str = "/v1/sessions/projects";

/// A v0.24.0 session id, which both fixture servers list.
const A: &str = "96e35b6f40c6444b8bc0e4106c3f8b72";
const HEAD: &str = "subagents_sse_root_resolve.http";

/// The accounts fixtures' account and the grant the server issued for it.
const USERNAME: &str = "probe";
const PASSWORD: &str = "sample-password-not-real";
const GRANT: &str = "czYbCEMh-imLMn86IGmhgalDWz9yYQE08aUrCUq_aE4";
const ROTATED_GRANT: &str = "rotatedGrant-000000000000000000000000000000";

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    keychain: Arc<MemoryKeychain>,
    main: AnyWindowHandle,
}

/// A single-user server listing session A, which it serves.
fn single_user_server() -> FixtureServer {
    let mut routes: Vec<(String, String)> = vec![
        (
            "/.well-known/omnigent.json".into(),
            "well_known_header_single_user.http".into(),
        ),
        ("/v1/info".into(), "v1_info_single_user.http".into()),
        ("/v1/me".into(), "v1_me_single_user.http".into()),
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
            support::slim_path(A),
            "subagents_pending_slim_root.http".into(),
        ),
        (
            support::newest_page_path(A),
            "subagents_pending_items_root.http".into(),
        ),
    ];
    routes.sort();
    let borrowed: Vec<(&str, &str)> = routes
        .iter()
        .map(|(path, fixture)| (path.as_str(), fixture.as_str()))
        .collect();
    let server = FixtureServer::start(&borrowed);
    server
        .streams()
        .serve(&format!("/v1/sessions/{A}/stream"), HEAD);
    server
}

/// An accounts server that signs the fixture account in and revokes its
/// grant.
fn accounts_server() -> FixtureServer {
    FixtureServer::start(&[
        ("/.well-known/omnigent.json", "well_known_accounts.http"),
        ("/v1/info", "v1_info_accounts.http"),
        ("/auth/login", "auth_login_success.http"),
        ("/v1/me", "v1_me_bearer_login_token.http"),
        ("/oauth/token", "oauth_token_refresh_success.http"),
        ("/oauth/revoke", "oauth_revoke_success.http"),
    ])
}

fn url_of(server: &FixtureServer) -> ServerUrl {
    ServerUrl::parse(server.origin()).expect("server URL")
}

/// The main window: entered on `entered` when given, else on the Connect
/// form. The saved server is `saved`.
fn launch(
    entered: Option<&FixtureServer>,
    saved: Option<&FixtureServer>,
    keychain: Arc<MemoryKeychain>,
    cx: &mut TestAppContext,
) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    if let Some(saved) = saved {
        server_store::save_entered(&db, &url_of(saved)).expect("save");
    }
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
        Theme::update(cx, |theme| theme.cursor_blink = CursorBlink::steady());
    });
    let entered = entered.map(url_of);
    let (shell_db, shell_keychain) = (db.clone(), keychain.clone() as SharedKeychain);
    let opening = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(1280.), px(800.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = AppShell::new(
                    shell_db,
                    Settings::default(),
                    None,
                    shell_keychain,
                    support::FakeBrowser::shared(),
                    window,
                    cx,
                );
                if let Some(url) = entered {
                    shell.enter(EnteredServer::new(url, "local"), window, cx);
                }
                shell
            })
        })
    });
    let main = cx
        .foreground_executor()
        .block_test(opening)
        .expect("window opens")
        .0;
    cx.run_until_parked();
    Harness {
        _dir: dir,
        _locale: locale,
        db,
        keychain,
        main,
    }
}

fn settle(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    for _ in 0..4000 {
        cx.executor()
            .advance_clock(omnigent_native::transcript::STREAM_POLL);
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("did not settle");
}

fn shell(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Entity<AppShell> {
    cx.update_window(handle, |root, _, cx| {
        root.downcast::<gpui_kit::base::Root>()
            .expect("a GPUI Kit root")
            .read(cx)
            .view()
            .clone()
            .downcast::<AppShell>()
            .expect("an app window")
    })
    .unwrap()
}

fn windows(cx: &mut TestAppContext) -> Vec<AnyWindowHandle> {
    cx.update(|cx| cx.windows())
}

/// The window opened last.
fn newest(cx: &mut TestAppContext) -> AnyWindowHandle {
    windows(cx)
        .into_iter()
        .max_by_key(|handle| handle.window_id().as_u64())
        .expect("a window")
}

fn run(handle: AnyWindowHandle, action: impl Action, cx: &mut TestAppContext) {
    let action: Box<dyn Action> = Box::new(action);
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_action(action.boxed_clone(), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(handle: AnyWindowHandle, id: &str, cx: &mut TestAppContext) {
    let id = id.to_owned();
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn type_into(handle: AnyWindowHandle, id: &str, text: &str, cx: &mut TestAppContext) {
    let (id, text) = (id.to_owned(), text.to_owned());
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        window.click(SharedString::from(id.clone()), cx);
        window.press(SELECT_ALL, cx);
        window.input(&text, cx);
    })
    .unwrap();
}

fn shown(handle: AnyWindowHandle, id: &str, cx: &mut TestAppContext) -> bool {
    let id = id.to_owned();
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .is_some_and(|found| found.visible())
    })
    .unwrap_or(false)
}

fn label_of(handle: AnyWindowHandle, id: &str, cx: &mut TestAppContext) -> Option<String> {
    let id = id.to_owned();
    cx.update_window(handle, move |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(SharedString::from(id.clone()))
            .and_then(|found| found.label().map(str::to_owned))
    })
    .unwrap()
}

/// The server the window is entered on.
fn entered(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Option<ServerUrl> {
    let shell = shell(handle, cx);
    cx.update(|cx| {
        shell
            .read(cx)
            .entered_server()
            .map(|server| server.url().clone())
    })
}

/// The address on the window's Connect form, while it shows it.
fn connect_form(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Option<String> {
    let shell = shell(handle, cx);
    cx.update(|cx| match shell.read(cx).screen() {
        Screen::Connect(page) => Some(page.read(cx).typed(cx)),
        _ => None,
    })
}

fn connect_to(handle: AnyWindowHandle, server: &FixtureServer, cx: &mut TestAppContext) {
    type_into(handle, "server-url", server.origin(), cx);
    click(handle, "connect", cx);
}

fn saved_server(harness: &Harness) -> Option<ServerUrl> {
    server_store::current(&harness.db)
        .expect("saved server loads")
        .map(|saved| saved.url().clone())
}

/// Opens a window on a different server from `from` and connects it to
/// `server`.
fn window_on(
    from: AnyWindowHandle,
    server: &FixtureServer,
    cx: &mut TestAppContext,
) -> AnyWindowHandle {
    let before = windows(cx).len();
    run(from, NewWindowOnDifferentServer, cx);
    settle(cx, |cx| windows(cx).len() == before + 1);
    let other = newest(cx);
    connect_to(other, server, cx);
    let url = url_of(server);
    settle(cx, |cx| entered(other, cx).as_ref() == Some(&url));
    other
}

fn sign_in(handle: AnyWindowHandle, server: &FixtureServer, cx: &mut TestAppContext) {
    connect_to(handle, server, cx);
    settle(cx, |cx| shown(handle, "sign-in-page", cx));
    type_into(handle, "username", USERNAME, cx);
    type_into(handle, "password", PASSWORD, cx);
    click(handle, "sign-in", cx);
    let url = url_of(server);
    settle(cx, |cx| entered(handle, cx).as_ref() == Some(&url));
}

fn credentials(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Option<Credentials> {
    let shell = shell(handle, cx);
    cx.update(|cx| shell.read(cx).credentials().cloned())
}

// #127: each window is pinned to its own server

#[gpui_kit::test]
fn a_window_on_a_different_server_connects_for_itself_alone(cx: &mut TestAppContext) {
    let (local, remote) = (single_user_server(), single_user_server());
    let harness = launch(Some(&local), Some(&local), MemoryKeychain::shared(), cx);

    run(harness.main, NewWindowOnDifferentServer, cx);
    settle(cx, |cx| windows(cx).len() == 2);
    let other = newest(cx);
    assert_eq!(
        connect_form(other, cx).as_deref(),
        Some(""),
        "the form starts empty, since the point is another server"
    );
    let other_shell = shell(other, cx);
    assert!(cx.update(|cx| other_shell.read(cx).is_window_only()));

    connect_to(other, &remote, cx);
    let remote_url = url_of(&remote);
    settle(cx, |cx| entered(other, cx).as_ref() == Some(&remote_url));
    assert_eq!(entered(harness.main, cx), Some(url_of(&local)));
    assert_eq!(
        saved_server(&harness),
        Some(url_of(&local)),
        "the window's server is not the one the app connects to at launch"
    );

    for (handle, server) in [(harness.main, &local), (other, &remote)] {
        let row = format!("session-row-{A}");
        settle(cx, |cx| shown(handle, &row, cx));
        click(handle, &row, cx);
        settle(cx, |cx| shown(handle, "transcript-title", cx));
        assert_eq!(server.requests_to(&support::slim_path(A)).len(), 1);
    }

    run(other, ChangeServer, cx);
    assert_eq!(
        connect_form(other, cx).as_deref(),
        Some(url_of(&remote).as_str())
    );
    assert_eq!(entered(harness.main, cx), Some(url_of(&local)));
    assert!(shown(harness.main, "transcript-title", cx));
    assert_eq!(saved_server(&harness), Some(url_of(&local)));
}

#[gpui_kit::test]
fn new_window_opens_on_the_same_server_and_session(cx: &mut TestAppContext) {
    let (local, remote) = (single_user_server(), single_user_server());
    let harness = launch(Some(&local), Some(&local), MemoryKeychain::shared(), cx);
    let other = window_on(harness.main, &remote, cx);
    let row = format!("session-row-{A}");
    settle(cx, |cx| shown(other, &row, cx));
    click(other, &row, cx);
    settle(cx, |cx| shown(other, "transcript-title", cx));

    run(other, NewWindow, cx);
    settle(cx, |cx| windows(cx).len() == 3);
    let clone = newest(cx);
    assert_eq!(entered(clone, cx), Some(url_of(&remote)));
    settle(cx, |cx| shown(clone, "transcript-title", cx));
    let clone_shell = shell(clone, cx);
    assert!(
        cx.update(|cx| clone_shell.read(cx).is_window_only()),
        "a clone of a window on a different server stays one"
    );
    assert_eq!(local.requests_to(&support::slim_path(A)).len(), 0);
}

#[gpui_kit::test]
fn the_same_session_on_two_servers_opens_in_two_windows(cx: &mut TestAppContext) {
    let (local, remote) = (single_user_server(), single_user_server());
    let harness = launch(Some(&local), Some(&local), MemoryKeychain::shared(), cx);
    let other = window_on(harness.main, &remote, cx);
    let row = format!("session-row-{A}");
    for handle in [harness.main, other] {
        settle(cx, |cx| shown(handle, &row, cx));
        let before = windows(cx).len();
        click(handle, &format!("session-actions-{A}"), cx);
        click(handle, "session-menu-open-window", cx);
        settle(cx, |cx| windows(cx).len() == before + 1);
        let popped = newest(cx);
        let server = if handle == harness.main {
            &local
        } else {
            &remote
        };
        assert_eq!(entered(popped, cx), Some(url_of(server)));
    }
    assert_eq!(windows(cx).len(), 4);
    assert_eq!(local.requests_to(&support::slim_path(A)).len(), 1);
    assert_eq!(remote.requests_to(&support::slim_path(A)).len(), 1);
}

// #128: an unreachable server, in its own windows only

#[gpui_kit::test]
fn an_unreachable_server_is_said_in_its_window_and_connect_retries_it(cx: &mut TestAppContext) {
    let (local, remote) = (single_user_server(), single_user_server());
    let harness = launch(Some(&local), Some(&local), MemoryKeychain::shared(), cx);
    let other = window_on(harness.main, &remote, cx);
    let row = format!("session-row-{A}");
    settle(cx, |cx| shown(harness.main, &row, cx));
    settle(cx, |_| local.updates().open() == 1);

    local.go_down();
    settle(cx, |cx| {
        shown(harness.main, "landing-server-unreachable", cx)
    });
    assert_eq!(
        label_of(harness.main, "landing-server-unreachable", cx).as_deref(),
        Some("Server unreachable — reconnecting…")
    );
    assert!(!shown(other, "landing-server-unreachable", cx));
    assert_eq!(entered(other, cx), Some(url_of(&remote)));

    click(harness.main, "landing-server-unreachable", cx);
    assert_eq!(
        connect_form(harness.main, cx).as_deref(),
        Some(url_of(&local).as_str())
    );
    assert!(shown(harness.main, "connect-error", cx));
    assert_eq!(entered(other, cx), Some(url_of(&remote)));
    assert_eq!(saved_server(&harness), Some(url_of(&local)));

    click(harness.main, "connect", cx);
    settle(cx, |cx| shown(harness.main, "connect-error", cx));
    assert!(entered(harness.main, cx).is_none(), "still down");

    local.come_back();
    click(harness.main, "connect", cx);
    let local_url = url_of(&local);
    settle(cx, |cx| {
        entered(harness.main, cx).as_ref() == Some(&local_url)
    });
    assert!(!shown(harness.main, "landing-server-unreachable", cx));
}

#[gpui_kit::test]
fn the_note_shows_over_an_open_session_and_leaves_when_the_server_answers(cx: &mut TestAppContext) {
    let local = single_user_server();
    let harness = launch(Some(&local), Some(&local), MemoryKeychain::shared(), cx);
    let row = format!("session-row-{A}");
    settle(cx, |cx| shown(harness.main, &row, cx));
    click(harness.main, &row, cx);
    settle(cx, |cx| shown(harness.main, "transcript-title", cx));
    settle(cx, |_| local.updates().open() == 1);

    local.go_down();
    settle(cx, |cx| {
        shown(harness.main, "transcript-server-unreachable", cx)
    });
    local.come_back();
    settle(cx, |cx| {
        !shown(harness.main, "transcript-server-unreachable", cx)
    });
    assert_eq!(entered(harness.main, cx), Some(url_of(&local)));
}

// #129: sign out across a server's windows

#[gpui_kit::test]
fn signing_out_sends_every_window_on_the_server_to_connect(cx: &mut TestAppContext) {
    let (accounts, local) = (accounts_server(), single_user_server());
    let harness = launch(None, None, MemoryKeychain::shared(), cx);
    sign_in(harness.main, &accounts, cx);
    let url = url_of(&accounts);
    assert_eq!(harness.keychain.stored(&url).as_deref(), Some(GRANT));
    let signed_in = credentials(harness.main, cx).expect("signed in");

    run(harness.main, NewWindow, cx);
    settle(cx, |cx| windows(cx).len() == 2);
    let second = newest(cx);
    assert_eq!(entered(second, cx), Some(url.clone()));
    let third = window_on(harness.main, &local, cx);

    click(harness.main, "user-footer", cx);
    assert_eq!(
        label_of(harness.main, "profile-menu-sign-out", cx),
        Some(format!("Sign out of {}", url.authority()))
    );
    click(harness.main, "profile-menu-sign-out", cx);

    for handle in [harness.main, second] {
        assert_eq!(connect_form(handle, cx).as_deref(), Some(url.as_str()));
        assert!(credentials(handle, cx).is_none());
    }
    assert_eq!(entered(third, cx), Some(url_of(&local)));
    assert!(signed_in.client().is_none(), "nothing sends the old token");
    settle(cx, |_| accounts.requests_to("/oauth/revoke").len() == 1);
    settle(cx, |_| harness.keychain.stored(&url).is_none());
    let revoke = &accounts.requests_to("/oauth/revoke")[0];
    assert_eq!(revoke.body, format!("refresh_token={GRANT}"));
    let saved = server_store::find(&harness.db, &url).expect("load");
    assert!(!saved.is_some_and(|saved| saved.grant_in_keychain()));
    assert!(!shown(harness.main, "connect-error", cx));

    connect_to(harness.main, &accounts, cx);
    settle(cx, |cx| shown(harness.main, "sign-in-page", cx));
    assert_eq!(
        accounts.requests_to("/oauth/token").len(),
        0,
        "the next Connect asks for the password, with no grant to resume"
    );
}

#[gpui_kit::test]
fn a_revocation_the_server_does_not_confirm_is_reported(cx: &mut TestAppContext) {
    let accounts = accounts_server();
    accounts.set_route("/oauth/revoke", &["synthetic_502_bad_gateway.http"]);
    let harness = launch(None, None, MemoryKeychain::shared(), cx);
    sign_in(harness.main, &accounts, cx);
    let url = url_of(&accounts);

    run(harness.main, SignOutOfServer, cx);
    settle(cx, |cx| shown(harness.main, "connect-error", cx));
    assert_eq!(
        label_of(harness.main, "connect-error", cx),
        Some(format!(
            "Signed out of {} on this computer, but the server didn't confirm it revoked the sign-in.",
            url.authority()
        ))
    );
    assert!(label_of(harness.main, "connect-error-detail", cx).is_some());
    assert!(harness.keychain.stored(&url).is_none());
}

#[gpui_kit::test]
fn an_unreachable_server_does_not_hold_up_the_local_sign_out(cx: &mut TestAppContext) {
    let accounts = accounts_server();
    let harness = launch(None, None, MemoryKeychain::shared(), cx);
    sign_in(harness.main, &accounts, cx);
    let url = url_of(&accounts);

    accounts.go_down();
    run(harness.main, SignOutOfServer, cx);
    assert_eq!(
        connect_form(harness.main, cx).as_deref(),
        Some(url.as_str())
    );
    settle(cx, |cx| shown(harness.main, "connect-error", cx));
    assert!(harness.keychain.stored(&url).is_none());
    assert!(
        label_of(harness.main, "connect-error", cx)
            .is_some_and(|message| message.contains("didn't confirm")),
        "the revocation is not reported done"
    );
}

#[gpui_kit::test]
fn a_grant_the_keychain_keeps_is_reported(cx: &mut TestAppContext) {
    let accounts = accounts_server();
    let keychain = MemoryKeychain::shared();
    let harness = launch(None, None, keychain.clone(), cx);
    sign_in(harness.main, &accounts, cx);
    let url = url_of(&accounts);

    keychain.fail_on(
        KeychainOperation::Delete,
        Some(KeychainError::Denied("access denied".into())),
    );
    run(harness.main, SignOutOfServer, cx);
    settle(cx, |cx| shown(harness.main, "connect-error", cx));
    assert_eq!(
        label_of(harness.main, "connect-error", cx),
        Some(format!(
            "Couldn't finish signing out of {}; its saved sign-in may still be used. Connect, then sign out again.",
            url.authority()
        ))
    );
    assert_eq!(
        label_of(harness.main, "connect-error-detail", cx).as_deref(),
        Some("access denied")
    );
    assert_eq!(accounts.requests_to("/oauth/revoke").len(), 1);
}

#[gpui_kit::test]
fn a_keychain_that_never_took_the_grant_does_not_hold_up_the_sign_out(cx: &mut TestAppContext) {
    let accounts = accounts_server();
    let keychain = MemoryKeychain::shared();
    keychain.fail_with(Some(KeychainError::Unavailable("no keychain".into())));
    let harness = launch(None, None, keychain.clone(), cx);
    sign_in(harness.main, &accounts, cx);

    run(harness.main, SignOutOfServer, cx);
    settle(cx, |_| accounts.requests_to("/oauth/revoke").len() == 1);
    cx.run_until_parked();
    assert!(!shown(harness.main, "connect-error", cx));
}

#[test]
fn a_renewal_under_way_cannot_sign_back_in() {
    let server =
        FixtureServer::start(&[("/oauth/token", "synthetic_oauth_token_refresh_rotated.http")]);
    server.set_route("/oauth/revoke", &["oauth_revoke_success.http"]);
    let url = url_of(&server);
    let keychain = MemoryKeychain::shared();
    keychain.put(&url, GRANT);
    let credentials = Credentials::restored(url.clone(), GRANT.into(), keychain.clone());
    credentials.keep_restored(GRANT).expect("kept");
    let gate = server.hold("/oauth/token");

    let renewing = credentials.clone();
    let renewal = std::thread::spawn(move || renewing.renew());
    while !gate.waiting() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let signing_out = credentials.clone();
    let sign_out = std::thread::spawn(move || signing_out.sign_out());
    while !credentials.is_signed_out() {
        std::thread::sleep(Duration::from_millis(1));
    }
    gate.release();

    assert!(matches!(renewal.join().unwrap(), Err(RenewError::Ended(_))));
    let signed_out = sign_out.join().unwrap();
    assert!(signed_out.complete());
    assert_eq!(signed_out.revocation, Some(Ok(())));
    assert!(keychain.stored(&url).is_none());
    assert!(credentials.client().is_none());
    assert!(!credentials.has_grant());
    let revoked = server.requests_to("/oauth/revoke");
    assert_eq!(revoked.len(), 1);
    assert_eq!(
        revoked[0].body,
        format!("refresh_token={ROTATED_GRANT}"),
        "the grant the server rotated to is the live one"
    );
}
