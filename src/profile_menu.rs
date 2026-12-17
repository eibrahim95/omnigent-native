//! The sidebar's account footer: the viewer and the server, which opens the
//! profile menu (Settings, the saved servers to switch to, Connect to new
//! server…), and the gear that opens Settings or, inside it, goes home, as
//! the official desktop shell draws them (`shell/SidebarServerPicker.tsx:197-370`).

use gpui_kit::base::{A11yDisabledExt as _, LogicalStyledExt as _, Selectable as _};
use gpui_kit::component::ElementExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    kbd::Kbd,
    v_flex,
};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, ClickEvent, Context, Div, ElementId, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, ParentElement as _,
    Pixels, Render, Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Task, TestSupportExt as _, Toggled, Window, anchored, deferred, div,
    prelude::FluentBuilder as _, px, transparent_black,
};
use rust_i18n::t;

use crate::{
    app::{GoHome, OpenSettings, SETTINGS_KEY},
    assets,
    connect::{EnteredServer, SavedServer, store},
    db::Db,
    l10n, menu,
    menu_bar::SignOutOfServer,
    server::ServerUrl,
    sessions::model::{viewer_initials, viewer_name},
    shared,
};

/// Switches to the saved server at the given URL through the usual connect
/// flow.
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = omnigent_native, no_json)]
pub struct SwitchServer(pub ServerUrl);

gpui_kit::actions!(
    omnigent_native,
    [
        /// Back to Connect, prefilled with the entered server.
        ConnectToNewServer
    ]
);

/// The menu's widest: `max-w-[min(20rem,…)]` of the 16 px root.
const MAX_WIDTH: f32 = 320.;
/// The trigger (`h-9`) and its avatar (`size-7`).
const TRIGGER_HEIGHT: f32 = 36.;
const AVATAR: f32 = 28.;
/// The `Recents` label: 13 px text on its 18 px line in `py-1`.
const LABEL_TEXT: f32 = 13.;
const LABEL_LINE: f32 = 18.;
/// A server's host under its name (`text-xs`, 12 px on a 16 px line).
const HOST_TEXT: f32 = 12.;
const HOST_LINE: f32 = 16.;
/// The current server's row, drawn at half strength as the official app
/// shows its disabled current row.
const CURRENT_OPACITY: f32 = 0.5;
/// The Settings shortcut's key caps after its label (`ml-auto pl-4`).
const SHORTCUT_GAP: f32 = 16.;

/// A server as the menu shows it: the name the server gives itself over
/// its host, or the host alone (`ServerLabel`, `:55-71`).
#[derive(Clone, Debug, PartialEq)]
struct ServerRow {
    url: ServerUrl,
    name: Option<String>,
}

impl ServerRow {
    fn host(&self) -> String {
        self.url.authority()
    }

    /// The name only when it says more than the host (`:186-187`).
    fn own_name(&self) -> Option<&str> {
        self.name
            .as_deref()
            .filter(|name| *name != self.host().as_str())
    }

    fn label(&self) -> SharedString {
        match self.own_name() {
            Some(name) => shared(t!("connect.named_server", name = name, host = self.host())),
            None => shared(self.host()),
        }
    }
}

impl From<&SavedServer> for ServerRow {
    fn from(saved: &SavedServer) -> Self {
        Self {
            url: saved.url().clone(),
            name: saved.server_name().map(str::to_owned),
        }
    }
}

/// The entered server, then the other saved servers, most recent first, at
/// most [`store::SHOWN_SERVERS`] in all.
fn recents(current: &ServerRow, saved: &[SavedServer]) -> Vec<ServerRow> {
    std::iter::once(current.clone())
        .chain(
            saved
                .iter()
                .filter(|saved| saved.url() != &current.url)
                .map(ServerRow::from),
        )
        .take(store::SHOWN_SERVERS)
        .collect()
}

/// A row of the open menu that can be picked.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Settings,
    Server(ServerUrl),
    ConnectToNewServer,
    SignOut,
}

impl Pick {
    fn action(&self) -> Box<dyn Action> {
        match self {
            Self::Settings => Box::new(OpenSettings),
            Self::Server(url) => Box::new(SwitchServer(url.clone())),
            Self::ConnectToNewServer => Box::new(ConnectToNewServer),
            Self::SignOut => Box::new(SignOutOfServer),
        }
    }
}

/// The account footer of the entered server, in the session sidebar and in
/// Settings alike.
pub struct ProfileMenu {
    db: Db,
    current: EnteredServer,
    action_context: FocusHandle,
    trigger_focus: FocusHandle,
    menu_focus: FocusHandle,
    saved: Vec<SavedServer>,
    /// `Some` while the menu is open, with the highlighted pick if any.
    open: Option<Option<usize>>,
    in_settings: bool,
    /// The server was signed in to through the app, so the menu ends in
    /// Sign out of <server> (`canSignOut`, `:179-181`).
    signed_in: bool,
    trigger_width: Pixels,
    _reload: Option<Task<()>>,
}

impl ProfileMenu {
    /// The footer of the entered `current` server, reading the saved servers
    /// from `db` and sending its commands to `action_context`.
    pub fn new(
        db: Db,
        current: EnteredServer,
        action_context: FocusHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            db,
            current,
            action_context,
            trigger_focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(),
            saved: Vec::new(),
            open: None,
            in_settings: false,
            signed_in: false,
            trigger_width: Pixels::ZERO,
            _reload: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Inside Settings the gear becomes the way home (`:364-369`).
    pub fn set_in_settings(&mut self, in_settings: bool, cx: &mut Context<Self>) {
        self.in_settings = in_settings;
        self.open = None;
        cx.notify();
    }

    pub fn set_signed_in(&mut self, signed_in: bool, cx: &mut Context<Self>) {
        if self.signed_in != signed_in {
            self.signed_in = signed_in;
            cx.notify();
        }
    }

    fn current_row(&self) -> ServerRow {
        ServerRow {
            url: self.current.url().clone(),
            name: self.current.server_name().map(str::to_owned),
        }
    }

    fn picks(&self) -> Vec<Pick> {
        std::iter::once(Pick::Settings)
            .chain(
                recents(&self.current_row(), &self.saved)
                    .into_iter()
                    .skip(1)
                    .map(|server| Pick::Server(server.url)),
            )
            .chain(std::iter::once(Pick::ConnectToNewServer))
            .chain(self.signed_in.then_some(Pick::SignOut))
            .collect()
    }

    /// Opens the menu with no row highlighted, from the pointer and the
    /// keyboard alike, as the design shows it; the arrows then move in.
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.close(window, cx);
            return;
        }
        self.open = Some(None);
        self.menu_focus.focus(window, cx);
        self.reload(cx);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.trigger_focus.focus(window, cx);
        cx.notify();
    }

    /// Reads the saved servers off the UI thread each time the menu opens
    /// (`:202-211`).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let db = self.db.clone();
        let read = cx.background_spawn(async move { store::saved(&db) });
        self._reload = Some(cx.spawn(async move |this, cx| {
            let Ok(saved) = read.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.saved = saved;
                let last = this.picks().len() - 1;
                if let Some(highlighted) = &mut this.open {
                    *highlighted = highlighted.map(|at| at.min(last));
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
        self.action_context.focus(window, cx);
        window.dispatch_action(pick.action(), cx);
    }

    fn highlight(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(highlighted) = &mut self.open
            && *highlighted != Some(at)
        {
            *highlighted = Some(at);
            cx.notify();
        }
    }

    /// The menu's keys, as Radix's menu takes them: the arrows, Home and End
    /// move the highlight, Enter or Space picks it, Escape and Tab close.
    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(highlighted) = self.open else {
            return;
        };
        let picks = self.picks();
        let last = picks.len() - 1;
        let next = match event.keystroke.key.as_str() {
            "down" => highlighted.map_or(0, |at| if at == last { 0 } else { at + 1 }),
            "up" => highlighted.map_or(last, |at| at.checked_sub(1).unwrap_or(last)),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                if let Some(pick) = highlighted.and_then(|at| picks.get(at)) {
                    self.pick(pick.clone(), window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "escape" | "tab" => {
                self.close(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.open = Some(Some(next));
        cx.stop_propagation();
        cx.notify();
    }

    /// The viewer's name, `Local user` on a single-user server (`:177`).
    fn viewer(&self) -> String {
        viewer_name(self.current.user_id())
            .map(str::to_owned)
            .unwrap_or_else(|| t!("sidebar.local_user").to_string())
    }

    fn render_trigger(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let name = self.viewer();
        let row = self.current_row();
        let host = row.own_name().map_or_else(|| row.host(), str::to_owned);
        let description = row.label();
        let open = self.open.is_some();
        let theme = cx.theme();
        // The official `data-[state=open]:bg-muted`: an open button paints its
        // custom variant's active colour at full strength, while the idle
        // colour is mixed toward transparent.
        let foreground = if open {
            theme.foreground
        } else {
            theme.muted_foreground
        };
        Button::new("user-footer")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(foreground)
                    .hover(menu::highlight(cx))
                    .active(theme.muted),
            )
            .open(open)
            .track_focus(&self.trigger_focus)
            .flex_1()
            .min_w_0()
            .h(px(TRIGGER_HEIGHT))
            .px_2()
            .py_1()
            .gap_2()
            .justify_start()
            .rounded(px(menu::ROW_RADIUS))
            .aria_expanded(open)
            .accessibility_label(shared(t!(
                "profile_menu.open",
                name = name.clone(),
                description = description.clone()
            )))
            .when(!open, |this| this.tooltip(description))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .size(px(AVATAR))
                    .rounded_full()
                    .items_center()
                    .justify_center()
                    .bg(theme.secondary)
                    .text_color(theme.secondary_foreground)
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(viewer_initials(self.current.user_id())),
            )
            .child(
                l10n::align_start(v_flex(), cx)
                    .flex_1()
                    .min_w_0()
                    .text_start(cx)
                    .child(
                        div()
                            .id("user-name")
                            .test_support()
                            .role(Role::Label)
                            .aria_label(shared(name.clone()))
                            .w_full()
                            .truncate()
                            .text_size(px(14.))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .child(
                        div()
                            .id("user-host")
                            .test_support()
                            .role(Role::Label)
                            .aria_label(shared(host.clone()))
                            .w_full()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .text_color(theme.muted_foreground)
                            .child(host),
                    ),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle(window, cx)))
    }

    /// The gear: Settings, or Home while Settings is open (`:364-369`).
    fn render_gear(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (icon, label, action): (Icon, SharedString, Box<dyn Action>) = if self.in_settings {
            (
                Icon::default().path(assets::HOUSE),
                shared(t!("sidebar.home")),
                Box::new(GoHome),
            )
        } else {
            (
                Icon::new(IconName::Settings),
                shared(t!("sidebar.settings")),
                Box::new(OpenSettings),
            )
        };
        let button = Button::new("sidebar-settings")
            .ghost()
            .size(px(TRIGGER_HEIGHT))
            .rounded(px(menu::ROW_RADIUS))
            .icon(icon.size(px(16.)))
            .text_color(cx.theme().muted_foreground)
            .accessibility_label(label.clone());
        let button = if self.in_settings {
            button.tooltip(label)
        } else {
            button.tooltip_with_action(label, &OpenSettings, None)
        };
        let context = self.action_context.clone();
        button.on_click(move |_, window, cx| {
            context.focus(window, cx);
            window.dispatch_action(action.boxed_clone(), cx);
        })
    }

    fn render_menu(
        &self,
        highlighted: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let recents = recents(&self.current_row(), &self.saved);
        let width = self.trigger_width.min(px(MAX_WIDTH));
        let settings = shared(t!("settings.title"));
        let connect = shared(t!("settings.connect_to_new_server"));
        let recents_label = shared(t!("profile_menu.recents"));
        let separator_height = 2. * menu::SEPARATOR_MARGIN + 1.;
        let mut rhythm = menu::Rhythm::default();
        let settings_height = rhythm.next(menu::ROW_HEIGHT, window);
        rhythm.next(separator_height, window);
        rhythm.next(2. * menu::ROW_PADDING + LABEL_LINE, window);
        let mut surface = menu::surface("profile-menu".into(), 0., cx)
            .min_w(width)
            .max_w(px(MAX_WIDTH))
            .track_focus(&self.menu_focus)
            .on_key_down(cx.listener(Self::menu_key))
            .child(
                self.row("profile-menu-settings".into(), Some(0), highlighted, cx)
                    .h(settings_height)
                    .test_support()
                    .aria_label(settings.clone())
                    .child(menu_icon(Icon::new(IconName::Settings), cx))
                    .child(settings)
                    .child(div().flex_1().min_w(px(SHORTCUT_GAP)))
                    .child(shortcut_chips(cx)),
            )
            .child(menu::separator(
                menu::SEPARATOR_MARGIN,
                menu::SEPARATOR_MARGIN,
                cx,
            ))
            .child(
                div()
                    .id("profile-menu-recents")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(recents_label.clone())
                    .flex_shrink_0()
                    .px(px(menu::ROW_INSET))
                    .py(px(menu::ROW_PADDING))
                    .text_size(px(LABEL_TEXT))
                    .line_height(px(LABEL_LINE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().muted_foreground)
                    .text_start(cx)
                    .child(recents_label),
            );
        for (index, server) in recents.iter().enumerate() {
            let id = SharedString::from(format!("profile-menu-server:{}", server.url));
            let lines = match server.own_name() {
                Some(_) => menu::ROW_HEIGHT + HOST_LINE,
                None => menu::ROW_HEIGHT,
            };
            let height = rhythm.next(lines, window);
            let row = if index == 0 {
                self.row(id.into(), None, highlighted, cx)
                    .h(height)
                    .test_support()
                    .aria_label(server.label())
                    .opacity(CURRENT_OPACITY)
                    .aria_toggled(Toggled::True)
                    .child(menu_icon(Icon::new(IconName::Check), cx))
                    .child(server_label(server, true, cx))
                    .a11y_disabled(true)
                    .into_any_element()
            } else {
                self.row(id.into(), Some(index), highlighted, cx)
                    .h(height)
                    .test_support()
                    .aria_label(server.label())
                    .child(div().flex_shrink_0().size(px(menu::ICON_BOX)))
                    .child(server_label(server, false, cx))
                    .into_any_element()
            };
            surface = surface.child(row);
        }
        rhythm.next(separator_height, window);
        let connect_height = rhythm.next(menu::ROW_HEIGHT, window);
        surface
            .child(menu::separator(
                menu::SEPARATOR_MARGIN,
                menu::SEPARATOR_MARGIN,
                cx,
            ))
            .child(
                self.row(
                    "profile-menu-connect".into(),
                    Some(recents.len()),
                    highlighted,
                    cx,
                )
                .h(connect_height)
                .test_support()
                .aria_label(connect.clone())
                .child(menu_icon(Icon::new(IconName::Plus), cx))
                .child(connect),
            )
            .when(self.signed_in, |surface| {
                let row = self.current_row();
                let host = row.own_name().map_or_else(|| row.host(), str::to_owned);
                let sign_out = shared(t!("profile_menu.sign_out", server = host));
                rhythm.next(separator_height, window);
                let sign_out_height = rhythm.next(menu::ROW_HEIGHT, window);
                surface
                    .child(menu::separator(
                        menu::SEPARATOR_MARGIN,
                        menu::SEPARATOR_MARGIN,
                        cx,
                    ))
                    .child(
                        self.row(
                            "profile-menu-sign-out".into(),
                            Some(recents.len() + 1),
                            highlighted,
                            cx,
                        )
                        .h(sign_out_height)
                        .test_support()
                        .aria_label(sign_out.clone())
                        .child(menu_icon(crate::sessions::lucide("log-out"), cx))
                        .child(div().min_w_0().truncate().child(sign_out)),
                    )
            })
    }

    /// One row of the menu; `at` is its place among the rows that can be
    /// picked (`picks`), `None` for the inert current server.
    fn row(
        &self,
        id: ElementId,
        at: Option<usize>,
        highlighted: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = menu::highlight(cx);
        l10n::row(cx)
            .id(id)
            .role(Role::MenuItem)
            .flex_shrink_0()
            .items_center()
            .gap(px(menu::ICON_GAP))
            .px(px(menu::ROW_INSET))
            .py(px(menu::ROW_PADDING))
            .rounded(px(menu::ROW_RADIUS))
            .text_size(px(menu::ROW_TEXT))
            .line_height(px(menu::ROW_LINE))
            .text_start(cx)
            .when_some(at, |this, at| this.aria_selected(highlighted == Some(at)))
            .when(at.is_some() && at == highlighted, |this| this.bg(hover))
            .when_some(at, |this, at| {
                this.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.highlight(at, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(pick) = this.picks().get(at).cloned() {
                        this.pick(pick, window, cx);
                    }
                }))
            })
    }
}

impl Render for ProfileMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rtl = l10n::is_rtl(cx);
        let open = self.open;
        let state = cx.entity().downgrade();
        l10n::row(cx)
            .id("sidebar-footer")
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .px_2()
            .pt_1()
            .pb_2()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(self.render_trigger(cx))
                    .on_prepaint(move |bounds, _, cx| {
                        state
                            .update(cx, |menu, _| menu.trigger_width = bounds.size.width)
                            .ok();
                    })
                    .when_some(open, |this, highlighted| {
                        this.child(menu::backdrop(
                            "profile-menu-backdrop",
                            window,
                            cx.listener(|this, _, window, cx| this.close(window, cx)),
                        ))
                        .child(
                            div()
                                .absolute()
                                .top(px(-menu::OFFSET))
                                .inset_s(px(0.), cx)
                                .size_0()
                                .child(
                                    deferred(
                                        anchored()
                                            .anchor(if rtl {
                                                gpui_kit::Anchor::BottomRight
                                            } else {
                                                gpui_kit::Anchor::BottomLeft
                                            })
                                            .snap_to_window_with_margin(px(4.))
                                            .child(self.render_menu(highlighted, window, cx)),
                                    )
                                    .with_priority(2),
                                ),
                        )
                    }),
            )
            .child(self.render_gear(cx))
    }
}

/// A row's 16 px icon, muted as the official `[&_svg]:text-muted-foreground`.
fn menu_icon(icon: Icon, cx: &App) -> Icon {
    icon.size(px(menu::ICON_BOX))
        .flex_shrink_0()
        .text_color(cx.theme().muted_foreground)
}

/// A server's host, or its name over its host in small muted text; the
/// current one in the medium weight (`ServerLabel`).
fn server_label(server: &ServerRow, current: bool, cx: &App) -> AnyElement {
    let weight = if current {
        FontWeight::MEDIUM
    } else {
        FontWeight::NORMAL
    };
    match server.own_name() {
        None => div()
            .min_w_0()
            .truncate()
            .font_weight(weight)
            .child(server.host())
            .into_any_element(),
        Some(name) => l10n::align_start(v_flex(), cx)
            .min_w_0()
            .child(div().truncate().font_weight(weight).child(name.to_owned()))
            .child(
                div()
                    .truncate()
                    .text_size(px(HOST_TEXT))
                    .line_height(px(HOST_LINE))
                    .text_color(cx.theme().muted_foreground)
                    .child(server.host()),
            )
            .into_any_element(),
    }
}

/// The Settings shortcut's keys at the end of its row, one chip each, drawn
/// as the official `CompactKbd` (`components/ui/kbd.tsx:5-13`). Its `<kbd>`
/// takes the browser's 13 px monospace face, as the design shows.
fn shortcut_chips(cx: &App) -> Div {
    l10n::row(cx)
        .flex_shrink_0()
        .gap_0p5()
        .children(shortcut_keys().into_iter().map(|key| key_chip(key, cx)))
}

/// One key as the official `CompactKbd` draws it: a 16 px chip in the
/// 13 px monospace face.
pub(crate) fn key_chip(key: impl Into<SharedString>, cx: &App) -> Kbd {
    let theme = cx.theme();
    Kbd::label(key)
        .flex()
        .items_center()
        .justify_center()
        .h(px(16.))
        .min_w(px(16.))
        .px_1()
        .py_0()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.border.opacity(0.8))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(13.))
}

/// The Settings shortcut's keys as the platform names them: `Ctrl`, `Alt`,
/// `,`.
fn shortcut_keys() -> Vec<String> {
    let Ok(keystroke) = Keystroke::parse(SETTINGS_KEY) else {
        return Vec::new();
    };
    let shown = Kbd::format(&keystroke);
    if cfg!(target_os = "macos") {
        shown.chars().map(String::from).collect()
    } else {
        shown.split('+').map(str::to_owned).collect()
    }
}
