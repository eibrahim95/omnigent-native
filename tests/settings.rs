mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, SharedString, TestAppContext,
    WindowBounds, WindowOptions, px, size,
};
use omnigent_native::app::{AppShell, Page};
use omnigent_native::connect::store as server_store;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, LANGUAGES, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::{
    CopyPreference, Settings, TerminalClipboard, TerminalTheme, ThemeChoice, TranscriptView,
    store as settings_store,
};
use omnigent_native::sign_in::MemoryKeychain;
use support::{FixtureServer, closed_origin};
use tempfile::TempDir;

const SINGLE_USER: &[(&str, &str)] = &[
    (
        "/.well-known/omnigent.json",
        "well_known_header_single_user.http",
    ),
    ("/v1/info", "v1_info_single_user.http"),
    ("/v1/me", "v1_me_single_user.http"),
];

const NAMED_SINGLE_USER: &[(&str, &str)] = &[
    (
        "/.well-known/omnigent.json",
        "synthetic_well_known_named.http",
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

fn url(raw: &str) -> ServerUrl {
    ServerUrl::parse(raw).expect("server URL")
}

/// Launches on a database where `saved` were entered in order, the last
/// one most recently, with `names` given to some of them, and connects to
/// the most recent one.
fn launch_connected(saved: &[&str], names: &[(&str, &str)], cx: &mut TestAppContext) -> Harness {
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    for raw in saved {
        server_store::save_entered(&db, &url(raw)).expect("save");
        std::thread::sleep(Duration::from_millis(2));
    }
    for (raw, name) in names {
        server_store::remember_name(&db, &url(raw), Some(name)).expect("name");
    }
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let current = server_store::current(&db).expect("saved server loads");
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
    });
    let shell_db = db.clone();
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
                    shell_db,
                    Settings::default(),
                    current,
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
    let harness = Harness {
        _dir: dir,
        _locale: locale,
        db,
        window,
        shell,
    };
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("connect", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        entered_url(&harness, cx).is_some(),
        "the current server is entered"
    );
    harness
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

fn page(harness: &Harness, cx: &mut TestAppContext) -> Page {
    cx.update(|cx| harness.shell.read(cx).page())
}

fn open_settings(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-alt-,", cx);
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

fn open_servers(harness: &Harness, cx: &mut TestAppContext) {
    open_settings(harness, cx);
    click(harness, "settings-nav-servers", cx);
}

fn switch_button(raw: &str) -> SharedString {
    SharedString::from(format!("switch-server:{}", url(raw)))
}

/// Each saved server row's label and whether it shows `Connected` or a
/// `Switch` button, top to bottom.
fn servers_listed(harness: &Harness, cx: &mut TestAppContext) -> Vec<(String, &'static str)> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let mut rows: Vec<_> = gpui_kit::base::test_support::snapshots(window)
            .into_iter()
            .filter(|snapshot| {
                snapshot
                    .path()
                    .last()
                    .is_some_and(|id| id.to_string().starts_with("saved-server:"))
            })
            .collect();
        rows.sort_by(|a, b| {
            f32::from(a.bounds().origin.y).total_cmp(&f32::from(b.bounds().origin.y))
        });
        rows.into_iter()
            .map(|row| {
                let id = row.path().last().expect("id").to_string();
                let raw = id.trim_start_matches("saved-server:").to_owned();
                let within = window.within(SharedString::from(id.clone()));
                let status = match (
                    within.try_find("server-connected"),
                    within.try_find(switch_button(&raw)),
                ) {
                    (Some(_), None) => "Connected",
                    (None, Some(button)) => {
                        assert_eq!(
                            button.label(),
                            Some(format!("Switch to {}", row.label().unwrap_or_default()).as_str())
                        );
                        "Switch"
                    }
                    other => panic!("{raw} shows {other:?}"),
                };
                (row.label().unwrap_or_default().to_owned(), status)
            })
            .collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn ctrl_alt_comma_opens_settings_and_back_returns(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    assert_eq!(page(&harness, cx), Page::Sessions);

    open_settings(&harness, cx);
    assert_eq!(page(&harness, cx), Page::Settings);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("sessions-page").is_none());
        assert_eq!(window.find("settings-back").label(), Some("Back"));
        assert_eq!(
            window.find("settings-page-title").label(),
            Some("Appearance")
        );
    })
    .unwrap();

    click(&harness, "settings-back", cx);
    assert_eq!(page(&harness, cx), Page::Sessions);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-back").is_none());
        assert!(window.try_find("sessions-page").is_some());
    })
    .unwrap();
    assert_eq!(
        entered_url(&harness, cx),
        Some(format!("{}/", local.origin()))
    );
}

#[gpui_kit::test]
fn settings_lists_the_saved_servers_most_recent_first_with_connected_on_the_current_one(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(
        &[
            "https://192.168.1.20:6767",
            "https://lab.northwind.dev:6767",
            "https://omnigent.northwind.dev",
            local.origin(),
        ],
        &[("https://omnigent.northwind.dev", "Northwind team server")],
        cx,
    );
    open_servers(&harness, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("settings-page-title").label(), Some("Servers"));
    })
    .unwrap();
    assert_eq!(
        servers_listed(&harness, cx),
        [
            (local.authority().to_owned(), "Connected"),
            (
                "Northwind team server (omnigent.northwind.dev)".to_owned(),
                "Switch"
            ),
            ("lab.northwind.dev:6767".to_owned(), "Switch"),
            ("192.168.1.20:6767".to_owned(), "Switch"),
        ]
    );
}

#[gpui_kit::test]
fn switch_in_settings_enters_the_other_server_through_the_shared_flow(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let remote = FixtureServer::start(NAMED_SINGLE_USER);
    let harness = launch_connected(&[remote.origin(), local.origin()], &[], cx);
    open_servers(&harness, cx);

    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(switch_button(remote.origin()), cx);
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("server-url").value(),
            Some(format!("{}/", remote.origin()).as_str())
        );
        assert_eq!(window.find("connect").label(), Some("Connecting…"));
    })
    .unwrap();
    cx.run_until_parked();

    let remote_url = format!("{}/", remote.origin());
    assert_eq!(entered_url(&harness, cx), Some(remote_url.clone()));
    assert_eq!(page(&harness, cx), Page::Sessions);
    open_servers(&harness, cx);
    assert_eq!(
        servers_listed(&harness, cx),
        [
            (
                format!("Northwind team server ({})", remote.authority()),
                "Connected"
            ),
            (local.authority().to_owned(), "Switch"),
        ]
    );

    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(switch_button(local.origin()), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        entered_url(&harness, cx),
        Some(format!("{}/", local.origin()))
    );
}

/// Every stored column of a saved server: url, connected_at, server_name,
/// username and grant_in_keychain.
type Row = (String, String, Option<String>, Option<String>, bool);

fn rows(db: &Db) -> Vec<Row> {
    let conn = db.connect().expect("connect");
    let mut statement = conn
        .prepare(
            "SELECT url, connected_at, server_name, username, grant_in_keychain
             FROM server ORDER BY url",
        )
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .expect("query")
        .map(|row| row.expect("row"))
        .collect()
}

#[track_caller]
fn assert_failed_switch(harness: &Harness, target: &str, error: &str, cx: &mut TestAppContext) {
    open_servers(harness, cx);
    let before = rows(&harness.db);
    click(harness, switch_button(target), cx);
    assert_eq!(entered_url(harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("server-url").value(),
            Some(url(target).as_str())
        );
        assert_eq!(window.find("connect-error").label(), Some(error));
        assert_eq!(window.find("connect").label(), Some("Connect"));
    })
    .unwrap();
    assert_eq!(rows(&harness.db), before);
}

#[gpui_kit::test]
fn a_failed_switch_to_an_unreachable_server_shows_the_connect_error_and_changes_nothing(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let unreachable = closed_origin();
    let harness = launch_connected(&[unreachable.as_str(), local.origin()], &[], cx);
    assert_failed_switch(
        &harness,
        &unreachable,
        "Connection refused. Check that the server is running.",
        cx,
    );
}

#[gpui_kit::test]
fn a_failed_switch_to_a_502_shows_the_connect_error_and_changes_nothing(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let gateway = FixtureServer::start(&[(
        "/.well-known/omnigent.json",
        "synthetic_502_bad_gateway.http",
    )]);
    let harness = launch_connected(&[gateway.origin(), local.origin()], &[], cx);
    assert_failed_switch(&harness, gateway.origin(), "502 Bad Gateway", cx);
}

#[gpui_kit::test]
fn connect_to_new_server_returns_to_connect_with_the_current_server(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    open_servers(&harness, cx);
    let before = rows(&harness.db);
    click(&harness, "connect-to-new-server", cx);
    assert_eq!(entered_url(&harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("server-url").value(),
            Some(format!("{}/", local.origin()).as_str())
        );
        assert_eq!(window.find("connect").label(), Some("Connect"));
        assert!(window.try_find("connect-error").is_none());
    })
    .unwrap();
    assert_eq!(rows(&harness.db), before);
}

#[gpui_kit::test]
fn appearance_sets_and_stores_the_theme(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    open_settings(&harness, cx);
    for (id, choice, dark) in [
        ("theme-dark", ThemeChoice::Dark, Some(true)),
        ("theme-light", ThemeChoice::Light, Some(false)),
        ("theme-system", ThemeChoice::System, None),
    ] {
        click(&harness, id, cx);
        assert_eq!(
            settings_store::load(&harness.db)
                .expect("settings load")
                .theme(),
            choice
        );
        cx.update(|cx| assert_eq!(harness.shell.read(cx).theme_choice(), choice));
        if let Some(dark) = dark {
            assert_eq!(cx.update(|cx| cx.theme().is_dark()), dark);
        }
    }
}

#[gpui_kit::test]
fn appearance_sets_and_stores_the_terminal_theme_and_the_default_view(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    open_settings(&harness, cx);
    let stored = |harness: &Harness| settings_store::load(&harness.db).expect("settings load");
    assert_eq!(stored(&harness).terminal_theme(), TerminalTheme::Auto);
    for (id, choice) in [
        ("terminal-theme-dark", TerminalTheme::Dark),
        ("terminal-theme-light", TerminalTheme::Light),
        ("terminal-theme-auto", TerminalTheme::Auto),
    ] {
        click(&harness, id, cx);
        assert_eq!(stored(&harness).terminal_theme(), choice);
        assert_eq!(cx.update(|cx| TerminalTheme::get(cx)), choice);
        assert!(
            !cx.update(|cx| cx.theme().is_dark()),
            "the app's own theme stays as it was"
        );
    }
    assert_eq!(stored(&harness).transcript_view(), TranscriptView::Chat);
    click(&harness, "transcript-view-default-terminal", cx);
    assert_eq!(stored(&harness).transcript_view(), TranscriptView::Terminal);
    click(&harness, "transcript-view-default-chat", cx);
    assert_eq!(stored(&harness).transcript_view(), TranscriptView::Chat);
}

#[gpui_kit::test]
fn general_sets_and_stores_copying_from_terminals_for_this_server(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    open_settings(&harness, cx);
    click(&harness, "settings-nav-general", cx);
    let server = url(local.origin());
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-terminal-clipboard").label(),
            Some("Ask before copying")
        );
        window.click("settings-terminal-clipboard", cx);
        let mut menu = window.within("popup-menu");
        for (index, choice) in ["Ask before copying", "Allow copying", "Block copying"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(menu.find(index).label(), Some(choice));
        }
        menu.click(2usize, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| TerminalClipboard::get(server.as_str(), cx)),
        CopyPreference::Block
    );
    for _ in 0..200 {
        if settings_store::load_copy(&harness.db)
            .expect("copy preferences load")
            .get(server.as_str())
            == Some(&CopyPreference::Block)
        {
            break;
        }
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        settings_store::load_copy(&harness.db)
            .expect("copy preferences load")
            .get(server.as_str()),
        Some(&CopyPreference::Block)
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-terminal-clipboard").label(),
            Some("Block copying")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn appearance_sets_and_stores_the_language(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    open_settings(&harness, cx);
    let arabic = LANGUAGES
        .iter()
        .position(|language| *language == ARABIC)
        .expect("Arabic is listed");
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("settings-language").label(), Some("English"));
        window.click("settings-language", cx);
        let mut menu = window.within("popup-menu");
        for (index, language) in LANGUAGES.iter().enumerate() {
            assert_eq!(menu.find(index).label(), Some(language.name()));
            assert_eq!(menu.find(index).checked(), Some(*language == ENGLISH));
        }
        menu.click(arabic, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(Language::current(), ARABIC);
    assert_eq!(
        settings_store::load(&harness.db)
            .expect("settings load")
            .language(),
        Some(ARABIC)
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("settings-language").label(), Some("العربية"));
        let nav = window.find("settings-nav-appearance").bounds();
        let title = window.find("settings-page-title").bounds();
        assert!(
            nav.left() >= title.right(),
            "in Arabic the nav sits on the right"
        );
    })
    .unwrap();
    assert_eq!(page(&harness, cx), Page::Settings);
    cx.update(|cx| ENGLISH.apply(cx));
}
