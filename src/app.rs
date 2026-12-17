use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    menu::DropdownMenu as _,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    Anchor, AnyWindowHandle, App, AppContext as _, BoxShadow, Context, Entity, FocusHandle,
    FontWeight, Global, Hsla, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    Pixels, Render, Role, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, StyledImage as _, Subscription, Task, TestSupportExt as _, WeakEntity, Window,
    WindowBounds, WindowOptions, div, img, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder as _, px, size, svg,
};
use rust_i18n::t;

use crate::{
    assets,
    browser_sign_in::SharedBrowser,
    composer::{Composer, ComposerEvent, Draft},
    connect::{self, ConnectEvent, ConnectPage, ConnectProblem, EnteredServer, SavedServer},
    db::Db,
    inbox::{InboxEvent, InboxPage},
    l10n::{self, LANGUAGES, Language},
    menu_bar::{self, MenuBar, MenuState},
    new_session::{Creating, Launch, NewSessionEvent, NewSessionPage, TEMP_PREFIX},
    notifications::Notifier,
    open_windows::{self, SavedWindow},
    profile_menu::{ConnectToNewServer, ProfileMenu, SwitchServer},
    server::{
        ApiError, RequestError, ServerUrl, Unreachable,
        wire::{Project, SessionStatus},
        wire::{SessionRow, StartupInput},
    },
    server_unreachable,
    sessions::BASELINE_SHIFT,
    sessions::{
        LIVE_POLL, LoadError, PALETTE_WIDTH, SearchPalette, SearchPaletteEvent, SessionSidebar,
        SessionSidebarEvent, SessionSource, toast,
    },
    settings::{
        self, SettingKey, Settings, SettingsEvent, SettingsPage, TerminalClipboard, TerminalTheme,
        ThemeChoice, TranscriptView,
    },
    shared,
    sign_in::{
        self, Credentials, RENEW_RETRY, RenewError, SharedKeychain, SignInEnded, SignInEvent,
        SignInNotice, SignInPage, SignInRequest, SignedIn,
    },
    switcher::{self, NextSession, PreviousSession, SessionSwitcher, SwitcherEvent, model::Visits},
    theme::AppColors,
    theme::{self, Palette},
    transcript::{self, CodeWrap, PendingEvent, PendingPage, TranscriptEvent, TranscriptPage},
    unread_badge,
};

#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = omnigent_native, no_json)]
pub struct SetTheme(pub ThemeChoice);

#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = omnigent_native, no_json)]
pub struct SetLanguage(pub Language);

#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = omnigent_native, no_json)]
pub struct ShowPage(pub Page);

gpui_kit::actions!(
    omnigent_native,
    [
        /// Opens the search palette (the official Ctrl+K, Cmd+K on macOS).
        OpenSearch,
        /// Opens Settings (the official Ctrl+Alt+, shown in the profile menu).
        OpenSettings,
        /// Leaves Settings for the landing (the footer's house).
        GoHome,
        /// Leaves About Omnigent (Escape or Back).
        LeaveAbout,
        /// Marks the open session unread, or read if it is marked unread
        /// (the official `session.toggleUnread`, Ctrl+Alt+U).
        ToggleUnread
    ]
);

/// The Settings shortcut, as the official profile menu shows it
/// (`components/KeyboardShortcut.tsx:70-75`).
#[cfg(target_os = "macos")]
pub const SETTINGS_KEY: &str = "cmd-alt-,";
#[cfg(not(target_os = "macos"))]
pub const SETTINGS_KEY: &str = "ctrl-alt-,";

/// The search palette's shortcut (`useGlobalHotkeys`, `mod+k`).
#[cfg(target_os = "macos")]
pub const SEARCH_KEY: &str = "cmd-k";
#[cfg(not(target_os = "macos"))]
pub const SEARCH_KEY: &str = "ctrl-k";

/// The unread toggle's shortcut (`mod+alt+KeyU`,
/// `lib/shortcuts/registry.ts:288-292`).
#[cfg(target_os = "macos")]
pub const TOGGLE_UNREAD_KEY: &str = "cmd-alt-u";
#[cfg(not(target_os = "macos"))]
pub const TOGGLE_UNREAD_KEY: &str = "ctrl-alt-u";

/// The Chat/Terminal switch's shortcut (`mod+alt+Backslash`,
/// `lib/shortcuts/registry.ts:597-601`).
#[cfg(target_os = "macos")]
pub const TOGGLE_VIEW_KEY: &str = "cmd-alt-\\";
#[cfg(not(target_os = "macos"))]
pub const TOGGLE_VIEW_KEY: &str = "ctrl-alt-\\";

/// The app's own shortcuts.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        gpui_kit::KeyBinding::new(SEARCH_KEY, OpenSearch, None),
        gpui_kit::KeyBinding::new(SETTINGS_KEY, OpenSettings, None),
        gpui_kit::KeyBinding::new(TOGGLE_UNREAD_KEY, ToggleUnread, None),
        gpui_kit::KeyBinding::new(TOGGLE_VIEW_KEY, transcript::ToggleView, None),
        gpui_kit::KeyBinding::new("escape", LeaveAbout, Some(ABOUT_CONTEXT)),
        gpui_kit::KeyBinding::new(
            "escape",
            crate::composer::Interrupt,
            Some(crate::composer::KEY_CONTEXT),
        ),
        gpui_kit::KeyBinding::new(
            "enter",
            transcript::QuestionEnter,
            Some(transcript::QUESTION_CONTEXT),
        ),
        gpui_kit::KeyBinding::new(
            "escape",
            transcript::QuestionEscape,
            Some(transcript::QUESTION_CONTEXT),
        ),
    ]);
    cx.bind_keys(
        ["1", "2", "3", "4", "5", "6", "7", "8", "9"]
            .into_iter()
            .zip(1..)
            .map(|(key, digit)| {
                gpui_kit::KeyBinding::new(
                    key,
                    transcript::QuestionDigit(digit),
                    Some(transcript::QUESTION_CONTEXT),
                )
            }),
    );
    menu_bar::bind_keys(cx);
    switcher::bind_keys(cx);
}

/// The key context of About Omnigent, where Escape leaves it.
const ABOUT_CONTEXT: &str = "AboutPage";
/// The menu bar's height and its padding at each end (`.proto-menubar`:
/// `height: 26px; padding: 0 4px`).
pub const MENU_BAR_HEIGHT: f32 = menu_bar::STRIP_HEIGHT + 1.;
const MENU_BAR_INSET: f32 = 4.;
/// The official About window's size (`about_window.js`, `ABOUT_WIDTH`,
/// `ABOUT_HEIGHT`) and its brand column (`grid-template-columns: 220px`).
const ABOUT_WIDTH: f32 = 760.;
const ABOUT_HEIGHT: f32 = 480.;
const ABOUT_ASIDE_WIDTH: f32 = 220.;
const ABOUT_ICON_SIZE: f32 = 132.;

pub const MIN_WINDOW_SIZE: (f32, f32) = (720., 480.);
const START_WINDOW_SIZE: (f32, f32) = (1024., 720.);
const CONTENT_MAX_WIDTH: f32 = 760.;
/// The official sidebar's default width (DESIGN.md, responsive behaviour).
pub const SIDEBAR_WIDTH: f32 = 320.;
/// The sidebar's brand row (`md:h-12`).
const HEADER_HEIGHT: f32 = 48.;
/// The wordmark's height (`h-[15px]`), drawn 1 px low (`translate-y-px`).
const WORDMARK_HEIGHT: f32 = 15.;
/// The landing's heading (`md:text-[2.15em]` of the 14 px UI text).
const HEADING_SIZE: f32 = 30.1;
/// The room the official landing gives the composer below the heading,
/// which holds Otto and the heading where the official landing has them,
/// and the space from the heading to the workspace strip.
const COMPOSER_ROOM: f32 = 356.;
const COMPOSER_TOP: f32 = 28.;

/// What the main pane shows: the landing while no session is open, About,
/// or Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Sessions,
    Inbox,
    About,
    Settings,
}

/// What fills the window: the Connect to server form until a server is
/// entered, the sign-in form of an accounts server, then the app shell for
/// that server.
pub enum Screen {
    Connect(Entity<ConnectPage>),
    SignIn(Entity<SignInPage>),
    Entered(EnteredServer),
}

/// Settings over the entered server's pages, and the page Back returns to.
struct SettingsOverlay {
    page: Entity<SettingsPage>,
    previous: Page,
    _subscription: Subscription,
}

pub struct AppShell {
    db: Db,
    keychain: SharedKeychain,
    browser: SharedBrowser,
    screen: Screen,
    /// The session list of the entered server.
    sessions: Option<Entity<SessionSidebar>>,
    _sessions_subscription: Option<Subscription>,
    /// Keeps the transcript's menu in step with the list's mute facts.
    _sessions_observation: Option<Subscription>,
    /// How the entered server is read, shared by the list and the transcript.
    source: Option<SessionSource>,
    /// The open session's transcript, in the main pane in place of the landing.
    transcript: Option<Entity<TranscriptPage>>,
    /// The Inbox of the entered server, once shown.
    inbox: Option<Entity<InboxPage>>,
    _inbox_subscription: Option<Subscription>,
    _transcript_subscriptions: Vec<Subscription>,
    /// Each visited session's composer, so its draft and a send in flight
    /// outlive opening another session (`draftKey`, `ChatPage.tsx:4612`).
    composers: HashMap<String, (Entity<Composer>, Subscription)>,
    /// New session, the landing while no session is open.
    new_session: Option<Entity<NewSessionPage>>,
    /// The session New session is starting, until the server names it or
    /// refuses it.
    starting: Option<Starting>,
    /// The starts on managed sandboxes whose first message the server
    /// holds, by session: their drafts, files and choices, which "Copy
    /// message to new session" gives back if it is not delivered.
    sandbox_launches: HashMap<String, Launch>,
    _new_session_subscription: Option<Subscription>,
    /// Follows the search palette while it is open.
    _palette_subscription: Option<Subscription>,
    /// The open search palette, held here so that what it reports as it
    /// closes still reaches the shell.
    search_palette: Option<Entity<SearchPalette>>,
    /// The sessions opened on the entered server, most recent first.
    visits: Visits,
    _visits_load: Option<Task<()>>,
    /// The Ctrl+Tab switcher while a gesture is under way, and what had
    /// the keyboard before it.
    switcher: Option<(Entity<SessionSwitcher>, Option<FocusHandle>, Subscription)>,
    page: Page,
    /// Settings while it is open.
    settings: Option<SettingsOverlay>,
    /// The account footer of the entered server.
    profile_menu: Option<Entity<ProfileMenu>>,
    /// The application menu bar above the window's content on Linux and
    /// Windows; macOS shows the menus itself.
    menu_bar: Entity<MenuBar>,
    /// About Omnigent while it is shown, where Escape leaves it.
    about_focus: FocusHandle,
    theme_choice: ThemeChoice,
    focus_handle: FocusHandle,
    /// The sign-in of the entered accounts server; `None` on a single-user server.
    credentials: Option<Credentials>,
    /// Set when the keychain did not take the refresh grant, so the sign-in
    /// ends when the app quits.
    sign_in_not_kept: bool,
    /// The entered server was signed in to through the browser, so a lapsed
    /// sign-in goes back to Connect rather than to a password form.
    signed_in_through_browser: bool,
    _renewal: Option<Task<()>>,
    /// Follows whether the keychain holds the grant as renewals rotate it.
    _kept_watch: Option<Task<()>>,
    _screen_subscription: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
    /// Whether the sidebar shows; a session window starts without it
    /// (`initialSidebarOpen`, `AppShell.tsx:4226-4229`).
    sidebar_open: bool,
    /// Whether the closed sidebar floats over the page as a card, shown by
    /// resting the pointer on Open sidebar (`sidebarPeek`, `AppShell.tsx:692`).
    sidebar_peek: bool,
    _peek_dwell: Option<Task<()>>,
    _peek_grace: Option<Task<()>>,
    /// The session this window was opened for with Open in new window.
    session_window: Option<String>,
    /// The window connects for itself alone, as New Window on Different
    /// Server… opens one, so nothing it enters becomes the saved server
    /// (`ephemeral`, `main.js:3060-3080`).
    window_only: bool,
    /// The window says its server is unreachable.
    shows_unreachable: bool,
    /// What this window was at the last quit, until it is on that server
    /// again.
    restore: Option<SavedWindow>,
    /// The session restored here, until it opens or is found gone.
    restored_session: Option<String>,
}

/// The windows opened with Open in new window, by server and session, so
/// that opening one again brings its window forward instead of stacking a
/// duplicate (`findSessionWindow`, `electron/src/sessionWindows.js:72-88`).
/// Set once the app's key bindings are in, so a second window binds none.
struct KeysBound;

impl Global for KeysBound {}

#[derive(Default)]
struct SessionWindows(Vec<(ServerUrl, String, AnyWindowHandle, WeakEntity<AppShell>)>);

impl Global for SessionWindows {}

/// Whether two claims name one session: the same id on the same server,
/// whatever the titles (`findSessionWindow`, `sessionWindows.js:80-88`).
fn same_session(a: (&ServerUrl, &str), b: (&ServerUrl, &str)) -> bool {
    a == b
}

/// A session window's size (`SESSION_WINDOW_SIZE`, `sessionWindows.js:10`).
const SESSION_WINDOW_SIZE: (f32, f32) = (960., 820.);

/// The Open sidebar button, centred on the 48 px page header.
const SIDEBAR_OPEN_TOP: f32 = 10.;
/// How long the pointer rests on Open sidebar before the sidebar peeks
/// (`SidebarOpenButton.tsx:33-44`).
pub const PEEK_DWELL: Duration = Duration::from_millis(400);
/// How long a peeking sidebar waits after the pointer leaves it before it
/// closes (`Sidebar.tsx:1366-1378`, `AppShell.tsx:2262-2316`).
pub const PEEK_GRACE: Duration = Duration::from_millis(200);
/// The peeking card's gap to the window's edges (`md:inset-2`) and its
/// corners (`rounded-xl`, `Sidebar.tsx:1428-1432`).
const PEEK_INSET: f32 = 8.;
const PEEK_RADIUS: f32 = 12.;

/// A session being started from New session (`handleCreate`,
/// `NewChatDialog.tsx:6287-7062`).
struct Starting {
    launch: Launch,
    /// The temp view, in the main pane while its row is selected.
    page: Entity<PendingPage>,
    /// The create request, while its answer is awaited.
    _create: Option<Task<()>>,
    _subscription: Subscription,
}

impl AppShell {
    pub fn new(
        db: Db,
        stored: Settings,
        saved: Option<SavedServer>,
        keychain: SharedKeychain,
        browser: SharedBrowser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if !cx.has_global::<KeysBound>() {
            cx.set_global(KeysBound);
            bind_keys(cx);
        }
        let theme_choice = stored.theme();
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        theme::apply(theme_choice, Palette::Connect, Some(window), cx);
        let follow_system = cx.observe_window_appearance(window, |this, window, cx| {
            if this.theme_choice == ThemeChoice::System {
                theme::apply(ThemeChoice::System, this.palette(), Some(window), cx);
                cx.notify();
            }
        });
        cx.set_global(CodeWrap(stored.code_wrap()));
        let keep_code_wrap = cx.observe_global_in::<CodeWrap>(window, |this, window, cx| {
            let value = if CodeWrap::get(cx) { "on" } else { "off" };
            this.store_setting(SettingKey::CodeWrap, value, window, cx);
        });
        TerminalClipboard::ensure(&db, cx);
        cx.set_global(stored.terminal_theme());
        let keep_terminal_theme =
            cx.observe_global_in::<TerminalTheme>(window, |this, window, cx| {
                let value = TerminalTheme::get(cx).code();
                this.store_setting(SettingKey::TerminalTheme, value, window, cx);
            });
        cx.set_global(stored.transcript_view());
        let keep_transcript_view =
            cx.observe_global_in::<TranscriptView>(window, |this, window, cx| {
                let value = TranscriptView::get(cx).code();
                this.store_setting(SettingKey::TranscriptView, value, window, cx);
            });
        let placeholder = cx.new(|cx| {
            ConnectPage::new(
                db.clone(),
                keychain.clone(),
                browser.clone(),
                None,
                window,
                cx,
            )
        });
        cx.set_menus(menu_bar::menus(MenuState::default()));
        let menus = menu_bar::menus(MenuState::default());
        let fallback = focus_handle.clone();
        let menu_bar = cx.new(|cx| MenuBar::new(menus, fallback, cx));
        let about_focus = cx.focus_handle();
        let mut shell = Self {
            db,
            keychain,
            browser,
            screen: Screen::Connect(placeholder),
            sessions: None,
            _sessions_subscription: None,
            _sessions_observation: None,
            source: None,
            transcript: None,
            inbox: None,
            _inbox_subscription: None,
            _transcript_subscriptions: Vec::new(),
            composers: HashMap::new(),
            new_session: None,
            starting: None,
            sandbox_launches: HashMap::new(),
            _new_session_subscription: None,
            _palette_subscription: None,
            search_palette: None,
            visits: Visits::default(),
            _visits_load: None,
            switcher: None,
            page: Page::Sessions,
            settings: None,
            profile_menu: None,
            menu_bar,
            about_focus,
            theme_choice,
            focus_handle,
            credentials: None,
            sign_in_not_kept: false,
            signed_in_through_browser: false,
            _renewal: None,
            _kept_watch: None,
            _screen_subscription: None,
            _subscriptions: vec![
                follow_system,
                keep_code_wrap,
                keep_terminal_theme,
                keep_transcript_view,
                cx.observe_window_bounds(window, |_, _, cx| open_windows::changed(cx)),
            ],
            sidebar_open: true,
            sidebar_peek: false,
            _peek_dwell: None,
            _peek_grace: None,
            session_window: None,
            window_only: false,
            shows_unreachable: false,
            restore: None,
            restored_session: None,
        };
        shell.show_connect(saved.as_ref(), None, window, cx);
        Notifier::register(window.window_handle(), cx.entity().downgrade(), cx);
        open_windows::track(window.window_handle(), cx.entity().downgrade(), cx);
        unread_badge::track(window.window_handle(), cx.entity().downgrade(), cx);
        shell
    }

    /// This window as the next launch restores it. A window still waiting
    /// to be on its server again keeps that server and session.
    pub fn saved_window(&self, window: &Window, cx: &App) -> SavedWindow {
        let kind = if self.window_only {
            open_windows::Kind::Own
        } else if self.session_window.is_some() {
            open_windows::Kind::Session
        } else {
            open_windows::Kind::Main
        };
        let placement = Some(open_windows::placement_of(window.window_bounds()));
        if let Some(restore) = &self.restore {
            return SavedWindow {
                placement,
                ..restore.clone()
            };
        }
        let server = self.entered_server().map(|server| server.url().clone());
        let session = server.as_ref().and_then(|_| {
            self.session_window.clone().or_else(|| {
                self.transcript
                    .as_ref()
                    .map(|page| page.read(cx).session_id().to_owned())
                    .filter(|id| !id.starts_with(TEMP_PREFIX))
            })
        });
        SavedWindow {
            kind,
            server,
            session,
            placement,
        }
    }

    /// Back on the server it was on at the last quit: the window shows its
    /// session again, as a session window if it was one, and every other
    /// window waiting for this server enters it too.
    fn finish_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.entered_server().map(|server| server.url().clone()) else {
            return;
        };
        if let Some(restore) = self.restore.take()
            && restore.server.as_ref() == Some(&url)
            && let Some(id) = restore.session
        {
            if restore.kind == open_windows::Kind::Session {
                self.session_window = Some(id.clone());
                self.sidebar_open = false;
                let entry = (
                    url.clone(),
                    id.clone(),
                    window.window_handle(),
                    cx.entity().downgrade(),
                );
                cx.default_global::<SessionWindows>().0.push(entry);
            }
            self.restored_session = Some(id.clone());
            if let Some(sessions) = self.sessions.clone() {
                let selected = id.clone();
                sessions.update(cx, |sessions, cx| sessions.select(Some(selected), cx));
            }
            self.open_session(Some(id), window, cx);
        }
        let waiting = cx
            .try_global::<RestoreWaiting>()
            .is_some_and(|waiting| waiting.0.iter().any(|(server, _, _)| server == &url));
        if !waiting {
            return;
        }
        let leader = cx.entity().downgrade();
        cx.defer(move |cx| enter_waiting(leader, url, cx));
    }

    /// The restored session is gone from its server: the window stays on
    /// the server, with no session open.
    fn restored_session_missing(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.restored_session.as_deref() != Some(id) {
            return;
        }
        self.restored_session = None;
        if self.session_window.take().is_some() {
            self.sidebar_open = true;
        }
        self.go_home(window, cx);
    }

    /// Makes this a window that connects for itself alone, showing the
    /// Connect form with no address.
    fn become_window_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_only = true;
        self.db = self.db.for_one_window();
        self.show_connect(None, None, window, cx);
    }

    pub fn is_window_only(&self) -> bool {
        self.window_only
    }

    /// Shows the Connect form, prefilled with `saved`, with `problem` on it.
    fn show_connect(
        &mut self,
        saved: Option<&SavedServer>,
        problem: Option<ConnectProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (db, keychain, browser) =
            (self.db.clone(), self.keychain.clone(), self.browser.clone());
        let window_only = self.window_only;
        let page = cx.new(|cx| {
            let mut page = ConnectPage::new(db, keychain, browser, saved, window, cx);
            if window_only {
                page = page.window_only(saved.map(SavedServer::url), window, cx);
            }
            match problem {
                Some(problem) => page.with_problem(problem),
                None => page,
            }
        });
        self._screen_subscription = Some(cx.subscribe_in(
            &page,
            window,
            |this, _, event: &ConnectEvent, window, cx| match event {
                ConnectEvent::Entered(server) => this.enter(server.clone(), window, cx),
                ConnectEvent::SignedIn(signed_in) => {
                    this.enter_signed_in((**signed_in).clone(), window, cx)
                }
                ConnectEvent::SignIn(request) => this.show_sign_in(request.clone(), window, cx),
            },
        ));
        self.screen = Screen::Connect(page);
        open_windows::changed(cx);
        self.leave_entered(window, cx);
        self.leave_sign_in();
        theme::apply(self.theme_choice, Palette::Connect, Some(window), cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Switches to the saved server at `url`, the one way every surface
    /// changes servers: the current server's state goes, the Connect form
    /// shows `url` and connects to it at once through the usual flow. Only a
    /// successful entry saves it; a failed one stays on the form with its
    /// error and `url`, and changes nothing stored.
    pub fn switch_to(&mut self, url: ServerUrl, window: &mut Window, cx: &mut Context<Self>) {
        self.show_connect(Some(&SavedServer::new(url)), None, window, cx);
        if let Screen::Connect(page) = &self.screen {
            page.update(cx, |page, cx| page.switch(window, cx));
        }
    }

    /// Back to the Connect form, prefilled with the entered server and
    /// waiting for the user, as the official `Connect to new server…` does.
    pub fn connect_to_new_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.entered_server().map(|server| server.url().clone()) else {
            return;
        };
        self.show_connect(Some(&SavedServer::new(url)), None, window, cx);
    }

    /// Opens Settings over the entered server's pages.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return;
        }
        let (Some(url), Some(footer)) = (
            self.entered_server().map(|server| server.url().clone()),
            self.profile_menu.clone(),
        ) else {
            return;
        };
        footer.update(cx, |footer, cx| footer.set_in_settings(true, cx));
        let (db, theme) = (self.db.clone(), self.theme_choice);
        let page = cx.new(|cx| SettingsPage::new(db, url, theme, footer.into(), cx));
        page.read(cx).focus_handle().focus(window, cx);
        let subscription = cx.subscribe_in(
            &page,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Back => this.close_settings(window, cx),
                SettingsEvent::Switch(url) => this.switch_to(url.clone(), window, cx),
                SettingsEvent::ConnectToNewServer => this.connect_to_new_server(window, cx),
                SettingsEvent::SetTheme(choice) => this.set_theme(*choice, window, cx),
                SettingsEvent::SetLanguage(language) => this.set_language(*language, window, cx),
            },
        );
        self.settings = Some(SettingsOverlay {
            page,
            previous: self.page,
            _subscription: subscription,
        });
        self.end_peek(cx);
        self.page = Page::Settings;
        self.sync_session_shown(cx);
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = self.settings.take() {
            self.page = settings.previous;
            self.sync_session_shown(cx);
            if let Some(footer) = &self.profile_menu {
                footer.update(cx, |footer, cx| footer.set_in_settings(false, cx));
            }
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    /// Shows the username and password form of an accounts server.
    pub fn show_sign_in(
        &mut self,
        request: SignInRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (db, keychain) = (self.db.clone(), self.keychain.clone());
        let page = cx.new(|cx| SignInPage::new(db, keychain, request, window, cx));
        self._screen_subscription = Some(cx.subscribe_in(
            &page,
            window,
            |this, _, event: &SignInEvent, window, cx| match event {
                SignInEvent::SignedIn(signed_in) => {
                    this.enter_signed_in((**signed_in).clone(), window, cx)
                }
                SignInEvent::ChangeServer(url) => {
                    this.show_connect(Some(&SavedServer::new(url.clone())), None, window, cx)
                }
            },
        ));
        self.screen = Screen::SignIn(page);
        self.leave_entered(window, cx);
        self.leave_sign_in();
        theme::apply(self.theme_choice, Palette::Shell, Some(window), cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Drops the entered server's state and closes the dialogs over it,
    /// which would otherwise outlive it and keep reading from it.
    fn leave_entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sessions.take().is_some() {
            window.close_all_dialogs(cx);
            unread_badge::changed(cx);
        }
        self.page = Page::Sessions;
        self.settings = None;
        self.profile_menu = None;
        self._sessions_subscription = None;
        self._sessions_observation = None;
        self.source = None;
        self.transcript = None;
        self.inbox = None;
        self._inbox_subscription = None;
        self.shows_unreachable = false;
        self.composers.clear();
        self.new_session = None;
        self._new_session_subscription = None;
        self._transcript_subscriptions.clear();
        self._palette_subscription = None;
        self.search_palette = None;
    }

    /// Drops the sign-in of the server that was entered, if any.
    fn leave_sign_in(&mut self) {
        self.credentials = None;
        self._renewal = None;
        self._kept_watch = None;
        self.sign_in_not_kept = false;
        self.signed_in_through_browser = false;
    }

    /// Enters an accounts server with its sign-in, and keeps the access
    /// token fresh until the sign-in ends. A sign-in with no refresh grant
    /// lasts as long as its access token.
    pub fn enter_signed_in(
        &mut self,
        signed_in: SignedIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let credentials = signed_in.credentials;
        let lifetime = credentials.lifetime();
        let source = SessionSource::SignedIn(credentials.clone());
        self.enter_with(signed_in.server, source, window, cx);
        self.sign_in_not_kept = signed_in.kept.is_err();
        self.signed_in_through_browser = signed_in.browser;
        self.watch_kept(&credentials, cx);
        let has_grant = credentials.has_grant();
        self.credentials = Some(credentials);
        self.refresh_menus(cx);
        if has_grant {
            self.schedule_renewal(Credentials::renew_after(lifetime), lifetime, window, cx);
        } else {
            self.schedule_expiry(lifetime, window, cx);
        }
    }

    /// Keeps the keychain notice and the database's `grant_in_keychain` in
    /// step with the keychain whenever a renewal rotates the grant, whether
    /// the timer or a request renewed it.
    fn watch_kept(&mut self, credentials: &Credentials, cx: &mut Context<Self>) {
        let (sender, receiver) = async_channel::unbounded();
        credentials.watch_kept(move |kept| {
            sender.try_send(kept.is_ok()).ok();
        });
        let db = self.db.clone();
        let url = credentials.server().clone();
        self._kept_watch = Some(cx.spawn(async move |this, cx| {
            while let Ok(kept) = receiver.recv().await {
                let (db, url) = (db.clone(), url.clone());
                cx.background_spawn(async move {
                    sign_in::store::set_grant_in_keychain(&db, &url, kept)
                })
                .await
                .ok();
                let shown = this.update(cx, |this, cx| {
                    if this.sign_in_not_kept == kept {
                        this.sign_in_not_kept = !kept;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
            }
        }));
    }

    pub fn credentials(&self) -> Option<&Credentials> {
        self.credentials.as_ref()
    }

    pub fn sign_in_not_kept(&self) -> bool {
        self.sign_in_not_kept
    }

    /// Renews after `delay`, while the access token has `left` to live.
    /// When the server cannot be reached, asks again every [`RENEW_RETRY`]
    /// for as long as it takes. When it answers without renewing, asks
    /// again until the token runs out, then shows the sign-in form.
    fn schedule_renewal(
        &mut self,
        delay: Duration,
        left: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(credentials) = self.credentials.clone() else {
            return;
        };
        self._renewal = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let result = cx
                .background_spawn(async move { credentials.renew() })
                .await;
            let left = left.saturating_sub(delay);
            this.update_in(cx, |this, window, cx| match result {
                Ok(renewed) => this.schedule_renewal(
                    Credentials::renew_after(renewed.lifetime),
                    renewed.lifetime,
                    window,
                    cx,
                ),
                Err(RenewError::Transient(_)) => {
                    this.schedule_renewal(RENEW_RETRY, left, window, cx)
                }
                Err(RenewError::Failed(_)) if !left.is_zero() => {
                    this.schedule_renewal(RENEW_RETRY.min(left), left, window, cx)
                }
                Err(RenewError::Failed(error)) => {
                    let detail = ConnectProblem::from(error).message().to_string();
                    this.sign_in_lapsed(SignInNotice::NotRenewed(Some(detail)), window, cx)
                }
                Err(RenewError::Ended(ended)) => this.sign_in_ended(ended, window, cx),
            })
            .ok();
        }));
    }

    /// A sign-in without a refresh grant asks for the password again once
    /// its access token has run out.
    fn schedule_expiry(&mut self, lifetime: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self._renewal = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(lifetime).await;
            this.update_in(cx, |this, window, cx| {
                this.sign_in_lapsed(SignInNotice::Expired, window, cx)
            })
            .ok();
        }));
    }

    /// The sign-in can no longer be used, though the server did not end it:
    /// the sign-in form for the same server and account, with `notice`.
    fn sign_in_lapsed(
        &mut self,
        notice: SignInNotice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.entered_server().cloned() else {
            return;
        };
        if self.signed_in_through_browser {
            let url = server.url().clone();
            let problem = ConnectProblem::BrowserSignInNeeded(url.clone());
            return self.show_connect(Some(&SavedServer::new(url)), Some(problem), window, cx);
        }
        self.show_sign_in(
            SignInRequest {
                url: server.url().clone(),
                username: Some(server.user_id().to_owned()),
                notice: Some(notice),
                server_name: server.server_name().map(str::to_owned),
            },
            window,
            cx,
        );
    }

    /// The server no longer accepts the sign-in: back to Connect for that
    /// server with its message. No browser opens and the grant is not tried
    /// again: Connect appears only once the database no longer offers it.
    pub fn sign_in_ended(
        &mut self,
        ended: Box<SignInEnded>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_sign_in();
        let db = self.db.clone();
        let url = ended.server.clone();
        let forget =
            cx.background_spawn(async move { sign_in::store::forget_grant(&db, &url).ok() });
        self._renewal = Some(cx.spawn_in(window, async move |this, cx| {
            forget.await;
            this.update_in(cx, |this, window, cx| {
                let saved = SavedServer::new(ended.server.clone());
                this.show_connect(
                    Some(&saved),
                    Some(ConnectProblem::SignInEnded(ended)),
                    window,
                    cx,
                );
            })
            .ok();
        }));
    }

    pub fn sessions(&self) -> Option<&Entity<SessionSidebar>> {
        self.sessions.as_ref()
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    pub fn entered_server(&self) -> Option<&EnteredServer> {
        match &self.screen {
            Screen::Entered(server) => Some(server),
            Screen::Connect(_) | Screen::SignIn(_) => None,
        }
    }

    /// Replaces the Connect form with the app shell for the single-user
    /// server `server`.
    pub fn enter(&mut self, server: EnteredServer, window: &mut Window, cx: &mut Context<Self>) {
        let source = SessionSource::local(server.url().clone());
        self.enter_with(server, source, window, cx);
    }

    fn enter_with(
        &mut self,
        server: EnteredServer,
        source: SessionSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let db = self.db.clone();
        self.source = Some(source.clone());
        self.transcript = None;
        self.switcher = None;
        self.visits = Visits::default();
        let (visits_db, url) = (self.db.clone(), server.url().clone());
        let read = cx.background_spawn(async move { switcher::store::visits(&visits_db, &url) });
        self._visits_load = Some(cx.spawn(async move |this, cx| {
            let order = read.await.unwrap_or_else(|error| {
                eprintln!("omnigent: the session visits could not be read: {error:#}");
                Vec::new()
            });
            this.update(cx, |this, _| {
                let mut visits = Visits::new(order);
                for id in this.visits.order().iter().rev() {
                    visits.visit(id);
                }
                this.visits = visits;
            })
            .ok();
        }));
        self.starting = None;
        self.composers.clear();
        self._transcript_subscriptions.clear();
        let sessions = cx.new(|cx| SessionSidebar::new(db, server.clone(), source, window, cx));
        let (db, focus) = (self.db.clone(), self.focus_handle.clone());
        let entered = server.clone();
        self.profile_menu = Some(cx.new(|cx| ProfileMenu::new(db, entered, focus, cx)));
        self._sessions_subscription = Some(cx.subscribe_in(
            &sessions,
            window,
            |this, _, event: &SessionSidebarEvent, window, cx| match event {
                SessionSidebarEvent::SignInEnded(ended) => {
                    this.sign_in_ended(ended.clone(), window, cx)
                }
                SessionSidebarEvent::Selected(id) => this.open_session(id.clone(), window, cx),
                SessionSidebarEvent::HostsChanged => {
                    if let Some(page) = &this.new_session {
                        page.update(cx, |page, cx| page.hosts_changed(cx));
                    }
                }
                SessionSidebarEvent::NewSessionIn(project) => {
                    this.new_session_in(Some(project.clone()), window, cx)
                }
                SessionSidebarEvent::Created { token, id } => {
                    this.started(token, id.clone(), None, window, cx)
                }
                SessionSidebarEvent::OpenInNewWindow(id) => {
                    this.open_session_window(id.clone(), window, cx)
                }
            },
        ));
        let landing_source = self.source.clone().expect("the source was just set");
        let landing_db = self.db.clone();
        let new_session = cx.new(|cx| NewSessionPage::new(landing_db, landing_source, window, cx));
        self._new_session_subscription = Some(cx.subscribe_in(
            &new_session,
            window,
            |this, _, event: &NewSessionEvent, window, cx| match event {
                NewSessionEvent::SignInEnded(ended) => {
                    this.sign_in_ended(ended.clone(), window, cx)
                }
                NewSessionEvent::Start => this.start_session(window, cx),
            },
        ));
        self.new_session = Some(new_session);
        self._sessions_observation = Some(cx.observe(&sessions, |this, sessions, cx| {
            let info = sessions.read(cx).server_info().cloned();
            if let Some(page) = this.new_session.clone() {
                page.update(cx, |page, cx| page.set_info(info, cx));
            }
            this.sync_mark_unread_offered(cx);
            this.sync_server_unreachable(cx);
            unread_badge::changed(cx);
            cx.notify();
        }));
        self.sessions = Some(sessions);
        self.inbox = None;
        self._inbox_subscription = None;
        self.screen = Screen::Entered(server);
        self.page = Page::Sessions;
        self.settings = None;
        theme::apply(self.theme_choice, Palette::Shell, Some(window), cx);
        self.focus_handle.focus(window, cx);
        self.refresh_menus(cx);
        self.finish_restore(window, cx);
        open_windows::changed(cx);
        cx.notify();
    }

    /// The open session's transcript, if a session is open.
    pub fn transcript(&self) -> Option<&Entity<TranscriptPage>> {
        self.transcript.as_ref()
    }

    /// Opens the session `id`'s transcript in the main pane, or the landing
    /// when `id` is `None`. A session already open stays as it is.
    fn open_session(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        open_windows::changed(cx);
        if id.as_deref().is_some_and(|id| id.starts_with(TEMP_PREFIX)) {
            self._transcript_subscriptions.clear();
            self.transcript = None;
            self.sync_mark_unread_offered(cx);
            self.show(Page::Sessions, window, cx);
            cx.notify();
            return;
        }
        let open = self
            .transcript
            .as_ref()
            .map(|page| page.read(cx).session_id().to_owned());
        if let Some(id) = &id {
            self.record_visit(id, cx);
        }
        if open != id {
            let panel = self
                .transcript
                .as_ref()
                .and_then(|page| page.read(cx).panel());
            let agents_mode = self
                .transcript
                .as_ref()
                .map(|page| page.read(cx).agents_mode())
                .unwrap_or_default();
            self._transcript_subscriptions.clear();
            self.transcript = match (id, self.source.clone()) {
                (Some(id), Some(source)) => {
                    let composer = self.composer(&source, &id, window, cx);
                    let page = cx.new(|cx| {
                        let own = self.session_window.as_deref() == Some(id.as_str());
                        let closed = !self.sidebar_open;
                        let unreachable = self.shows_unreachable;
                        let mut page = TranscriptPage::new(source, id, composer, window, cx);
                        page.set_panel(panel);
                        page.set_agents_mode(agents_mode);
                        page.set_own_window(own);
                        page.set_sidebar_closed(closed, cx);
                        page.set_server_unreachable(unreachable, cx);
                        page
                    });
                    self._transcript_subscriptions = vec![
                        cx.subscribe_in(
                            &page,
                            window,
                            |this, page, event: &TranscriptEvent, window, cx| match event {
                                TranscriptEvent::SignInEnded(ended) => {
                                    this.sign_in_ended(ended.clone(), window, cx)
                                }
                                TranscriptEvent::Missing => {
                                    let id = page.read(cx).session_id().to_owned();
                                    this.restored_session_missing(&id, window, cx);
                                }
                                TranscriptEvent::Opened => {
                                    this.restored_session = None;
                                    let composer = page.read(cx).composer().clone();
                                    composer.update(cx, |composer, cx| composer.focus(window, cx));
                                }
                                TranscriptEvent::MarkUnread => this.mark_open_unread(cx),
                                TranscriptEvent::OpenInNewWindow => {
                                    let id = page.read(cx).session_id().to_owned();
                                    this.open_session_window(id, window, cx);
                                }
                                TranscriptEvent::StartNewChat => this.new_session(window, cx),
                                TranscriptEvent::ServerUnreachable => {
                                    this.show_unreachable(window, cx)
                                }
                                TranscriptEvent::CopyToNewSession(input) => {
                                    let id = page.read(cx).session_id().to_owned();
                                    this.copy_to_new_session(&id, input, window, cx);
                                }
                                TranscriptEvent::OpenSession(id) => {
                                    if let Some(sessions) = this.sessions.clone() {
                                        sessions.update(cx, |sessions, cx| {
                                            sessions.select(Some(id.clone()), cx)
                                        });
                                    }
                                }
                            },
                        ),
                        cx.observe(&page, |this, _, cx| this.sync_mark_unread_offered(cx)),
                    ];
                    Some(page)
                }
                _ => None,
            };
        }
        self.sync_mark_unread_offered(cx);
        self.sync_own_window(cx);
        if self.transcript.is_some() {
            self.show(Page::Sessions, window, cx);
        }
        cx.notify();
    }

    /// Open in new window: the session `id` of the entered server in a
    /// window of its own, or, when one already shows it, that window brought
    /// forward. This window stays as it is
    /// (`omnigent:open-session-window`, `electron/src/main.js:5519-5536`).
    pub fn open_session_window(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(server), Some(source)) = (self.entered_server().cloned(), self.source.clone())
        else {
            return;
        };
        let url = server.url().clone();
        let here = window.window_handle().window_id();
        let open: Vec<_> = cx
            .windows()
            .iter()
            .map(|handle| handle.window_id())
            .collect();
        let windows = cx.default_global::<SessionWindows>();
        windows
            .0
            .retain(|(_, _, handle, _)| open.contains(&handle.window_id()));
        let claimed: Vec<(AnyWindowHandle, WeakEntity<AppShell>)> = windows
            .0
            .iter()
            .filter(|(server, session, handle, _)| {
                same_session((server, session), (&url, &id)) && handle.window_id() != here
            })
            .map(|(_, _, handle, shell)| (*handle, shell.clone()))
            .collect();
        let existing = claimed.into_iter().find(|(_, shell)| {
            shell
                .upgrade()
                .is_some_and(|shell| shell.read(cx).shows_own_session(cx))
        });
        if let Some((handle, _)) = existing {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .ok();
            return;
        }
        let settings = Settings::new(self.theme_choice, Some(Language::current()))
            .with_code_wrap(CodeWrap::get(cx))
            .with_shared(cx);
        let (db, keychain, browser) =
            (self.db.clone(), self.keychain.clone(), self.browser.clone());
        let credentials = self.credentials.clone();
        let (width, height) = SESSION_WINDOW_SIZE;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(width), px(height)),
                cx,
            )),
            ..window_options(cx)
        };
        let session = id.clone();
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = AppShell::new(db, settings, None, keychain, browser, window, cx);
                shell.enter_session_window(server, source, credentials, session, window, cx);
                shell
            })
        });
        let source = window.window_handle();
        cx.spawn(async move |_, cx| match opened.await {
            Ok((handle, shell)) => {
                let shell = shell.downgrade();
                cx.update(|cx| {
                    cx.default_global::<SessionWindows>()
                        .0
                        .push((url, id, handle, shell));
                });
            }
            Err(error) => {
                eprintln!("omnigent: a session window could not open: {error:#}");
                source
                    .update(cx, |_, window, cx| {
                        window.push_notification(toast(shared(t!("sessions.window_failed"))), cx);
                    })
                    .ok();
            }
        })
        .detach();
    }

    /// Makes this window the session window of `id` on `server`: the
    /// sidebar starts closed and the session shows.
    fn enter_session_window(
        &mut self,
        server: EnteredServer,
        source: SessionSource,
        credentials: Option<Credentials>,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_open = false;
        self.session_window = Some(id.clone());
        self.enter_with(server, source, window, cx);
        self.credentials = credentials;
        self.refresh_menus(cx);
        if let Some(sessions) = self.sessions.clone() {
            sessions.update(cx, |sessions, cx| sessions.select(Some(id.clone()), cx));
        }
        self.open_session(Some(id), window, cx);
    }

    /// The settings a new window starts with: this window's theme and
    /// language, and the code wrap.
    fn settings_for_new_window(&self, cx: &App) -> Settings {
        Settings::new(self.theme_choice, Some(Language::current()))
            .with_code_wrap(CodeWrap::get(cx))
            .with_shared(cx)
    }

    /// File > New Window: a window on this window's server, showing what
    /// this one shows; on the Connect form, one on the saved server. A
    /// window that connects for itself alone opens another like it
    /// (`newWindow`, `main.js:3645-3655`).
    pub fn new_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings_for_new_window(cx);
        let (db, keychain, browser) =
            (self.db.clone(), self.keychain.clone(), self.browser.clone());
        let window_only = self.window_only;
        let entered = self.entered_server().cloned().zip(self.source.clone());
        let Some((server, source)) = entered else {
            if window_only {
                return self.new_window_on_different_server(window, cx);
            }
            let read_db = db.clone();
            let read = cx.background_spawn(async move { connect::store::current(&read_db) });
            cx.spawn_in(window, async move |_, cx| {
                let saved = read.await.ok().flatten();
                cx.update(|window, cx| {
                    open_shell_window(window, cx, move |window, cx| {
                        AppShell::new(db, settings, saved, keychain, browser, window, cx)
                    })
                })
                .ok();
            })
            .detach();
            return;
        };
        let credentials = self.credentials.clone();
        let session = self
            .transcript
            .as_ref()
            .map(|page| page.read(cx).session_id().to_owned());
        open_shell_window(window, cx, move |window, cx| {
            let mut shell = AppShell::new(db, settings, None, keychain, browser, window, cx);
            shell.window_only = window_only;
            shell.enter_with(server, source, window, cx);
            shell.credentials = credentials;
            shell.refresh_menus(cx);
            if let Some(id) = session {
                if let Some(sessions) = shell.sessions.clone() {
                    sessions.update(cx, |sessions, cx| sessions.select(Some(id.clone()), cx));
                }
                shell.open_session(Some(id), window, cx);
            }
            shell
        });
    }

    /// File > New Window on Different Server…: a window on the Connect
    /// form that connects for itself alone; this window and the saved
    /// server stay as they are (`main.js:4279-4285`).
    pub fn new_window_on_different_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings_for_new_window(cx);
        let (db, keychain, browser) =
            (self.db.clone(), self.keychain.clone(), self.browser.clone());
        open_shell_window(window, cx, move |window, cx| {
            let mut shell = AppShell::new(db, settings, None, keychain, browser, window, cx);
            shell.become_window_only(window, cx);
            shell
        });
    }

    /// Why this window's server has been unreachable long enough to say
    /// so, while it is.
    fn server_unreachable(&self, cx: &App) -> Option<Unreachable> {
        self.sessions
            .as_ref()
            .and_then(|sessions| sessions.read(cx).server_unreachable().cloned())
    }

    /// Keeps the transcript's note in step with the session list's socket.
    fn sync_server_unreachable(&mut self, cx: &mut Context<Self>) {
        let unreachable = self.server_unreachable(cx).is_some();
        if self.shows_unreachable == unreachable {
            return;
        }
        self.shows_unreachable = unreachable;
        if let Some(page) = self.transcript.clone() {
            page.update(cx, |page, cx| page.set_server_unreachable(unreachable, cx));
        }
        cx.notify();
    }

    /// The note that the server is unreachable was selected: this window
    /// alone goes to its Connect form, with the server's address and the
    /// error, where Connect tries the same server again. Nothing saved
    /// changes, and other windows stay where they are.
    pub fn show_unreachable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.entered_server().map(|server| server.url().clone()) else {
            return;
        };
        let problem = self.server_unreachable(cx).map(ConnectProblem::Unreachable);
        self.show_connect(Some(&SavedServer::new(url)), problem, window, cx);
    }

    /// Whether this window is on `url` or on its way there: entered, at its
    /// sign-in form, or connecting to it.
    fn is_on_server(&self, url: &ServerUrl, cx: &App) -> bool {
        match &self.screen {
            Screen::Entered(server) => server.url() == url,
            Screen::SignIn(page) => page.read(cx).server() == url,
            Screen::Connect(page) => {
                let page = page.read(cx);
                page.is_connecting()
                    && ServerUrl::parse(page.typed(cx).trim()).is_ok_and(|typed| &typed == url)
            }
        }
    }

    /// Server > Sign Out of Server, and the profile menu's Sign out of
    /// <server>: every window on this window's server goes back to Connect
    /// at once, with nothing of the sign-in left to send or renew; then,
    /// off the UI thread, the grant leaves the keychain and the server is
    /// asked to revoke it. Windows on other servers stay as they are. When
    /// the keychain kept the grant or the server did not confirm the
    /// revocation, the Connect form says so (`signOutOfServer`,
    /// `main.js:3707-3801`).
    pub fn sign_out_of_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(url), Some(_)) = (
            self.entered_server().map(|server| server.url().clone()),
            self.credentials.as_ref(),
        ) else {
            return;
        };
        let here = window.window_handle().window_id();
        let mut signing_out: Vec<Credentials> = Vec::new();
        let mut pages: Vec<WeakEntity<ConnectPage>> = Vec::new();
        for (handle, shell) in shell_windows(cx) {
            if handle.window_id() == here {
                continue;
            }
            handle
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        if let Some((credentials, page)) = shell.signed_out_here(&url, window, cx) {
                            signing_out.extend(credentials);
                            pages.push(page);
                        }
                    })
                })
                .ok();
        }
        if let Some((credentials, page)) = self.signed_out_here(&url, window, cx) {
            signing_out.extend(credentials);
            pages.push(page);
        }
        let db = self.db.clone();
        let forget_url = url.clone();
        let done = cx.background_spawn(async move {
            let outcomes: Vec<_> = signing_out.iter().map(Credentials::sign_out).collect();
            sign_in::store::forget_grant(&db, &forget_url).ok();
            outcomes
        });
        cx.spawn(async move |_, cx| {
            let outcomes = done.await;
            let unfinished = outcomes
                .iter()
                .find(|outcome| outcome.removal.is_err())
                .or_else(|| outcomes.iter().find(|outcome| !outcome.complete()))
                .cloned();
            let Some(unfinished) = unfinished else {
                return;
            };
            for page in pages {
                let problem = ConnectProblem::SignOutUnfinished(Box::new(unfinished.clone()));
                page.update(cx, |page, cx| page.set_problem(problem, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Sends this window to Connect for `url` when it is on that server,
    /// returning its sign-in, if it had one, and the Connect form shown.
    fn signed_out_here(
        &mut self,
        url: &ServerUrl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Option<Credentials>, WeakEntity<ConnectPage>)> {
        if !self.is_on_server(url, cx) {
            return None;
        }
        let credentials = self.credentials.clone();
        self.show_connect(Some(&SavedServer::new(url.clone())), None, window, cx);
        match &self.screen {
            Screen::Connect(page) => Some((credentials, page.downgrade())),
            _ => None,
        }
    }

    /// Whether this is a session window that still shows the session it
    /// was opened for; one that moved on can be opened afresh
    /// (`leftSession`, `sessionWindows.js:50-69`).
    fn shows_own_session(&self, cx: &App) -> bool {
        self.session_window.as_deref().is_some_and(|own| {
            self.transcript
                .as_ref()
                .is_some_and(|page| page.read(cx).session_id() == own)
        })
    }

    /// Whether this window shows session `id` in its main pane.
    pub fn shows_session(&self, id: &str, cx: &App) -> bool {
        self.page == Page::Sessions
            && self
                .transcript
                .as_ref()
                .is_some_and(|page| page.read(cx).session_id() == id)
    }

    /// Whether this is a window opened for one session.
    pub fn is_session_window(&self) -> bool {
        self.session_window.is_some()
    }

    /// Opens session `id` of the entered server, as a click on its
    /// notification asks; a window that shows it already stays as it is.
    pub fn open_notified(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.shows_session(&id, cx) {
            return;
        }
        if let Some(sessions) = self.sessions.clone() {
            let selected = id.clone();
            sessions.update(cx, |sessions, cx| sessions.select(Some(selected), cx));
        }
        self.open_session(Some(id), window, cx);
        cx.notify();
    }

    /// The session window's own session, while it shows it, which its menus
    /// do not offer to open in a new window (`isOwnSessionWindow`,
    /// `lib/sessionWindow.ts:50-54`).
    fn sync_own_window(&self, cx: &mut Context<Self>) {
        let own = self
            .shows_own_session(cx)
            .then(|| self.session_window.clone())
            .flatten();
        if let Some(sessions) = self.sessions.clone() {
            sessions.update(cx, |sessions, cx| sessions.set_own_window(own, cx));
        }
    }

    pub fn sidebar_open(&self) -> bool {
        self.sidebar_open
    }

    pub fn sidebar_peeking(&self) -> bool {
        self.sidebar_peek
    }

    /// Rests the pointer on Open sidebar: after [`PEEK_DWELL`] the sidebar
    /// peeks, unless the pointer left or pressed first.
    fn arm_peek(&mut self, cx: &mut Context<Self>) {
        self._peek_dwell = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PEEK_DWELL).await;
            this.update(cx, |this, cx| {
                this._peek_dwell = None;
                if !this.sidebar_open {
                    this.sidebar_peek = true;
                    this._peek_grace = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The pointer left the peeking card: it closes after [`PEEK_GRACE`],
    /// later while one of its menus is open, unless the pointer comes back.
    fn leave_peek(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar_peek || self._peek_grace.is_some() {
            return;
        }
        self._peek_grace = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PEEK_GRACE).await;
                let closed = this.update(cx, |this, cx| {
                    if this.peek_menu_open(cx) {
                        return false;
                    }
                    this.end_peek(cx);
                    true
                });
                if closed.unwrap_or(true) {
                    return;
                }
            }
        }));
    }

    fn end_peek(&mut self, cx: &mut Context<Self>) {
        self._peek_dwell = None;
        self._peek_grace = None;
        if std::mem::take(&mut self.sidebar_peek) {
            cx.notify();
        }
    }

    /// Whether a menu of the peeking sidebar is open, which keeps it open
    /// while the pointer is on the menu (`tryClose`, `Sidebar.tsx:1369-1376`).
    fn peek_menu_open(&self, cx: &App) -> bool {
        self.sessions
            .as_ref()
            .is_some_and(|sessions| sessions.read(cx).menu_open())
            || self
                .profile_menu
                .as_ref()
                .is_some_and(|menu| menu.read(cx).is_open())
    }

    fn set_sidebar_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.end_peek(cx);
        self.sidebar_open = open;
        if let Some(page) = self.transcript.clone() {
            page.update(cx, |page, cx| page.set_sidebar_closed(!open, cx));
        }
        if let Some(page) = self.shown_pending(cx) {
            page.update(cx, |page, cx| {
                page.sidebar_closed = !open;
                cx.notify();
            });
        }
        cx.notify();
    }

    /// The session `id` was opened: it moves to the front of its server's
    /// visits, here and in the data folder.
    fn record_visit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Screen::Entered(server) = &self.screen else {
            return;
        };
        if self.visits.order().first().map(String::as_str) == Some(id) {
            return;
        }
        self.visits.visit(id);
        let (db, url, id) = (self.db.clone(), server.url().clone(), id.to_owned());
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        cx.background_spawn(async move {
            if let Err(error) = switcher::store::record_visit(&db, &url, &id, at) {
                eprintln!("omnigent: the session visit could not be kept: {error:#}");
            }
        })
        .detach();
    }

    /// Ctrl+Tab: opens the switcher on the entered server's visits. With no
    /// eligible session it stays closed.
    fn open_switcher(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.is_some()
            || self.settings.is_some()
            || !matches!(self.screen, Screen::Entered(_))
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(sessions) = self.sessions.clone() else {
            return;
        };
        let current = self
            .transcript
            .as_ref()
            .map(|page| page.read(cx).session_id().to_owned());
        let previous = window.focused(cx);
        let Some(switcher) = SessionSwitcher::open(
            &self.visits,
            current.as_deref(),
            forward,
            sessions,
            window,
            cx,
        ) else {
            return;
        };
        let subscription = cx.subscribe_in(
            &switcher,
            window,
            |this, _, event: &SwitcherEvent, window, cx| {
                let Some((_, previous, _)) = this.switcher.take() else {
                    return;
                };
                match event {
                    SwitcherEvent::Open(id) => {
                        if let Some(sessions) = this.sessions.clone() {
                            sessions
                                .update(cx, |sessions, cx| sessions.select(Some(id.clone()), cx));
                        }
                    }
                    SwitcherEvent::Dismiss => {
                        if let Some(previous) = previous {
                            previous.focus(window, cx);
                        }
                    }
                }
                cx.notify();
            },
        );
        self.switcher = Some((switcher, previous, subscription));
        cx.notify();
    }

    /// Starts the session `launch` describes: its italic row and temp view
    /// show at once, then `POST /v1/sessions` goes out. Whichever names the
    /// session first, the answer or a pushed row with the start's token,
    /// opens it; the answer's absence leaves the start unconfirmed, never
    /// sent again (decision O16-5). A start while another is unresolved
    /// does nothing (`createAttemptRef`, `NewChatDialog.tsx:6303`).
    fn start_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(source), Some(sessions)) = (self.source.clone(), self.sessions.clone()) else {
            return;
        };
        let Some(page) = self.new_session.clone() else {
            return;
        };
        let Some(launch) = page.update(cx, |page, _| page.take_launch()) else {
            return;
        };
        if self.starting.is_some() {
            page.update(cx, |page, cx| page.restore(launch, window, cx));
            return;
        }
        let context = launch.context.clone();
        let composer = cx.new(|cx| Composer::pending(source.clone(), context, window, cx));
        let prompt = launch.prompt();
        let closed = !self.sidebar_open;
        let page = cx.new(|cx| {
            let mut page = PendingPage::new(prompt, composer, cx);
            page.sidebar_closed = closed;
            page
        });
        let subscription = cx.subscribe_in(
            &page,
            window,
            |this, _, event: &PendingEvent, window, cx| match event {
                PendingEvent::Discard => this.discard_start(window, cx),
            },
        );
        let token = launch.token.clone();
        sessions.update(cx, |sessions, cx| {
            sessions.set_pending(Some((token.clone(), launch.title())), cx)
        });
        self._transcript_subscriptions.clear();
        self.transcript = None;
        let creating = Creating::send(source, &launch);
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = loop {
                cx.background_executor().timer(LIVE_POLL).await;
                if let Some(result) = creating.answered() {
                    break result;
                }
            };
            this.update_in(cx, |this, window, cx| match result {
                Ok(row) => this.started(&token, row.id.clone(), Some(row), window, cx),
                Err(LoadError::Ended(ended)) => this.sign_in_ended(ended, window, cx),
                Err(LoadError::Request(error)) if is_refusal(&error) => {
                    this.start_refused(&token, &error, window, cx)
                }
                Err(LoadError::Request(_)) => this.start_unconfirmed(&token, cx),
            })
            .ok();
        });
        self.starting = Some(Starting {
            launch,
            page,
            _create: Some(task),
            _subscription: subscription,
        });
        self.show(Page::Sessions, window, cx);
        cx.notify();
    }

    /// The session the start `token` asked for is `id`, from the create's
    /// answer or a pushed or listed row, whichever came first: the temp row
    /// and view become the session, its stream opens, and the draft goes
    /// out as its first message through the session's own composer
    /// (`hydrateLocalConversation`, `chatStore.ts:571-660`). A second word
    /// of the same start finds nothing left to do.
    fn started(
        &mut self,
        token: &str,
        id: String,
        row: Option<SessionRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .starting
            .as_ref()
            .is_none_or(|starting| starting.launch.token != token)
        {
            return;
        }
        let Some(Starting { launch, .. }) = self.starting.take() else {
            return;
        };
        let (Some(source), Some(sessions)) = (self.source.clone(), self.sessions.clone()) else {
            return;
        };
        let shown = self.pending_shown(cx, &launch.token);
        sessions.update(cx, |sessions, cx| {
            sessions.set_pending(None, cx);
            sessions.name_started(id.clone(), launch.title(), cx);
            if let Some(row) = row {
                sessions.add_created(row, cx);
            }
        });
        if launch.sends_with_create() {
            self.sandbox_launches.insert(id.clone(), launch);
            if shown {
                self.open_session(Some(id.clone()), window, cx);
                sessions.update(cx, |sessions, cx| sessions.select(Some(id), cx));
            }
            cx.notify();
            return;
        }
        if let Some(page) = self
            .new_session
            .as_ref()
            .filter(|_| launch.sandbox.is_none())
        {
            let (host, workspace) = (launch.host_id.clone(), launch.workspace.clone());
            page.update(cx, |page, cx| {
                page.record_created_workspace(&host, &workspace, cx)
            });
        }
        let composer = self.composer(&source, &id, window, cx);
        composer.update(cx, |composer, cx| {
            composer.put_draft(launch.draft, window, cx)
        });
        if shown {
            self.open_session(Some(id.clone()), window, cx);
            sessions.update(cx, |sessions, cx| sessions.select(Some(id), cx));
        }
        composer.update(cx, |composer, cx| composer.send(window, cx));
        cx.notify();
    }

    /// The server refused the start: the temp row and view go, the draft
    /// and its choices go back to New session, and the server's message
    /// shows as it was sent (`returnDraftToUser`, `tearDownLocalConversation`,
    /// `NewChatDialog.tsx:6833-6847`; decision O16-1).
    fn start_refused(
        &mut self,
        token: &str,
        error: &RequestError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .starting
            .as_ref()
            .is_none_or(|starting| starting.launch.token != token)
        {
            return;
        }
        let Some(Starting { launch, .. }) = self.starting.take() else {
            return;
        };
        let message = refusal_message(error);
        self.return_launch(launch, window, cx);
        window.push_notification(toast(shared(message)), cx);
    }

    /// The create's answer never came: the session may still start, so the
    /// temp row and view stay, matched to the start's token on every push
    /// and list read, and nothing is sent again (decision O16-5).
    fn start_unconfirmed(&mut self, token: &str, cx: &mut Context<Self>) {
        let Some(starting) = self
            .starting
            .as_mut()
            .filter(|starting| starting.launch.token == token)
        else {
            return;
        };
        starting._create = None;
        starting
            .page
            .update(cx, |page, cx| page.set_unconfirmed(true, cx));
    }

    /// The viewer gave up on a start whose answer never came: its draft
    /// goes back to New session. If the server did create it, its row
    /// shows up in the list as any session's does.
    fn discard_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Starting { launch, .. }) = self.starting.take() {
            self.return_launch(launch, window, cx);
        }
    }

    /// Takes the temp row away and gives `launch`'s draft and choices back
    /// to New session, which shows if the temp view did.
    fn return_launch(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.pending_shown(cx, &launch.token);
        if let Some(sessions) = &self.sessions {
            sessions.update(cx, |sessions, cx| sessions.set_pending(None, cx));
        }
        if let Some(page) = self.new_session.clone() {
            page.update(cx, |page, cx| page.restore(launch, window, cx));
        }
        if shown {
            self.go_home(window, cx);
        }
        cx.notify();
    }

    /// The temp view, while its row is the selected one.
    fn shown_pending(&self, cx: &App) -> Option<Entity<PendingPage>> {
        let starting = self.starting.as_ref()?;
        self.pending_shown(cx, &starting.launch.token)
            .then(|| starting.page.clone())
    }

    /// Whether the main pane shows the temp view of the start `token`.
    fn pending_shown(&self, cx: &App, token: &str) -> bool {
        self.page == Page::Sessions
            && self.transcript.is_none()
            && self.sessions.as_ref().is_some_and(|sessions| {
                sessions
                    .read(cx)
                    .selected()
                    .is_some_and(|id| id.strip_prefix(TEMP_PREFIX) == Some(token))
            })
    }

    /// The session `id`'s composer, made on its first visit.
    fn composer(
        &mut self,
        source: &SessionSource,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Composer> {
        if let Some((composer, _)) = self.composers.get(id) {
            return composer.clone();
        }
        let composer = cx.new(|cx| Composer::new(source.clone(), id.to_owned(), window, cx));
        let subscription = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &ComposerEvent, window, cx| match event {
                ComposerEvent::SignInEnded(ended) => this.sign_in_ended(ended.clone(), window, cx),
                ComposerEvent::Start
                | ComposerEvent::ModelTaken(_)
                | ComposerEvent::OpenSession(_) => {}
            },
        );
        self.composers
            .insert(id.to_owned(), (composer.clone(), subscription));
        composer
    }

    /// The open session's id and the list, while a session is open.
    fn open_in_list(&self, cx: &App) -> Option<(String, Entity<SessionSidebar>)> {
        let id = self.transcript.as_ref()?.read(cx).session_id().to_owned();
        Some((id, self.sessions.clone()?))
    }

    /// Gives the list the open session as its transcript read it, offers
    /// Mark as unread in the transcript's menu while the session's row is
    /// known and it is not muted, and gives the transcript what the row
    /// says the session waits for in the agent's terminal
    /// (`useSessionState.ts:42-43`) and whether its host is connected now
    /// (`HostBadge.tsx:123-161`).
    fn sync_mark_unread_offered(&self, cx: &mut Context<Self>) {
        let Some(sessions) = self.sessions.clone() else {
            return;
        };
        let Some(page) = self.transcript.clone() else {
            sessions.update(cx, |sessions, _| sessions.set_open_row(None));
            return;
        };
        let (id, row) = {
            let page = page.read(cx);
            (page.session_id().to_owned(), page.session_row())
        };
        sessions.update(cx, |sessions, _| sessions.set_open_row(row));
        let (offered, blocked_on, title, host_online) = {
            let sessions = sessions.read(cx);
            let title = sessions.listed_title(&id);
            let host_online = sessions.host_online(&id);
            let blocked_on = sessions
                .listed_row(&id)
                .filter(|row| row.status == Some(SessionStatus::Running))
                .and_then(|row| row.blocked_on.clone())
                .filter(|reason| !reason.is_empty());
            (
                sessions.can_mark_unread(&id),
                blocked_on,
                title,
                host_online,
            )
        };
        page.update(cx, |page, cx| {
            page.set_mark_unread_offered(offered, cx);
            page.set_listed_blocked_on(blocked_on, cx);
            page.set_listed_title(title, cx);
            page.set_live_host_online(host_online, cx);
        });
    }

    fn mark_open_unread(&self, cx: &mut Context<Self>) {
        if let Some((id, sessions)) = self.open_in_list(cx) {
            sessions.update(cx, |sessions, cx| sessions.mark_unread(&id, cx));
        }
    }

    fn toggle_unread(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, sessions)) = self.open_in_list(cx) {
            sessions.update(cx, |sessions, cx| sessions.toggle_unread(window, cx));
        }
    }

    pub fn theme_choice(&self) -> ThemeChoice {
        self.theme_choice
    }

    /// The official app paints its Connect page from the Electron setup
    /// page's tokens and everything after it from the web UI's.
    fn palette(&self) -> Palette {
        match self.screen {
            Screen::Connect(_) => Palette::Connect,
            Screen::SignIn(_) | Screen::Entered(_) => Palette::Shell,
        }
    }

    pub fn set_theme(&mut self, choice: ThemeChoice, window: &mut Window, cx: &mut Context<Self>) {
        theme::apply(choice, self.palette(), Some(window), cx);
        self.theme_choice = choice;
        self.store_setting(SettingKey::Theme, choice.code(), window, cx);
        cx.refresh_windows();
    }

    fn store_setting(
        &self,
        key: SettingKey,
        value: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let db = self.db.clone();
        let write = cx.background_spawn(async move { settings::store::save(&db, key, value) });
        cx.spawn_in(window, async move |_, cx| {
            if let Err(error) = write.await {
                cx.update(|window, cx| {
                    window.push_notification(
                        shared(t!("settings.not_saved", error = format!("{error:#}"))),
                        cx,
                    )
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// Shows `page` of the entered server, leaving Settings if it is open.
    pub fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if page != Page::Settings {
            self.close_settings(window, cx);
        }
        let leaving_about = self.page == Page::About && page != Page::About;
        self.page = page;
        self.sync_session_shown(cx);
        if page == Page::About {
            let about = self.about_focus.clone();
            window.defer(cx, move |window, cx| about.focus(window, cx));
        } else if leaving_about {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Tells the session list whether the open session's page is in the
    /// main pane, where the viewer can see it.
    fn sync_session_shown(&self, cx: &mut Context<Self>) {
        let shown = self.page == Page::Sessions;
        if let Some(sessions) = &self.sessions {
            sessions.update(cx, |sessions, cx| sessions.set_session_shown(shown, cx));
        }
    }

    /// The wordmark's home link: back to the landing, with no session open
    /// or selected (`<Link to="/">`, `shell/Sidebar.tsx:1496-1508`). Closing
    /// the transcript stops its stream. The footer's house in Settings goes
    /// here too (`SidebarServerPicker.tsx:364-369`, `to="/"`).
    pub fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sessions) = self.sessions.clone() {
            sessions.update(cx, |sessions, cx| sessions.select(None, cx));
        }
        self.open_session(None, window, cx);
        self.show(Page::Sessions, window, cx);
    }

    /// The Inbox of the entered server, with no session open, as the
    /// official `/inbox` route leaves the chat (`App.tsx:77-79`).
    pub fn show_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(sessions), Some(source)) = (self.sessions.clone(), self.source.clone()) else {
            return;
        };
        sessions.update(cx, |sessions, cx| sessions.select(None, cx));
        self.open_session(None, window, cx);
        if self.inbox.is_none() {
            let db = self.db.clone();
            let inbox = cx.new(|cx| InboxPage::new(db, source, sessions.clone(), cx));
            self._inbox_subscription = Some(cx.subscribe_in(
                &inbox,
                window,
                |this, _, event: &InboxEvent, window, cx| match event {
                    InboxEvent::Open { session, request } => {
                        this.open_from_inbox(session.clone(), request.clone(), window, cx)
                    }
                    InboxEvent::RetryList => {
                        if let Some(sessions) = this.sessions.clone() {
                            sessions.update(cx, |sessions, cx| sessions.load(window, cx));
                        }
                    }
                },
            ));
            self.inbox = Some(inbox);
        }
        self.show(Page::Inbox, window, cx);
    }

    pub fn inbox(&self) -> Option<&Entity<InboxPage>> {
        self.inbox.as_ref()
    }

    /// Opens the session of an Inbox entry as the list opens it, at the
    /// entry's request when it has one.
    fn open_from_inbox(
        &mut self,
        session: String,
        request: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sessions) = self.sessions.clone() {
            let id = session.clone();
            sessions.update(cx, |sessions, cx| sessions.select(Some(id), cx));
        }
        self.open_session(Some(session), window, cx);
        if let (Some(request), Some(transcript)) = (request, self.transcript.clone()) {
            transcript.update(cx, |page, cx| page.reveal_request(request, cx));
        }
    }

    /// The sessions this window adds to the app's icon badge, with the
    /// server they are on; `None` until its session list has loaded.
    pub fn unread_sessions(&self, cx: &App) -> Option<(ServerUrl, Vec<String>)> {
        let server = self.entered_server()?.url().clone();
        let candidates = self.sessions.as_ref()?.read(cx).inbox_candidates()?;
        Some((server, crate::inbox::model::badge_sessions(&candidates)))
    }

    /// What waits on the viewer on the entered server, as the sidebar and
    /// the Inbox both count it.
    pub fn inbox_count(&self, cx: &App) -> usize {
        self.sessions
            .as_ref()
            .and_then(|sessions| sessions.read(cx).inbox_candidates())
            .map_or(0, |candidates| crate::inbox::model::attention(&candidates))
    }

    /// New session: the landing with no session open, its agents and hosts
    /// read again and the keyboard in its message box (sidebar New
    /// session, File > New Session, Start a new chat).
    pub fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_session_in(None, window, cx);
    }

    /// New session, inside `project` when given: its placeholder and its
    /// stored defaults (the project row's "New session in {name}").
    fn new_session_in(
        &mut self,
        project: Option<Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sessions.is_none() {
            return;
        }
        self.go_home(window, cx);
        if let Some(page) = self.new_session.clone() {
            page.update(cx, |page, cx| match &project {
                Some(project) => page.open_in_project(project, window, cx),
                None => page.open_plain(window, cx),
            });
            let composer = page.read(cx).composer().clone();
            window.defer(cx, move |window, cx| {
                composer.update(cx, |composer, cx| composer.focus(window, cx));
            });
        }
    }

    /// "Copy message to new session" under the undelivered first message
    /// `input` of the session `id`: New session opens with the draft, its
    /// files and its choices as they were started, when this app started
    /// it; else with the message's text, and a note naming the files to
    /// attach again (`UndeliveredMessageNotice.tsx:45-64`).
    fn copy_to_new_session(
        &mut self,
        id: &str,
        input: &StartupInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let launch = self.sandbox_launches.remove(id);
        self.new_session(window, cx);
        let Some(page) = self.new_session.clone() else {
            return;
        };
        match launch {
            Some(launch) => page.update(cx, |page, cx| page.restore(launch, window, cx)),
            None => {
                let draft = Draft::from_text(input.text());
                page.update(cx, |page, cx| page.put_draft(draft, window, cx));
                let files = input.files();
                if !files.is_empty() {
                    let note = t!("transcript.sandbox.files_missing", files = files.join(", "));
                    window.push_notification(toast(shared(note)), cx);
                }
            }
        }
    }

    /// The New session page, while a server is entered.
    pub fn new_session_page(&self) -> Option<&Entity<NewSessionPage>> {
        self.new_session.as_ref()
    }

    /// Whether the main pane shows New session.
    fn on_new_session(&self, cx: &App) -> bool {
        self.page == Page::Sessions
            && self.transcript.is_none()
            && self.new_session.is_some()
            && self.shown_pending(cx).is_none()
    }

    /// What the menus can run in the window as it is now.
    pub fn menu_state(&self) -> MenuState {
        MenuState {
            entered: self.entered_server().is_some(),
            signed_in: self.entered_server().is_some() && self.credentials.is_some(),
        }
    }

    /// Lists the menus again for what the window shows now.
    fn refresh_menus(&mut self, cx: &mut Context<Self>) {
        let state = self.menu_state();
        if let Some(footer) = self.profile_menu.clone() {
            footer.update(cx, |footer, cx| footer.set_signed_in(state.signed_in, cx));
        }
        cx.set_menus(menu_bar::menus(state));
        self.menu_bar
            .update(cx, |bar, cx| bar.set_menus(menu_bar::menus(state), cx));
    }

    /// Server > Change Server…: back to the Connect form, as the profile
    /// menu's Connect to new server… and the sign-in form's change link do.
    pub fn change_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.screen {
            Screen::Entered(_) => self.connect_to_new_server(window, cx),
            Screen::SignIn(page) => {
                let url = page.read(cx).server().clone();
                self.show_connect(Some(&SavedServer::new(url)), None, window, cx);
            }
            Screen::Connect(_) => self.show(Page::Sessions, window, cx),
        }
    }

    /// F10: focus moves to the first menu, where Enter opens it.
    fn focus_menu_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_bar
            .update(cx, |bar, cx| bar.focus_first(window, cx));
    }

    /// Opens the search palette over the window, a quarter of the way down
    /// (`CommandPalette`, `top-1/4 sm:max-w-2xl rounded-xl`).
    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sessions) = &self.sessions else {
            return;
        };
        if window.has_active_dialog(cx) {
            return;
        }
        let palette = cx.new(|cx| SearchPalette::new(sessions, window, cx));
        self.search_palette = Some(palette.clone());
        self._palette_subscription = Some(cx.subscribe_in(
            &palette,
            window,
            |this, _, event: &SearchPaletteEvent, window, cx| match event {
                SearchPaletteEvent::SignInEnded(ended) => {
                    window.close_dialog(cx);
                    this.sign_in_ended(ended.clone(), window, cx);
                }
                SearchPaletteEvent::Open(id) => {
                    window.close_dialog(cx);
                    if let Some(sessions) = this.sessions.clone() {
                        sessions.update(cx, |sessions, cx| sessions.choose(id.clone(), cx));
                    }
                }
            },
        ));
        let content = palette.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let colors = AppColors::of(cx);
            dialog
                .w(px(PALETTE_WIDTH))
                .margin_top(window.viewport_size().height * 0.25)
                .close_button(false)
                .entrance(DialogEntrance::Fade)
                .p_0()
                .gap_0()
                .rounded(px(11.2))
                .bg(colors.menu_surface)
                .border_color(colors.menu_border)
                .child(content.clone())
        });
        let focus = palette.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }

    pub fn set_language(
        &mut self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        language.apply(cx);
        self.refresh_menus(cx);
        self.store_setting(SettingKey::Language, language.code(), window, cx);
        cx.notify();
    }

    /// The official sidebar: the brand row, New session and Inbox, the
    /// session list, and the account footer (`shell/Sidebar.tsx:1385-1810`).
    fn render_sidebar(
        &self,
        sessions: Option<Entity<SessionSidebar>>,
        height: Pixels,
        radius: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        sidebar_frame("sidebar", height, radius, cx)
            .child(self.render_brand_row(cx))
            .child(self.render_primary_nav(cx))
            .child(div().flex_1().min_h_0().children(sessions))
            .children(self.profile_menu.clone())
    }

    fn render_brand_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let icon_button = |id: &'static str, icon: Icon, tooltip: String| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon.size(px(16.)))
                .text_color(muted)
                .tooltip(shared(tooltip))
        };
        l10n::row(cx)
            .flex_shrink_0()
            .h(px(HEADER_HEIGHT))
            .items_center()
            .justify_between()
            .ps(px(16.), cx)
            .pe(px(12.), cx)
            .child(
                div()
                    .id("sidebar-brand")
                    .test_support()
                    .role(Role::Link)
                    .aria_label(shared(t!("app.title")))
                    .relative()
                    .top(px(2.))
                    .child(
                        svg()
                            .path(assets::WORDMARK)
                            .h(px(WORDMARK_HEIGHT))
                            .w(px(WORDMARK_HEIGHT * assets::WORDMARK_ASPECT))
                            .text_color(cx.theme().foreground),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.go_home(window, cx))),
            )
            .child(
                l10n::row(cx)
                    .gap_1()
                    .child(if self.sidebar_peek {
                        icon_button(
                            "sidebar-collapse",
                            crate::sessions::lucide("panel-left-open"),
                            t!("sidebar.open").to_string(),
                        )
                        .accessibility_label(shared(t!("sidebar.open")))
                        .on_click(cx.listener(|this, _, _, cx| this.set_sidebar_open(true, cx)))
                    } else {
                        icon_button(
                            "sidebar-collapse",
                            Icon::new(IconName::PanelRightOpen),
                            t!("sidebar.collapse").to_string(),
                        )
                        .accessibility_label(shared(t!("sidebar.close")))
                        .on_click(cx.listener(|this, _, _, cx| this.set_sidebar_open(false, cx)))
                    })
                    .child(
                        icon_button(
                            "sidebar-search-button",
                            Icon::new(IconName::Search),
                            t!("sidebar.search").to_string(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))),
                    ),
            )
    }

    /// New session, the current row while its page shows, and Inbox with
    /// what waits on the viewer.
    fn render_primary_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let (fg, muted, hover) = (theme.foreground, theme.muted_foreground, theme.muted);
        let active = self.on_new_session(cx);
        let new_session_label = t!("sidebar.new_session").to_string();
        let (row_fg, icon_fg) = if active {
            (
                colors.sidebar_active_foreground,
                colors.sidebar_active_foreground,
            )
        } else {
            (fg, muted)
        };
        let new_session = div()
            .id("nav-new-session")
            .test_support()
            .role(Role::Link)
            .aria_label(shared(new_session_label.clone()))
            .aria_selected(active)
            .rounded(px(6.))
            .cursor_pointer()
            .map(|row| {
                if active {
                    row.bg(colors.sidebar_active)
                } else {
                    row.hover(move |style| style.bg(hover))
                }
            })
            .on_click(cx.listener(|this, _, window, cx| this.new_session(window, cx)))
            .child(
                crate::sessions::row_frame(8., cx)
                    .text_color(row_fg)
                    .child(crate::sessions::icon_box(
                        crate::sessions::lucide("message-circle-plus"),
                        icon_fg,
                    ))
                    .child(new_session_label),
            );
        let inbox_active = self.page == Page::Inbox;
        let inbox_count = self.inbox_count(cx);
        let inbox_label = t!("sidebar.inbox").to_string();
        let (inbox_fg, inbox_icon) = if inbox_active {
            (
                colors.sidebar_active_foreground,
                colors.sidebar_active_foreground,
            )
        } else {
            (fg, muted)
        };
        let badge_label = if inbox_count == 1 {
            t!("sidebar.inbox_waiting_one").to_string()
        } else {
            t!("sidebar.inbox_waiting_other", count = inbox_count).to_string()
        };
        let inbox = div()
            .id("nav-inbox")
            .test_support()
            .role(Role::Link)
            .aria_label(shared(inbox_label.clone()))
            .aria_selected(inbox_active)
            .rounded(px(6.))
            .cursor_pointer()
            .map(|row| {
                if inbox_active {
                    row.bg(colors.sidebar_active)
                } else {
                    row.hover(move |style| style.bg(hover))
                }
            })
            .on_click(cx.listener(|this, _, window, cx| this.show_inbox(window, cx)))
            .child(
                crate::sessions::row_frame(8., cx)
                    .text_color(inbox_fg)
                    .child(crate::sessions::icon_box(
                        Icon::new(IconName::Inbox),
                        inbox_icon,
                    ))
                    .child(div().flex_1().child(inbox_label))
                    .when(inbox_count > 0, |row| {
                        row.child(
                            div()
                                .id("nav-inbox-count")
                                .test_support()
                                .aria_label(shared(badge_label))
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(16.))
                                .min_w(px(16.))
                                .px(px(4.))
                                .rounded_full()
                                .when(!inbox_active, |badge| badge.bg(colors.sidebar_active))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(colors.sidebar_active_foreground)
                                .child(shared(inbox_count.to_string())),
                        )
                    }),
            );
        v_flex()
            .flex_shrink_0()
            .px_2()
            .pt_2()
            .gap(px(1.))
            .child(new_session)
            .child(inbox)
    }

    /// The application menu bar across the top of the window on Linux and
    /// Windows, in the window's title bar so it also moves the window: a
    /// strip of neutral OS chrome, as the official Linux window shows
    /// Electron's native menu bar above the page (`.proto-menubar`).
    fn menu_strip(&self, cx: &App) -> Option<TitleBar> {
        if cfg!(target_os = "macos") {
            return None;
        }
        let colors = AppColors::of(cx);
        Some(
            TitleBar::new()
                .h(px(MENU_BAR_HEIGHT))
                .pl(px(MENU_BAR_INSET))
                .pr(px(MENU_BAR_INSET))
                .bg(colors.menu_bar)
                .border_color(colors.menu_bar_border)
                .child(self.menu_bar.clone()),
        )
    }

    fn theme_menu(&self) -> impl IntoElement {
        let focus = self.focus_handle.clone();
        let current = self.theme_choice;
        Button::new("theme")
            .ghost()
            .small()
            .icon(theme_icon(current))
            .label(theme_label(current))
            .tooltip(shared(t!("theme.label")))
            .dropdown_menu_with_anchor(MENU_ANCHOR, move |menu, _, _| {
                ThemeChoice::ALL.into_iter().fold(
                    menu.action_context(focus.clone()),
                    |menu, choice| {
                        menu.menu_with_check(
                            theme_label(choice),
                            choice == current,
                            Box::new(SetTheme(choice)),
                        )
                    },
                )
            })
    }

    fn language_menu(&self) -> impl IntoElement {
        let focus = self.focus_handle.clone();
        let current = Language::current();
        Button::new("language")
            .ghost()
            .small()
            .icon(IconName::Globe)
            .label(current.name())
            .tooltip(shared(t!("language.label")))
            .dropdown_menu_with_anchor(MENU_ANCHOR, move |menu, _, _| {
                LANGUAGES
                    .iter()
                    .fold(menu.action_context(focus.clone()), |menu, &language| {
                        menu.menu_with_check(
                            language.name(),
                            language == current,
                            Box::new(SetLanguage(language)),
                        )
                    })
            })
    }

    /// The Connect or sign-in `form`, or About Omnigent in its place,
    /// which keeps what was typed on the form.
    fn form_or_about(
        &self,
        form: gpui_kit::AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        if self.page != Page::About {
            return form;
        }
        self.about_page(cx)
    }

    /// About Omnigent: the official About window's content
    /// (`electron/about/index.html`) with the app's version, and Back
    /// (or Escape) to where it was opened from.
    fn about_page(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let back = Button::new("about-back")
            .ghost()
            .small()
            .icon(Icon::new(l10n::back_arrow(cx)))
            .label(shared(t!("about.back")))
            .on_click(cx.listener(|this, _, window, cx| this.show(Page::Sessions, window, cx)));
        div()
            .id("about-scroll")
            .key_context(ABOUT_CONTEXT)
            .track_focus(&self.about_focus)
            .on_action(
                cx.listener(|this, _: &LeaveAbout, window, cx| {
                    this.show(Page::Sessions, window, cx)
                }),
            )
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .min_h_full()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .gap_3()
                    .child(
                        l10n::align_start(v_flex(), cx)
                            .w(px(ABOUT_WIDTH))
                            .child(back),
                    )
                    .child(about_window(cx)),
            )
            .into_any_element()
    }

    fn render_page(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.page {
            // The transcript is drawn again only when it changed: a frame
            // drawn for something else, such as the sidebar's spinner,
            // reuses what it drew last (P12-1).
            Page::Sessions if let Some(transcript) = self.transcript.clone() => div()
                .size_full()
                .child(transcript.cached(StyleRefinement::default().size_full()))
                .into_any_element(),
            Page::Sessions if let Some(page) = self.shown_pending(cx) => {
                div().size_full().child(page).into_any_element()
            }
            Page::Sessions => v_flex()
                .id("sessions-page")
                .test_support()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    img(assets::MASCOT)
                        .id("landing-mascot")
                        .size(px(assets::MASCOT_SIZE))
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .id("landing-heading")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(shared(t!("landing.heading")))
                        .mt_4()
                        .relative()
                        .top(px(BASELINE_SHIFT))
                        .text_size(px(HEADING_SIZE))
                        .line_height(px(38.))
                        .text_color(cx.theme().foreground)
                        .child(shared(t!("landing.heading"))),
                )
                .when(self.shows_unreachable, |page| {
                    let shell = cx.entity().downgrade();
                    page.child(div().mt_4().w_full().child(server_unreachable::pill(
                        "landing-server-unreachable",
                        move |_, window, cx| {
                            shell
                                .update(cx, |shell, cx| shell.show_unreachable(window, cx))
                                .ok();
                        },
                        cx,
                    )))
                })
                .child(
                    div()
                        .flex_shrink(1.)
                        .w_full()
                        .h(px(COMPOSER_ROOM))
                        .pt(px(COMPOSER_TOP))
                        .children(self.new_session.clone()),
                )
                .into_any_element(),
            Page::Inbox => div()
                .size_full()
                .children(self.inbox.clone())
                .into_any_element(),
            Page::About => self.about_page(cx),
            Page::Settings => div().into_any_element(),
        }
        .with_keychain_warning(self.sign_in_not_kept, window, cx)
    }
}

/// The official About window's two columns: the app icon, name and
/// platform, then the desktop app and its version. The update checks and
/// the CLI section are left out: the auto-updater is outside v1
/// (`spec/spec.md:55`) and the app does not run the CLI.
fn about_window(cx: &App) -> impl IntoElement {
    let colors = AppColors::of(cx);
    let platform = platform_name();
    l10n::row(cx)
        .id("about-page")
        .test_support()
        .w(px(ABOUT_WIDTH))
        .h(px(ABOUT_HEIGHT))
        .flex_shrink_0()
        .overflow_hidden()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(colors.about_border)
        .bg(colors.about_background)
        .text_color(colors.about_foreground)
        .child(
            v_flex()
                .id("about-brand")
                .w(px(ABOUT_ASIDE_WIDTH))
                .h_full()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .px(px(24.))
                .py(px(32.))
                .bg(colors.about_aside)
                .border_e(px(1.), cx)
                .border_color(colors.about_border)
                .child(
                    img(assets::APP_ICON)
                        .size(px(ABOUT_ICON_SIZE))
                        .rounded(px(28.))
                        .shadow(vec![BoxShadow {
                            color: gpui_kit::black().opacity(0.18),
                            offset: point(px(0.), px(10.)),
                            blur_radius: px(30.),
                            spread_radius: px(0.),
                            inset: false,
                        }]),
                )
                .child(
                    div()
                        .id("about-name")
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(shared(t!("app.title")))
                        .mt(px(20.))
                        .text_size(px(22.))
                        .line_height(px(26.4))
                        .font_weight(FontWeight::BOLD)
                        .child(shared(t!("app.title"))),
                )
                .child(
                    div()
                        .mt(px(5.))
                        .text_size(px(13.))
                        .text_color(colors.about_muted)
                        .child(platform),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .justify_center()
                .px(px(32.))
                .py(px(28.))
                .child(
                    v_flex()
                        .py(px(23.))
                        .child(
                            div()
                                .id("about-app")
                                .test_support()
                                .role(Role::Heading)
                                .aria_label(shared(t!("about.app", platform = platform)))
                                .text_size(px(17.))
                                .line_height(px(22.1))
                                .font_weight(FontWeight::BOLD)
                                .child(shared(t!("about.app", platform = platform))),
                        )
                        .child(
                            l10n::row(cx)
                                .mt(px(16.))
                                .gap(px(14.))
                                .text_size(px(13.))
                                .line_height(px(18.2))
                                .child(
                                    div()
                                        .w(px(72.))
                                        .flex_shrink_0()
                                        .text_color(colors.about_muted)
                                        .child(shared(t!("about.version"))),
                                )
                                .child(
                                    div()
                                        .id("about-version")
                                        .test_support()
                                        .aria_label(crate::VERSION)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(crate::VERSION),
                                ),
                        ),
                ),
        )
}

/// The platform the official page names (`about_window.js`,
/// `platformDisplayName`).
/// Whether a failed create is the server's answer, which rolls the start
/// back, rather than a lost one, after which the session may still exist.
fn is_refusal(error: &RequestError) -> bool {
    matches!(error, RequestError::Api(_) | RequestError::Status(_))
}

/// What a refused create shows: the server's own message, else the
/// official "Couldn't create the session (HTTP {status})."
/// (`describeCreateError`, `NewChatDialog.tsx:868-905`).
fn refusal_message(error: &RequestError) -> String {
    match error {
        RequestError::Api(api) if !api.message.is_empty() => api.message.clone(),
        RequestError::Api(ApiError { status, .. }) | RequestError::Status(status) => {
            let code = status.split_whitespace().next().unwrap_or(status);
            t!("new_session.create_failed", status = code).to_string()
        }
        _ => t!("new_session.create_failed", status = "?").to_string(),
    }
}

fn platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Linux"
    }
}

trait KeychainWarningExt {
    fn with_keychain_warning(
        self,
        shown: bool,
        window: &mut Window,
        cx: &App,
    ) -> gpui_kit::AnyElement;
}

impl KeychainWarningExt for gpui_kit::AnyElement {
    /// The keychain warning over the top of the main pane, when the sign-in
    /// will not outlive the app.
    fn with_keychain_warning(
        self,
        shown: bool,
        window: &mut Window,
        cx: &App,
    ) -> gpui_kit::AnyElement {
        if !shown {
            return self;
        }
        div()
            .relative()
            .size_full()
            .child(self)
            .child(
                div()
                    .absolute()
                    .top(px(HEADER_HEIGHT))
                    .left_0()
                    .w_full()
                    .px_6()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(CONTENT_MAX_WIDTH))
                            .mx_auto()
                            .child(sign_in::keychain_warning(window, cx)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, action: &SetTheme, window, cx| {
                this.set_theme(action.0, window, cx)
            }))
            .on_action(cx.listener(|this, action: &SetLanguage, window, cx| {
                this.set_language(action.0, window, cx)
            }))
            .on_action(
                cx.listener(|this, action: &ShowPage, window, cx| this.show(action.0, window, cx)),
            )
            .on_action(cx.listener(|this, _: &GoHome, window, cx| this.go_home(window, cx)))
            .on_action(cx.listener(|this, _: &menu_bar::NewSession, window, cx| {
                this.new_session(window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| this.open_search(window, cx)))
            .on_action(
                cx.listener(|this, _: &ToggleUnread, window, cx| this.toggle_unread(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, action: &SwitchServer, window, cx| {
                this.switch_to(action.0.clone(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ConnectToNewServer, window, cx| {
                this.connect_to_new_server(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &menu_bar::NewWindow, window, cx| {
                    this.new_window(window, cx)
                }),
            )
            .on_action(cx.listener(
                |this, _: &menu_bar::NewWindowOnDifferentServer, window, cx| {
                    this.new_window_on_different_server(window, cx)
                },
            ))
            .on_action(
                cx.listener(|this, _: &menu_bar::SignOutOfServer, window, cx| {
                    this.sign_out_of_server(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &menu_bar::ChangeServer, window, cx| {
                this.change_server(window, cx)
            }))
            .on_action(cx.listener(|this, _: &menu_bar::FocusMenuBar, window, cx| {
                this.focus_menu_bar(window, cx)
            }))
            .on_action(cx.listener(|this, _: &menu_bar::Reload, window, cx| {
                if let Some(page) = this.transcript.clone() {
                    page.update(cx, |page, cx| page.reload(window, cx));
                }
            }))
            .on_action(|_: &menu_bar::Close, window, _| window.remove_window())
            .on_action(|_: &menu_bar::CloseWindow, window, _| window.remove_window())
            .on_action(|_: &menu_bar::Quit, _, cx| cx.quit())
            .on_action(|_: &menu_bar::ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_action(|_: &menu_bar::Minimize, window, _| window.minimize_window())
            .on_action(|_: &menu_bar::Zoom, window, _| window.zoom_window())
            .on_action(
                cx.listener(|this, _: &NextSession, window, cx| {
                    this.open_switcher(true, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &PreviousSession, window, cx| {
                this.open_switcher(false, window, cx)
            }))
            .relative()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        let strip = self.menu_strip(cx);
        let body = self.render_body(window, cx);
        let switcher = self
            .switcher
            .as_ref()
            .map(|(switcher, _, _)| switcher.clone());
        root.children(strip)
            .child(div().relative().flex_1().min_h_0().w_full().child(body))
            .children(switcher)
    }
}

impl AppShell {
    /// Everything below the menu bar.
    fn render_body(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        match &self.screen {
            Screen::Connect(page) => {
                let form = self.form_or_about(page.clone().into_any_element(), cx);
                return div()
                    .relative()
                    .size_full()
                    .child(div().size_full().child(form))
                    .child(
                        div()
                            .id("connect-footer")
                            .test_support()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .w_full()
                            .child(
                                l10n::row(cx)
                                    .justify_center()
                                    .gap_1()
                                    .p_2()
                                    .child(self.theme_menu())
                                    .child(self.language_menu()),
                            ),
                    )
                    .into_any_element();
            }
            Screen::SignIn(page) => {
                return self.form_or_about(page.clone().into_any_element(), cx);
            }
            Screen::Entered(_) => {}
        };
        if let Some(settings) = &self.settings {
            return settings.page.clone().into_any_element();
        }
        let sessions = self.sessions.clone();
        let height = window.viewport_size().height - self.menu_strip_height();
        let opener = (!self.sidebar_open).then(|| {
            div()
                .id("sidebar-open-dwell")
                .absolute()
                .top(px(SIDEBAR_OPEN_TOP))
                .inset_s(px(12.), cx)
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.arm_peek(cx);
                    } else {
                        this._peek_dwell = None;
                    }
                }))
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, _, _| this._peek_dwell = None),
                )
                .child(
                    Button::new("sidebar-open")
                        .ghost()
                        .small()
                        .icon(crate::sessions::lucide("panel-left").size(px(16.)))
                        .text_color(cx.theme().muted_foreground)
                        .tooltip(shared(t!("sidebar.open")))
                        .accessibility_label(shared(t!("sidebar.open")))
                        .on_click(cx.listener(|this, _, _, cx| this.set_sidebar_open(true, cx))),
                )
        });
        let peek = (!self.sidebar_open && self.sidebar_peek).then(|| {
            div()
                .id("sidebar-peek")
                .test_support()
                .absolute()
                .top(px(PEEK_INSET))
                .bottom(px(PEEK_INSET))
                .inset_s(px(PEEK_INSET), cx)
                .rounded(px(PEEK_RADIUS))
                .border_1()
                .border_color(cx.theme().border)
                .shadow_xl()
                .occlude()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if *hovered {
                        this._peek_grace = None;
                    } else {
                        this.leave_peek(cx);
                    }
                }))
                .child(self.render_sidebar(
                    sessions.clone(),
                    height - px(PEEK_INSET * 2.),
                    px(PEEK_RADIUS),
                    cx,
                ))
        });
        l10n::row(cx)
            .relative()
            .size_full()
            .min_h_0()
            .when(self.sidebar_open, |row| {
                row.child(self.render_sidebar(sessions, height, px(0.), cx))
            })
            .child(
                div()
                    .id("content")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(self.sidebar_peek, |this| {
                        this.on_mouse_move(cx.listener(|this, _, _, cx| this.leave_peek(cx)))
                            .on_any_mouse_down(cx.listener(|this, _, _, cx| this.end_peek(cx)))
                    })
                    .when(cx.theme().is_dark(), |this| {
                        this.child(
                            img(assets::CENTER_GLOW)
                                .object_fit(ObjectFit::Fill)
                                .id("center-glow")
                                .absolute()
                                .inset_0()
                                .size_full(),
                        )
                    })
                    .child(self.render_page(window, cx))
                    .children(opener),
            )
            .children(peek)
            .into_any_element()
    }

    fn menu_strip_height(&self) -> Pixels {
        if cfg!(target_os = "macos") {
            px(0.)
        } else {
            px(MENU_BAR_HEIGHT)
        }
    }
}

/// The official sidebar's surface, `height` tall: its fill, the edge at its
/// end with the inset shadow, the dark mode's sheen and wash
/// (`shell/Sidebar.tsx:1385-1400`, `index.css:340-342`).
pub(crate) fn sidebar_frame(
    id: &'static str,
    height: Pixels,
    radius: Pixels,
    cx: &App,
) -> impl gpui_kit::Element
+ gpui_kit::ParentElement
+ gpui_kit::StatefulInteractiveElement
+ gpui_kit::Styled
+ gpui_kit::prelude::FluentBuilder
+ use<> {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let rtl = l10n::is_rtl(cx);
    v_flex()
        .id(id)
        .test_support()
        .relative()
        .flex_shrink_0()
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .overflow_hidden()
        .rounded(radius)
        .bg(theme.sidebar)
        .text_color(theme.sidebar_foreground)
        .border_e(px(1.), cx)
        .border_color(colors.sidebar_edge)
        .shadow(vec![BoxShadow {
            color: colors.sidebar_edge_shadow,
            offset: point(px(if rtl { 4. } else { -4. }), px(0.)),
            blur_radius: px(6.),
            spread_radius: px(-4.),
            inset: true,
        }])
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(css_135deg_gradient(
                    size(px(SIDEBAR_WIDTH - 1.), height),
                    (colors.sidebar_sheen, 0.),
                    (colors.sidebar_sheen.opacity(0.), 0.6),
                )),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(colors.sidebar_wash.opacity(0.), 0.35),
                    linear_color_stop(colors.sidebar_wash, 1.),
                )),
        )
}

/// A CSS `linear-gradient(135deg, …)` over a box of `bounds`. GPUI turns an
/// angled gradient toward the box's corner and spans it over the box's long
/// side (`gpui_renderer_wgpu` 0.3.0 `shaders.wgsl:446-457`), where CSS keeps the
/// angle and spans `|w sin a| + |h cos a|`. So the angle is picked to point
/// along the true diagonal, and the stops are moved to CSS's span.
fn css_135deg_gradient(
    bounds: gpui_kit::Size<Pixels>,
    from: (Hsla, f32),
    to: (Hsla, f32),
) -> gpui_kit::Background {
    let (w, h) = (f32::from(bounds.width), f32::from(bounds.height));
    if w <= 0. || h <= 0. {
        return linear_gradient(
            135.,
            linear_color_stop(from.0, from.1),
            linear_color_stop(to.0, to.1),
        );
    }
    let tilt = if h >= w {
        (w / h).atan() + 1e-3
    } else {
        (w / h).atan() - 1e-3
    };
    let extent = w.max(h);
    let css_span = (w + h) * std::f32::consts::FRAC_1_SQRT_2;
    let stop = |at: f32| 0.5 + (at - 0.5) * css_span / extent;
    linear_gradient(
        tilt.to_degrees() + 90.,
        linear_color_stop(from.0, stop(from.1)),
        linear_color_stop(to.0, stop(to.1)),
    )
}

/// Every window's shell, with its window.
fn shell_windows(cx: &App) -> Vec<(AnyWindowHandle, Entity<AppShell>)> {
    cx.windows()
        .into_iter()
        .filter_map(|handle| {
            let root = handle.downcast::<gpui_kit::base::Root>()?;
            let shell = root
                .read(cx)
                .ok()?
                .view()
                .clone()
                .downcast::<AppShell>()
                .ok()?;
            Some((handle, shell))
        })
        .collect()
}

/// Opens a main window with the shell `build` makes, telling `window` with
/// a toast when it cannot open.
fn open_shell_window(
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<AppShell>) -> AppShell + 'static,
) {
    let options = window_options(cx);
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| build(window, cx))
    });
    window
        .spawn(cx, async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("omnigent: a window could not open: {error:#}");
                cx.update(|window, cx| {
                    window.push_notification(toast(shared(t!("sessions.window_failed"))), cx);
                })
                .ok();
            }
        })
        .detach();
}

pub fn window_options(cx: &mut App) -> WindowOptions {
    let (width, height) = START_WINDOW_SIZE;
    let (min_width, min_height) = MIN_WINDOW_SIZE;
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        )),
        window_min_size: Some(size(px(min_width), px(min_height))),
        app_id: Some(crate::APP_ID.to_owned()),
        ..TitleBar::window_options()
    }
}

fn theme_label(choice: ThemeChoice) -> SharedString {
    shared(match choice {
        ThemeChoice::System => t!("theme.system"),
        ThemeChoice::Light => t!("theme.light"),
        ThemeChoice::Dark => t!("theme.dark"),
    })
}

fn theme_icon(choice: ThemeChoice) -> IconName {
    match choice {
        ThemeChoice::System => IconName::Palette,
        ThemeChoice::Light => IconName::Sun,
        ThemeChoice::Dark => IconName::Moon,
    }
}

/// The theme and language menus sit in the footer of the Connect page, so
/// they open upwards from their start edge. GPUI Kit mirrors the anchor in
/// right-to-left layout.
const MENU_ANCHOR: Anchor = Anchor::BottomLeft;

/// The windows restored from the last quit that wait, on the Connect
/// form, for another window to enter their server.
#[derive(Default)]
struct RestoreWaiting(Vec<(ServerUrl, AnyWindowHandle, WeakEntity<AppShell>)>);

impl Global for RestoreWaiting {}

/// `leader` entered `url`: each window waiting for it enters too, with
/// the leader's sign-in, unless it went elsewhere meanwhile.
fn enter_waiting(leader: WeakEntity<AppShell>, url: ServerUrl, cx: &mut App) {
    let Some(leader) = leader.upgrade() else {
        return;
    };
    let shell = leader.read(cx);
    let (Some(server), Some(source)) = (shell.entered_server().cloned(), shell.source.clone())
    else {
        return;
    };
    let credentials = shell.credentials.clone();
    if server.url() != &url {
        return;
    }
    let mut followers = Vec::new();
    cx.default_global::<RestoreWaiting>()
        .0
        .retain(|(waiting, handle, shell)| {
            if waiting == &url {
                followers.push((*handle, shell.clone()));
                false
            } else {
                true
            }
        });
    for (handle, follower) in followers {
        let Some(follower) = follower.upgrade() else {
            continue;
        };
        let (server, source, credentials) = (server.clone(), source.clone(), credentials.clone());
        handle
            .update(cx, |_, window, cx| {
                follower.update(cx, |shell, cx| {
                    let still_waiting = matches!(shell.screen, Screen::Connect(_))
                        && shell
                            .restore
                            .as_ref()
                            .is_some_and(|restore| restore.server.as_ref() == Some(&url));
                    if still_waiting {
                        shell.enter_with(server, source, window, cx);
                        shell.credentials = credentials;
                        shell.refresh_menus(cx);
                    }
                })
            })
            .ok();
    }
}

/// Opens the windows `saved` at the last quit (spec #36). Each window on a
/// saved server goes back to it: the first through the usual sign-in
/// resume, the others with its sign-in once it is in. A window whose
/// server is no longer saved opens on the Connect form at the default
/// size. Bounds no display can show open at the default size, centred.
#[allow(clippy::too_many_arguments)]
pub fn restore_windows(
    db: Db,
    stored: Settings,
    current: Option<SavedServer>,
    known: &[SavedServer],
    saved: Vec<SavedWindow>,
    keychain: SharedKeychain,
    browser: SharedBrowser,
    cx: &mut App,
) {
    theme::apply(stored.theme(), Palette::Connect, None, cx);
    let displays = open_windows::displays(cx);
    let form = current
        .as_ref()
        .map(|current| SavedServer::new(current.url().clone()));
    let mut leaders: Vec<ServerUrl> = Vec::new();
    let mut opening = Vec::new();
    for record in open_windows::model::without_duplicates(saved) {
        let pinned = record
            .server
            .as_ref()
            .and_then(|url| known.iter().find(|known| known.url() == url))
            .cloned();
        let removed = record.server.is_some() && pinned.is_none();
        let mut options = window_options(cx);
        if record.kind == open_windows::Kind::Session && !removed {
            let (width, height) = SESSION_WINDOW_SIZE;
            options.window_bounds = Some(WindowBounds::centered(
                None,
                size(px(width), px(height)),
                cx,
            ));
        }
        let placement = (!removed)
            .then(|| open_windows::model::usable(record.placement, &displays, MIN_WINDOW_SIZE))
            .flatten();
        if let Some(placement) = placement {
            options.window_bounds = Some(open_windows::window_bounds(placement));
        }
        let leads = pinned.as_ref().is_some_and(|pinned| {
            record.kind == open_windows::Kind::Own || !leaders.contains(pinned.url())
        });
        if leads && record.kind != open_windows::Kind::Own {
            leaders.extend(pinned.as_ref().map(|pinned| pinned.url().clone()));
        }
        let (db, stored, keychain, browser, form) = (
            db.clone(),
            stored,
            keychain.clone(),
            browser.clone(),
            form.clone(),
        );
        opening.push(gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = AppShell::new(db, stored, form, keychain, browser, window, cx);
                let own = record.kind == open_windows::Kind::Own;
                if own {
                    shell.window_only = true;
                    shell.db = shell.db.for_one_window();
                }
                match pinned {
                    Some(pinned) if leads => {
                        shell.restore = Some(record);
                        shell.show_connect(Some(&pinned), None, window, cx);
                        if let Screen::Connect(page) = &shell.screen {
                            page.update(cx, |page, cx| page.resume(window, cx));
                        }
                    }
                    Some(pinned) => {
                        let url = pinned.url().clone();
                        shell.restore = Some(record);
                        shell.show_connect(Some(&SavedServer::new(url.clone())), None, window, cx);
                        let entry = (url, window.window_handle(), cx.entity().downgrade());
                        cx.default_global::<RestoreWaiting>().0.push(entry);
                    }
                    None if own => shell.show_connect(None, None, window, cx),
                    None => {}
                }
                shell
            })
        }));
    }
    cx.spawn(async move |cx| {
        let mut opened_any = false;
        for opened in opening {
            match opened.await {
                Ok(_) => opened_any = true,
                Err(error) => eprintln!("omnigent: a restored window could not open: {error:#}"),
            }
        }
        if !opened_any {
            cx.update(|cx| open_main_window(db, stored, current, keychain, browser, cx));
        }
    })
    .detach();
}

pub fn open_main_window(
    db: Db,
    stored: Settings,
    saved: Option<SavedServer>,
    keychain: SharedKeychain,
    browser: SharedBrowser,
    cx: &mut App,
) {
    theme::apply(stored.theme(), Palette::Connect, None, cx);
    let options = window_options(cx);
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| AppShell::new(db, stored, saved, keychain, browser, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            eprintln!("omnigent: the main window could not open: {error:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_window_is_claimed_by_server_and_session_together() {
        let local = ServerUrl::parse("http://localhost:6767").unwrap();
        let other = ServerUrl::parse("https://omnigent.example.test").unwrap();
        assert!(same_session((&local, "a1"), (&local, "a1")));
        assert!(!same_session((&local, "a1"), (&other, "a1")));
        assert!(!same_session((&local, "a1"), (&local, "b2")));
    }
}
