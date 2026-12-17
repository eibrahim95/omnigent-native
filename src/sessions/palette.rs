//! The search palette: the official command palette's session search,
//! opened by the sidebar's search button and Ctrl+K (owner decision O3,
//! `shell/CommandPalette.tsx`, `shell/usePaletteSessionSearch.ts`). Sessions
//! are searched on the server, so a match far down the list is found as
//! readily as one on its first page.

use std::time::Duration;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Subscription, Task, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use rust_i18n::t;

use super::model::{self, Pages};
use super::source::{Fetched, LoadError, SessionSource};
use super::view::{SessionSidebar, lucide};
use crate::l10n;
use crate::server::SearchScope;
use crate::server::wire::{Project, SessionRow};
use crate::shared;
use crate::sign_in::SignInEnded;

/// How long typing settles before the palette searches (`DEBOUNCE_MS`).
pub const DEBOUNCE: Duration = Duration::from_millis(300);
/// The palette's width (`sm:max-w-2xl`).
pub const PALETTE_WIDTH: f32 = 672.;
/// The palette's corners (`rounded-xl`, 1.4 × the 8 px radius).
const RADIUS: f32 = 11.2;
/// The search field (`h-8! rounded-lg!`).
const FIELD_HEIGHT: f32 = 32.;
const FIELD_RADIUS: f32 = 8.;
/// The field's start padding before the search icon (`pl-2`).
const FIELD_START: f32 = 8.;
const FIELD_ICON: f32 = 16.;
/// GPUI Kit's gap between an input's prefix and its text (medium size).
const FIELD_ICON_GAP: f32 = 6.;
/// The results list's most height before it scrolls (`max-h-72`).
const LIST_MAX_HEIGHT: f32 = 288.;
/// Command and group padding (`p-1`).
const INSET: f32 = 4.;
/// A result's start padding, lining titles up with icon rows (`pl-6`).
const ITEM_START: f32 = 24.;
const ITEM_RADIUS: f32 = 8.;
const UI_TEXT: f32 = 14.;
const UI_LINE: f32 = 1.6;
const SMALL_TEXT: f32 = 13.;
const SMALL_LINE: f32 = 1.3;

/// The two search groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Title,
    Content,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum More {
    Idle,
    Fetching,
    Failed,
}

/// One list the palette reads: the recent sessions, or a search group.
enum Group {
    Idle,
    Loading,
    Loaded { pages: Pages, more: More },
    Failed,
}

impl Group {
    fn rows(&self) -> &[SessionRow] {
        match self {
            Self::Loaded { pages, .. } => pages.rows(),
            _ => &[],
        }
    }

    fn fetching(&self) -> bool {
        matches!(
            self,
            Self::Loading
                | Self::Loaded {
                    more: More::Fetching,
                    ..
                }
        )
    }

    fn failed(&self) -> bool {
        matches!(
            self,
            Self::Failed
                | Self::Loaded {
                    more: More::Failed,
                    ..
                }
        )
    }

    fn more_failed(&self) -> bool {
        matches!(
            self,
            Self::Loaded {
                more: More::Failed,
                ..
            }
        )
    }

    /// The group's `Show more` row: while the server has more and the last
    /// page did not fail (`renderShowMore`).
    fn show_more(&self) -> Option<bool> {
        match self {
            Self::Loaded { pages, more } if pages.next().is_some() && *more != More::Failed => {
                Some(*more == More::Fetching)
            }
            _ => None,
        }
    }
}

/// A row the selection can rest on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Session(Which, String),
    More(Which),
}

pub enum SearchPaletteEvent {
    /// The server no longer accepts the sign-in the palette searched with.
    SignInEnded(Box<SignInEnded>),
    /// A session was chosen: the shell closes the palette and opens it
    /// (`goToSession`, `CommandPalette.tsx:196-212`).
    Open(String),
}

pub struct SearchPalette {
    source: SessionSource,
    /// The sidebar's project folders, which name each result's project; kept
    /// up to date as the sidebar reads them.
    projects: Vec<Project>,
    input: Entity<InputState>,
    /// The query as typed.
    query: String,
    /// The query searched for, `DEBOUNCE` after the typing stopped.
    searched: String,
    /// Whether the server searches titles and content apart; `None` until
    /// `GET /v1/info` answers.
    scoped: Option<bool>,
    recent: Group,
    title: Group,
    content: Group,
    selected: Option<Item>,
    /// The selection follows the first row until the user moves it.
    moved: bool,
    scroll: ScrollHandle,
    _debounce: Option<Task<()>>,
    _scope_task: Option<Task<()>>,
    _recent_task: Option<Task<()>>,
    _title_task: Option<Task<()>>,
    _content_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SearchPaletteEvent> for SearchPalette {}

impl SearchPalette {
    pub fn new(
        sidebar: &Entity<SessionSidebar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (source, projects) = sidebar.read(cx).search_context();
        let scoped = sidebar.read(cx).searches_by_scope();
        let projects_read = cx.observe(sidebar, |this, sidebar, cx| {
            this.projects = sidebar.read(cx).search_context().1;
            cx.notify();
        });
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.typed(cx),
            InputEvent::PressEnter { .. } => this.confirm(cx),
            _ => {}
        });
        let mut palette = Self {
            source,
            projects,
            input,
            query: String::new(),
            searched: String::new(),
            scoped,
            recent: Group::Idle,
            title: Group::Idle,
            content: Group::Idle,
            selected: None,
            moved: false,
            scroll: ScrollHandle::new(),
            _debounce: None,
            _scope_task: None,
            _recent_task: None,
            _title_task: None,
            _content_task: None,
            _subscriptions: vec![subscription, projects_read],
        };
        palette.load_recent(cx);
        palette
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }

    fn searching(&self) -> bool {
        !self.searched.is_empty()
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        if query == self.query {
            return;
        }
        self.query = query.clone();
        let timer = cx.background_executor().timer(DEBOUNCE);
        self._debounce = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| this.search(query, cx)).ok();
        }));
        cx.notify();
    }

    /// Searches for `text` once typing has settled, or goes back to the
    /// recent sessions when it is empty.
    fn search(&mut self, text: String, cx: &mut Context<Self>) {
        if text == self.searched {
            return;
        }
        self.searched = text;
        self.moved = false;
        self.selected = None;
        self.title = Group::Idle;
        self.content = Group::Idle;
        self._title_task = None;
        self._content_task = None;
        self._scope_task = None;
        if self.searching() {
            self.title = Group::Loading;
            if self.scoped != Some(false) {
                self.content = Group::Loading;
            }
            self.start_search(cx);
        }
        cx.notify();
    }

    /// Reads the first page of each group once `GET /v1/info` has said, a
    /// single time per palette, whether the server searches by scope. An
    /// answer that does not come counts as no, as the official boot probe's
    /// failure does.
    fn start_search(&mut self, cx: &mut Context<Self>) {
        let Some(scoped) = self.scoped else {
            let source = self.source.clone();
            let probe = cx.background_spawn(async move { source.searches_by_scope() });
            self._scope_task = Some(cx.spawn(async move |this, cx| {
                let answer = probe.await;
                this.update(cx, |this, cx| {
                    match answer {
                        Err(LoadError::Ended(ended)) => {
                            this.title = Group::Failed;
                            this.content = Group::Idle;
                            cx.emit(SearchPaletteEvent::SignInEnded(ended));
                        }
                        answer => {
                            this.scoped = Some(answer.unwrap_or(false));
                            if this.searching() {
                                this.start_search(cx);
                            }
                        }
                    }
                    cx.notify();
                })
                .ok();
            }));
            return;
        };
        self.fetch(Which::Title, None, cx);
        if scoped {
            self.fetch(Which::Content, None, cx);
        } else {
            self.content = Group::Idle;
        }
    }

    fn load_recent(&mut self, cx: &mut Context<Self>) {
        self.recent = Group::Loading;
        let source = self.source.clone();
        let read = cx.background_spawn(async move { source.fetch(&model::recent_query()) });
        self._recent_task = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                this.recent = match result {
                    Ok(fetched) => Group::Loaded {
                        pages: Pages::first(fetched.page),
                        more: More::Idle,
                    },
                    Err(error) => {
                        if let LoadError::Ended(ended) = error {
                            cx.emit(SearchPaletteEvent::SignInEnded(ended));
                        }
                        Group::Failed
                    }
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Reads a page of `which` for the searched text: the first, or the
    /// one after `after`. A server that does not search by scope gets one
    /// request over titles and content together.
    fn fetch(&mut self, which: Which, after: Option<String>, cx: &mut Context<Self>) {
        let scope = match which {
            Which::Content => SearchScope::Content,
            Which::Title if self.scoped == Some(true) => SearchScope::Title,
            Which::Title => SearchScope::All,
        };
        let mut query = model::search_query(&self.searched, scope);
        if let Some(after) = after {
            query = query.after(after);
        }
        let source = self.source.clone();
        let read = cx.background_spawn(async move { source.fetch(&query) });
        let text = self.searched.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                if this.searched != text {
                    return;
                }
                if let Err(LoadError::Ended(ended)) = &result {
                    cx.emit(SearchPaletteEvent::SignInEnded(ended.clone()));
                }
                this.take(which, result);
                cx.notify();
            })
            .ok();
        });
        match which {
            Which::Title => self._title_task = Some(task),
            Which::Content => self._content_task = Some(task),
        }
    }

    fn group(&self, which: Which) -> &Group {
        match which {
            Which::Title => &self.title,
            Which::Content => &self.content,
        }
    }

    fn group_mut(&mut self, which: Which) -> &mut Group {
        match which {
            Which::Title => &mut self.title,
            Which::Content => &mut self.content,
        }
    }

    fn take(&mut self, which: Which, result: Result<Fetched, LoadError>) {
        let group = self.group_mut(which);
        *group = match (std::mem::replace(group, Group::Idle), result) {
            (Group::Loaded { mut pages, .. }, Ok(fetched)) => {
                fetched.add_to(&mut pages);
                Group::Loaded {
                    pages,
                    more: More::Idle,
                }
            }
            (_, Ok(fetched)) => Group::Loaded {
                pages: Pages::first(fetched.page),
                more: More::Idle,
            },
            (Group::Loaded { pages, .. }, Err(_)) => Group::Loaded {
                pages,
                more: More::Failed,
            },
            (_, Err(_)) => Group::Failed,
        };
    }

    /// `Show more`: the group's next page. The selection parks on the
    /// group's last row, so the next Down reaches the new rows.
    fn show_more(&mut self, which: Which, cx: &mut Context<Self>) {
        let Group::Loaded { pages, more } = self.group_mut(which) else {
            return;
        };
        let Some(after) = pages.next().map(str::to_owned) else {
            return;
        };
        if *more == More::Fetching {
            return;
        }
        *more = More::Fetching;
        self.moved = true;
        let shown = match which {
            Which::Title => self.sessions(),
            Which::Content => self.in_messages(),
        };
        if let Some(last) = shown.last() {
            self.selected = Some(Item::Session(which, last.id.clone()));
        }
        self.fetch(which, Some(after), cx);
        cx.notify();
    }

    /// `Retry`: each failed list reads its failed page again.
    fn retry(&mut self, cx: &mut Context<Self>) {
        if !self.searching() {
            self.load_recent(cx);
            return;
        }
        for which in [Which::Title, Which::Content] {
            let group = self.group(which);
            if group.more_failed() {
                if let Group::Loaded { pages, more } = self.group_mut(which) {
                    let after = pages.next().map(str::to_owned);
                    *more = More::Fetching;
                    self.fetch(which, after, cx);
                }
            } else if matches!(group, Group::Failed) {
                *self.group_mut(which) = Group::Loading;
                if self.scoped.is_some() {
                    self.fetch(which, None, cx);
                }
            }
        }
        if self.scoped.is_none() {
            self.start_search(cx);
        }
        cx.notify();
    }

    /// The Sessions group: the title matches while searching, else the five
    /// most recently updated sessions.
    fn sessions(&self) -> Vec<SessionRow> {
        if self.searching() {
            model::excluding(self.title.rows(), &[])
        } else {
            model::recent(self.recent.rows())
        }
    }

    /// The In messages group: content matches the Sessions group does not
    /// already list.
    fn in_messages(&self) -> Vec<SessionRow> {
        if self.searching() {
            model::excluding(self.content.rows(), &self.sessions())
        } else {
            Vec::new()
        }
    }

    fn items(&self, sessions: &[SessionRow], in_messages: &[SessionRow]) -> Vec<Item> {
        let mut items: Vec<Item> = sessions
            .iter()
            .map(|row| Item::Session(Which::Title, row.id.clone()))
            .collect();
        if self.searching() && self.title.show_more() == Some(false) {
            items.push(Item::More(Which::Title));
        }
        items.extend(
            in_messages
                .iter()
                .map(|row| Item::Session(Which::Content, row.id.clone())),
        );
        if !in_messages.is_empty() && self.content.show_more() == Some(false) {
            items.push(Item::More(Which::Content));
        }
        items
    }

    fn current(&self, items: &[Item]) -> Option<Item> {
        match &self.selected {
            Some(item) if self.moved && items.contains(item) => Some(item.clone()),
            _ => items.first().cloned(),
        }
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let (sessions, in_messages) = (self.sessions(), self.in_messages());
        let items = self.items(&sessions, &in_messages);
        if items.is_empty() {
            return;
        }
        let at = self
            .current(&items)
            .and_then(|current| items.iter().position(|item| *item == current));
        let next = match (at, down) {
            (None, _) => 0,
            (Some(at), true) => (at + 1).min(items.len() - 1),
            (Some(at), false) => at.saturating_sub(1),
        };
        self.moved = true;
        self.selected = Some(items[next].clone());
        self.scroll
            .scroll_to_item(self.child_index(&items[next], &sessions, &in_messages));
        cx.notify();
    }

    /// Whether a list failed to read, which puts `Retry` above the rows.
    fn load_error(&self) -> bool {
        if self.searching() {
            self.title.failed() || self.content.failed()
        } else {
            self.recent.failed()
        }
    }

    /// Where `item` sits among the list's children: the error line when a
    /// read failed, then each group as a top pad, its heading, its rows and
    /// a bottom pad.
    fn child_index(
        &self,
        item: &Item,
        sessions: &[SessionRow],
        in_messages: &[SessionRow],
    ) -> usize {
        let status = usize::from(self.load_error());
        let title_rows =
            sessions.len() + usize::from(self.searching() && self.title.show_more().is_some());
        let first_group = if sessions.is_empty() {
            0
        } else {
            title_rows + 3
        };
        status
            + match item {
                Item::Session(Which::Title, id) => {
                    2 + sessions.iter().position(|row| &row.id == id).unwrap_or(0)
                }
                Item::More(Which::Title) => 2 + sessions.len(),
                Item::Session(Which::Content, id) => {
                    first_group
                        + 2
                        + in_messages
                            .iter()
                            .position(|row| &row.id == id)
                            .unwrap_or(0)
                }
                Item::More(Which::Content) => first_group + 2 + in_messages.len(),
            }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let control = keystroke.modifiers.control;
        let down = match keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            "n" if control => true,
            "p" if control => false,
            _ => return,
        };
        cx.stop_propagation();
        self.step(down, cx);
    }

    /// Enter: a session closes the palette and opens; `Show more` reads the
    /// next page.
    fn confirm(&mut self, cx: &mut Context<Self>) {
        let (sessions, in_messages) = (self.sessions(), self.in_messages());
        let items = self.items(&sessions, &in_messages);
        match self.current(&items) {
            Some(Item::Session(_, id)) => Self::open(id, cx),
            Some(Item::More(which)) => self.show_more(which, cx),
            None => {}
        }
    }

    fn open(id: String, cx: &mut Context<Self>) {
        cx.emit(SearchPaletteEvent::Open(id));
    }

    fn render_heading(id: &'static str, label: SharedString, cx: &App) -> AnyElement {
        div()
            .id(id)
            .test_support()
            .role(Role::Heading)
            .aria_label(label.clone())
            .mx(px(INSET))
            .px_2()
            .py(px(6.))
            .text_size(px(SMALL_TEXT))
            .line_height(relative(SMALL_LINE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .text_start(cx)
            .child(label)
            .into_any_element()
    }

    fn render_session(
        &self,
        which: Which,
        row: &SessionRow,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, hover, border) = (
            theme.foreground,
            theme.muted_foreground,
            theme.muted,
            theme.border,
        );
        let title =
            model::palette_title(row).unwrap_or_else(|| t!("sessions.untitled").to_string());
        let agent = model::agent_of(row).unwrap_or_else(|| t!("search.other").to_string());
        let project = model::project_of(row, &self.projects).map(str::to_owned);
        let snippet = row
            .search_snippet
            .clone()
            .filter(|snippet| !snippet.is_empty());
        let prefix = match which {
            Which::Title => "palette-session",
            Which::Content => "palette-content",
        };
        let item = Item::Session(which, row.id.clone());
        let hovered_item = item.clone();
        let chosen = row.id.clone();
        let highlight = |text: &str| highlighted(text, &self.searched, fg);
        l10n::row(cx)
            .id(SharedString::from(format!("{prefix}-{}", row.id)))
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(shared(title.clone()))
            .aria_selected(selected)
            .items_start()
            .gap_2()
            .mx(px(INSET))
            .ps(px(ITEM_START), cx)
            .pe(px(8.), cx)
            .py(px(6.))
            .rounded(px(ITEM_RADIUS))
            .text_size(px(UI_TEXT))
            .line_height(relative(UI_LINE))
            .text_color(fg)
            .when(selected, |this| this.bg(hover))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.selected.as_ref() != Some(&hovered_item) {
                    this.moved = true;
                    this.selected = Some(hovered_item.clone());
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |_, _, _, cx| Self::open(chosen.clone(), cx)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().truncate().text_start(cx).child(highlight(&title)))
                    .when_some(project, |this, project| {
                        this.child(
                            l10n::row(cx)
                                .id(SharedString::from(format!("palette-project-{}", row.id)))
                                .test_support()
                                .aria_label(shared(project.clone()))
                                .min_w_0()
                                .items_center()
                                .gap_1()
                                .text_size(px(SMALL_TEXT))
                                .line_height(relative(SMALL_LINE))
                                .text_color(muted)
                                .child(lucide("folder").size(px(12.)).text_color(muted))
                                .child(div().truncate().child(project)),
                        )
                    })
                    .when_some(snippet, |this, snippet| {
                        this.child(
                            div()
                                .id(SharedString::from(format!("palette-snippet-{}", row.id)))
                                .test_support()
                                .aria_label(shared(snippet.clone()))
                                .truncate()
                                .text_start(cx)
                                .text_size(px(SMALL_TEXT))
                                .line_height(relative(SMALL_LINE))
                                .text_color(muted)
                                .child(highlight(&snippet)),
                        )
                    }),
            )
            .when(row.archived, |this| {
                this.child(
                    div()
                        .id(SharedString::from(format!("palette-archived-{}", row.id)))
                        .test_support()
                        .aria_label(shared(t!("search.archived")))
                        .ms(px(8.), cx)
                        .flex_shrink_0()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .px_2()
                        .rounded_full()
                        .border_1()
                        .border_color(border)
                        .text_size(px(SMALL_TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted)
                        .child(shared(t!("search.archived"))),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("palette-agent-{}", row.id)))
                    .test_support()
                    .aria_label(shared(agent.clone()))
                    .ms(px(8.), cx)
                    .flex_shrink_0()
                    .text_size(px(SMALL_TEXT))
                    .line_height(relative(SMALL_LINE))
                    .text_color(muted)
                    .child(agent),
            )
            // The item's check, drawn only for a chosen command, keeps its
            // 16 px place at the end (`CommandItem`'s `CheckIcon`).
            .child(div().flex_shrink_0().size(px(16.)))
            .into_any_element()
    }

    fn render_more(
        &self,
        which: Which,
        fetching: bool,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.muted);
        let label = shared(if fetching {
            t!("search.loading")
        } else {
            t!("search.show_more")
        });
        let item = Item::More(which);
        let id = match which {
            Which::Title => "palette-more-title",
            Which::Content => "palette-more-content",
        };
        l10n::row(cx)
            .id(id)
            .test_support()
            .role(Role::ListBoxOption)
            .aria_label(label.clone())
            .aria_selected(selected)
            .items_center()
            .mx(px(INSET))
            .ps(px(ITEM_START), cx)
            .pe(px(8.), cx)
            .py(px(6.))
            .rounded(px(ITEM_RADIUS))
            .text_size(px(UI_TEXT))
            .line_height(relative(UI_LINE))
            .text_color(muted)
            .when(fetching, |this| this.opacity(0.5))
            .when(selected && !fetching, |this| this.bg(hover))
            .when(!fetching, |this| {
                this.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered && this.selected.as_ref() != Some(&item) {
                        this.moved = true;
                        this.selected = Some(item.clone());
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.show_more(which, cx)))
            })
            .child(label)
            .into_any_element()
    }

    /// `Couldn't load sessions.` or `Couldn't load more sessions.`, then
    /// `Retry`.
    fn render_status(&self, more: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let text = shared(if more {
            t!("search.more_failed")
        } else {
            t!("search.failed")
        });
        l10n::row(cx)
            .flex_wrap()
            .items_center()
            .px_3()
            .py_2()
            .text_size(px(SMALL_TEXT))
            .line_height(relative(SMALL_LINE))
            .text_color(muted)
            .child(
                div()
                    .id("palette-error")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .child(text),
            )
            .child(
                div()
                    .id("palette-retry")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(shared(t!("search.retry")))
                    .ms(px(8.), cx)
                    .underline()
                    .cursor_pointer()
                    .child(shared(t!("search.retry")))
                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
            )
            .into_any_element()
    }
}

/// `text` with each match of `query` in semibold foreground
/// (`HighlightedText`).
fn highlighted(text: &str, query: &str, color: gpui_kit::Hsla) -> StyledText {
    let style = HighlightStyle {
        color: Some(color),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    StyledText::new(text.to_owned()).with_highlights(
        model::matches(text, query)
            .into_iter()
            .map(|range| (range, style)),
    )
}

impl Render for SearchPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = self.searching();
        let (sessions, in_messages) = (self.sessions(), self.in_messages());
        let items = self.items(&sessions, &in_messages);
        let current = self.current(&items);
        let load_error = self.load_error();
        let more_error = if searching {
            self.title.more_failed() || self.content.more_failed()
        } else {
            self.recent.more_failed()
        };
        let search_fetching = searching && (self.title.fetching() || self.content.fetching());
        let theme = cx.theme();
        let (popover, popover_fg, icon_color) = (
            theme.popover,
            theme.popover_foreground,
            theme.muted_foreground.opacity(0.5),
        );
        let colors = crate::theme::AppColors::of(cx);

        let mut list: Vec<AnyElement> = Vec::new();
        if load_error {
            list.push(self.render_status(more_error, cx));
        } else if sessions.is_empty() && in_messages.is_empty() {
            let text = shared(if search_fetching {
                t!("search.searching")
            } else {
                t!("search.no_results")
            });
            list.push(
                div()
                    .id("palette-empty")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .w_full()
                    .py_6()
                    .text_center()
                    .text_size(px(UI_TEXT))
                    .line_height(relative(UI_LINE))
                    .child(text)
                    .into_any_element(),
            );
        }
        let pad = || div().h(px(INSET)).into_any_element();
        if !sessions.is_empty() {
            list.push(pad());
            list.push(Self::render_heading(
                "palette-group-sessions",
                shared(t!("search.sessions")),
                cx,
            ));
            for row in &sessions {
                let selected = current == Some(Item::Session(Which::Title, row.id.clone()));
                list.push(self.render_session(Which::Title, row, selected, cx));
            }
            if searching && let Some(fetching) = self.title.show_more() {
                let selected = current == Some(Item::More(Which::Title));
                list.push(self.render_more(Which::Title, fetching, selected, cx));
            }
            list.push(pad());
        }
        if !in_messages.is_empty() {
            list.push(pad());
            list.push(Self::render_heading(
                "palette-group-messages",
                shared(t!("search.in_messages")),
                cx,
            ));
            for row in &in_messages {
                let selected = current == Some(Item::Session(Which::Content, row.id.clone()));
                list.push(self.render_session(Which::Content, row, selected, cx));
            }
            if let Some(fetching) = self.content.show_more() {
                let selected = current == Some(Item::More(Which::Content));
                list.push(self.render_more(Which::Content, fetching, selected, cx));
            }
            list.push(pad());
        }

        let field_icon = Icon::new(IconName::Search)
            .size(px(FIELD_ICON))
            .text_color(icon_color);
        let hint = self.input.read(cx).value().is_empty().then(|| {
            l10n::row(cx)
                .id("palette-placeholder")
                .test_support()
                .absolute()
                .top_0()
                .bottom_0()
                .inset_s(px(FIELD_START + FIELD_ICON + FIELD_ICON_GAP), cx)
                .inset_e(px(FIELD_START), cx)
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(UI_TEXT))
                .text_color(colors.field_placeholder)
                .child(shared(t!("search.placeholder")))
        });
        v_flex()
            .id("search-palette")
            .test_support()
            .role(Role::Group)
            .aria_label(shared(t!("search.label")))
            .capture_key_down(cx.listener(Self::key_down))
            .w_full()
            .p(px(INSET))
            .rounded(px(RADIUS))
            .bg(popover)
            .text_color(popover_fg)
            .child(
                div().p(px(INSET)).pb_0().child(
                    l10n::row(cx)
                        .relative()
                        .h(px(FIELD_HEIGHT))
                        .items_center()
                        .rounded(px(FIELD_RADIUS))
                        .border_1()
                        .border_color(colors.field_border)
                        .bg(colors.field)
                        .ps(px(FIELD_START), cx)
                        .child(
                            Input::new(&self.input)
                                .id("palette-input")
                                .aria_label(shared(t!("search.placeholder")))
                                .prefix(field_icon)
                                .appearance(false)
                                .text_size(px(UI_TEXT))
                                .text_color(popover_fg)
                                .flex_1()
                                .p_0(),
                        )
                        .children(hint),
                ),
            )
            .child(
                v_flex()
                    .id("palette-list")
                    .test_support()
                    .role(Role::ListBox)
                    .max_h(px(LIST_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(list),
            )
    }
}
