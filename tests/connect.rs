mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::AppShell;
use omnigent_native::connect::{EnteredServer, SavedServer, store as server_store};
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, LANGUAGES};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::{Settings, ThemeChoice, store as settings_store};
use omnigent_native::sign_in::MemoryKeychain;
use support::{FixtureServer, UntrustedTlsServer, WireProbe, closed_origin};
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

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

fn launch(cx: &mut TestAppContext) -> Harness {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    launch_with(dir, db, cx)
}

fn launch_with(dir: TempDir, db: Db, cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let saved = server_store::current(&db).expect("saved server loads");
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
    });
    let shell_db = db.clone();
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
                    MemoryKeychain::shared(),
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
        _dir: dir,
        _locale: locale,
        db,
        window,
        shell,
    }
}

#[gpui_kit::test]
fn first_launch_shows_the_connect_form_with_the_local_server_prefilled(cx: &mut TestAppContext) {
    let harness = launch(cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let url = window.find("server-url");
        assert!(url.visible());
        assert_eq!(url.value(), Some("http://localhost:6767"));
        assert_eq!(url.focused(), Some(true));
        assert_eq!(window.find("connect").label(), Some("Connect"));
        assert!(window.try_find("sidebar").is_none());
    })
    .unwrap();
    assert_eq!(server_store::current(&harness.db).expect("load"), None);
}

fn launch_with_saved(url: &str, cx: &mut TestAppContext) -> Harness {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    let url = ServerUrl::parse(url).expect("server URL");
    server_store::save_entered(&db, &url).expect("save");
    launch_with(dir, db, cx)
}

fn type_url(harness: &Harness, url: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("server-url", cx);
        window.press(SELECT_ALL, cx);
        window.input(url, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn type_url_and_connect(harness: &Harness, url: &str, cx: &mut TestAppContext) {
    type_url(harness, url, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("connect", cx);
    })
    .unwrap();
}

fn saved(harness: &Harness) -> Option<String> {
    server_store::current(&harness.db)
        .expect("saved server loads")
        .map(|saved: SavedServer| saved.url().as_str().to_owned())
}

fn entered_url(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        harness
            .shell
            .read(cx)
            .entered_server()
            .map(|server| server.url().as_str().to_owned())
    })
}

#[track_caller]
fn assert_still_on_the_form(harness: &Harness, typed: &str, error: &str, cx: &mut TestAppContext) {
    assert_eq!(entered_url(harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(typed));
        assert_eq!(window.find("connect").label(), Some("Connect"));
        assert_eq!(window.find("connect-error").label(), Some(error));
    })
    .unwrap();
}

#[gpui_kit::test]
fn connecting_to_a_local_single_user_server_enters_it_and_saves_it(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let harness = launch(cx);
    type_url_and_connect(&harness, server.origin(), cx);
    cx.run_until_parked();

    let expected = format!("{}/", server.origin());
    assert_eq!(entered_url(&harness, cx), Some(expected.clone()));
    assert_eq!(saved(&harness), Some(expected));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("server-url").is_none());
        assert!(window.find("sessions-page").visible());
    })
    .unwrap();
    let requests = server.requests();
    let paths: Vec<_> = connect_requests(&server)
        .into_iter()
        .map(|r| r.path)
        .collect();
    assert_eq!(paths, ["/.well-known/omnigent.json", "/v1/info", "/v1/me"]);
    for request in &requests {
        assert_eq!(request.method, "GET");
        for header in ["authorization", "cookie", "origin", "x-forwarded-email"] {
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
fn pressing_enter_in_the_url_field_connects(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let harness = launch(cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("server-url", cx);
        window.press(SELECT_ALL, cx);
        window.input(server.origin(), cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        entered_url(&harness, cx),
        Some(format!("{}/", server.origin()))
    );
}

#[gpui_kit::test]
fn the_form_shows_progress_until_the_attempt_ends(cx: &mut TestAppContext) {
    let server = FixtureServer::start(&[(
        "/.well-known/omnigent.json",
        "synthetic_502_bad_gateway.http",
    )]);
    let harness = launch(cx);
    type_url_and_connect(&harness, server.origin(), cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("Connecting…"));
        assert!(window.try_find("connect-error").is_none());
        window.click("server-url", cx);
        window.input("typed while connecting", cx);
        window.click("connect", cx);
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(server.origin()));
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        server.requests().len(),
        1,
        "a second click while connecting sends nothing"
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("Connect"));
        assert_eq!(
            window.find("connect-error").label(),
            Some("502 Bad Gateway")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_unreachable_server_keeps_the_typed_url_and_the_saved_server(cx: &mut TestAppContext) {
    let harness = launch_with_saved("http://localhost:6767", cx);
    let typed = format!("  {}/some/path", closed_origin());
    type_url_and_connect(&harness, &typed, cx);
    cx.run_until_parked();

    assert_still_on_the_form(
        &harness,
        &typed,
        "Connection refused. Check that the server is running.",
        cx,
    );
    assert_eq!(saved(&harness).as_deref(), Some("http://localhost:6767/"));
}

#[gpui_kit::test]
fn a_502_keeps_the_typed_url_and_the_saved_server(cx: &mut TestAppContext) {
    let server = FixtureServer::start(&[
        (
            "/.well-known/omnigent.json",
            "synthetic_502_bad_gateway.http",
        ),
        ("/v1/info", "v1_info_single_user.http"),
        ("/v1/me", "v1_me_single_user.http"),
    ]);
    let harness = launch_with_saved("http://localhost:6767", cx);
    type_url_and_connect(&harness, server.origin(), cx);
    cx.run_until_parked();

    assert_still_on_the_form(&harness, server.origin(), "502 Bad Gateway", cx);
    assert_eq!(saved(&harness).as_deref(), Some("http://localhost:6767/"));
}

#[gpui_kit::test]
fn a_multi_user_header_server_is_not_entered_without_sign_in(cx: &mut TestAppContext) {
    let server = FixtureServer::start(&[
        (
            "/.well-known/omnigent.json",
            "well_known_header_multi_user.http",
        ),
        ("/v1/info", "v1_info_header_multi_user.http"),
        ("/v1/me", "v1_me_header_multi_user.http"),
    ]);
    let harness = launch(cx);
    type_url_and_connect(&harness, server.origin(), cx);
    cx.run_until_parked();

    assert_still_on_the_form(
        &harness,
        server.origin(),
        &format!(
            "{} runs in header mode, but it is not a single-user server and no trusted proxy \
             sits in front of it, so it cannot tell who you are. Ask its administrator to put \
             it behind a trusted proxy, then select Connect to try again.",
            server.authority()
        ),
        cx,
    );
    assert_eq!(saved(&harness), None);
}

#[track_caller]
fn assert_entered_over_http(typed: &str, server: &FixtureServer, cx: &mut TestAppContext) {
    let harness = launch(cx);
    type_url_and_connect(&harness, typed, cx);
    cx.run_until_parked();

    let expected = format!("http://{}/", typed.trim().to_ascii_lowercase());
    assert_eq!(entered_url(&harness, cx), Some(expected.clone()));
    assert_eq!(saved(&harness), Some(expected));
    assert_eq!(connect_requests(server).len(), 3);
}

#[gpui_kit::test]
fn a_scheme_less_ipv4_loopback_address_connects_over_http(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    assert_entered_over_http(server.authority(), &server, cx);
}

#[gpui_kit::test]
fn a_scheme_less_ipv6_loopback_address_connects_over_http(cx: &mut TestAppContext) {
    let server = FixtureServer::start_on("[::1]:0", SINGLE_USER);
    assert_entered_over_http(server.authority(), &server, cx);
}

#[gpui_kit::test]
fn a_scheme_less_localhost_connects_over_http(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let port = server.authority().rsplit(':').next().expect("port");
    assert_entered_over_http(&format!(" LocalHost:{port} "), &server, cx);
}

/// Submits `typed` and returns the error shown, checking that the form kept
/// the text and the saved server is unchanged.
fn connect_and_read_error(typed: &str, cx: &mut TestAppContext) -> String {
    let harness = launch_with_saved("http://localhost:6767", cx);
    type_url_and_connect(&harness, typed, cx);
    cx.run_until_parked();
    assert_eq!(entered_url(&harness, cx), None);
    assert_eq!(saved(&harness).as_deref(), Some("http://localhost:6767/"));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(typed));
        window
            .find("connect-error")
            .label()
            .expect("an error shows")
            .to_owned()
    })
    .unwrap()
}

// 127.0.0.2 answers on Linux loopback, but it is not one of the official
// local hosts, so a scheme-less address defaults to HTTPS.
#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_scheme_less_non_loopback_address_connects_over_https(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.2:0");
    connect_and_read_error(probe.authority(), cx);
    assert_eq!(probe.tls_handshakes(), [true]);
}

#[gpui_kit::test]
fn an_explicit_https_scheme_is_kept_for_a_loopback_address(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.1:0");
    connect_and_read_error(&format!("https://{}", probe.authority()), cx);
    assert_eq!(probe.tls_handshakes(), [true]);
}

#[cfg(target_os = "linux")]
const PLAIN_HTTP_WARNING: &str = "Warning: unencrypted http:// to a remote host \u{2014} anyone on the network path can act as this server. Click Connect again to proceed.";

#[cfg(target_os = "linux")]
fn click_connect(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("connect", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn explicit_http_to_a_non_loopback_host_warns_and_sends_nothing(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.2:0");
    let harness = launch_with_saved("http://localhost:6767", cx);
    let typed = format!("http://{}", probe.authority());
    type_url_and_connect(&harness, &typed, cx);
    cx.run_until_parked();

    assert_still_on_the_form(&harness, &typed, PLAIN_HTTP_WARNING, cx);
    assert_eq!(probe.tls_handshakes(), Vec::<bool>::new());
    assert_eq!(saved(&harness).as_deref(), Some("http://localhost:6767/"));
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_second_connect_on_the_same_address_sends_plain_http_to_it(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.2:0");
    let harness = launch_with_saved("http://localhost:6767", cx);
    let typed = format!("http://{}", probe.authority());
    type_url_and_connect(&harness, &typed, cx);
    cx.run_until_parked();
    assert_eq!(probe.tls_handshakes(), Vec::<bool>::new());

    click_connect(&harness, cx);
    assert_eq!(probe.tls_handshakes(), [false]);
    assert_eq!(entered_url(&harness, cx), None);
    assert_eq!(saved(&harness).as_deref(), Some("http://localhost:6767/"));
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("server-url").value(), Some(typed.as_str()));
        assert_ne!(
            window.find("connect-error").label(),
            Some(PLAIN_HTTP_WARNING)
        );
    })
    .unwrap();
}

#[cfg(target_os = "linux")]
fn shown_error(harness: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find("connect-error")
            .and_then(|error| error.label().map(str::to_owned))
    })
    .unwrap()
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn editing_after_the_warning_to_a_loopback_http_address_connects_at_once(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.2:0");
    let server = FixtureServer::start(SINGLE_USER);
    let harness = launch(cx);
    type_url_and_connect(&harness, &format!("http://{}", probe.authority()), cx);
    cx.run_until_parked();
    assert_eq!(
        shown_error(&harness, cx).as_deref(),
        Some(PLAIN_HTTP_WARNING)
    );

    type_url_and_connect(&harness, server.origin(), cx);
    cx.run_until_parked();

    assert_eq!(
        entered_url(&harness, cx),
        Some(format!("{}/", server.origin()))
    );
    assert_eq!(connect_requests(&server).len(), 3);
    assert_eq!(probe.tls_handshakes(), Vec::<bool>::new());
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn editing_after_the_warning_to_another_remote_http_address_warns_again(cx: &mut TestAppContext) {
    let first = WireProbe::start_on("127.0.0.2:0");
    let second = WireProbe::start_on("127.0.0.3:0");
    let harness = launch(cx);
    type_url_and_connect(&harness, &format!("http://{}", first.authority()), cx);
    cx.run_until_parked();

    let edited = format!("http://{}", second.authority());
    type_url_and_connect(&harness, &edited, cx);
    cx.run_until_parked();

    assert_still_on_the_form(&harness, &edited, PLAIN_HTTP_WARNING, cx);
    assert_eq!(first.tls_handshakes(), Vec::<bool>::new());
    assert_eq!(second.tls_handshakes(), Vec::<bool>::new());
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn editing_clears_the_warning_and_the_next_connect_warns_again(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.2:0");
    let harness = launch(cx);
    let typed = format!("http://{}", probe.authority());
    type_url_and_connect(&harness, &typed, cx);
    cx.run_until_parked();

    type_url(&harness, &format!("{typed}x"), cx);
    assert_eq!(shown_error(&harness, cx), None);
    type_url(&harness, &typed, cx);

    click_connect(&harness, cx);
    assert_still_on_the_form(&harness, &typed, PLAIN_HTTP_WARNING, cx);
    assert_eq!(probe.tls_handshakes(), Vec::<bool>::new());
}

#[cfg(target_os = "linux")]
#[gpui_kit::test]
fn a_retry_after_a_confirmed_attempt_fails_warns_again(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.2:0");
    let harness = launch(cx);
    let typed = format!("http://{}", probe.authority());
    type_url_and_connect(&harness, &typed, cx);
    cx.run_until_parked();
    click_connect(&harness, cx);
    assert_eq!(probe.tls_handshakes(), [false]);

    click_connect(&harness, cx);
    assert_still_on_the_form(&harness, &typed, PLAIN_HTTP_WARNING, cx);
    assert_eq!(probe.tls_handshakes(), [false]);
}

#[gpui_kit::test]
fn an_explicit_http_scheme_in_capitals_enters_the_server_origin(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let port = server.authority().rsplit(':').next().expect("port");
    let harness = launch(cx);
    type_url_and_connect(
        &harness,
        &format!("HTTP://LOCALHOST:{port}/a/path?x=1#y"),
        cx,
    );
    cx.run_until_parked();

    let expected = format!("http://localhost:{port}/");
    assert_eq!(entered_url(&harness, cx), Some(expected.clone()));
    assert_eq!(saved(&harness), Some(expected));
    let paths: Vec<_> = connect_requests(&server)
        .into_iter()
        .map(|r| r.path)
        .collect();
    assert_eq!(paths, ["/.well-known/omnigent.json", "/v1/info", "/v1/me"]);
}

#[gpui_kit::test]
fn an_unsupported_scheme_is_rejected_on_the_form_without_a_request(cx: &mut TestAppContext) {
    let server = FixtureServer::start(SINGLE_USER);
    let harness = launch_with_saved("http://localhost:6767", cx);
    let authority = server.authority();
    for (typed, scheme) in [
        (format!("ftp://{authority}"), "ftp:"),
        (format!("ws://{authority}"), "ws:"),
        ("file:///etc/passwd".to_owned(), "file:"),
    ] {
        type_url_and_connect(&harness, &typed, cx);
        cx.run_until_parked();
        assert_still_on_the_form(
            &harness,
            &typed,
            &format!("Unsupported scheme '{scheme}' (use http/https)"),
            cx,
        );
    }
    assert!(server.requests().is_empty());
    assert_eq!(saved(&harness).as_deref(), Some("http://localhost:6767/"));
}

#[gpui_kit::test]
fn a_scheme_without_slashes_is_rejected_rather_than_read_as_a_host(cx: &mut TestAppContext) {
    assert_eq!(
        connect_and_read_error("mailto:me@127.0.0.1", cx),
        "Unsupported scheme 'mailto:' (use http/https)"
    );
    assert_eq!(
        connect_and_read_error("JavaScript:alert(1)", cx),
        "Unsupported scheme 'javascript:' (use http/https)"
    );
}

#[gpui_kit::test]
fn an_untrusted_certificate_shows_the_secure_connection_error(cx: &mut TestAppContext) {
    let server = UntrustedTlsServer::start();
    let harness = launch(cx);
    type_url_and_connect(&harness, &format!("https://{}", server.authority()), cx);
    cx.run_until_parked();
    let (error, detail) = shown_error_and_detail(&harness, cx);
    assert_eq!(error, "Secure connection failed.");
    let detail = detail.expect("the certificate error shows");
    assert!(detail.contains("certificate"), "detail: {detail}");
}

#[gpui_kit::test]
fn a_host_that_does_not_resolve_shows_server_not_found(cx: &mut TestAppContext) {
    assert_eq!(
        connect_and_read_error("doesnotexist.invalid", cx),
        "Server not found. Check the address."
    );
}

#[gpui_kit::test]
fn a_json_answer_that_is_not_omnigent_info_is_not_an_omnigent_server(cx: &mut TestAppContext) {
    let server = FixtureServer::start(&[
        (
            "/.well-known/omnigent.json",
            "well_known_header_single_user.http",
        ),
        ("/v1/info", "synthetic_ok_json.http"),
        ("/v1/me", "synthetic_ok_json.http"),
    ]);
    assert_eq!(
        connect_and_read_error(server.origin(), cx),
        "This address did not answer as an Omnigent server."
    );
}

#[gpui_kit::test]
fn a_host_with_a_non_numeric_port_is_an_invalid_address(cx: &mut TestAppContext) {
    for typed in ["localhost:abc", "example.com:80a"] {
        assert_eq!(
            connect_and_read_error(typed, cx),
            "Enter a server URL, such as http://localhost:6767.",
            "typed {typed}"
        );
    }
}

/// The requests the Connect form sent, without those of the session list
/// that opens once a server is entered.
fn connect_requests(server: &FixtureServer) -> Vec<support::Request> {
    server
        .requests()
        .into_iter()
        // The entered landing's own reads (sessions, agents, hosts).
        .filter(|request| {
            !request.path.starts_with("/v1/sessions")
                && !matches!(request.path.as_str(), "/v1/agents" | "/v1/hosts")
        })
        .collect()
}

fn choose(harness: &Harness, menu_button: &'static str, index: usize, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(menu_button, cx);
        window.within("popup-menu").click(index, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_language_and_theme_menus_work_before_connecting(cx: &mut TestAppContext) {
    let harness = launch(cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("language").label(), Some("English"));
        assert_eq!(window.find("theme").label(), Some("System"));
    })
    .unwrap();

    let arabic = LANGUAGES
        .iter()
        .position(|language| *language == ARABIC)
        .expect("Arabic is listed");
    choose(&harness, "language", arabic, cx);
    let dark = ThemeChoice::ALL
        .iter()
        .position(|choice| *choice == ThemeChoice::Dark)
        .expect("Dark is listed");
    choose(&harness, "theme", dark, cx);

    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("connect").label(), Some("اتصال"));
        assert_eq!(window.find("language").label(), Some(ARABIC.name()));
        assert!(window.find("server-url").visible());
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let trigger = window.find("language").bounds();
        window.click("language", cx);
        window.render_frame(cx);
        let menu = window.find("popup-menu").bounds();
        assert!(menu.bottom() <= trigger.top(), "opens upward");
        assert!(
            f32::from(menu.right() - trigger.right()).abs() <= 1.,
            "in Arabic the menu starts at the trigger's right edge: {menu:?} {trigger:?}"
        );
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.update(|cx| cx.theme().is_dark()));
    assert_eq!(entered_url(&harness, cx), None);
    let stored = settings_store::load(&harness.db).expect("settings load");
    assert_eq!(stored.language(), Some(ARABIC));
    assert_eq!(stored.theme(), ThemeChoice::Dark);
    cx.update(|cx| ENGLISH.apply(cx));
}

/// The error line and the system detail under it, if any.
fn shown_error_and_detail(harness: &Harness, cx: &mut TestAppContext) -> (String, Option<String>) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let error = window
            .find("connect-error")
            .label()
            .expect("an error shows")
            .to_owned();
        let detail = window
            .try_find("connect-error-detail")
            .and_then(|detail| detail.label().map(str::to_owned));
        (error, detail)
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_system_error_shows_under_a_short_translated_line(cx: &mut TestAppContext) {
    let probe = WireProbe::start_on("127.0.0.1:0");
    let harness = launch(cx);
    type_url_and_connect(&harness, &format!("https://{}", probe.authority()), cx);
    cx.run_until_parked();
    let (error, detail) = shown_error_and_detail(&harness, cx);
    assert_eq!(error, "Couldn't connect to the server.");
    let detail = detail.expect("the system error shows on its own line");
    assert!(
        !detail.is_empty() && !detail.starts_with("io:"),
        "detail: {detail}"
    );

    let arabic = LANGUAGES
        .iter()
        .position(|language| *language == ARABIC)
        .expect("Arabic is listed");
    choose(&harness, "language", arabic, cx);
    let (error, detail_ar) = shown_error_and_detail(&harness, cx);
    assert_eq!(error, "تعذّر الاتصال بالخادم.");
    assert_eq!(detail_ar, Some(detail));
    cx.update(|cx| ENGLISH.apply(cx));
}

#[gpui_kit::test]
fn a_relaunch_prefills_the_saved_server(cx: &mut TestAppContext) {
    let harness = launch_with_saved("http://127.0.0.1:7000", cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("server-url").value(),
            Some("http://127.0.0.1:7000/")
        );
    })
    .unwrap();
    assert_eq!(entered_url(&harness, cx), None);
}

#[gpui_kit::test]
#[ignore = "needs a running v0.24.0 single-user server at OMNIGENT_LIVE_URL"]
fn a_live_local_server_is_entered_without_sign_in_and_saved(cx: &mut TestAppContext) {
    let url = std::env::var("OMNIGENT_LIVE_URL").expect("OMNIGENT_LIVE_URL is set");
    let harness = launch(cx);
    type_url_and_connect(&harness, &url, cx);
    cx.run_until_parked();

    let expected = ServerUrl::parse(&url)
        .expect("server URL")
        .as_str()
        .to_owned();
    assert_eq!(entered_url(&harness, cx), Some(expected.clone()));
    assert_eq!(saved(&harness), Some(expected));
    let user = cx.update(|cx| {
        let shell = harness.shell.read(cx);
        let server = shell.entered_server().expect("entered");
        (
            server.user_id().to_owned(),
            server.server_version().map(str::to_owned),
        )
    });
    assert_eq!(user, ("local".to_owned(), Some("0.24.0".to_owned())));
}

#[gpui_kit::test]
fn the_menus_sit_in_a_footer_below_the_form_and_not_in_the_title_bar(cx: &mut TestAppContext) {
    let harness = launch(cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.within("title-bar").try_find("theme").is_none());
        assert!(window.within("title-bar").try_find("language").is_none());
        let footer = window.within("connect-footer");
        assert_eq!(footer.find("theme").label(), Some("System"));
        assert_eq!(footer.find("language").label(), Some("English"));
        let footer_top = window.find("connect-footer").bounds().top();
        let form_bottom = window.find("connect").bounds().bottom();
        assert!(form_bottom < footer_top, "the footer sits below the form");
    })
    .unwrap();
}

fn theme_index(choice: ThemeChoice) -> usize {
    ThemeChoice::ALL
        .iter()
        .position(|listed| *listed == choice)
        .expect("listed")
}

#[gpui_kit::test]
fn the_connect_form_shows_the_omnigent_logo_above_the_form(cx: &mut TestAppContext) {
    let harness = launch(cx);
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        choose(&harness, "theme", theme_index(choice), cx);
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            let logo = window.find("connect-logo");
            assert!(logo.visible());
            assert_eq!(logo.label(), Some("Omnigent"));
            assert_eq!(logo.bounds().size.height, px(80.));
            assert!(logo.bounds().bottom() < window.find("server-url").bounds().top());
        })
        .unwrap();
    }
}

fn hex(color: gpui_kit::Hsla) -> String {
    let rgb = color.to_rgb();
    let channel = |value: f32| (value * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgb.r),
        channel(rgb.g),
        channel(rgb.b)
    )
}

#[track_caller]
fn assert_palette(cx: &mut TestAppContext, expected: [&str; 5]) {
    let actual = cx.update(|cx| {
        let theme = cx.theme();
        [
            theme.background,
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.danger,
        ]
        .map(hex)
    });
    let names = [
        "background",
        "foreground",
        "muted_foreground",
        "border",
        "danger",
    ];
    for ((name, want), got) in names.iter().zip(expected).zip(actual) {
        assert_eq!(got, want, "{name}");
    }
}

#[gpui_kit::test]
fn the_connect_form_uses_the_official_setup_palette_and_the_shell_the_web_palette(
    cx: &mut TestAppContext,
) {
    let harness = launch(cx);
    choose(&harness, "theme", theme_index(ThemeChoice::Light), cx);
    assert_palette(cx, ["#ffffff", "#11171c", "#6f6f6f", "#e8ecf0", "#c8324c"]);
    choose(&harness, "theme", theme_index(ThemeChoice::Dark), cx);
    assert_palette(cx, ["#1e1927", "#f2f4f5", "#92a4b3", "#27292b", "#e65b77"]);

    cx.update_window(harness.window, |_, window, cx| {
        harness.shell.update(cx, |shell, cx| {
            let local = ServerUrl::parse("http://localhost:6767").expect("server URL");
            shell.enter(EnteredServer::new(local, "local"), window, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    assert_palette(cx, ["#0e0b19", "#f5f5f4", "#8f8e94", "#27292b", "#e65b77"]);
    cx.update_window(harness.window, |_, window, cx| {
        harness.shell.update(cx, |shell, cx| {
            shell.set_theme(ThemeChoice::Light, window, cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    assert_palette(cx, ["#ffffff", "#27272a", "#71717a", "#e4e4e7", "#c8324c"]);
}

#[gpui_kit::test]
fn about_omnigent_opens_from_the_connect_form_and_back_keeps_what_was_typed(
    cx: &mut TestAppContext,
) {
    let harness = launch(cx);
    let typed = closed_origin();
    type_url_and_connect(&harness, &typed, cx);
    cx.run_until_parked();
    let error = "Connection refused. Check that the server is running.";
    assert_still_on_the_form(&harness, &typed, error, cx);

    support::choose_about(harness.window, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("about-page").visible());
        assert!(window.try_find("server-url").is_none());
        assert!(window.try_find("sidebar").is_none());
        assert_eq!(window.find("about-back").label(), Some("Back"));
        window.click("about-back", cx);
    })
    .unwrap();
    cx.run_until_parked();

    assert_still_on_the_form(&harness, &typed, error, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("about-page").is_none());
    })
    .unwrap();
}

// The application menu bar (owner decision D4)

const MENUS: [&str; 8] = [
    "File", "Edit", "View", "Go", "Session", "Server", "Window", "Help",
];

fn rows(items: &[(&str, bool)]) -> Vec<(String, bool)> {
    items
        .iter()
        .map(|(label, enabled)| ((*label).to_owned(), *enabled))
        .collect()
}

#[gpui_kit::test]
fn the_connect_form_has_the_official_linux_menu_bar_without_settings(cx: &mut TestAppContext) {
    let harness = launch(cx);
    assert_eq!(support::menu_bar_names(harness.window, cx), MENUS);

    support::click_menu(harness.window, "File", cx);
    assert_eq!(
        support::open_menu_items(harness.window, cx),
        rows(&[
            ("New Session", false),
            ("New Window", true),
            ("New Window on Different Server…", true),
            ("New Terminal", false),
            ("Settings…", false),
            ("Close", true),
            ("Close Window", true),
            ("Quit Omnigent", true),
        ])
    );
    cx.update_window(harness.window, |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();
    support::click_menu(harness.window, "Help", cx);
    assert_eq!(
        support::open_menu_items(harness.window, cx),
        rows(&[("Check for Updates…", false), ("About Omnigent", true)])
    );
}

#[gpui_kit::test]
fn escape_leaves_about_omnigent_for_the_connect_form(cx: &mut TestAppContext) {
    let harness = launch(cx);
    type_url(&harness, "localhost:7000", cx);
    support::choose_about(harness.window, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("about-page").visible());
        assert_eq!(
            window.find("about-version").label(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(window.find("about-name").label(), Some("Omnigent"));
        let platform = if cfg!(target_os = "macos") {
            "macOS"
        } else if cfg!(target_os = "windows") {
            "Windows"
        } else {
            "Linux"
        };
        assert_eq!(
            window.find("about-app").label().map(str::to_owned),
            Some(format!("Omnigent {platform} app"))
        );
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("about-page").is_none());
        assert_eq!(window.find("server-url").value(), Some("localhost:7000"));
    })
    .unwrap();
}
