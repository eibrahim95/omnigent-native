pub mod store;
mod view;

use std::collections::BTreeMap;

use gpui_kit::{App, AppContext as _, Global};

use crate::db::Db;

use crate::l10n::Language;

pub use view::{SIDEBAR_WIDTH, SettingsEvent, SettingsPage, SettingsSection};

/// The official app offers the same three, with System as the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.code() == code)
    }
}

/// The agent terminal's light or dark palette, apart from the app's
/// (`lib/terminalThemePreferences.ts`): it matches the app unless pinned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalTheme {
    #[default]
    Auto,
    Light,
    Dark,
}

impl Global for TerminalTheme {}

impl TerminalTheme {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Light, Self::Dark];

    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.code() == code)
    }

    /// The choice every window uses now.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// Whether the terminal draws dark, given whether the app does
    /// (`resolveTerminalIsDark`).
    pub fn is_dark(self, app_is_dark: bool) -> bool {
        match self {
            Self::Auto => app_is_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

/// The view a terminal-first session opens in when it is opened
/// (`lib/transcriptViewPreferences.ts`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranscriptView {
    #[default]
    Chat,
    Terminal,
}

impl Global for TranscriptView {}

impl TranscriptView {
    pub const ALL: [Self; 2] = [Self::Chat, Self::Terminal];

    pub fn code(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Terminal => "terminal",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.code() == code)
    }

    /// The choice every window uses now.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }
}

/// Copying from a server's terminals to the system clipboard
/// (`lib/terminalClipboardPreferences.ts`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyPreference {
    #[default]
    Ask,
    Allow,
    Block,
}

impl CopyPreference {
    pub const ALL: [Self; 3] = [Self::Ask, Self::Allow, Self::Block];

    pub fn code(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Allow => "allow",
            Self::Block => "block",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.code() == code)
    }
}

/// Each server's remembered copy preference, by server URL, and where it
/// is kept.
#[derive(Clone, Default)]
pub struct TerminalClipboard {
    db: Option<Db>,
    by_server: BTreeMap<String, CopyPreference>,
}

impl Global for TerminalClipboard {}

impl TerminalClipboard {
    pub fn new(db: Db, by_server: BTreeMap<String, CopyPreference>) -> Self {
        Self {
            db: Some(db),
            by_server,
        }
    }

    /// Keeps preferences in `db` from now on, unless something already does.
    pub fn ensure(db: &Db, cx: &mut App) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::new(db.clone(), BTreeMap::new()));
        }
    }

    /// The preference remembered for `server`, `Ask` when none is.
    pub fn get(server: &str, cx: &App) -> CopyPreference {
        cx.try_global::<Self>()
            .and_then(|clipboard| clipboard.by_server.get(server).copied())
            .unwrap_or_default()
    }

    /// Remembers `preference` for `server` and stores it.
    pub fn set(server: &str, preference: CopyPreference, cx: &mut App) {
        let mut clipboard = cx.try_global::<Self>().cloned().unwrap_or_default();
        clipboard.by_server.insert(server.to_owned(), preference);
        let db = clipboard.db.clone();
        cx.set_global(clipboard);
        if let Some(db) = db {
            let server = server.to_owned();
            cx.background_spawn(async move { store::save_copy(&db, &server, preference) })
                .detach();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingKey {
    Theme,
    Language,
    CodeWrap,
    TerminalTheme,
    TranscriptView,
}

impl SettingKey {
    pub fn code(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Language => "language",
            Self::CodeWrap => "code_wrap",
            Self::TerminalTheme => "terminal_theme",
            Self::TranscriptView => "transcript_view",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    theme: ThemeChoice,
    language: Option<Language>,
    code_wrap: bool,
    terminal_theme: TerminalTheme,
    transcript_view: TranscriptView,
}

impl Default for Settings {
    fn default() -> Self {
        Self::new(ThemeChoice::default(), None)
    }
}

impl Settings {
    pub fn new(theme: ThemeChoice, language: Option<Language>) -> Self {
        Self {
            theme,
            language,
            code_wrap: true,
            terminal_theme: TerminalTheme::default(),
            transcript_view: TranscriptView::default(),
        }
    }

    pub fn with_terminal_theme(mut self, theme: TerminalTheme) -> Self {
        self.terminal_theme = theme;
        self
    }

    pub fn terminal_theme(&self) -> TerminalTheme {
        self.terminal_theme
    }

    pub fn with_transcript_view(mut self, view: TranscriptView) -> Self {
        self.transcript_view = view;
        self
    }

    pub fn transcript_view(&self) -> TranscriptView {
        self.transcript_view
    }

    /// These settings with the app-wide choices as they are now.
    pub fn with_shared(self, cx: &App) -> Self {
        self.with_terminal_theme(TerminalTheme::get(cx))
            .with_transcript_view(TranscriptView::get(cx))
    }

    /// Whether code blocks wrap their long lines: one choice for every
    /// block, on until turned off (`omnigent:code-block-word-wrap`,
    /// `lib/codeWrapPreferences.ts`).
    pub fn with_code_wrap(mut self, wrap: bool) -> Self {
        self.code_wrap = wrap;
        self
    }

    pub fn code_wrap(&self) -> bool {
        self.code_wrap
    }

    pub fn theme(&self) -> ThemeChoice {
        self.theme
    }

    pub fn language(&self) -> Option<Language> {
        self.language
    }
}
