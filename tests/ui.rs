mod support;

use std::sync::{Mutex, MutexGuard, Once};

use gpui_kit::base::LayoutDirection;
use gpui_kit::component::{ActiveTheme as _, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds,
    WindowOptions, px, size,
};
use omnigent_native::app::{self, AppShell};
use omnigent_native::connect::EnteredServer;
use omnigent_native::db::Db;
use omnigent_native::l10n::{ARABIC, ENGLISH, LANGUAGES, Language};
use omnigent_native::server::ServerUrl;
use omnigent_native::settings::{Settings, ThemeChoice, store as settings_store};
use omnigent_native::sign_in::MemoryKeychain;
use support::FixtureServer;
use tempfile::TempDir;

static LOCALE: Mutex<()> = Mutex::new(());
static TRANSLATIONS: Once = Once::new();

struct Harness {
    _dir: TempDir,
    _locale: MutexGuard<'static, ()>,
    db: Db,
    _server: FixtureServer,
    window: AnyWindowHandle,
    shell: Entity<AppShell>,
}

fn open(cx: &mut TestAppContext) -> Harness {
    let locale = LOCALE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    TRANSLATIONS.call_once(omnigent_native::extend_component_translations);
    let dir = TempDir::new().expect("temp dir");
    let db = Db::open_in(dir.path()).expect("database opens");
    cx.update(|cx| {
        gpui_kit::init(cx);
        ENGLISH.apply(cx);
    });
    let server = FixtureServer::start(&[]);
    let local = ServerUrl::parse(server.origin()).expect("server URL");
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
                let mut shell = AppShell::new(
                    shell_db,
                    Settings::default(),
                    None,
                    MemoryKeychain::shared(),
                    support::FakeBrowser::shared(),
                    window,
                    cx,
                );
                shell.enter(EnteredServer::new(local, "local"), window, cx);
                shell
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
        _server: server,
        window,
        shell,
    }
}

fn click(harness: &Harness, id: &'static str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_gear_leads_to_the_language_and_arabic_mirrors_the_shell(cx: &mut TestAppContext) {
    let harness = open(cx);
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let content = window.find("sessions-page").bounds();
        assert!(window.find("sidebar").bounds().right() <= content.left());
    })
    .unwrap();
    click(&harness, "sidebar-settings", cx);
    let arabic = LANGUAGES
        .iter()
        .position(|language| *language == ARABIC)
        .unwrap();
    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-language", cx);
        window.within("popup-menu").click(arabic, cx);
    })
    .unwrap();
    cx.run_until_parked();
    click(&harness, "sidebar-settings", cx);

    cx.update_window(harness.window, |_, window, cx| {
        window.render_frame(cx);
        let content = window.find("sessions-page").bounds();
        assert!(
            window.find("sidebar").bounds().left() >= content.right(),
            "in Arabic the sidebar sits on the right"
        );
    })
    .unwrap();
    cx.update(|cx| {
        assert!(
            LayoutDirection::global(cx).is_rtl(),
            "GPUI Kit mirrors its components"
        )
    });
    assert_eq!(Language::current(), ARABIC);
    let stored = settings_store::load(&harness.db).expect("settings load");
    assert_eq!(stored.language(), Some(ARABIC));
    cx.update(|cx| {
        assert_eq!(harness.shell.read(cx).page(), app::Page::Sessions);
    });
    cx.update(|cx| ENGLISH.apply(cx));
}

#[gpui_kit::test]
fn the_gear_leads_to_the_theme_system_light_or_dark(cx: &mut TestAppContext) {
    let harness = open(cx);
    cx.update(|cx| assert_eq!(harness.shell.read(cx).theme_choice(), ThemeChoice::System));
    click(&harness, "sidebar-settings", cx);
    for (id, choice) in [
        ("theme-dark", ThemeChoice::Dark),
        ("theme-light", ThemeChoice::Light),
        ("theme-system", ThemeChoice::System),
    ] {
        click(&harness, id, cx);
        let stored = settings_store::load(&harness.db).expect("settings load");
        assert_eq!(stored.theme(), choice);
        cx.update(|cx| assert_eq!(harness.shell.read(cx).theme_choice(), choice));
        let is_dark = cx.update(|cx| cx.theme().is_dark());
        match choice {
            ThemeChoice::Dark => assert!(is_dark),
            ThemeChoice::Light => assert!(!is_dark),
            ThemeChoice::System => {
                let system_dark = cx
                    .update_window(harness.window, |_, window, _| {
                        ThemeMode::from(window.appearance()).is_dark()
                    })
                    .unwrap();
                assert_eq!(is_dark, system_dark);
            }
        }
    }
}
