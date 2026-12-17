pub mod app;
pub mod assets;
pub mod browser_sign_in;
pub mod changes;
pub mod compatibility;
pub mod composer;
pub mod connect;
pub mod db;
pub mod fonts;
pub mod inbox;
pub mod l10n;
pub mod menu;
pub mod menu_bar;
pub mod new_session;
pub mod notifications;
pub mod open_windows;
pub mod profile_menu;
pub mod right_panel;
pub mod server;
pub mod server_unreachable;
pub mod sessions;
pub mod settings;
pub mod sign_in;
pub mod spinner;
pub mod sub_agents;
pub mod switcher;
pub mod terminal;
pub mod theme;
pub mod transcript;
pub mod unread_badge;

use std::process::ExitCode;

use gpui_kit::App;

rust_i18n::i18n!("locales", fallback = "en");

// `i18n!` reads the files in `locales/` without telling rustc, so a build
// cache such as sccache would reuse a crate built from older strings.
// Including each file makes it a tracked input of this crate. Add a line here
// for every new language file.
const _: &str = include_str!("../locales/en.yml");
const _: &str = include_str!("../locales/ar.yml");

pub const APP_ID: &str = "io.github.eibrahim95.omnigent_native";
pub const PKG: &str = env!("CARGO_PKG_NAME");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub enum Command {
    Launch,
    Version,
    Migrate,
}

impl Command {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        match args {
            [] => Ok(Self::Launch),
            [flag] if flag == "--version" || flag == "-V" => Ok(Self::Version),
            [command] if command == "migrate" => Ok(Self::Migrate),
            _ => Err(format!(
                "usage: {PKG} [--version | migrate]\nunknown arguments: {}",
                args.join(" ")
            )),
        }
    }
}

pub fn run(args: &[String]) -> ExitCode {
    let command = match Command::parse(args) {
        Ok(command) => command,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    match command {
        Command::Version => {
            println!("{PKG} {VERSION}");
            ExitCode::SUCCESS
        }
        Command::Migrate => match db::Db::open_default()
            .and_then(|db| Ok((db.schema_version()?, db.applied_at_open())))
        {
            Ok((version, applied)) => {
                println!("schema version {version} (applied {applied} migrations)");
                ExitCode::SUCCESS
            }
            Err(error) => report_startup_error(&error),
        },
        Command::Launch => launch(),
    }
}

fn report_startup_error(error: &anyhow::Error) -> ExitCode {
    let folder = db::data_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|_| "<unknown>".into());
    eprintln!("{PKG}: cannot open the database in {folder}: {error:#}");
    ExitCode::FAILURE
}

fn launch() -> ExitCode {
    let db = match db::Db::open_default() {
        Ok(db) => db,
        Err(error) => return report_startup_error(&error),
    };
    let stored = match settings::store::load(&db) {
        Ok(stored) => stored,
        Err(error) => return report_startup_error(&error),
    };
    let copy = match settings::store::load_copy(&db) {
        Ok(copy) => copy,
        Err(error) => return report_startup_error(&error),
    };
    let saved = match connect::store::current(&db) {
        Ok(saved) => saved,
        Err(error) => return report_startup_error(&error),
    };
    let known = match connect::store::saved(&db) {
        Ok(known) => known,
        Err(error) => return report_startup_error(&error),
    };
    let windows = match open_windows::store::load(&db) {
        Ok(windows) => windows,
        Err(error) => return report_startup_error(&error),
    };
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            extend_component_translations();
            gpui_kit::init(cx);
            fonts::load(cx);
            let system = l10n::system_locale();
            let stored_language = stored.language().map(l10n::Language::code);
            l10n::Language::initial(stored_language, system.as_deref()).apply(cx);
            cx.set_app_identity(APP_ID, &rust_i18n::t!("app.title"));
            cx.set_global(settings::TerminalClipboard::new(db.clone(), copy));
            open_windows::init(db.clone(), cx);
            unread_badge::init(unread_badge::platform(APP_ID), cx);
            let keychain = sign_in::OsKeychain::shared();
            let browser = browser_sign_in::SystemBrowser::shared();
            if windows.is_empty() {
                app::open_main_window(db, stored, saved, keychain, browser, cx);
            } else {
                app::restore_windows(db, stored, saved, &known, windows, keychain, browser, cx);
            }
            cx.activate(true);
        });
    ExitCode::SUCCESS
}

pub fn extend_component_translations() {
    use gpui_kit::component as gpui_component;
    rust_i18n::extend!(gpui_component);
}

pub fn shared(text: impl Into<String>) -> gpui_kit::SharedString {
    gpui_kit::SharedString::from(text.into())
}
