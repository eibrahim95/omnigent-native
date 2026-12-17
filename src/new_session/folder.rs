//! The folder dialog: browses the selected host's filesystem for the new
//! session's working directory (`WorkspacePicker`,
//! `components/WorkspacePicker.tsx`).

use gpui_kit::base::{A11yDisabledExt as _, LogicalStyledExt as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, BoxShadow, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, point, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::model::{
    basename, breadcrumbs, home_of, is_navigable, listing, listing_filter, normalize_typed_path,
    parent_of,
};
use crate::l10n;
use crate::server::wire::DirectoryEntry;
use crate::server::{Directory, RequestError};
use crate::sessions::{LoadError, SessionSource, lucide};
use crate::shared;
use crate::sign_in::SignInEnded;
use crate::theme::AppColors;

/// The picker's card (`h-[600px] w-[800px] rounded-[20px]`), centred in
/// the dialog's frame.
const CARD_WIDTH: f32 = 800.;
const CARD_HEIGHT: f32 = 600.;
const CARD_RADIUS: f32 = 20.;
/// The frame's room around the card: the dialog is 1024 wide and two
/// pixels taller than the card.
const FRAME_INSET: f32 = 1.;
/// The header (`h-12 border-b px-3`) and its 32 px icon buttons.
const HEADER_HEIGHT: f32 = 48.;
const HEADER_INSET: f32 = 12.;
const ICON_BUTTON: f32 = 32.;
/// The search row (`p-2`) and its field (`h-8`).
const SEARCH_PADDING: f32 = 8.;
const FIELD_HEIGHT: f32 = 32.;
/// A listed entry (`px-2 py-[3px]`, on the 22.4 px line).
const ROW_HEIGHT: f32 = 29.;
const LIST_INSET: f32 = 8.;
const LIST_TOP: f32 = 7.;
/// The footer (`min-h-16 px-5`) and its buttons (`h-8`).
const FOOTER_HEIGHT: f32 = 64.;
const FOOTER_INSET: f32 = 20.;
const BUTTON_HEIGHT: f32 = 32.;
const TEXT: f32 = 14.;
const LINE: f32 = 22.4;

pub enum FolderPickerEvent {
    Confirmed(String),
    Cancelled,
    SignInEnded(Box<SignInEnded>),
}

/// The open folder's listing.
enum Listing {
    Loading,
    Ready(Directory),
    /// The listing was refused, with what to say.
    Failed(String),
}

pub struct FolderPicker {
    source: SessionSource,
    host: String,
    /// The folder shown: an absolute path, or `""` for the home folder
    /// before the listing names it.
    current: String,
    home: Option<String>,
    listing: Listing,
    search: Entity<InputState>,
    show_hidden: bool,
    by_modified: bool,
    focus: FocusHandle,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FolderPickerEvent> for FolderPicker {}

impl Focusable for FolderPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }
}

impl FolderPicker {
    /// The dialog on `host`, at `start`, or its home folder when `start`
    /// is not an absolute path.
    pub fn new(
        source: SessionSource,
        host: String,
        start: String,
        home: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(shared(t!("new_session.folder.search")))
        });
        let subscriptions = vec![cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.enter(window, cx),
                _ => {}
            },
        )];
        let current = if is_navigable(&start) {
            normalize_typed_path(&start, home.as_deref()).unwrap_or_default()
        } else {
            String::new()
        };
        let mut picker = Self {
            source,
            host,
            current,
            home,
            listing: Listing::Loading,
            search,
            show_hidden: false,
            by_modified: false,
            focus: cx.focus_handle(),
            _load: None,
            _subscriptions: subscriptions,
        };
        picker.load(cx);
        picker
    }

    pub fn current(&self) -> &str {
        &self.current
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.listing = Listing::Loading;
        let (source, host, path) = (self.source.clone(), self.host.clone(), self.current.clone());
        let read = cx.background_spawn(async move { source.host_directory(&host, &path) });
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(directory) => {
                        if this.current.is_empty()
                            && let Some(home) = home_of(&directory.entries)
                        {
                            this.home = Some(home.clone());
                            this.current = home;
                        }
                        this.listing = Listing::Ready(directory);
                    }
                    Err(LoadError::Ended(ended)) => cx.emit(FolderPickerEvent::SignInEnded(ended)),
                    Err(LoadError::Request(error)) => {
                        this.listing = Listing::Failed(this.refusal(&error));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// What a refused listing says (`WorkspacePicker.tsx:560-585`).
    fn refusal(&self, error: &RequestError) -> String {
        if error.is_not_found() {
            return if self.current.is_empty() {
                t!("new_session.folder.missing_home").to_string()
            } else {
                t!("new_session.folder.missing", path = self.current).to_string()
            };
        }
        match error {
            RequestError::Api(api) if !api.message.is_empty() => api.message.clone(),
            RequestError::Api(api) => failed(&api.status),
            RequestError::Status(status) => failed(status),
            other => LoadError::Request(other.clone()).message(),
        }
    }

    fn navigate(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.current = path;
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.load(cx);
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = parent_of(&self.current) {
            self.navigate(parent, window, cx);
        }
    }

    fn filter(&self, cx: &App) -> Option<String> {
        let typed = self.search.read(cx).value().to_string();
        listing_filter(&typed, &self.current, self.home.as_deref())
    }

    fn shown(&self, cx: &App) -> Vec<DirectoryEntry> {
        match &self.listing {
            Listing::Ready(directory) => listing(
                &directory.entries,
                self.filter(cx).as_deref(),
                self.show_hidden,
                self.by_modified,
            ),
            _ => Vec::new(),
        }
    }

    /// Enter in the search field: a typed path opens; a search opens the
    /// first folder it matches (`WorkspacePicker.tsx:700-735`).
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.search.read(cx).value().trim().to_owned();
        if self.filter(cx).is_some()
            && let Some(entry) = self
                .shown(cx)
                .into_iter()
                .find(DirectoryEntry::is_directory)
        {
            self.navigate(entry.path, window, cx);
            return;
        }
        if is_navigable(&typed)
            && let Some(path) = normalize_typed_path(&typed, self.home.as_deref())
        {
            self.navigate(path, window, cx);
        }
    }

    fn can_confirm(&self) -> bool {
        matches!(self.listing, Listing::Ready(_)) && !self.current.is_empty()
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.can_confirm() {
            cx.emit(FolderPickerEvent::Confirmed(self.current.clone()));
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (fg, muted_fg) = (theme.foreground, theme.muted_foreground);
        let icon_button = |id: &'static str, icon: Icon, label: SharedString| {
            Button::new(id)
                .ghost()
                .size(px(ICON_BUTTON))
                .rounded(px(8.))
                .icon(icon.size(px(16.)))
                .text_color(muted_fg)
                .accessibility_label(label.clone())
                .tooltip(label)
        };
        let crumbs = breadcrumbs(&self.current, self.home.as_deref());
        let last = crumbs.len().saturating_sub(1);
        let trail = crumbs.into_iter().enumerate().flat_map(|(at, crumb)| {
            let separator = (at > 0 || crumb.label != "/")
                .then(|| div().text_color(muted_fg).child("/").into_any_element());
            let is_root = crumb.label == "/";
            let current = at == last;
            let path = crumb.path.clone();
            let item = (!is_root || current).then(|| {
                div()
                    .id(ElementId::Name(format!("folder-crumb-{at}").into()))
                    .test_support()
                    .role(Role::Link)
                    .aria_label(shared(crumb.label.clone()))
                    .px(px(2.))
                    .rounded(px(4.))
                    .when(current, |item| {
                        item.font_weight(FontWeight::MEDIUM).text_color(fg)
                    })
                    .when(!current, |item| {
                        item.text_color(muted_fg)
                            .cursor_pointer()
                            .hover(move |item| item.text_color(fg))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.navigate(path.clone(), window, cx)
                    }))
                    .child(crumb.label.clone())
                    .into_any_element()
            });
            separator.into_iter().chain(item)
        });
        let trail: Vec<AnyElement> = trail.collect();
        let hidden_label = if self.show_hidden {
            t!("new_session.folder.hide_hidden")
        } else {
            t!("new_session.folder.show_hidden")
        };
        let sort_label = if self.by_modified {
            t!("new_session.folder.sort_by_name")
        } else {
            t!("new_session.folder.sort_by_date")
        };
        l10n::row(cx)
            .id("folder-header")
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(HEADER_INSET))
            .gap(px(8.))
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                icon_button(
                    "folder-up",
                    lucide("corner-left-up"),
                    shared(t!("new_session.folder.up")),
                )
                .disabled(parent_of(&self.current).is_none())
                .on_click(cx.listener(|this, _, window, cx| this.up(window, cx))),
            )
            .child(
                l10n::row(cx)
                    .id("folder-breadcrumbs")
                    .test_support()
                    .role(Role::Navigation)
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(TEXT))
                    .line_height(px(20.))
                    .children(trail),
            )
            .child(
                l10n::row(cx)
                    .gap(px(1.))
                    .items_center()
                    .child(
                        icon_button(
                            "folder-new",
                            lucide("folder-plus"),
                            shared(t!("new_session.folder.new_folder")),
                        )
                        .disabled(true)
                        .opacity(0.5),
                    )
                    .child(
                        icon_button(
                            "folder-hidden",
                            Icon::new(if self.show_hidden {
                                IconName::Eye
                            } else {
                                IconName::EyeOff
                            }),
                            shared(hidden_label),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_hidden = !this.show_hidden;
                            cx.notify();
                        })),
                    )
                    .child(
                        icon_button(
                            "folder-sort",
                            lucide(if self.by_modified {
                                "clock-arrow-down"
                            } else {
                                "arrow-down-a-z"
                            }),
                            shared(sort_label),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.by_modified = !this.by_modified;
                            cx.notify();
                        })),
                    )
                    .child(
                        icon_button(
                            "folder-refresh",
                            Icon::new(IconName::RefreshCw),
                            shared(t!("new_session.folder.refresh")),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                    )
                    .child(
                        icon_button(
                            "folder-close",
                            Icon::new(IconName::Close),
                            shared(t!("new_session.folder.close")),
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FolderPickerEvent::Cancelled))),
                    ),
            )
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted_fg) = (theme.foreground, theme.muted_foreground);
        let hover = crate::menu::highlight(cx);
        let note = |id: &'static str, text: String| {
            div()
                .id(id)
                .test_support()
                .role(Role::Status)
                .aria_label(shared(text.clone()))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(TEXT))
                .line_height(px(LINE))
                .text_color(muted_fg)
                .text_start(cx)
                .child(text)
                .into_any_element()
        };
        let body: Vec<AnyElement> = match &self.listing {
            Listing::Loading => vec![note(
                "folder-loading",
                t!("new_session.folder.loading").to_string(),
            )],
            Listing::Failed(why) => vec![note("folder-error", why.clone())],
            Listing::Ready(directory) => {
                let shown = self.shown(cx);
                let mut rows: Vec<AnyElement> = if shown.is_empty() {
                    let empty = if self.filter(cx).is_some() {
                        t!("new_session.folder.no_match")
                    } else {
                        t!("new_session.folder.empty")
                    };
                    vec![note("folder-empty", empty.to_string())]
                } else {
                    shown
                        .into_iter()
                        .map(|entry| {
                            let directory = entry.is_directory();
                            let path = entry.path.clone();
                            l10n::row(cx)
                                .id(ElementId::Name(
                                    format!("folder-entry-{}", entry.name).into(),
                                ))
                                .test_support()
                                .role(Role::ListItem)
                                .aria_label(shared(entry.name.clone()))
                                .h(px(ROW_HEIGHT))
                                .flex_shrink_0()
                                .px(px(8.))
                                .gap(px(8.))
                                .items_center()
                                .rounded(px(6.))
                                .text_size(px(TEXT))
                                .line_height(px(LINE))
                                .text_color(if directory { fg } else { muted_fg })
                                .when(directory, |row| {
                                    row.cursor_pointer()
                                        .hover(move |row| row.bg(hover))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.navigate(path.clone(), window, cx)
                                        }))
                                })
                                .when(!directory, |row| row.opacity(0.6))
                                .child(
                                    Icon::new(if directory {
                                        IconName::Folder
                                    } else {
                                        IconName::File
                                    })
                                    .size(px(16.))
                                    .text_color(muted_fg)
                                    .flex_shrink_0(),
                                )
                                .child(div().flex_1().min_w_0().truncate().child(entry.name))
                                .when(directory, |row| {
                                    row.child(
                                        Icon::new(l10n::forward_icon(cx))
                                            .size(px(16.))
                                            .text_color(muted_fg)
                                            .flex_shrink_0(),
                                    )
                                })
                                .a11y_disabled(!directory)
                                .into_any_element()
                        })
                        .collect()
                };
                if directory.truncated {
                    rows.push(note(
                        "folder-truncated",
                        t!("new_session.folder.truncated").to_string(),
                    ));
                }
                rows
            }
        };
        v_flex()
            .id("folder-list")
            .test_support()
            .role(Role::List)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(LIST_INSET))
            .pt(px(LIST_TOP))
            .pb(px(LIST_INSET))
            .children(body)
            .into_any_element()
    }
}

/// `Couldn't list the directory (HTTP <code>).` for a status line such as
/// `502 Bad Gateway`.
fn failed(status: &str) -> String {
    let code = status.split_whitespace().next().unwrap_or(status);
    t!("new_session.folder.failed", status = code).to_string()
}

impl Render for FolderPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.render_header(cx);
        let list = self.render_list(cx);
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let confirmable = self.can_confirm();
        let name = basename(&self.current);
        div()
            .id("folder-picker")
            .test_support()
            .track_focus(&self.focus)
            .w_full()
            .py(px(FRAME_INSET))
            .flex()
            .justify_center()
            .child(
                v_flex()
                    .id("folder-card")
                    .test_support()
                    .role(Role::Dialog)
                    .aria_label(shared(t!("new_session.folder.title")))
                    .w(px(CARD_WIDTH))
                    .h(px(CARD_HEIGHT))
                    .overflow_hidden()
                    .rounded(px(CARD_RADIUS))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .text_color(theme.foreground)
                    .shadow(vec![BoxShadow {
                        color: colors.menu_shadow,
                        offset: point(px(0.), px(20.)),
                        blur_radius: px(25.),
                        spread_radius: px(-5.),
                        inset: false,
                    }])
                    .child(header)
                    .child(
                        div().flex_shrink_0().p(px(SEARCH_PADDING)).child(
                            l10n::row(cx)
                                .h(px(FIELD_HEIGHT))
                                .items_center()
                                .rounded(px(8.))
                                .border_1()
                                // The official field: transparent on the
                                // light card, the input tint on the dark one.
                                .border_color(theme.input)
                                .bg(colors.settings_button)
                                .ps(px(11.), cx)
                                .child(
                                    Input::new(&self.search)
                                        .id("folder-search")
                                        .aria_label(shared(t!("new_session.folder.search")))
                                        .prefix(
                                            Icon::new(IconName::Search)
                                                .size(px(16.))
                                                .text_color(theme.muted_foreground),
                                        )
                                        .appearance(false)
                                        .small()
                                        .text_size(px(TEXT))
                                        .flex_1()
                                        .p_0(),
                                ),
                        ),
                    )
                    .child(list)
                    .child(
                        l10n::row(cx)
                            .flex_shrink_0()
                            .min_h(px(FOOTER_HEIGHT))
                            .px(px(FOOTER_INSET))
                            .gap(px(8.))
                            .items_center()
                            .justify_end()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(
                                Button::new("folder-cancel")
                                    .outline()
                                    .bg(colors.settings_button)
                                    .border_color(colors.card_button_border)
                                    .h(px(BUTTON_HEIGHT))
                                    .px(px(10.))
                                    .label(shared(t!("new_session.folder.cancel")))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(FolderPickerEvent::Cancelled)
                                    })),
                            )
                            .child(
                                Button::new("folder-confirm")
                                    .primary()
                                    .h(px(BUTTON_HEIGHT))
                                    .px(px(10.))
                                    .label(shared(t!("new_session.folder.confirm")))
                                    .tooltip(shared(t!(
                                        "new_session.folder.confirm_title",
                                        name = name
                                    )))
                                    .disabled(!confirmable)
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                            ),
                    ),
            )
    }
}
