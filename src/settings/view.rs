use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _,
    button::{Button, ButtonRounded, ButtonVariants as _, Toggle, ToggleGroup},
    menu::DropdownMenu as _,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, ElementId, EventEmitter, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription,
    Task, TestSupportExt as _, Window, div, img, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::{CopyPreference, TerminalClipboard, TerminalTheme, ThemeChoice, TranscriptView};
use crate::app::sidebar_frame;
use crate::compatibility;
use crate::connect::{SavedServer, store};
use crate::db::Db;
use crate::l10n::{self, LANGUAGES, Language};
use crate::server::ServerUrl;
use crate::theme::AppColors;
use crate::{assets, shared};

/// The Settings sidebar's width, the official sidebar's default.
pub const SIDEBAR_WIDTH: f32 = crate::app::SIDEBAR_WIDTH;
/// A page column (`max-w-4xl` less its `px-8`).
const PAGE_MAX_WIDTH: f32 = 896.;
const PAGE_INSET_X: f32 = 32.;
/// The room above a page's title (`pt-20`), and below its last group.
const PAGE_INSET_Y: f32 = 80.;
const NAV_ROW_HEIGHT: f32 = 28.;
/// The Lucide glyph of a `ui-icon` (Back, the nav, row buttons).
const NAV_ICON_SIZE: f32 = 14.;
/// The icons of the Mode choices (`size-4`).
const CONTROL_ICON_SIZE: f32 = 16.;
/// A row button's icon to its label (`gap-1.5`).
const ICON_LABEL_GAP: f32 = 6.;
const CONTROL_RADIUS: f32 = 6.;
/// A group's card corners (`rounded-xl`, 0.7 of the 16 px root).
const CARD_RADIUS: f32 = 11.2;
const ROW_BUTTON_HEIGHT: f32 = 28.;
/// Settings > Appearance > Mode: three 36 px choices in a 2 px inset tray.
const MODE_CHOICE_SIZE: f32 = 36.;
const MODE_TRAY_INSET: f32 = 2.;

#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = omnigent_native, no_json)]
struct ChooseLanguage(Language);

#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = omnigent_native, no_json)]
struct ChooseCopy(CopyPreference);

/// The pages of Settings this app has, in nav order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Appearance,
    Servers,
}

impl SettingsSection {
    pub const ALL: [Self; 3] = [Self::General, Self::Appearance, Self::Servers];

    fn id(self) -> &'static str {
        match self {
            Self::General => "settings-nav-general",
            Self::Appearance => "settings-nav-appearance",
            Self::Servers => "settings-nav-servers",
        }
    }

    fn title(self) -> SharedString {
        shared(match self {
            Self::General => t!("settings.general"),
            Self::Appearance => t!("settings.appearance"),
            Self::Servers => t!("settings.servers"),
        })
    }

    fn description(self) -> SharedString {
        shared(match self {
            Self::General => t!("settings.general_description"),
            Self::Appearance => t!("settings.appearance_description"),
            Self::Servers => t!("settings.servers_description"),
        })
    }

    fn icon(self) -> Icon {
        match self {
            Self::General => Icon::new(IconName::Settings),
            Self::Appearance => Icon::new(IconName::Palette),
            Self::Servers => Icon::default().path(assets::SERVER),
        }
    }
}

/// What the user asked Settings for; the app shell carries it out, so a
/// switch goes through the same flow as anywhere else.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsEvent {
    Back,
    Switch(ServerUrl),
    ConnectToNewServer,
    SetTheme(ThemeChoice),
    SetLanguage(Language),
}

/// Settings: Back and a nav of Appearance and Servers, with the chosen
/// page beside it. Servers lists the saved servers from the same store the
/// Connect page reads.
pub struct SettingsPage {
    current: ServerUrl,
    /// The account footer the session sidebar shows too.
    footer: AnyView,
    section: SettingsSection,
    theme: ThemeChoice,
    servers: Vec<SavedServer>,
    focus_handle: FocusHandle,
    _load: Task<()>,
    _compatibility: Subscription,
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

impl SettingsPage {
    /// Settings for the entered server at `current`, opened on Appearance,
    /// with `footer` at the foot of its sidebar.
    pub fn new(
        db: Db,
        current: ServerUrl,
        theme: ThemeChoice,
        footer: AnyView,
        cx: &mut Context<Self>,
    ) -> Self {
        let load = cx.background_spawn(async move { store::saved(&db) });
        let load = cx.spawn(async move |this, cx| {
            if let Ok(servers) = load.await {
                this.update(cx, |this, cx| {
                    this.servers = servers;
                    cx.notify();
                })
                .ok();
            }
        });
        Self {
            current,
            footer,
            section: SettingsSection::Appearance,
            theme,
            servers: Vec::new(),
            focus_handle: cx.focus_handle(),
            _load: load,
            _compatibility: compatibility::observe(cx),
        }
    }

    pub fn section(&self) -> SettingsSection {
        self.section
    }

    /// Shows `section` and moves the keyboard into it, as following a link
    /// does.
    pub fn show(&mut self, section: SettingsSection, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    fn set_theme(&mut self, choice: ThemeChoice, cx: &mut Context<Self>) {
        self.theme = choice;
        cx.emit(SettingsEvent::SetTheme(choice));
        cx.notify();
    }

    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = SettingsSection::ALL
            .into_iter()
            .map(|section| self.render_nav_item(section, cx))
            .collect::<Vec<_>>();
        let theme = cx.theme();
        let height = window.viewport_size().height;
        let back = Button::new("settings-back")
            .ghost()
            .h(px(NAV_ROW_HEIGHT))
            .px_2()
            .rounded(ButtonRounded::Size(px(CONTROL_RADIUS)))
            .text_color(theme.muted_foreground)
            .accessibility_label(shared(t!("settings.back")))
            .child(ui_icon(Icon::new(l10n::back_arrow(cx))))
            .child(shared(t!("settings.back")))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Back)));
        sidebar_frame("settings-sidebar", height, px(0.), cx)
            .child(
                l10n::row(cx)
                    .flex_shrink_0()
                    .items_center()
                    .px_3()
                    .pt_3()
                    .child(back),
            )
            .child(
                v_flex()
                    .id("settings-nav")
                    .test_support()
                    .role(Role::Navigation)
                    .aria_label(shared(t!("settings.title")))
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .py_3()
                    .child(
                        l10n::row(cx)
                            .h(px(NAV_ROW_HEIGHT))
                            .items_center()
                            .px_2()
                            .text_size(px(13.))
                            .text_color(theme.muted_foreground)
                            .child(shared(t!("settings.general_group"))),
                    )
                    .child(v_flex().mt_1().gap(px(1.)).children(items)),
            )
            .child(self.footer.clone())
    }

    fn render_nav_item(&self, section: SettingsSection, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let active = self.section == section;
        let (foreground, icon_color) = if active {
            (theme.primary, theme.primary)
        } else {
            (theme.sidebar_foreground, theme.muted_foreground)
        };
        let active_bg = AppColors::of(cx).settings_nav_active;
        Button::new(section.id())
            .ghost()
            .selected(active)
            .w_full()
            .h(px(NAV_ROW_HEIGHT))
            .px_2()
            .rounded(ButtonRounded::Size(px(CONTROL_RADIUS)))
            .text_color(foreground)
            .when(active, |button| button.bg(active_bg))
            .accessibility_label(section.title())
            .child(ui_icon(section.icon()).text_color(icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_start(cx)
                    .truncate()
                    .child(section.title()),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.show(section, window, cx)))
            .into_any_element()
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (foreground, muted, background, tray, radius) = (
            theme.foreground,
            theme.muted_foreground,
            theme.background,
            theme.muted,
            theme.radius,
        );
        let button_bg = AppColors::of(cx).settings_button;
        let current = self.theme;
        let choices = ThemeChoice::ALL.map(|choice| {
            let checked = choice == current;
            Toggle::new(theme_choice_id(choice))
                .checked(checked)
                .size(px(MODE_CHOICE_SIZE))
                .rounded(px(CONTROL_RADIUS))
                .tooltip(theme_label(choice))
                .text_color(if checked { foreground } else { muted })
                .when(checked, |toggle| toggle.bg(background))
                .child(theme_icon(choice).size(px(CONTROL_ICON_SIZE)))
        });
        let mode = ToggleGroup::new("theme-mode")
            .single()
            .gap(px(MODE_TRAY_INSET))
            .p(px(MODE_TRAY_INSET))
            .rounded(radius)
            .bg(tray)
            .children(choices)
            .on_click(cx.listener(|this, checks: &Vec<bool>, _, cx| {
                if let Some(index) = checks.iter().position(|checked| *checked) {
                    this.set_theme(ThemeChoice::ALL[index], cx);
                }
            }));
        let terminal_current = TerminalTheme::get(cx);
        let terminal_choices = TerminalTheme::ALL.map(|choice| {
            let checked = choice == terminal_current;
            Toggle::new(terminal_theme_id(choice))
                .checked(checked)
                .size(px(MODE_CHOICE_SIZE))
                .rounded(px(CONTROL_RADIUS))
                .tooltip(terminal_theme_label(choice))
                .text_color(if checked { foreground } else { muted })
                .when(checked, |toggle| toggle.bg(background))
                .child(terminal_theme_icon(choice).size(px(CONTROL_ICON_SIZE)))
        });
        let terminal_mode = ToggleGroup::new("terminal-theme")
            .single()
            .gap(px(MODE_TRAY_INSET))
            .p(px(MODE_TRAY_INSET))
            .rounded(radius)
            .bg(tray)
            .children(terminal_choices)
            .on_click(cx.listener(|_, checks: &Vec<bool>, _, cx| {
                if let Some(index) = checks.iter().position(|checked| *checked) {
                    cx.set_global(TerminalTheme::ALL[index]);
                    cx.notify();
                }
            }));
        let view_current = TranscriptView::get(cx);
        let view_choices = TranscriptView::ALL.map(|choice| {
            let checked = choice == view_current;
            Toggle::new(transcript_view_id(choice))
                .checked(checked)
                .h(px(MODE_CHOICE_SIZE))
                .px_2()
                .rounded(px(CONTROL_RADIUS))
                .text_color(if checked { foreground } else { muted })
                .when(checked, |toggle| toggle.bg(background))
                .child(
                    l10n::row(cx)
                        .items_center()
                        .gap_1p5()
                        .text_size(px(13.))
                        .child(transcript_view_icon(choice).size(px(CONTROL_ICON_SIZE)))
                        .child(transcript_view_label(choice)),
                )
        });
        let default_view = ToggleGroup::new("transcript-view-default")
            .single()
            .gap(px(MODE_TRAY_INSET))
            .p(px(MODE_TRAY_INSET))
            .rounded(radius)
            .bg(tray)
            .children(view_choices)
            .on_click(cx.listener(|_, checks: &Vec<bool>, _, cx| {
                if let Some(index) = checks.iter().position(|checked| *checked) {
                    cx.set_global(TranscriptView::ALL[index]);
                    cx.notify();
                }
            }));
        let language = Language::current();
        let focus = self.focus_handle.clone();
        let language_menu = Button::new("settings-language")
            .outline()
            .h(px(ROW_BUTTON_HEIGHT))
            .px(px(10.))
            .rounded(ButtonRounded::Size(px(CONTROL_RADIUS)))
            .bg(button_bg)
            .text_color(foreground)
            .label(language.name())
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                LANGUAGES
                    .iter()
                    .fold(menu.action_context(focus.clone()), |menu, &choice| {
                        menu.menu_with_check(
                            choice.name(),
                            choice == language,
                            Box::new(ChooseLanguage(choice)),
                        )
                    })
            });
        vec![
            group(
                t!("settings.theme_group"),
                vec![
                    setting_row(
                        t!("settings.mode"),
                        Some(t!("settings.mode_description")),
                        mode.into_any_element(),
                        cx,
                    ),
                    setting_row(
                        t!("settings.terminal_theme"),
                        Some(t!("settings.terminal_theme_description")),
                        terminal_mode.into_any_element(),
                        cx,
                    ),
                ],
                cx,
            ),
            group(
                t!("settings.chat_defaults_group"),
                vec![setting_row(
                    t!("settings.transcript_view"),
                    Some(t!("settings.transcript_view_description")),
                    default_view.into_any_element(),
                    cx,
                )],
                cx,
            ),
            group(
                t!("settings.language_group"),
                vec![setting_row(
                    t!("settings.language"),
                    Some(t!("settings.language_description")),
                    language_menu.into_any_element(),
                    cx,
                )],
                cx,
            ),
        ]
    }

    fn render_general(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let foreground = cx.theme().foreground;
        let button_bg = AppColors::of(cx).settings_button;
        let current = TerminalClipboard::get(self.current.as_str(), cx);
        let focus = self.focus_handle.clone();
        let copy_menu = Button::new("settings-terminal-clipboard")
            .outline()
            .h(px(ROW_BUTTON_HEIGHT))
            .px(px(10.))
            .rounded(ButtonRounded::Size(px(CONTROL_RADIUS)))
            .bg(button_bg)
            .text_color(foreground)
            .label(copy_label(current))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                CopyPreference::ALL.iter().fold(
                    menu.action_context(focus.clone()),
                    |menu, &choice| {
                        menu.menu_with_check(
                            copy_label(choice),
                            choice == current,
                            Box::new(ChooseCopy(choice)),
                        )
                    },
                )
            });
        vec![group(
            t!("settings.terminal_group"),
            vec![setting_row(
                t!("settings.terminal_clipboard"),
                Some(t!("settings.terminal_clipboard_description")),
                copy_menu.into_any_element(),
                cx,
            )],
            cx,
        )]
    }

    fn render_servers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let button_bg = AppColors::of(cx).settings_button;
        let rows = self
            .servers
            .iter()
            .map(|saved| {
                let url = saved.url().clone();
                let host = url.authority();
                let label = saved.label();
                let found = compatibility::of(&url, cx).and_then(compatibility::summary);
                let (title, meta) = match (saved.server_name(), found) {
                    (Some(name), Some(found)) => {
                        (shared(name), Some(shared(format!("{host} · {found}"))))
                    }
                    (Some(name), None) => (shared(name), Some(shared(host))),
                    (None, found) => (shared(host), found),
                };
                let trailing = if url == self.current {
                    div()
                        .id("server-connected")
                        .test_support()
                        .flex_shrink_0()
                        .text_size(px(13.))
                        .line_height(px(16.9))
                        .text_color(muted)
                        .child(shared(t!("settings.connected")))
                        .into_any_element()
                } else {
                    let target = url.clone();
                    Button::new(ElementId::from(SharedString::from(format!(
                        "switch-server:{url}"
                    ))))
                    .outline()
                    .flex_shrink_0()
                    .h(px(ROW_BUTTON_HEIGHT))
                    .px(px(10.))
                    .rounded(ButtonRounded::Size(px(CONTROL_RADIUS)))
                    .bg(button_bg)
                    .text_color(foreground)
                    .label(shared(t!("settings.switch")))
                    .accessibility_label(shared(t!("settings.switch_to", label = label)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::Switch(target.clone()))
                    }))
                    .into_any_element()
                };
                div()
                    .id(ElementId::from(SharedString::from(format!(
                        "saved-server:{url}"
                    ))))
                    .test_support()
                    .role(Role::Group)
                    .aria_label(label)
                    .child(row_layout(
                        title,
                        meta.map(|meta| {
                            (
                                ElementId::from(SharedString::from(format!("server-meta:{url}"))),
                                meta,
                            )
                        }),
                        trailing,
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();
        let new_server = Button::new("connect-to-new-server")
            .outline()
            .h(px(ROW_BUTTON_HEIGHT))
            .px(px(10.))
            .rounded(ButtonRounded::Size(px(CONTROL_RADIUS)))
            .bg(button_bg)
            .text_color(foreground)
            .accessibility_label(shared(t!("settings.connect_to_new_server")))
            .child(
                l10n::row(cx)
                    .items_center()
                    .gap(px(ICON_LABEL_GAP))
                    .child(ui_icon(Icon::new(IconName::Plus)))
                    .child(shared(t!("settings.connect_to_new_server"))),
            )
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ConnectToNewServer)));
        vec![
            group(t!("settings.saved_servers"), rows, cx),
            group(
                t!("settings.add_server"),
                vec![setting_row(
                    t!("settings.new_server"),
                    Some(t!("settings.new_server_description")),
                    new_server.into_any_element(),
                    cx,
                )],
                cx,
            ),
        ]
    }

    fn render_content(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self.section;
        let groups = match section {
            SettingsSection::General => self.render_general(cx),
            SettingsSection::Appearance => self.render_appearance(cx),
            SettingsSection::Servers => self.render_servers(cx),
        };
        let theme = cx.theme();
        let (foreground, muted, dark) = (theme.foreground, theme.muted_foreground, theme.is_dark());
        let page = div()
            .id("settings-content")
            .test_support()
            .size_full()
            .track_focus(&self.focus_handle)
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .id(match section {
                        SettingsSection::General => "settings-general",
                        SettingsSection::Appearance => "settings-appearance",
                        SettingsSection::Servers => "settings-servers",
                    })
                    .test_support()
                    .w_full()
                    .max_w(px(PAGE_MAX_WIDTH))
                    .mx_auto()
                    .px(px(PAGE_INSET_X))
                    .py(px(PAGE_INSET_Y))
                    .text_color(foreground)
                    .child(
                        div()
                            .id("settings-page-title")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(section.title())
                            .text_start(cx)
                            .text_size(px(24.))
                            .line_height(px(32.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(section.title()),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_start(cx)
                            .text_size(px(13.))
                            .line_height(px(16.9))
                            .text_color(muted)
                            .child(section.description()),
                    )
                    .children(groups),
            );
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(dark, |this| {
                this.child(
                    img(assets::CENTER_GLOW)
                        .object_fit(ObjectFit::Fill)
                        .absolute()
                        .inset_0()
                        .size_full(),
                )
            })
            .child(page)
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        l10n::row(cx)
            .id("settings-page")
            .test_support()
            .on_action(cx.listener(|_, action: &ChooseLanguage, _, cx| {
                cx.emit(SettingsEvent::SetLanguage(action.0))
            }))
            .on_action(cx.listener(|this, action: &ChooseCopy, _, cx| {
                TerminalClipboard::set(this.current.as_str(), action.0, cx);
                cx.notify();
            }))
            .size_full()
            .min_h_0()
            .items_start()
            .bg(cx.theme().background)
            .child(self.render_sidebar(window, cx))
            .child(self.render_content(cx))
    }
}

/// A titled group of rows on one card (`SettingsSection` in the official
/// Settings page).
fn group(title: impl Into<String>, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let divider = theme.border;
    v_flex()
        .mt_6()
        .child(
            div()
                .text_start(cx)
                .text_size(px(14.))
                .line_height(px(22.4))
                .font_weight(FontWeight::MEDIUM)
                .child(shared(title.into())),
        )
        .child(
            v_flex()
                .mt_3()
                .p_4()
                .rounded(px(CARD_RADIUS))
                .border_1()
                .border_color(colors.settings_card_border)
                .bg(colors.settings_card)
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    div()
                        .when(index > 0, |row| {
                            row.mt_4().pt_4().border_t_1().border_color(divider)
                        })
                        .child(row)
                })),
        )
        .into_any_element()
}

/// One setting: its title and help on the reading start side, its control
/// at the end, centred on each other.
fn setting_row(
    title: impl Into<String>,
    description: Option<impl Into<String>>,
    control: AnyElement,
    cx: &App,
) -> AnyElement {
    let title = shared(title.into());
    let description = description.map(|description| {
        let id = ElementId::from(SharedString::from(format!("setting-help:{title}")));
        (id, shared(description.into()))
    });
    row_layout(title, description, control, cx)
}

fn row_layout(
    title: SharedString,
    meta: Option<(ElementId, SharedString)>,
    trailing: AnyElement,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    l10n::row(cx)
        .w_full()
        .items_start()
        .justify_between()
        .gap_6()
        .child(
            l10n::align_start(v_flex(), cx)
                .flex_1()
                .min_w_0()
                .text_start(cx)
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(22.4))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .children(meta.map(|(id, meta)| {
                    div()
                        .id(id)
                        .test_support()
                        .aria_label(meta.clone())
                        .text_size(px(13.))
                        .line_height(px(16.9))
                        .text_color(muted)
                        .child(meta)
                })),
        )
        .child(trailing)
        .into_any_element()
}

/// A 14 px glyph centred in the 16 px slot of the official `ui-icon`.
fn ui_icon(icon: Icon) -> Icon {
    icon.size(px(NAV_ICON_SIZE))
        .m(px((16. - NAV_ICON_SIZE) / 2.))
}

fn theme_choice_id(choice: ThemeChoice) -> &'static str {
    match choice {
        ThemeChoice::System => "theme-system",
        ThemeChoice::Light => "theme-light",
        ThemeChoice::Dark => "theme-dark",
    }
}

fn theme_label(choice: ThemeChoice) -> SharedString {
    shared(match choice {
        ThemeChoice::System => t!("theme.system"),
        ThemeChoice::Light => t!("theme.light"),
        ThemeChoice::Dark => t!("theme.dark"),
    })
}

fn theme_icon(choice: ThemeChoice) -> Icon {
    match choice {
        ThemeChoice::System => Icon::default().path(assets::MONITOR),
        ThemeChoice::Light => Icon::new(IconName::Sun),
        ThemeChoice::Dark => Icon::new(IconName::Moon),
    }
}

fn terminal_theme_id(choice: TerminalTheme) -> &'static str {
    match choice {
        TerminalTheme::Auto => "terminal-theme-auto",
        TerminalTheme::Light => "terminal-theme-light",
        TerminalTheme::Dark => "terminal-theme-dark",
    }
}

fn terminal_theme_label(choice: TerminalTheme) -> SharedString {
    shared(match choice {
        TerminalTheme::Auto => t!("settings.terminal_theme_auto"),
        TerminalTheme::Light => t!("theme.light"),
        TerminalTheme::Dark => t!("theme.dark"),
    })
}

fn terminal_theme_icon(choice: TerminalTheme) -> Icon {
    match choice {
        TerminalTheme::Auto => Icon::default().path(assets::MONITOR),
        TerminalTheme::Light => Icon::new(IconName::Sun),
        TerminalTheme::Dark => Icon::new(IconName::Moon),
    }
}

fn transcript_view_id(choice: TranscriptView) -> &'static str {
    match choice {
        TranscriptView::Chat => "transcript-view-default-chat",
        TranscriptView::Terminal => "transcript-view-default-terminal",
    }
}

fn transcript_view_label(choice: TranscriptView) -> SharedString {
    shared(match choice {
        TranscriptView::Chat => t!("settings.transcript_view_chat"),
        TranscriptView::Terminal => t!("settings.transcript_view_terminal"),
    })
}

fn transcript_view_icon(choice: TranscriptView) -> Icon {
    match choice {
        TranscriptView::Chat => crate::sessions::lucide("messages-square"),
        TranscriptView::Terminal => crate::sessions::lucide("terminal"),
    }
}

fn copy_label(choice: CopyPreference) -> SharedString {
    shared(match choice {
        CopyPreference::Ask => t!("settings.copy_ask"),
        CopyPreference::Allow => t!("settings.copy_allow"),
        CopyPreference::Block => t!("settings.copy_block"),
    })
}
