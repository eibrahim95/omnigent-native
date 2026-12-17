//! The Inbox page: what waits on the viewer across the entered server's
//! sessions, by tab, newest first in recency groups, each entry opening
//! its session (`pages/InboxPage.tsx` at v0.24.0).

use std::collections::{HashMap, HashSet};

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window,
    div, prelude::FluentBuilder as _, px, transparent_black,
};
use jiff::ZonedDateTime;
use rust_i18n::t;

use super::model::{self, Candidate, Entry, Filter, Group, Kind};
use super::store;
use crate::db::Db;
use crate::server::elicitation::ElicitationRequest;
use crate::sessions::{SessionSidebar, SessionSource, lucide};
use crate::{l10n, shared};

/// The page column (`max-w-[880px]`, `InboxPage.tsx:1209`).
const COLUMN_WIDTH: f32 = 880.;
const COLUMN_TOP: f32 = 54.;
const COLUMN_X: f32 = 24.;
const TITLE_SIZE: f32 = 24.;
const TEXT: f32 = 14.;
const SMALL: f32 = 13.;
const ROW_HEIGHT: f32 = 48.;
const TILE: f32 = 32.;
const LABEL_WIDTH: f32 = 140.;
const DOT: f32 = 6.;

pub enum InboxEvent {
    /// Open the session `session`, at its request `request` when given.
    Open {
        session: String,
        request: Option<String>,
    },
    /// Read the session list again after it failed.
    RetryList,
}

/// One session's read of what the Inbox shows for it: the value last read,
/// the row state it was read for, and the read under way or failed.
struct Read<T> {
    key: (i64, u32),
    value: Option<T>,
    failed: bool,
    _task: Option<Task<()>>,
}

pub struct InboxPage {
    db: Db,
    source: SessionSource,
    sidebar: Entity<SessionSidebar>,
    filter: Filter,
    requests: HashMap<String, Read<Vec<ElicitationRequest>>>,
    previews: HashMap<String, Read<String>>,
    _filter_load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<InboxEvent> for InboxPage {}

impl InboxPage {
    pub fn new(
        db: Db,
        source: SessionSource,
        sidebar: Entity<SessionSidebar>,
        cx: &mut Context<Self>,
    ) -> Self {
        let observed = cx.observe(&sidebar, |this, _, cx| this.sync(cx));
        let read_db = db.clone();
        let read = cx.background_spawn(async move { store::filter(&read_db) });
        let filter_load = cx.spawn(async move |this, cx| {
            let filter = read.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                this.filter = filter;
                cx.notify();
            })
            .ok();
        });
        let mut page = Self {
            db,
            source,
            sidebar,
            filter: Filter::default(),
            requests: HashMap::new(),
            previews: HashMap::new(),
            _filter_load: Some(filter_load),
            _subscriptions: vec![observed],
        };
        page.sync(cx);
        page
    }

    pub fn filter(&self) -> Filter {
        self.filter
    }

    pub fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self._filter_load = None;
        let db = self.db.clone();
        cx.background_spawn(async move { store::set_filter(&db, filter) })
            .detach();
        cx.notify();
    }

    fn candidates(&self, cx: &App) -> Option<Vec<Candidate>> {
        self.sidebar.read(cx).inbox_candidates()
    }

    /// Reads the requests of each session newly waiting on some, and the
    /// latest output of each newly unread one, again whenever its row
    /// changed; forgets the sessions that no longer list.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(candidates) = self.candidates(cx) else {
            cx.notify();
            return;
        };
        let waiting = model::waiting(&candidates);
        let keep: HashSet<&str> = waiting.iter().map(|(id, _, _)| id.as_str()).collect();
        self.requests.retain(|id, _| keep.contains(id.as_str()));
        for (id, updated_at, count) in waiting {
            let key = (updated_at, count);
            if self.requests.get(&id).is_none_or(|read| read.key != key) {
                self.read_requests(id, key, cx);
            }
        }
        let unread = model::unread(&candidates);
        let keep: HashSet<&str> = unread.iter().map(|(id, _)| id.as_str()).collect();
        self.previews.retain(|id, _| keep.contains(id.as_str()));
        for (id, updated_at) in unread {
            let key = (updated_at, 0);
            if self.previews.get(&id).is_none_or(|read| read.key != key) {
                self.read_preview(id, key, cx);
            }
        }
        cx.notify();
    }

    fn read_requests(&mut self, id: String, key: (i64, u32), cx: &mut Context<Self>) {
        let source = self.source.clone();
        let session = id.clone();
        let work = cx.background_spawn(async move {
            source.session_slim(&session).map(|snapshot| {
                snapshot
                    .pending_elicitations
                    .iter()
                    .filter_map(ElicitationRequest::from_event)
                    .collect::<Vec<_>>()
            })
        });
        let task = cx.spawn({
            let id = id.clone();
            async move |this, cx| {
                let result = work.await;
                this.update(cx, |this, cx| {
                    if let Some(read) = this.requests.get_mut(&id).filter(|read| read.key == key) {
                        match result {
                            Ok(requests) => {
                                read.value = Some(requests);
                                read.failed = false;
                            }
                            Err(_) => read.failed = true,
                        }
                        read._task = None;
                        cx.notify();
                    }
                })
                .ok();
            }
        });
        let value = self.requests.remove(&id).and_then(|read| read.value);
        self.requests.insert(
            id,
            Read {
                key,
                value,
                failed: false,
                _task: Some(task),
            },
        );
    }

    fn read_preview(&mut self, id: String, key: (i64, u32), cx: &mut Context<Self>) {
        let source = self.source.clone();
        let session = id.clone();
        let work = cx.background_spawn(async move {
            source
                .call(|client| client.session_items(&session, model::PREVIEW_SCAN_ITEMS, None))
                .map(|page| model::latest_output(&page.data))
        });
        let task = cx.spawn({
            let id = id.clone();
            async move |this, cx| {
                let result = work.await;
                this.update(cx, |this, cx| {
                    if let Some(read) = this.previews.get_mut(&id).filter(|read| read.key == key) {
                        read.value = result.ok().flatten();
                        read._task = None;
                        cx.notify();
                    }
                })
                .ok();
            }
        });
        let value = self.previews.remove(&id).and_then(|read| read.value);
        self.previews.insert(
            id,
            Read {
                key,
                value,
                failed: false,
                _task: Some(task),
            },
        );
    }

    /// Reads again the requests whose read failed.
    fn retry(&mut self, cx: &mut Context<Self>) {
        let failed: Vec<(String, (i64, u32))> = self
            .requests
            .iter()
            .filter(|(_, read)| read.failed)
            .map(|(id, read)| (id.clone(), read.key))
            .collect();
        for (id, key) in failed {
            self.read_requests(id, key, cx);
        }
        cx.notify();
    }

    /// Whether no read of the Inbox's is under way.
    pub fn is_settled(&self) -> bool {
        self.requests.values().all(|read| read._task.is_none())
            && self.previews.values().all(|read| read._task.is_none())
    }

    fn failed_sessions(&self) -> usize {
        self.requests.values().filter(|read| read.failed).count()
    }

    /// Whether a read the Inbox waits on is still under way.
    fn assembling(&self) -> bool {
        self.requests
            .values()
            .any(|read| read._task.is_some() && read.value.is_none())
    }

    /// The entries the Inbox lists, by the list's rows and what was read.
    pub fn entries(&self, cx: &App) -> Vec<Entry> {
        let Some(candidates) = self.candidates(cx) else {
            return Vec::new();
        };
        let requests: HashMap<String, Vec<ElicitationRequest>> = self
            .requests
            .iter()
            .filter_map(|(id, read)| read.value.clone().map(|value| (id.clone(), value)))
            .collect();
        let previews: HashMap<String, String> = self
            .previews
            .iter()
            .filter_map(|(id, read)| read.value.clone().map(|value| (id.clone(), value)))
            .collect();
        model::entries(&candidates, &requests, &previews)
    }

    fn render_header(&self, candidates: &[Candidate], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let count = model::attention(candidates);
        let approvals = model::counted_requests(candidates);
        let unread = model::counted_unread(candidates);
        let mut summary = Vec::new();
        if approvals == 1 {
            summary.push(t!("inbox.approvals_one").to_string());
        } else if approvals > 1 {
            summary.push(t!("inbox.approvals_other", count = approvals).to_string());
        }
        if unread > 0 {
            summary.push(t!("inbox.unread", count = unread).to_string());
        }
        let summary = summary.join(" · ");
        l10n::row(cx)
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .id("inbox-title")
                    .test_support()
                    .role(Role::Heading)
                    .text_size(px(TITLE_SIZE))
                    .line_height(px(32.))
                    .text_color(theme.foreground)
                    .child(shared(t!("inbox.title"))),
            )
            .when(count > 0, |header| {
                header.child(
                    div()
                        .id("inbox-count")
                        .test_support()
                        .aria_label(shared(summary.clone()))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(shared(summary.clone()))
                                .build(window, cx)
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(20.))
                        .min_w(px(20.))
                        .px(px(6.))
                        .rounded_full()
                        .bg(theme.foreground)
                        .text_color(theme.background)
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(shared(count.to_string())),
                )
            })
            .into_any_element()
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted_fg, muted) = (theme.foreground, theme.muted_foreground, theme.muted);
        let tabs = Filter::ALL.into_iter().map(|filter| {
            let selected = self.filter == filter;
            let (id, label) = match filter {
                Filter::All => ("inbox-tab-all", t!("inbox.tab_all")),
                Filter::Unread => ("inbox-tab-unread", t!("inbox.tab_unread")),
                Filter::Awaiting => ("inbox-tab-awaiting", t!("inbox.tab_awaiting")),
            };
            div()
                .rounded(px(8.))
                .when(selected, |tab| tab.bg(muted))
                .child(
                    Button::new(id)
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .color(transparent_black())
                                .foreground(if selected { fg } else { muted_fg })
                                .hover(if selected { transparent_black() } else { muted })
                                .active(transparent_black()),
                        )
                        .h(px(28.))
                        .px(px(12.))
                        .rounded(px(8.))
                        .text_size(px(TEXT))
                        .label(shared(label))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_filter(filter, cx)
                        })),
                )
        });
        l10n::row(cx)
            .id("inbox-tabs")
            .test_support()
            .role(Role::TabList)
            .gap(px(4.))
            .children(tabs)
            .into_any_element()
    }

    fn render_load_error(&self, failed: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let message = if failed == 1 {
            t!("inbox.failed_one").to_string()
        } else {
            t!("inbox.failed_other", count = failed).to_string()
        };
        error_banner(
            message,
            Button::new("inbox-retry")
                .outline()
                .small()
                .label(shared(t!("inbox.retry")))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.retry(cx))),
            theme.danger,
            cx,
        )
    }

    fn render_list_failure(&self, message: String, cx: &mut Context<Self>) -> AnyElement {
        error_banner(
            t!("sessions.failed_to_load", message = message).to_string(),
            Button::new("inbox-retry")
                .outline()
                .small()
                .label(shared(t!("inbox.retry")))
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(InboxEvent::RetryList))),
            cx.theme().danger,
            cx,
        )
    }

    fn render_empty(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (title, body) = match self.filter {
            Filter::All => (t!("inbox.empty_all_title"), t!("inbox.empty_all_body")),
            Filter::Unread => (
                t!("inbox.empty_unread_title"),
                t!("inbox.empty_unread_body"),
            ),
            Filter::Awaiting => (
                t!("inbox.empty_awaiting_title"),
                t!("inbox.empty_awaiting_body"),
            ),
        };
        v_flex()
            .id("inbox-empty")
            .test_support()
            .items_center()
            .gap_2()
            .py(px(64.))
            .child(
                Icon::new(IconName::Inbox)
                    .size(px(32.))
                    .text_color(theme.muted_foreground.opacity(0.5)),
            )
            .child(
                div()
                    .id("inbox-empty-title")
                    .test_support()
                    .aria_label(shared(title.clone()))
                    .text_size(px(TEXT))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(shared(title)),
            )
            .child(
                div()
                    .text_size(px(SMALL))
                    .text_color(theme.muted_foreground)
                    .text_center()
                    .child(shared(body)),
            )
            .into_any_element()
    }

    fn render_loading(&self, id: &'static str, label: String, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        l10n::row(cx)
            .id(id)
            .test_support()
            .items_center()
            .gap_2()
            .py(px(if id == "inbox-loading" { 48. } else { 8. }))
            .text_size(px(SMALL))
            .text_color(muted)
            .child(crate::spinner::spinner(px(14.)).text_color(muted))
            .child(shared(label))
            .into_any_element()
    }

    fn render_entry(&self, entry: &Entry, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted_fg, border, hover) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.muted,
        );
        let (icon, tile_bg, tile_fg, label) = match entry.kind {
            Kind::Approval => (
                lucide("hand"),
                theme.warning.opacity(0.15),
                theme.warning,
                t!("inbox.kind_approval"),
            ),
            Kind::Question => (
                lucide("hand"),
                theme.warning.opacity(0.15),
                theme.warning,
                t!("inbox.kind_question"),
            ),
            Kind::Done => (
                lucide("circle-check"),
                theme.muted,
                muted_fg,
                t!("inbox.kind_done"),
            ),
            Kind::Error => (
                lucide("circle-alert"),
                theme.danger.opacity(0.1),
                theme.danger,
                t!("inbox.kind_error"),
            ),
        };
        let title = entry
            .title
            .clone()
            .unwrap_or_else(|| t!("sessions.untitled").to_string());
        let age =
            crate::new_session::age_label(crate::new_session::worktree_age(Some(entry.at), now));
        let preview = entry.preview.lines().next().unwrap_or_default().to_owned();
        let (session, request) = (entry.session.clone(), entry.request.clone());
        let key = entry.key();
        let name = format!("{label} {title}");
        l10n::row(cx)
            .id(SharedString::from(format!("inbox-entry-{}", entry.key())))
            .test_support()
            .role(Role::Button)
            .aria_label(shared(name))
            .h(px(ROW_HEIGHT))
            .px(px(8.))
            .gap(px(12.))
            .items_center()
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .hover(move |row| row.bg(hover.opacity(0.5)))
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                cx.emit(InboxEvent::Open {
                    session: session.clone(),
                    request: request.clone(),
                })
            }))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .size(px(TILE))
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .bg(tile_bg)
                    .child(icon.size(px(16.)).text_color(tile_fg)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(LABEL_WIDTH))
                    .text_size(px(TEXT))
                    .text_color(muted_fg)
                    .text_start(cx)
                    .truncate()
                    .child(shared(label)),
            )
            .child(
                l10n::row(cx)
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .overflow_hidden()
                    .text_size(px(TEXT))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w_full()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(shared(title)),
                    )
                    .when(!preview.is_empty(), |line| {
                        line.child(
                            div()
                                .id(SharedString::from(format!("inbox-entry-{key}-preview")))
                                .test_support()
                                .aria_label(shared(t!("inbox.preview", preview = preview.clone())))
                                .min_w_0()
                                .truncate()
                                .text_color(muted_fg)
                                .child(shared(t!("inbox.preview", preview = preview))),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(muted_fg)
                    .child(shared(age)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .size(px(DOT))
                    .me(px(8.), cx)
                    .rounded_full()
                    .when(entry.unread, |dot| dot.bg(fg)),
            )
            .into_any_element()
    }
}

fn error_banner(message: String, retry: Button, danger: Hsla, cx: &App) -> AnyElement {
    l10n::row(cx)
        .id("inbox-load-error")
        .test_support()
        .aria_label(shared(message.clone()))
        .items_center()
        .gap_2()
        .px(px(12.))
        .py(px(8.))
        .mb(px(16.))
        .rounded(px(8.))
        .border_1()
        .border_color(danger.opacity(0.3))
        .bg(danger.opacity(0.05))
        .text_size(px(TEXT))
        .text_color(cx.theme().foreground)
        .child(
            Icon::new(IconName::TriangleAlert)
                .size(px(16.))
                .text_color(danger),
        )
        .child(div().flex_1().text_start(cx).child(shared(message)))
        .child(retry)
        .into_any_element()
}

impl Render for InboxPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let candidates = self.candidates(cx);
        let list_failure = self.sidebar.read(cx).load_failure();
        let mut column = v_flex()
            .id("inbox-page")
            .test_support()
            .w_full()
            .max_w(px(COLUMN_WIDTH + 2. * COLUMN_X))
            .mx_auto()
            .px(px(COLUMN_X))
            .pt(px(COLUMN_TOP))
            .pb(px(48.))
            .child(self.render_header(candidates.as_deref().unwrap_or_default(), cx))
            .child(div().mt(px(12.)).child(self.render_tabs(cx)))
            .child(div().h(px(16.)));
        let failed = self.failed_sessions();
        if let Some(message) = list_failure.clone() {
            column = column.child(self.render_list_failure(message, cx));
        } else if failed > 0 {
            column = column.child(self.render_load_error(failed, cx));
        }
        let entries = self.entries(cx);
        let shown: Vec<&Entry> = entries
            .iter()
            .filter(|entry| self.filter.keeps(entry))
            .collect();
        let assembling = candidates.is_none() || self.assembling();
        if candidates.is_none() && list_failure.is_none() {
            column = column.child(self.render_loading(
                "inbox-loading",
                t!("inbox.loading").to_string(),
                cx,
            ));
        } else if shown.is_empty() {
            if assembling && candidates.is_some() {
                column = column.child(self.render_loading(
                    "inbox-loading",
                    t!("inbox.loading").to_string(),
                    cx,
                ));
            } else if failed == 0 && candidates.is_some() {
                column = column.child(self.render_empty(cx));
            }
        } else {
            let now = ZonedDateTime::now();
            let unix_now = now.timestamp().as_second();
            let muted_fg = cx.theme().muted_foreground;
            for (group, entries) in model::grouped(&shown, &now) {
                let rows: Vec<AnyElement> = entries
                    .into_iter()
                    .map(|entry| self.render_entry(entry, unix_now, cx))
                    .collect();
                column = column.child(
                    v_flex()
                        .id(SharedString::from(format!("inbox-group-{}", group.code())))
                        .test_support()
                        .gap(px(8.))
                        .mb(px(16.))
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(px(SMALL))
                                .text_color(muted_fg)
                                .text_start(cx)
                                .child(shared(group_label(group))),
                        )
                        .children(rows),
                );
            }
            if assembling {
                column = column.child(self.render_loading(
                    "inbox-checking",
                    t!("inbox.checking").to_string(),
                    cx,
                ));
            }
        }
        div()
            .id("inbox-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(column)
    }
}

fn group_label(group: Group) -> String {
    match group {
        Group::JustNow => t!("inbox.group_just_now"),
        Group::EarlierToday => t!("inbox.group_earlier_today"),
        Group::Yesterday => t!("inbox.group_yesterday"),
        Group::ThisWeek => t!("inbox.group_this_week"),
        Group::Older => t!("inbox.group_older"),
    }
    .to_string()
}
