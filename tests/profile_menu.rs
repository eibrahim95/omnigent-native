mod support;

use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, Role, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::{AppShell, Page};
use omnigent_native::connect::store as server_store;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::Settings;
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
    launch_connected_in(ENGLISH, saved, names, cx)
}

fn launch_connected_in(
    language: Language,
    saved: &[&str],
    names: &[(&str, &str)],
    cx: &mut TestAppContext,
) -> Harness {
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
        language.apply(cx);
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

/// One row of the open profile menu: its accessible name, whether it is
/// checked, whether it is disabled, and whether it only labels the rows
/// after it.
#[derive(Debug, PartialEq)]
struct MenuRow {
    label: String,
    checked: bool,
    disabled: bool,
    heading: bool,
}

fn item(label: &str) -> MenuRow {
    MenuRow {
        label: label.to_owned(),
        checked: false,
        disabled: false,
        heading: false,
    }
}

fn heading(label: &str) -> MenuRow {
    MenuRow {
        heading: true,
        ..item(label)
    }
}

fn current(label: &str) -> MenuRow {
    MenuRow {
        checked: true,
        disabled: true,
        ..item(label)
    }
}

/// Opens the profile menu and lists its rows top to bottom.
fn open_menu(harness: &Harness, cx: &mut TestAppContext) -> Vec<MenuRow> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("user-footer", cx);
    })
    .unwrap();
    cx.run_until_parked();
    menu_rows(harness, cx)
}

fn menu_rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<MenuRow> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let menu = window.within("profile-menu");
        let rows = menu.find_all_by_role(Role::MenuItem);
        let labels = menu.find_all_by_role(Role::Label);
        rows.into_iter()
            .map(|row| (row, false))
            .chain(labels.into_iter().map(|label| (label, true)))
            .map(|(row, heading)| {
                (
                    row.bounds().origin.y,
                    MenuRow {
                        label: row.label().unwrap_or_default().to_owned(),
                        checked: row.checked() == Some(true),
                        disabled: row.disabled() == Some(true),
                        heading,
                    },
                )
            })
            .collect::<Vec<_>>()
    })
    .map(|mut rows| {
        rows.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
        rows.into_iter().map(|(_, row)| row).collect()
    })
    .unwrap()
}

fn pick(harness: &Harness, label: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let row = window.within("profile-menu").find_by_label(label);
        let center = row.bounds().center();
        use gpui_kit::test::TestEventExt as _;
        window.pointer_down(center, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(center, gpui_kit::MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn settings_row() -> MenuRow {
    item("Settings")
}

#[gpui_kit::test]
fn the_menu_lists_settings_the_current_server_first_then_the_others_most_recent_first(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(
        &[
            "https://lab.northwind.dev:6767",
            "https://omnigent.northwind.dev",
            local.origin(),
        ],
        &[("https://omnigent.northwind.dev", "Northwind team server")],
        cx,
    );
    assert_eq!(
        open_menu(&harness, cx),
        [
            settings_row(),
            heading("Recents"),
            current(local.authority()),
            item("Northwind team server (omnigent.northwind.dev)"),
            item("lab.northwind.dev:6767"),
            item("Connect to new server…"),
        ]
    );
}

#[gpui_kit::test]
fn picking_another_saved_server_switches_to_it_and_the_menu_then_shows_it_as_current(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let remote = FixtureServer::start(NAMED_SINGLE_USER);
    let harness = launch_connected(&[remote.origin(), local.origin()], &[], cx);
    let remote_url = format!("{}/", remote.origin());
    let local_url = format!("{}/", local.origin());

    open_menu(&harness, cx);
    pick(&harness, remote.authority(), cx);

    assert_eq!(entered_url(&harness, cx), Some(remote_url));
    assert_eq!(
        open_menu(&harness, cx),
        [
            settings_row(),
            heading("Recents"),
            current(&format!("Northwind team server ({})", remote.authority())),
            item(local.authority()),
            item("Connect to new server…"),
        ]
    );

    pick(&harness, local.authority(), cx);
    assert_eq!(entered_url(&harness, cx), Some(local_url));
    assert_eq!(server_store::saved(&harness.db).expect("load").len(), 2);
}

/// Every stored column of every saved server: url, connected_at,
/// server_name, username and grant_in_keychain.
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
fn assert_failed_pick(harness: &Harness, target: &str, error: &str, cx: &mut TestAppContext) {
    let before = rows(&harness.db);
    open_menu(harness, cx);
    pick(harness, &url(target).authority(), cx);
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
fn a_failed_pick_of_an_unreachable_server_shows_the_connect_error_and_changes_nothing(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let unreachable = closed_origin();
    let harness = launch_connected(&[unreachable.as_str(), local.origin()], &[], cx);
    assert_failed_pick(
        &harness,
        &unreachable,
        "Connection refused. Check that the server is running.",
        cx,
    );
}

#[gpui_kit::test]
fn a_failed_pick_of_a_502_shows_the_connect_error_and_changes_nothing(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let gateway = FixtureServer::start(&[(
        "/.well-known/omnigent.json",
        "synthetic_502_bad_gateway.http",
    )]);
    let harness = launch_connected(&[gateway.origin(), local.origin()], &[], cx);
    assert_failed_pick(&harness, gateway.origin(), "502 Bad Gateway", cx);
}

#[gpui_kit::test]
fn the_current_server_row_does_nothing(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&["https://lab.northwind.dev:6767", local.origin()], &[], cx);
    let before = rows(&harness.db);
    open_menu(&harness, cx);
    pick(&harness, local.authority(), cx);
    assert_eq!(
        entered_url(&harness, cx),
        Some(format!("{}/", local.origin()))
    );
    assert_eq!(menu_rows(&harness, cx)[2], current(local.authority()));
    assert_eq!(rows(&harness.db), before);
}

#[gpui_kit::test]
fn the_settings_row_opens_settings_and_shows_its_shortcut(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    open_menu(&harness, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let drawn: Vec<String> = gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.visible())
            .map(|text| text.text().to_owned())
            .collect();
        for key in ["Ctrl", "Alt", ","] {
            assert!(
                drawn.iter().any(|text| text == key),
                "the {key} chip is drawn"
            );
        }
    })
    .unwrap();
    pick(&harness, "Settings", cx);
    assert_eq!(
        cx.update(|cx| harness.shell.read(cx).page()),
        Page::Settings
    );
}

#[gpui_kit::test]
fn connect_to_new_server_returns_to_connect_prefilled_with_the_current_server(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&["https://lab.northwind.dev:6767", local.origin()], &[], cx);
    let before = rows(&harness.db);
    open_menu(&harness, cx);
    pick(&harness, "Connect to new server…", cx);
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
fn the_menu_reads_the_saved_servers_again_each_time_it_opens(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    assert_eq!(open_menu(&harness, cx).len(), 4);
    cx.update_window(harness.window, |_, window, cx| window.press("escape", cx))
        .unwrap();
    cx.run_until_parked();

    server_store::save_entered(&harness.db, &url("https://lab.northwind.dev:6767")).expect("save");
    server_store::save_entered(&harness.db, &url(local.origin())).expect("save");
    assert_eq!(
        open_menu(&harness, cx),
        [
            settings_row(),
            heading("Recents"),
            current(local.authority()),
            item("lab.northwind.dev:6767"),
            item("Connect to new server…"),
        ]
    );
}

#[gpui_kit::test]
fn the_menu_lists_at_most_five_servers(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let mut saved: Vec<String> = (1..=6)
        .map(|n| format!("https://server{n}.northwind.dev"))
        .collect();
    saved.push(local.origin().to_owned());
    let saved: Vec<&str> = saved.iter().map(String::as_str).collect();
    let harness = launch_connected(&saved, &[], cx);
    let listed: Vec<String> = open_menu(&harness, cx)
        .into_iter()
        .map(|row| row.label)
        .collect();
    assert_eq!(
        listed,
        [
            "Settings".to_owned(),
            "Recents".to_owned(),
            local.authority().to_owned(),
            "server6.northwind.dev".to_owned(),
            "server5.northwind.dev".to_owned(),
            "server4.northwind.dev".to_owned(),
            "server3.northwind.dev".to_owned(),
            "Connect to new server…".to_owned(),
        ]
    );
}

#[gpui_kit::test]
fn the_trigger_names_the_viewer_and_the_server(cx: &mut TestAppContext) {
    let local = FixtureServer::start(NAMED_SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("user-footer").label(),
            Some(
                format!(
                    "Local user. Server: Northwind team server ({}). Open profile menu",
                    local.authority()
                )
                .as_str()
            )
        );
        assert_eq!(window.find("user-name").label(), Some("Local user"));
        assert_eq!(
            window.find("user-host").label(),
            Some("Northwind team server")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_sidebar_has_no_servers_item(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let sidebar = window.within("sidebar");
        assert!(sidebar.try_find_by_label("Servers").is_none());
        assert!(!sidebar.elements().is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_keeps_the_profile_menu_at_the_foot_of_its_sidebar(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let unreachable = closed_origin();
    let harness = launch_connected(&[unreachable.as_str(), local.origin()], &[], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-alt-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| harness.shell.read(cx).page()),
        Page::Settings
    );
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let sidebar = window.find("settings-sidebar").bounds();
        let trigger = window.find("user-footer").bounds();
        assert!(sidebar.contains(&trigger.center()));
        assert!(f32::from(sidebar.bottom() - trigger.bottom()) <= 8.);
    })
    .unwrap();
    let other = url(&unreachable).authority();
    assert_eq!(open_menu(&harness, cx)[3], item(&other));
    pick(&harness, &other, cx);
    assert_eq!(entered_url(&harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("server-url").value(),
            Some(url(&unreachable).as_str())
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn menus_take_the_menu_surface_and_tooltips_keep_the_popover_colour(cx: &mut TestAppContext) {
    use gpui_kit::component::ActiveTheme as _;
    use omnigent_native::settings::ThemeChoice;
    use omnigent_native::theme::AppColors;

    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update_window(harness.window, |_, window, cx| {
            harness
                .shell
                .update(cx, |shell, cx| shell.set_theme(choice, window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        let (menu, surface, tooltip) = cx.update(|cx| {
            let theme = cx.theme();
            (
                theme.popover,
                AppColors::of(cx).menu_surface,
                theme.tokens.popover.color,
            )
        });
        assert_eq!(menu, surface, "{choice:?}");
        if choice == ThemeChoice::Dark {
            assert_ne!(tooltip, surface, "the dark tooltip keeps --popover");
        }
    }
}

#[gpui_kit::test]
fn the_menu_opens_above_the_trigger_from_its_start_edge_in_both_directions(
    cx: &mut TestAppContext,
) {
    for (language, rtl) in [(ENGLISH, false), (ARABIC, true)] {
        let local = FixtureServer::start(SINGLE_USER);
        let harness = launch_connected_in(
            language,
            &["https://lab.northwind.dev:6767", local.origin()],
            &[],
            cx,
        );
        open_menu(&harness, cx);
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            let trigger = window.find("user-footer").bounds();
            let menu = window.find("profile-menu").bounds();
            assert!(menu.bottom() <= trigger.top(), "{language:?} opens upward");
            let (menu_start, trigger_start) = if rtl {
                (menu.right(), trigger.right())
            } else {
                (menu.left(), trigger.left())
            };
            assert!(
                f32::from(menu_start - trigger_start).abs() <= 1.,
                "{language:?}: menu {menu:?}, trigger {trigger:?}"
            );
            assert!(
                f32::from(trigger.top() - menu.bottom() - px(4.)).abs() <= 1.,
                "{language:?}: 4 px above the trigger"
            );
            assert!(
                f32::from(menu.size.width - trigger.size.width).abs() <= 1.,
                "{language:?}: as wide as the trigger {menu:?} {trigger:?}"
            );
        })
        .unwrap();
        drop(harness);
    }
}

fn page(harness: &Harness, cx: &mut TestAppContext) -> Page {
    cx.update(|cx| harness.shell.read(cx).page())
}

fn menu_open(harness: &Harness, cx: &mut TestAppContext) -> bool {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find("profile-menu").is_some()
    })
    .unwrap()
}

fn press(harness: &Harness, keys: &[&str], cx: &mut TestAppContext) {
    for key in keys {
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn the_gear_opens_settings_and_inside_it_the_house_goes_home(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("sidebar-settings").label(), Some("Settings"));
        window.click("sidebar-settings", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(page(&harness, cx), Page::Settings);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("popup-menu").is_none(),
            "the gear is a link"
        );
        let gear = window.within("settings-sidebar").find("sidebar-settings");
        assert_eq!(gear.label(), Some("Home"));
        window.click("sidebar-settings", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(page(&harness, cx), Page::Sessions);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-sidebar").is_none());
        assert_eq!(window.find("sidebar-settings").label(), Some("Settings"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn theme_and_language_are_not_in_the_sidebar(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let sidebar = window.within("sidebar");
        for label in ["Theme", "Language", "System", "Light", "Dark", "English"] {
            assert!(sidebar.try_find_by_label(label).is_none(), "{label}");
        }
        assert!(window.try_find("theme").is_none());
        assert!(window.try_find("language").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn about_omnigent_is_in_the_help_menu_from_the_sidebar_and_from_settings(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    for from_settings in [false, true] {
        if from_settings {
            press(&harness, &["ctrl-alt-,"], cx);
            assert_eq!(page(&harness, cx), Page::Settings);
        }
        support::choose_about(harness.window, cx);
        assert_eq!(page(&harness, cx), Page::About);
        cx.update_window(harness.window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("about-page").is_some());
            assert!(window.try_find("settings-sidebar").is_none());
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn the_keyboard_moves_through_the_menu_and_picks_a_server(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let remote = FixtureServer::start(NAMED_SINGLE_USER);
    let harness = launch_connected(&[remote.origin(), local.origin()], &[], cx);
    open_menu(&harness, cx);
    press(&harness, &["down", "down"], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("profile-menu").is_some());
    })
    .unwrap();
    press(&harness, &["enter"], cx);
    assert_eq!(
        entered_url(&harness, cx),
        Some(format!("{}/", remote.origin()))
    );
}

#[gpui_kit::test]
fn escape_and_a_click_outside_close_the_menu_and_change_nothing(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&["https://lab.northwind.dev:6767", local.origin()], &[], cx);
    let before = rows(&harness.db);

    open_menu(&harness, cx);
    assert!(menu_open(&harness, cx));
    press(&harness, &["escape"], cx);
    assert!(!menu_open(&harness, cx));

    open_menu(&harness, cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let center = window.find("landing-heading").bounds().center();
        use gpui_kit::test::TestEventExt as _;
        window.pointer_down(center, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(center, gpui_kit::MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!menu_open(&harness, cx));
    assert_eq!(page(&harness, cx), Page::Sessions);
    assert_eq!(
        entered_url(&harness, cx),
        Some(format!("{}/", local.origin()))
    );
    assert_eq!(rows(&harness.db), before);
}

fn highlighted_rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("profile-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .filter(|row| row.selected() == Some(true))
            .map(|row| row.label().unwrap_or_default().to_owned())
            .collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_menu_opened_from_the_keyboard_highlights_a_row_only_once_the_arrows_move(
    cx: &mut TestAppContext,
) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&["https://lab.northwind.dev:6767", local.origin()], &[], cx);
    // Back through the New session landing's controls to the footer.
    for _ in 0..30 {
        press(&harness, &["shift-tab"], cx);
        let on_footer = cx
            .update_window(harness.window, |_, window, cx| {
                window.render_frame(cx);
                window.find("user-footer").focused() == Some(true)
            })
            .unwrap();
        if on_footer {
            break;
        }
    }
    press(&harness, &["enter"], cx);
    assert!(menu_open(&harness, cx));
    assert_eq!(highlighted_rows(&harness, cx), Vec::<String>::new());
    press(&harness, &["down"], cx);
    assert_eq!(highlighted_rows(&harness, cx), vec!["Settings".to_owned()]);
    press(&harness, &["down"], cx);
    assert_eq!(
        highlighted_rows(&harness, cx),
        vec!["lab.northwind.dev:6767".to_owned()]
    );
}

/// Each row's top below the menu's top, and the menu's height, where the
/// official menu lays them out: 22.4 px text lines (`text-ui`) in `py-1`
/// rows, so rows of 30.4 px, a 46.4 px row for a named server, a 26 px
/// `Recents` label and 9 px separators, inside a 1 px border and `p-2`, on a
/// display of one device pixel per pixel, where GPUI rounds a 22.4 px line
/// to 22.
#[gpui_kit::test]
fn the_menu_rows_land_where_the_official_menu_lays_them_out(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(
        &[
            "https://lab.northwind.dev:6767",
            "https://omnigent.northwind.dev",
            local.origin(),
        ],
        &[("https://omnigent.northwind.dev", "Northwind team server")],
        cx,
    );
    cx.update_window(harness.window, |_, window, _| window.set_scale_factor(1.))
        .unwrap();
    open_menu(&harness, cx);
    let expected = [
        ("profile-menu-settings".to_owned(), 9.),
        ("profile-menu-recents".to_owned(), 48.4),
        (format!("profile-menu-server:{}/", local.origin()), 74.4),
        (
            "profile-menu-server:https://omnigent.northwind.dev/".to_owned(),
            104.8,
        ),
        (
            "profile-menu-server:https://lab.northwind.dev:6767/".to_owned(),
            151.2,
        ),
        ("profile-menu-connect".to_owned(), 190.6),
    ];
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let menu = window.find("profile-menu").bounds();
        for (id, top) in expected {
            let row = window
                .find(gpui_kit::SharedString::from(id.clone()))
                .bounds();
            let offset = f32::from(row.top() - menu.top());
            assert!((offset - top).abs() <= 1., "{id}: {offset} not {top}");
        }
        let height = f32::from(menu.size.height);
        assert!((height - 230.).abs() <= 1., "menu height {height} not 230");
    })
    .unwrap();
}

// The application menu bar (owner decision D4)

#[gpui_kit::test]
fn file_settings_in_the_menu_bar_opens_settings(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    support::click_menu(harness.window, "File", cx);
    let rows = support::open_menu_items(harness.window, cx);
    assert!(rows.contains(&("Settings…".to_owned(), true)), "{rows:?}");
    assert!(rows.contains(&("New Session".to_owned(), true)), "{rows:?}");
    press(&harness, &["escape"], cx);

    support::choose_menu_item(harness.window, "File", "Settings…", cx);
    assert_eq!(page(&harness, cx), Page::Settings);
}

#[gpui_kit::test]
fn the_session_menu_stays_disabled_with_no_session_open(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    support::click_menu(harness.window, "Session", cx);
    assert_eq!(
        support::open_menu_items(harness.window, cx),
        [
            ("Pin Session".to_owned(), false),
            ("Archive Session".to_owned(), false)
        ]
    );
}

#[gpui_kit::test]
fn server_change_server_in_the_menu_bar_goes_back_to_connect(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    support::choose_menu_item(harness.window, "Server", "Change Server…", cx);
    assert_eq!(entered_url(&harness, cx), None);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let expected = format!("{}/", local.origin());
        assert_eq!(window.find("server-url").value(), Some(expected.as_str()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn f10_moves_focus_to_the_first_menu_and_enter_opens_it(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    press(&harness, &["f10", "enter"], cx);
    let rows = support::open_menu_items(harness.window, cx);
    assert_eq!(rows.first(), Some(&("New Session".to_owned(), true)));
    press(&harness, &["right"], cx);
    let rows = support::open_menu_items(harness.window, cx);
    assert_eq!(rows.first(), Some(&("Undo".to_owned(), true)));
}

#[gpui_kit::test]
fn about_omnigent_in_the_shell_leaves_by_escape_or_by_its_focusable_back(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    support::choose_about(harness.window, cx);
    assert_eq!(page(&harness, cx), Page::About);
    press(&harness, &["escape"], cx);
    assert_eq!(page(&harness, cx), Page::Sessions);

    support::choose_about(harness.window, cx);
    assert_eq!(page(&harness, cx), Page::About);
    press(&harness, &["tab"], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("about-back").focused(), Some(true));
    })
    .unwrap();
    press(&harness, &["enter"], cx);
    assert_eq!(page(&harness, cx), Page::Sessions);
}

fn highlighted_menu_rows(harness: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("menu-bar-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .filter(|row| row.selected() == Some(true))
            .map(|row| row.label().unwrap_or_default().to_owned())
            .collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_arrows_skip_disabled_rows_and_enter_runs_the_highlighted_one(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    press(&harness, &["f10", "enter"], cx);
    assert_eq!(highlighted_menu_rows(&harness, cx), Vec::<String>::new());
    press(&harness, &["down"], cx);
    assert_eq!(highlighted_menu_rows(&harness, cx), ["New Session"]);
    press(&harness, &["down", "down"], cx);
    assert_eq!(
        highlighted_menu_rows(&harness, cx),
        ["New Window on Different Server…"]
    );
    press(&harness, &["down"], cx);
    assert_eq!(highlighted_menu_rows(&harness, cx), ["Settings…"]);
    press(&harness, &["up", "up", "up", "up"], cx);
    assert_eq!(highlighted_menu_rows(&harness, cx), ["Quit Omnigent"]);
    press(&harness, &["down", "down", "down", "down", "enter"], cx);
    assert_eq!(page(&harness, cx), Page::Settings);
}

#[gpui_kit::test]
fn escape_closes_the_menu_back_to_its_label_and_again_leaves_the_bar(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected(&[local.origin()], &[], cx);
    press(&harness, &["f10", "right", "enter"], cx);
    assert_eq!(
        support::open_menu_items(harness.window, cx).first(),
        Some(&("Undo".to_owned(), true))
    );
    press(&harness, &["escape"], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("menu-bar-menu").is_none());
        let edit = window.within("menu-bar").find_by_label("Edit");
        assert_eq!(edit.focused(), Some(true));
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let edit = window.within("menu-bar").find_by_label("Edit");
        assert_ne!(edit.focused(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn in_arabic_the_menu_bar_starts_at_the_right(cx: &mut TestAppContext) {
    let local = FixtureServer::start(SINGLE_USER);
    let harness = launch_connected_in(ARABIC, &[local.origin()], &[], cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let file = window.within("menu-bar").find_by_label("ملف").bounds();
        let help = window.within("menu-bar").find_by_label("مساعدة").bounds();
        assert!(file.origin.x > help.origin.x, "{file:?} {help:?}");
        assert!(file.right() > px(1400.), "{file:?}");
    })
    .unwrap();
}
