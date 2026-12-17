use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::base::A11yDisabledExt as _;
use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Placement, WindowExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    notification::Notification,
    v_flex,
};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, EventEmitter,
    FocusHandle, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Toggled,
    Window, anchored, canvas, deferred, div, prelude::FluentBuilder as _, px, relative,
    transparent_black,
};
use rust_i18n::t;

use super::live::{self, LiveEvent, LiveOrigin, LiveUpdates};
use super::model::{
    self, Display, MuteItem, Pages, RowMarker, RowStatus, Sharing, ShowField, Shown, Waiting,
};
use super::mute::{self, MuteSaves, Saves, StillSaving};
use super::read_state::{self, ReadMark, ReadState};
use super::source::{FirstLoad, LoadError, SessionSource, failed_to_load};
use super::store;
use crate::compatibility;
use crate::connect::EnteredServer;
use crate::db::Db;
use crate::new_session::launch::{TEMP_PREFIX, created_by};
use crate::notifications::{self, Baselines, Notifier};
use crate::server::wire::{Info, Project, SessionPage, SessionRow, SessionStatus};
use crate::server::{RequestError, ServerUrl, SessionsQuery, Unreachable, UpdateFrame};
use crate::shared;
use crate::sign_in::SignInEnded;
use crate::theme::AppColors;
use crate::transcript::UNREACHABLE_NOTICE;
use crate::{l10n, menu};

mod project_menu;
mod stop_session;

use project_menu::ProjectMenu;

/// A sidebar row: a 20 px line in 4 px of padding (`.sidebar-row`,
/// `index.css:408`).
pub const ROW_HEIGHT: f32 = 28.;
/// A row's title line (`.sidebar-row`, `line-height: 20px`).
const ROW_LINE: f32 = 20.;
/// The space between a row's title and its Show line (`gap-2`).
const META_GAP: f32 = 8.;
/// The Show line's caption text, 1 px under the 14 px body, on a 1.3
/// line (`--text-sm`, `index.css:176-177, 2176`).
const META_TEXT: f32 = 13.;
const META_LINE: f32 = 16.9;
/// The Show line's icons (`size-3.5`).
const META_ICON: f32 = 14.;
/// Row text (`--text-ui`, 14 px on desktop).
pub const ROW_TEXT: f32 = 14.;
/// Section headings and quiet lines (`text-sm`, 13 px).
pub const SMALL_TEXT: f32 = 13.;
/// A Lucide glyph in its 16 px box (`size-4`).
pub const ICON_BOX: f32 = 16.;
/// The rows' corner radius (`--radius-otto-button`).
pub const ROW_RADIUS: f32 = 6.;
/// The inset of a row's content (`px-2`).
pub const ROW_INSET: f32 = 8.;
/// The indent of a folder's sessions, which puts their titles under the
/// folder's name (`pl-6`).
const NESTED_INSET: f32 = 24.;
/// How far GPUI sets 13 px text above where the browser sets it in the same
/// box, measured against the official screens.
pub const BASELINE_SHIFT: f32 = 1.;
/// The space between sections (`gap-6`).
const SECTION_GAP: f32 = 24.;
/// The space above the first section (`pt-4`).
const LIST_TOP: f32 = 16.;
/// The space between a folder's name and its first session (`pt-1`).
const FOLDER_CONTENT_TOP: f32 = 4.;
/// The space after an open folder (`mb-2`, `Sidebar.tsx:2157`).
const FOLDER_CONTENT_BOTTOM: f32 = 8.;
/// The space between folders.
const FOLDER_GAP: f32 = 1.;
/// How near the viewport the end of the list must come for the next page to
/// load (`rootMargin`, `InfiniteScrollSentinel.tsx`).
const NEAR_END: f32 = 200.;
/// `Load more`: 6 px of padding around a 20 px line (`py-1.5`).
const LOAD_MORE_HEIGHT: f32 = 32.;
/// The spinner of a loading `Load more` or `Show more` (`size-3`).
const SPINNER: f32 = 12.;
/// The filter button (`size-6`).
const FILTER_BUTTON: f32 = 24.;
/// The filter menu's least width (`min-w-56`).
const MENU_MIN_WIDTH: f32 = 224.;
/// The Display submenu's least width (`min-w-40`).
const SUBMENU_MIN_WIDTH: f32 = 160.;
/// Menu rows: 14 px text on a 22.4 px line in 4 px of padding (`px-1.5 py-1
/// text-ui`), 30.4 px each, at the whole pixels the official menus land on:
/// Grouping, Display, Ordering, Show, and the Display choices.
const MENU_ROWS: [f32; 4] = [30., 31., 31., 31.];
const SUBMENU_ROWS: [f32; 4] = [30., 31., 30., 31.];
/// A radio row leaves room for its check at the end (`pr-8`, `right-2`).
const RADIO_ROW_END: f32 = 32.;
const RADIO_CHECK_INSET: f32 = 8.;
/// The space around the separator above `Show` (`my-1`).
const MENU_SEPARATOR_ABOVE: f32 = 3.;
const MENU_SEPARATOR_BELOW: f32 = 4.;
/// Where the Display submenu sits past the end of its row.
const SUBMENU_OFFSET: f32 = 7.;
/// How often the list takes what its session-updates socket received. The
/// socket's thread does not wake the list itself: GPUI's test scheduler
/// takes a wake from a thread of its own making for non-determinism
/// (`TestScheduler::end_test`), so every UI test that shows the list would
/// have to give up deterministic scheduling. A poll that finds nothing
/// waiting returns without touching the list.
pub const LIVE_POLL: Duration = Duration::from_millis(100);
/// How often the list is read again from the top while its socket is
/// down (`DISCONNECTED_STREAM_REFETCH_INTERVAL_MS`, `useConversations.ts:97`).
pub const REFRESH_OFFLINE: Duration = Duration::from_secs(45);
/// How often the open session's host is asked after while the socket is
/// down (`POLL_INTERVAL_MS`, `useRunnerHealth.ts:42`).
pub const HEALTH_POLL: Duration = Duration::from_secs(10);
/// The longest wait between those asks after failed ones
/// (`POLL_MAX_INTERVAL_MS`, `useRunnerHealth.ts:44`).
pub const HEALTH_POLL_MAX: Duration = Duration::from_secs(60);
/// How often the list is read again while its socket is open, to catch
/// what the socket does not send (`mineRefreshMs`, `appConfig.ts:29-37`;
/// `CONNECTED_STREAM_REFETCH_INTERVAL_MS`, `useConversations.ts:96`).
pub const REFRESH_ONLINE: Duration = Duration::from_secs(60);
/// How long an open socket may stay silent, heartbeats included, before
/// the list takes it for dead and opens another: a little over two missed
/// 30 s heartbeats (`HEARTBEAT_WATCHDOG_MS`, `sessionUpdatesSocket.ts:46-57`).
pub const WATCHDOG: Duration = Duration::from_secs(70);
/// How long rows leaving a list wait for others to leave too before the
/// list is read again to fill the gap, and the least time between two such
/// reads (`listReconcileScheduler.ts:16-28`).
pub const REFILL_DEBOUNCE: Duration = Duration::from_millis(250);
pub const REFILL_GAP: Duration = Duration::from_secs(2);
/// A row's status glyph: the spinner (`size-3`) or an icon (`size-3.5`) in
/// a 20 px slot (`h-5`, `SessionStateBadge.tsx`).
const STATUS_SPINNER: f32 = 12.;
const STATUS_ICON: f32 = 14.;
const STATUS_SLOT: f32 = 20.;
/// The unread dot (`size-1.5`), centred where the status icons are.
const UNREAD_DOT: f32 = 6.;
/// The Needs response pill's side padding (`px-2`).
const PILL_PADDING: f32 = 8.;
/// The pill's end, 4 px from the row's end (`right-1`).
const PILL_INSET: f32 = 4.;
/// The room a row's title leaves at its end while the pill shows (`pr-29`),
/// whatever the pill's words, so a longer pill runs over the title's end;
/// with the users icon, 28 px more (`pr-36`), and that icon's 24 px box
/// sits at the reserve's start (`right-29`, `TRAILING_SLOT_LAYOUT`,
/// `Sidebar.tsx:462-467`).
const PILL_RESERVE: f32 = 116.;
const PILL_SHARED_RESERVE: f32 = 144.;
const SHARED_BOX: f32 = 24.;
/// With the users icon and no pill, the title keeps 56 px at its end
/// beside a marker (`pr-14`), the icon's box sitting 32 px from the row's
/// end (`right-8`), or 32 px with no marker (`pr-8`), the box 4 px from the
/// end (`right-1`).
const MARKER_SHARED_RESERVE: f32 = 56.;
const MARKER_RESERVE: f32 = 32.;
/// A row's trailing buttons (`icon-xs`, 24 px), 2 px apart (`gap-0.5`),
/// 4 px from its end (`right-1`), and the room the title leaves them while
/// they show (`pr-20`).
const ROW_BUTTON: f32 = 24.;
const ROW_BUTTON_GAP: f32 = 2.;
const ROW_BUTTONS_INSET: f32 = 4.;
const ROW_BUTTONS_RESERVE: f32 = 80.;
/// A row button's glyph (`size-3.5`), and a row menu item's.
const ROW_BUTTON_ICON: f32 = 14.;
/// The row menu's least width (`min-w-44`).
const ROW_MENU_MIN_WIDTH: f32 = 176.;

pub enum SessionSidebarEvent {
    /// The server no longer accepts the sign-in the list was read with.
    SignInEnded(Box<SignInEnded>),
    /// The selected session changed: a row was chosen, or the selection
    /// cleared because its session was archived or deleted.
    Selected(Option<String>),
    /// A host connected, disconnected or changed (`hosts_changed`), so the
    /// hosts New session offers are read again (`NewChatDialog.tsx:3301-3315`).
    HostsChanged,
    /// A project's "New session in {name}" was pressed (decision O16-6).
    NewSessionIn(Project),
    /// A pushed or listed row is the session the start `token` created
    /// (`nextPushedSession`, `lib/sessionUpdatesSocket.ts:415-438`).
    Created { token: String, id: String },
    /// Open in new window was picked on the session `id`'s row.
    OpenInNewWindow(String),
}

enum ListState {
    Loading,
    Loaded(FirstLoad),
    Failed(LoadError),
}

enum FolderState {
    Loading,
    Loaded(Folder),
    Failed(LoadError),
}

/// An open folder's pages and how many of its rows show.
struct Folder {
    pages: Pages,
    shown: usize,
    fetching: bool,
}

/// What a refresh read again: each list's first rows, as many as were
/// asked for, and the pins and folders.
struct Refreshed {
    projects: Vec<Project>,
    mine: (SessionPage, u32),
    shared: Option<(SessionPage, u32)>,
    pinned: Vec<SessionRow>,
    folders: Vec<(String, SessionPage, u32)>,
}

/// The main list's next page.
enum More {
    Idle,
    Fetching,
    Failed,
}

/// A session row's menu (`ConversationMenuItems`, `Sidebar.tsx:5453-5978`),
/// open for the session `id`, with the highlighted item, by its place in
/// the menu, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RowMenu {
    id: String,
    highlighted: Option<usize>,
}

/// An item of a session row's menu, in the design's order. Open in new
/// window and Archive are drawn disabled (decision S21-1); Stop session
/// works for the session's owner only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowAction {
    OpenInNewWindow,
    Mute(MuteItem),
    MarkUnread,
    MarkRead,
    /// `stopping` while a stop of this session waits for its answer.
    StopSession {
        owned: bool,
        stopping: bool,
    },
    Archive,
}

impl RowAction {
    fn enabled(self) -> bool {
        matches!(
            self,
            Self::OpenInNewWindow
                | Self::Mute(MuteItem::Mute | MuteItem::Unmute)
                | Self::MarkUnread
                | Self::MarkRead
                | Self::StopSession {
                    owned: true,
                    stopping: false
                }
        )
    }

    /// Whether the menu's separator comes before this item: Stop session
    /// and Archive are grouped at the bottom (`Sidebar.tsx:5881-5883`).
    fn ends_session(self) -> bool {
        matches!(self, Self::StopSession { .. } | Self::Archive)
    }
}

/// The filter menu's rows that open a submenu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Submenu {
    Display,
    Show,
}

/// The filter menu (`Sidebar.tsx:4706-4930`): closed, or open with Display
/// or Show highlighted or its submenu out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FilterMenu {
    open: bool,
    highlighted: Option<Submenu>,
    submenu: Option<Submenu>,
    /// The highlighted row of the open submenu, by its place in it.
    choice: Option<usize>,
}

/// One switcher row: what the sidebar knows of a live session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitchRow {
    pub title: String,
    pub project: Option<String>,
    pub status: Option<RowStatus>,
}

/// The Pinned, Projects and Sessions sections of the sidebar, read from the
/// entered server. Folders the viewer opened stay open on the next visit.
pub struct SessionSidebar {
    /// The session this session window shows as its own, whose row does not
    /// offer to open it in a new window.
    own_window: Option<String>,
    db: Db,
    server: EnteredServer,
    source: SessionSource,
    /// The Display choice; read from the store on the first load.
    display: Option<Display>,
    /// The row details turned on under Show, read from the store.
    shown: Shown,
    /// Whether `Shared with me` is offered: not on this machine's origin.
    shared_offered: bool,
    filter: FilterMenu,
    filter_focus: FocusHandle,
    /// The filter button, which takes focus back when its menu closes from
    /// the keyboard, as a Radix menu returns it to its trigger.
    filter_button_focus: FocusHandle,
    state: ListState,
    more: More,
    /// The pages the list read on its own since it last started.
    auto_loads: usize,
    open: HashSet<String>,
    folders: HashMap<String, FolderState>,
    /// The session-updates socket, opened after the first load succeeds.
    live: Option<LiveUpdates>,
    /// The selected session's id. It stays while its row is filtered out,
    /// in a closed folder, past `Show more` or on a page not read yet.
    selected: Option<String>,
    /// The selected row the list last brought into view, so a row is
    /// centred once when it becomes the selected one, not on every frame.
    revealed: Option<String>,
    /// The titles the sessions started here had while they started (the
    /// prompt's first line), by id, kept while the server's title is empty
    /// (`recordOptimisticTitle`, `chatStore.ts:465-542`).
    started_titles: HashMap<String, String>,
    scroll: ScrollHandle,
    /// The open session as its transcript read it, for when the list does
    /// not hold its row.
    open_row: Option<SessionRow>,
    /// The session New session is starting, by its create token, drawn as
    /// an italic row at the top of Sessions until the server names it.
    pending: Option<(String, SessionRow)>,
    /// The sessions the live updates saw archived or deleted, which a
    /// list read before that does not bring back.
    departures: model::Departures,
    /// The latest copy of each row a frame brought since the list was last
    /// read, played again over what that read returns, so a frame that
    /// came while it was read is not undone by it.
    since_read: HashMap<String, SessionRow>,
    /// The rows this socket last reported, against which a live change is
    /// a transition worth a notice.
    baselines: Baselines,
    /// Each held row's focus handle, so Tab reaches it.
    row_focus: HashMap<String, FocusHandle>,
    /// Each held row's actions button, next after its row in the Tab order.
    actions_focus: HashMap<String, FocusHandle>,
    /// The row under the pointer, whose buttons show.
    hovered: Option<String>,
    row_menu: Option<RowMenu>,
    row_menu_focus: FocusHandle,
    /// The sessions stopped from here whose runner no frame has seen
    /// online since: the list rows carry no `runner_online`.
    runner_stopped: HashSet<String>,
    /// Whether each session's host is connected, as the socket's rows last
    /// said or, while it is down, the health poll
    /// (`RunnerHealthProvider.tsx:130-150`).
    host_liveness: HashMap<String, bool>,
    /// What the server can do, read once with the list.
    info: Option<Info>,
    /// The mutes saved from here, while they save and through their grace.
    mutes: MuteSaves,
    /// The project mutes saved from here, by project name.
    project_mutes: Saves<Project>,
    /// Each folder's actions button, by project name, so Tab reaches it.
    folder_actions_focus: HashMap<String, FocusHandle>,
    /// The folder header under the pointer, whose buttons show.
    hovered_folder: Option<String>,
    project_menu: Option<ProjectMenu>,
    project_menu_focus: FocusHandle,
    /// What [`Self::restart`] counts: a load started for an earlier server
    /// does nothing when it lands.
    epoch: u64,
    /// When the socket last opened, while it is open.
    opened_at: Option<Instant>,
    /// The openings that failed in a row, for the wait before the next.
    failed_openings: u32,
    /// Whether the list is read again as soon as the socket opens: after
    /// it was closed, refused or silent.
    refresh_on_open: bool,
    /// Why the last refresh failed, until one succeeds.
    refresh_failed: Option<LoadError>,
    /// When the last refresh started.
    refreshed_at: Option<Instant>,
    /// Whether the socket was refused for its bearer since it last opened:
    /// the list is read once to let the sign-in renew or end.
    refused_bearer: bool,
    /// Since when, and why, the socket has not reached the server, while
    /// it has not.
    unreachable: Option<(Instant, Unreachable)>,
    /// The socket has not reached the server for [`UNREACHABLE_NOTICE`],
    /// so the window says the server is unreachable.
    server_unreachable: bool,
    _unreachable_notice: Option<Task<()>>,
    /// What the viewer has seen of each session on this server.
    read: ReadState,
    /// Takes the read marks to the store in the order they were made.
    read_writes: async_channel::Sender<Vec<ReadMark>>,
    /// Takes the read marks to the server's copy, in order.
    read_mirror: async_channel::Sender<ReadMark>,
    _window_activation: Subscription,
    _load: Option<Task<()>>,
    _shown_read: Option<Task<()>>,
    _more: Option<Task<()>>,
    _folder_loads: HashMap<String, Task<()>>,
    _live_poll: Option<Task<()>>,
    _reconnect: Option<Task<()>>,
    _watchdog: Option<Task<()>>,
    _refresh: Option<Task<()>>,
    _refresh_poll: Option<Task<()>>,
    _health_poll: Option<Task<()>>,
    _refill: Option<Task<()>>,
    _confirm: Option<Task<()>>,
    _mute_saves: HashMap<String, Task<()>>,
    _mute_grace: HashMap<String, Task<()>>,
    _project_config: Option<Task<()>>,
    _project_saves: HashMap<String, Task<()>>,
    _project_grace: HashMap<String, Task<()>>,
    stops: HashMap<String, Task<()>>,
}

impl EventEmitter<SessionSidebarEvent> for SessionSidebar {}

impl SessionSidebar {
    pub fn new(
        db: Db,
        server: EnteredServer,
        source: SessionSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shared_offered = !server.url().is_loopback_origin();
        let read_writes = read_writer(&db, &server, cx);
        let read_mirror = read_mirror(&source, cx);
        let _window_activation = cx.observe_window_activation(window, |this, window, cx| {
            this.window_activation_changed(window.is_window_active(), cx)
        });
        let mut sidebar = Self {
            read: ReadState::new(window.is_window_active()),
            read_writes,
            read_mirror,
            _window_activation,
            db,
            server,
            source,
            display: None,
            shown: Shown::default(),
            shared_offered,
            filter: FilterMenu::default(),
            filter_focus: cx.focus_handle(),
            filter_button_focus: cx.focus_handle().tab_stop(true),
            state: ListState::Loading,
            more: More::Idle,
            auto_loads: 0,
            open: HashSet::new(),
            folders: HashMap::new(),
            live: None,
            selected: None,
            departures: model::Departures::default(),
            since_read: HashMap::new(),
            baselines: Baselines::default(),
            row_focus: HashMap::new(),
            actions_focus: HashMap::new(),
            hovered: None,
            row_menu: None,
            row_menu_focus: cx.focus_handle(),
            runner_stopped: HashSet::new(),
            host_liveness: HashMap::new(),
            info: None,
            mutes: MuteSaves::default(),
            project_mutes: Saves::default(),
            open_row: None,
            revealed: None,
            started_titles: HashMap::new(),
            scroll: ScrollHandle::new(),
            pending: None,
            folder_actions_focus: HashMap::new(),
            hovered_folder: None,
            project_menu: None,
            project_menu_focus: cx.focus_handle(),
            epoch: 0,
            own_window: None,
            opened_at: None,
            failed_openings: 0,
            refresh_on_open: false,
            refresh_failed: None,
            refreshed_at: None,
            refused_bearer: false,
            unreachable: None,
            server_unreachable: false,
            _unreachable_notice: None,
            _load: None,
            _shown_read: None,
            _more: None,
            _folder_loads: HashMap::new(),
            _live_poll: None,
            _reconnect: None,
            _watchdog: None,
            _refresh: None,
            _refresh_poll: None,
            _health_poll: None,
            _refill: None,
            _confirm: None,
            _mute_saves: HashMap::new(),
            _mute_grace: HashMap::new(),
            _project_config: None,
            _project_saves: HashMap::new(),
            _project_grace: HashMap::new(),
            stops: HashMap::new(),
        };
        sidebar.read_shown(window, cx);
        sidebar.load(window, cx);
        sidebar
    }

    /// Reads the row details turned on under Show for this server.
    fn read_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = Shown::default();
        let (db, url, epoch) = (self.db.clone(), self.server.url().clone(), self.epoch);
        let read = cx.background_spawn(async move { store::shown(&db, &url) });
        self._shown_read = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(shown) = read.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if this.epoch == epoch {
                    this.shown = shown;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The row details turned on under Show.
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// Turns `field` on or off under Show and remembers it for this server.
    /// The menu stays open, so several details can be turned in one go.
    fn toggle_shown(&mut self, field: ShowField, window: &mut Window, cx: &mut Context<Self>) {
        if !field.offered() {
            return;
        }
        let shown = self.shown.with(field, !self.shown.contains(field));
        let (db, url, saved) = (self.db.clone(), self.server.url().clone(), shown.clone());
        let write = cx.background_spawn(async move { store::set_shown(&db, &url, &saved) });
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
        self.shown = shown;
        self._shown_read = None;
        cx.notify();
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, ListState::Loading)
    }

    /// What the search palette needs from the list: the way to the server
    /// and the project folders, which name each result's project.
    pub fn search_context(&self) -> (SessionSource, Vec<Project>) {
        let projects = match &self.state {
            ListState::Loaded(first) => first.projects.clone(),
            _ => Vec::new(),
        };
        (self.source.clone(), projects)
    }

    /// Whether the server searches titles and message content apart, once
    /// the list has read what the server can do.
    pub fn searches_by_scope(&self) -> Option<bool> {
        self.info.as_ref().map(|info| info.session_search_scope)
    }

    fn display(&self) -> Display {
        self.display.unwrap_or_default()
    }

    /// The selected session's id.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn set_own_window(&mut self, own: Option<String>, cx: &mut Context<Self>) {
        if self.own_window != own {
            self.own_window = own;
            cx.notify();
        }
    }

    /// Selects the session `id`, or nothing, and tells the shell.
    pub fn select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.selected == id {
            return;
        }
        self.selected = id.clone();
        let marks = self.read.open(id.as_deref(), read_state::unix_now());
        self.store_read(marks);
        self.observe_read();
        self.watch_rows();
        self.report_viewing(cx);
        cx.emit(SessionSidebarEvent::Selected(id));
        cx.notify();
    }

    /// A session chosen by the viewer, from its row or the search palette:
    /// selects it, or, when it is selected already, tells the shell again so
    /// it shows the session.
    pub fn choose(&mut self, id: String, cx: &mut Context<Self>) {
        if id.starts_with(TEMP_PREFIX) {
            self.selected = Some(id.clone());
            cx.emit(SessionSidebarEvent::Selected(Some(id)));
            cx.notify();
        } else if self.selected.as_deref() == Some(id.as_str()) {
            cx.emit(SessionSidebarEvent::Selected(Some(id)));
        } else {
            self.select(Some(id), cx);
        }
    }

    /// Shows `server`'s sessions, read through `source`, in place of the
    /// ones shown: the selection clears, and the live updates, timers and
    /// reads started for the old server stop, so nothing they bring back
    /// applies. The Display and open folders are `server`'s own.
    pub fn restart(
        &mut self,
        server: EnteredServer,
        source: SessionSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.epoch += 1;
        self.shared_offered = !server.url().is_loopback_origin();
        self.read.reset();
        self.read_writes = read_writer(&self.db, &server, cx);
        self.read_mirror = read_mirror(&source, cx);
        self.server = server;
        self.source = source;
        self.display = None;
        self.filter = FilterMenu::default();
        self.read_shown(window, cx);
        self.open.clear();
        self.runner_stopped.clear();
        self.host_liveness.clear();
        self.stops.clear();
        self.live = None;
        self.departures = model::Departures::default();
        self.since_read.clear();
        self.baselines.clear();
        self.row_focus.clear();
        self.actions_focus.clear();
        self.hovered = None;
        self.row_menu = None;
        self.info = None;
        self.mutes = MuteSaves::default();
        self.project_mutes = Saves::default();
        self.open_row = None;
        self._mute_saves.clear();
        self._mute_grace.clear();
        self.folder_actions_focus.clear();
        self.hovered_folder = None;
        self.project_menu = None;
        self._project_config = None;
        self._project_saves.clear();
        self._project_grace.clear();
        self.opened_at = None;
        self.failed_openings = 0;
        self.refresh_on_open = false;
        self.refreshed_at = None;
        self.refused_bearer = false;
        self._live_poll = None;
        self._reconnect = None;
        self._watchdog = None;
        self._refresh_poll = None;
        self._health_poll = None;
        self._refill = None;
        self._confirm = None;
        if self.selected.take().is_some() {
            cx.emit(SessionSidebarEvent::Selected(None));
        }
        self.load(window, cx);
    }

    /// Whether `origin` is the live updates' current one: a timer or a read
    /// started for an older socket does nothing when it lands.
    fn is_live(&self, origin: &LiveOrigin) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.is_current(origin))
    }

    /// The live updates, once the first load started them.
    pub fn live(&self) -> Option<&LiveUpdates> {
        self.live.as_ref()
    }

    /// Shows `display`'s sessions from their first page and remembers the
    /// choice for this server.
    pub fn set_display(&mut self, display: Display, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_focus.is_focused(window) {
            self.filter_button_focus.focus(window, cx);
        }
        self.filter = FilterMenu::default();
        let display = display.or_offered(self.shared_offered);
        let (db, url) = (self.db.clone(), self.server.url().clone());
        let write = cx.background_spawn(async move { store::set_display(&db, &url, display) });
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
        self.display = Some(display);
        self.load(window, cx);
    }

    /// Reads the folders, the first page of sessions, the pins, and the
    /// sessions of every folder left open, then shows them all at once.
    /// Paging starts over: what was read and the automatic loads. Stored
    /// read marks are read until a read succeeds.
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state = ListState::Loading;
        self.more = More::Idle;
        self.auto_loads = 0;
        self._more = None;
        self._refresh = None;
        self.refresh_failed = None;
        self.since_read.clear();
        self.folders.clear();
        self._folder_loads.clear();
        cx.notify();
        let epoch = self.epoch;
        let (db, source, url, chosen, shared_offered) = (
            self.db.clone(),
            self.source.clone(),
            self.server.url().clone(),
            self.display,
            self.shared_offered,
        );
        let read_info = self.info.is_none();
        let viewer = (!self.read.is_restored()).then(|| self.viewer().to_owned());
        let work = cx.background_spawn(async move {
            let display = chosen
                .unwrap_or_else(|| store::display(&db, &url).unwrap_or_default())
                .or_offered(shared_offered);
            let open = store::open_folders(&db, &url).unwrap_or_default();
            let marks = viewer.and_then(|viewer| store::read_marks(&db, &url, &viewer).ok());
            let first = source.first_load(display)?;
            let folders: Vec<(String, Result<SessionPage, LoadError>)> = first
                .projects
                .iter()
                .filter(|project| display.shows_projects() && open.contains(&project.name))
                .map(|project| {
                    let page = source.sessions(&display.folder_query(&project.name));
                    (project.name.clone(), page)
                })
                .collect();
            let info = if read_info { source.info().ok() } else { None };
            Ok::<_, LoadError>((display, open, marks, first, folders, info))
        });
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, _, cx| {
                if this.epoch != epoch {
                    return;
                }
                match result {
                    Ok((display, open, marks, mut first, folders, info)) => {
                        if let Some(info) = info {
                            compatibility::record(
                                this.server.url().clone(),
                                info.compatibility.clone(),
                                cx,
                            );
                            this.info = Some(info);
                        }
                        this.display = Some(display);
                        this.open = open;
                        if let Some(marks) = marks {
                            this.read.restore(marks);
                        }
                        let departures = &this.departures;
                        let viewer = this.server.user_id();
                        first
                            .mine
                            .retain(|row| display.keeps(row) && departures.admits(row));
                        if let Some(shared) = first.shared.as_mut() {
                            shared.retain(|row| !row.archived && departures.admits(row));
                        }
                        first
                            .pinned
                            .retain(|row| !row.archived && departures.admits(row));
                        for (name, page) in folders {
                            let project =
                                first.projects.iter().find(|project| project.name == name);
                            let page = page.map(|page| {
                                departures.filter(page, |row| {
                                    project.is_none_or(|project| {
                                        display.keeps_in(row, project, viewer)
                                    })
                                })
                            });
                            this.folders.insert(name, folder_state(page));
                        }
                        let rows = first.rows();
                        this.reconcile_pending(&rows, cx);
                        this.state = ListState::Loaded(first);
                        this.replay_since_read();
                        this.start_live(cx);
                        this.send_watch(true);
                        this.sync_row_focus(cx);
                        this.paint_mutes(true);
                        this.observe_read();
                    }
                    Err(LoadError::Ended(ended)) => {
                        this.state = ListState::Failed(LoadError::Ended(ended.clone()));
                        cx.emit(SessionSidebarEvent::SignInEnded(ended));
                    }
                    Err(error) => this.state = ListState::Failed(error),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Opens or closes the folder of `project` and remembers it. An opened
    /// folder reads its sessions the first time.
    pub fn toggle_folder(&mut self, project: &str, window: &mut Window, cx: &mut Context<Self>) {
        let open = !self.open.contains(project);
        if open {
            self.open.insert(project.to_owned());
        } else {
            self.open.remove(project);
        }
        let (db, url, name) = (
            self.db.clone(),
            self.server.url().clone(),
            project.to_owned(),
        );
        let write =
            cx.background_spawn(async move { store::set_folder_open(&db, &url, &name, open) });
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
        if open && !matches!(self.folders.get(project), Some(FolderState::Loaded(_))) {
            self.load_folder(project, window, cx);
        }
        self.watch_rows();
        cx.notify();
    }

    fn load_folder(&mut self, project: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.folders
            .insert(project.to_owned(), FolderState::Loading);
        let (source, name) = (self.source.clone(), project.to_owned());
        let work = cx.background_spawn({
            let query = self.display().folder_query(&name);
            async move { source.sessions(&query) }
        });
        let epoch = self.epoch;
        let task = cx.spawn_in(window, {
            let name = name.clone();
            async move |this, cx| {
                let page = work.await;
                this.update_in(cx, |this, _, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    if let Err(LoadError::Ended(ended)) = &page {
                        cx.emit(SessionSidebarEvent::SignInEnded(ended.clone()));
                    }
                    let page = page.map(|page| this.admitted_in(&name, page));
                    this.folders.insert(name, folder_state(page));
                    this.rows_changed(cx);
                    cx.notify();
                })
                .ok();
            }
        });
        self._folder_loads.insert(name, task);
    }

    /// Reads the main list's next page. An automatic load, made as the
    /// list's end comes into view, counts against [`model::AUTO_LOADS`];
    /// after those the list waits for `Load more`.
    pub fn load_more(&mut self, automatic: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ListState::Loaded(first) = &self.state else {
            return;
        };
        if !first.has_more()
            || matches!(self.more, More::Fetching)
            || (automatic && self.auto_loads >= model::AUTO_LOADS)
        {
            return;
        }
        if automatic {
            self.auto_loads += 1;
        }
        let display = self.display();
        let main = first
            .mine
            .next()
            .map(|cursor| display.list_query().after(cursor));
        let shared = first
            .shared
            .as_ref()
            .and_then(Pages::next)
            .and_then(|cursor| display.shared_query().map(|query| query.after(cursor)));
        let source = self.source.clone();
        self.more = More::Fetching;
        cx.notify();
        let work = cx.background_spawn(async move {
            let main = main.map(|query| source.fetch(&query)).transpose()?;
            let shared = shared.map(|query| source.fetch(&query)).transpose()?;
            Ok::<_, LoadError>((main, shared))
        });
        let epoch = self.epoch;
        self._more = Some(cx.spawn_in(window, async move |this, cx| {
            let fetched = work.await;
            this.update_in(cx, |this, _, cx| {
                if this.epoch != epoch {
                    return;
                }
                match fetched {
                    Ok((main, shared)) => {
                        let departures = &this.departures;
                        if let ListState::Loaded(first) = &mut this.state {
                            if let Some(mut main) = main {
                                main.page = departures.filter(main.page, |row| display.keeps(row));
                                main.add_to(&mut first.mine);
                            }
                            if let (Some(mut fetched), Some(pages)) =
                                (shared, first.shared.as_mut())
                            {
                                fetched.page = departures.filter(fetched.page, |row| !row.archived);
                                fetched.add_to(pages);
                            }
                        }
                        this.more = More::Idle;
                        this.rows_changed(cx);
                    }
                    Err(error) => {
                        this.more = More::Failed;
                        if let LoadError::Ended(ended) = error {
                            cx.emit(SessionSidebarEvent::SignInEnded(ended));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Shows five more of the folder's rows, reading its next server page
    /// when the rows read so far run out.
    fn show_more(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ListState::Loaded(first) = &self.state else {
            return;
        };
        let Some(project) = first.projects.iter().find(|project| project.name == name) else {
            return;
        };
        let Some(FolderState::Loaded(folder)) = self.folders.get(name) else {
            return;
        };
        if folder.fetching {
            return;
        }
        let rows = model::folder_rows(
            self.display(),
            folder.pages.rows(),
            project,
            &first.pinned,
            self.viewer(),
        )
        .len();
        let cursor = folder.pages.next().map(str::to_owned);
        let (shown, fetch) = model::show_more(folder.shown, rows, cursor.is_some());
        let Some(FolderState::Loaded(folder)) = self.folders.get_mut(name) else {
            return;
        };
        folder.shown = shown;
        cx.notify();
        let Some(cursor) = cursor.filter(|_| fetch) else {
            return;
        };
        folder.fetching = true;
        let (source, query) = (
            self.source.clone(),
            self.display().folder_query(name).after(cursor),
        );
        let work = cx.background_spawn(async move { source.fetch(&query) });
        let epoch = self.epoch;
        let task = cx.spawn_in(window, {
            let name = name.to_owned();
            async move |this, cx| {
                let fetched = work.await;
                this.update_in(cx, |this, window, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    let fetched = fetched.map(|mut fetched| {
                        fetched.page = this.admitted_in(&name, fetched.page);
                        fetched
                    });
                    let Some(FolderState::Loaded(folder)) = this.folders.get_mut(&name) else {
                        return;
                    };
                    folder.fetching = false;
                    match fetched {
                        Ok(fetched) => {
                            fetched.add_to(&mut folder.pages);
                            this.rows_changed(cx);
                        }
                        Err(LoadError::Ended(ended)) => {
                            cx.emit(SessionSidebarEvent::SignInEnded(ended));
                        }
                        Err(error) => window.push_notification(failed_to_load(&error), cx),
                    }
                    cx.notify();
                })
                .ok();
            }
        });
        self._folder_loads.insert(name.to_owned(), task);
    }

    fn viewer(&self) -> &str {
        self.server.user_id()
    }

    /// `page` of the folder `name` without the rows that no longer belong
    /// there or that the live updates saw leave.
    fn admitted_in(&self, name: &str, page: SessionPage) -> SessionPage {
        let display = self.display();
        let viewer = self.viewer();
        let project = match &self.state {
            ListState::Loaded(first) => first.projects.iter().find(|project| project.name == name),
            _ => None,
        };
        self.departures.filter(page, |row| {
            project.is_none_or(|project| display.keeps_in(row, project, viewer))
        })
    }

    /// Which live updates the list applies now, if they have started.
    /// Anything tagged with another origin is from an older socket.
    pub fn live_origin(&self) -> Option<&LiveOrigin> {
        self.live.as_ref().map(LiveUpdates::origin)
    }

    /// Opens the session-updates socket once, and polls it while the list
    /// lives (`SessionUpdatesProvider.tsx:472-512` starts it after the
    /// first page loads).
    fn start_live(&mut self, cx: &mut Context<Self>) {
        if self.live.is_some() {
            return;
        }
        let live = LiveUpdates::start(self.source.clone());
        let origin = live.origin().clone();
        self.live = Some(live);
        self.poll_refresh(cx);
        self._live_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LIVE_POLL).await;
                let taken = this.update(cx, |this, cx| {
                    let waiting = this.live.as_ref().is_some_and(|live| live.waiting() > 0);
                    if this.is_live(&origin) && waiting {
                        this.take_live(cx);
                    }
                });
                if taken.is_err() {
                    return;
                }
            }
        }));
    }

    /// Watches every live row the list holds: the pins, the pages of the
    /// main and shared lists, and the open folders' rows
    /// (`watchedIds`, `useSidebarData.tsx:172-186`).
    fn watch_rows(&mut self) {
        self.send_watch(false);
    }

    /// After the rows the list holds changed: watches them and gives each
    /// new one its focus handle.
    fn rows_changed(&mut self, cx: &mut Context<Self>) {
        self.paint_mutes(true);
        self.watch_rows();
        self.sync_row_focus(cx);
        self.observe_read();
    }

    /// Every row the list holds, the pins first.
    fn held_rows(&self) -> Vec<&SessionRow> {
        held_rows(&self.state, &self.folders)
    }

    /// What the viewer has seen of each session on this server, for this
    /// run of the app.
    pub fn read_state(&self) -> &ReadState {
        &self.read
    }

    /// Whether the session `id` is unread, by the row the list holds for
    /// it; a session the list does not hold is not.
    pub fn is_unread(&self, id: &str) -> bool {
        self.held_rows()
            .into_iter()
            .find(|row| row.id == id)
            .is_some_and(|row| self.read.is_unread(row))
    }

    /// Each session the list holds, once, as the Inbox weighs it; `None`
    /// until the list has loaded.
    pub fn inbox_candidates(&self) -> Option<Vec<crate::inbox::Candidate>> {
        let ListState::Loaded(first) = &self.state else {
            return None;
        };
        let mut seen = HashSet::new();
        Some(
            self.held_rows()
                .into_iter()
                .filter(|row| seen.insert(row.id.as_str()))
                .map(|row| crate::inbox::Candidate {
                    row: row.clone(),
                    unread: self.row_unread(row),
                    muted: model::is_muted(row, &first.projects, self.viewer()),
                    viewed: self.viewing() == Some(row.id.as_str()),
                })
                .collect(),
        )
    }

    /// Why the list could not be read, while it could not.
    /// What the server said it can do, once the list read it.
    pub fn server_info(&self) -> Option<&Info> {
        self.info.as_ref()
    }

    pub fn load_failure(&self) -> Option<String> {
        match &self.state {
            ListState::Failed(error) => Some(error.message()),
            _ => None,
        }
    }

    /// Whether row `row` reads as unread here: the open row's news is
    /// already in front of the viewer, so it does only once marked unread
    /// (`useSessionIndicatorState.ts:45`).
    fn row_unread(&self, row: &SessionRow) -> bool {
        self.read.is_unread(row)
            && (self.selected.as_deref() != Some(row.id.as_str())
                || self.read.is_marked_unread(&row.id))
    }

    /// Whether the open session's page is in the main pane, rather than
    /// Settings or About.
    pub fn set_session_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        let marks = self.read.set_shown(shown, read_state::unix_now());
        self.store_read(marks);
        self.report_viewing(cx);
    }

    fn window_activation_changed(&mut self, active: bool, cx: &mut Context<Self>) {
        let marks = self.read.set_window_active(active, read_state::unix_now());
        if !marks.is_empty() {
            cx.notify();
        }
        self.store_read(marks);
        self.report_viewing(cx);
        crate::unread_badge::changed(cx);
    }

    /// The session open in front of the viewer: this window is focused and
    /// shows it.
    pub fn viewing(&self) -> Option<&str> {
        self.selected
            .as_deref()
            .filter(|id| !id.starts_with(TEMP_PREFIX) && self.read.is_viewing())
    }

    /// Tells the notifier the viewer looks at the open session, which may
    /// then notify again.
    fn report_viewing(&self, cx: &mut Context<Self>) {
        if let Some(id) = self.viewing() {
            let key = notifications::Key::new(self.server.url().clone(), id);
            cx.defer(move |cx| Notifier::viewed(key, cx));
        }
    }

    pub fn source(&self) -> &SessionSource {
        &self.source
    }

    /// What this list knows of session `id`, as a notice weighs it.
    pub fn notice_facts(&self, id: &str) -> Option<notifications::Facts> {
        let row = self.known_row(id).or_else(|| {
            self.since_read
                .get(id)
                .filter(|row| row.parent_session_id.is_none())
        })?;
        let projects = match &self.state {
            ListState::Loaded(first) => first.projects.as_slice(),
            _ => &[],
        };
        Some(notifications::Facts {
            title: model::palette_title(row),
            muted: model::is_muted(row, projects, self.viewer()),
            archived: row.archived,
            runner_offline: row.runner_online == Some(false) || self.runner_stopped.contains(id),
            status: row.status,
        })
    }

    /// Gives each session first held its baseline and follows the open
    /// session's updates. Baselines are stored only once the stored state
    /// was read, so they never write over marks that could not be read.
    fn observe_read(&mut self) {
        let rows = held_rows(&self.state, &self.folders);
        let observed = self.read.observe(rows, read_state::unix_now());
        if !observed.seeded.is_empty() && self.read.is_restored() {
            self.read_writes.try_send(observed.seeded).ok();
        }
        self.store_read(observed.seen);
    }

    /// Keeps `marks` here and mirrors each to the server's copy, in order.
    /// The server's answer never changes what is kept here
    /// (`useUnseenConversations.ts:116-128`).
    fn store_read(&self, marks: Vec<ReadMark>) {
        if marks.is_empty() {
            return;
        }
        for mark in &marks {
            self.read_mirror.try_send(mark.clone()).ok();
        }
        self.read_writes.try_send(marks).ok();
    }

    /// Shows the session the start `token` is creating, titled `title`, as
    /// the selected italic row at the top of Sessions; `None` takes it away
    /// (`beginLocalConversation`, `chatStore.ts:465-542`). Rows the list
    /// already holds are checked for the token at once.
    pub fn set_pending(&mut self, pending: Option<(String, String)>, cx: &mut Context<Self>) {
        let temp = |token: &str| format!("{TEMP_PREFIX}{token}");
        if let Some((token, _)) = &self.pending
            && self.selected.as_deref() == Some(temp(token).as_str())
        {
            self.selected = None;
        }
        self.pending = pending.map(|(token, title)| {
            let row = SessionRow {
                id: temp(&token),
                title: Some(title),
                status: Some(SessionStatus::Running),
                ..SessionRow::default()
            };
            self.selected = Some(row.id.clone());
            (token, row)
        });
        if let ListState::Loaded(first) = &self.state {
            let rows = first.rows();
            self.reconcile_pending(&rows, cx);
        }
        cx.notify();
    }

    /// Lists the session a create's answer named, as a pushed row would be,
    /// so the started session keeps its row when no push named it first
    /// (`hydrateLocalConversation`, `chatStore.ts:571-660`).
    pub fn add_created(&mut self, row: SessionRow, cx: &mut Context<Self>) {
        if self.merge_rows(std::slice::from_ref(&row), false).changed {
            cx.notify();
        }
    }

    /// Names the session `id` started here by `title` while the server
    /// has not titled it.
    pub fn name_started(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        self.started_titles.insert(id, title);
        cx.notify();
    }

    /// The title `row` shows: the server's, else the one its start had.
    fn title_of(&self, row: &SessionRow) -> Option<String> {
        row.title
            .clone()
            .filter(|title| !title.is_empty())
            .or_else(|| self.started_titles.get(&row.id).cloned())
    }

    /// The title the session `id` shows in the list, as its row has it.
    pub fn listed_title(&self, id: &str) -> Option<String> {
        self.listed_row(id).and_then(|row| self.title_of(row))
    }

    /// Tells the shell when one of `rows` is the session being started.
    fn reconcile_pending<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a SessionRow>,
        cx: &mut Context<Self>,
    ) {
        let Some((token, _)) = &self.pending else {
            return;
        };
        if let Some(row) = rows.into_iter().find(|row| created_by(row, token)) {
            cx.emit(SessionSidebarEvent::Created {
                token: token.clone(),
                id: row.id.clone(),
            });
        }
    }

    /// The row the list holds for the session `id`, as the server listed
    /// it.
    pub fn listed_row(&self, id: &str) -> Option<&SessionRow> {
        self.held_rows().into_iter().find(|row| row.id == id)
    }

    /// Takes the open session as its transcript read it, or none.
    pub fn set_open_row(&mut self, row: Option<SessionRow>) {
        self.open_row = row;
    }

    /// The row of the session `id`: the one the list holds, else the open
    /// session's as its transcript read it (`HeaderConversationMenu` reads
    /// the conversation itself, `HeaderConversationMenu.tsx:437-447`).
    /// What the switcher shows of the session `id`: its title, project and
    /// status, or none when the list no longer holds it live (archived or
    /// gone).
    pub fn switch_row(&self, id: &str) -> Option<SwitchRow> {
        let row = self.known_row(id).filter(|row| !row.archived)?;
        let projects = match &self.state {
            ListState::Loaded(first) => first.projects.as_slice(),
            _ => &[],
        };
        Some(SwitchRow {
            title: self
                .title_of(row)
                .unwrap_or_else(|| t!("sessions.untitled").to_string()),
            project: model::project_of(row, projects).map(str::to_owned),
            status: model::row_status(row),
        })
    }

    fn known_row(&self, id: &str) -> Option<&SessionRow> {
        self.held_rows()
            .into_iter()
            .find(|row| row.id == id)
            .or_else(|| self.open_row.as_ref().filter(|row| row.id == id))
    }

    /// Whether the session `id` is muted for the viewer, by its own mute or
    /// its project's.
    pub fn is_muted(&self, id: &str) -> bool {
        let projects = match &self.state {
            ListState::Loaded(first) => first.projects.as_slice(),
            _ => &[],
        };
        self.known_row(id)
            .is_some_and(|row| model::is_muted(row, projects, self.viewer()))
    }

    /// Whether the session `id` can be marked unread: its row is known and
    /// it is not muted (`canFlagUnread`, `lib/sessionMute.ts:153-156`).
    pub fn can_mark_unread(&self, id: &str) -> bool {
        self.known_row(id).is_some() && !self.is_muted(id)
    }

    fn known_update(&self, id: &str) -> Option<i64> {
        self.known_row(id).map(|row| row.updated_at)
    }

    /// Marks the session `id` unread, unless it is muted. Whether it was.
    pub fn mark_unread(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(updated_at) = self.known_update(id).filter(|_| !self.is_muted(id)) else {
            return false;
        };
        let mark = self.read.mark_unread(id, updated_at);
        self.store_read(vec![mark]);
        cx.notify();
        true
    }

    /// Marks the session `id` read. Whether its row is known.
    pub fn mark_read(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(updated_at) = self.known_update(id) else {
            return false;
        };
        let marks = self
            .read
            .mark_read(id, updated_at, read_state::unix_now())
            .into_iter()
            .collect();
        self.store_read(marks);
        cx.notify();
        true
    }

    /// The shortcut's toggle of the open session (`useToggleUnreadHotkey`,
    /// `hooks/useToggleUnreadHotkey.ts:27-35`): marked unread becomes read,
    /// a muted one stays as it is, any other becomes marked unread, each
    /// said in a toast. Nothing happens before the open session's row is
    /// known.
    pub fn toggle_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self
            .selected
            .clone()
            .filter(|id| self.known_row(id).is_some())
        else {
            return;
        };
        let message = if self.read.is_marked_unread(&id) {
            self.mark_read(&id, cx);
            t!("sessions.marked_as_read")
        } else if self.mark_unread(&id, cx) {
            t!("sessions.marked_as_unread")
        } else {
            t!("sessions.unmute_to_mark_unread")
        };
        window.push_notification(toast(shared(message)), cx);
    }

    /// Creates a focus handle for each row the list came to hold and drops
    /// the handles of the rows it no longer holds.
    fn sync_row_focus(&mut self, cx: &mut Context<Self>) {
        let held: HashSet<String> = self.held_rows().iter().map(|row| row.id.clone()).collect();
        self.row_focus.retain(|id, _| held.contains(id));
        self.actions_focus.retain(|id, _| held.contains(id));
        if self
            .row_menu
            .as_ref()
            .is_some_and(|menu| !held.contains(&menu.id))
        {
            self.row_menu = None;
        }
        for id in held {
            self.row_focus
                .entry(id.clone())
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
            self.actions_focus
                .entry(id)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        self.sync_folder_focus(cx);
    }

    /// Sends the watch; `afresh`, even when the rows are the ones watched
    /// already, so a reload hears again what changed while it read.
    fn send_watch(&mut self, afresh: bool) {
        let ListState::Loaded(first) = &self.state else {
            return;
        };
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let folders = self
            .folders
            .iter()
            .filter(|(name, _)| self.open.contains(*name))
            .filter_map(|(_, folder)| match folder {
                FolderState::Loaded(folder) => Some(folder.pages.rows()),
                _ => None,
            });
        let mut rows: Vec<&SessionRow> = first.pinned.iter().chain(first.mine.rows()).collect();
        if let Some(shared) = &first.shared {
            rows.extend(shared.rows());
        }
        rows.extend(folders.flatten());
        let ids = rows
            .into_iter()
            .filter(|row| !row.archived)
            .map(|row| row.id.clone())
            .chain(self.selected.clone());
        if afresh {
            live.watch_afresh(ids);
        } else {
            live.watch(ids);
        }
    }

    fn take_live(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let mut hosts_moved = false;
        let mut transitions = Vec::new();
        while let Some(tagged) = self.live.as_ref().and_then(LiveUpdates::try_next) {
            match tagged.event {
                LiveEvent::Connected => {
                    self.baselines.clear();
                    self.reached(cx);
                    self.opened_at = Some(cx.background_executor().now());
                    self.refused_bearer = false;
                    self._health_poll = None;
                    self.arm_watchdog(cx);
                    self.poll_refresh(cx);
                    if std::mem::take(&mut self.refresh_on_open) {
                        self.refresh(cx);
                    }
                }
                LiveEvent::Frame(frame) => {
                    self.arm_watchdog(cx);
                    self.departures.note(&frame);
                    match &frame {
                        UpdateFrame::Snapshot(rows) | UpdateFrame::Changed(rows) => {
                            let live = matches!(frame, UpdateFrame::Changed(_));
                            for row in rows {
                                if row.runner_online == Some(true) {
                                    self.runner_stopped.remove(&row.id);
                                }
                                if let Some(online) = row.host_online
                                    && self.host_liveness.insert(row.id.clone(), online)
                                        != Some(online)
                                {
                                    hosts_moved = true;
                                }
                                self.since_read.insert(row.id.clone(), row.clone());
                                if !live {
                                    self.baselines.seed(row);
                                } else if let Some(transition) = self.baselines.live(row) {
                                    transitions.push((row.id.clone(), transition));
                                }
                            }
                            self.reconcile_pending(rows, cx);
                        }
                        UpdateFrame::Removed(ids) => {
                            for id in ids {
                                self.since_read.remove(id);
                            }
                        }
                        UpdateFrame::HostsChanged => cx.emit(SessionSidebarEvent::HostsChanged),
                        UpdateFrame::Heartbeat | UpdateFrame::Other => {}
                    }
                    if self
                        .selected
                        .as_ref()
                        .is_some_and(|id| !self.display().keeps_selected(id, &frame))
                    {
                        self.select(None, cx);
                    }
                    let merged = self.apply_frame(frame);
                    changed |= merged.changed;
                    if merged.left {
                        self.refill_soon(cx);
                    }
                }
                LiveEvent::Refused(LoadError::Ended(ended)) => {
                    self._watchdog = None;
                    cx.emit(SessionSidebarEvent::SignInEnded(ended));
                }
                LiveEvent::Refused(LoadError::Request(RequestError::Unreachable(reason))) => {
                    self.not_reached(reason, cx);
                    self.went_down(cx);
                }
                LiveEvent::Refused(refused) => {
                    self.reached(cx);
                    let bearer = matches!(refused, LoadError::Request(RequestError::Unauthorized));
                    self.went_down(cx);
                    if bearer && !std::mem::replace(&mut self.refused_bearer, true) {
                        self.refresh(cx);
                    }
                }
                LiveEvent::Closed(_) => self.went_down(cx),
            }
        }
        if changed {
            self.rows_changed(cx);
        }
        if changed || hosts_moved {
            cx.notify();
        }
        if !transitions.is_empty() {
            let server = self.server.url().clone();
            cx.defer(move |cx| {
                for (id, transition) in transitions {
                    Notifier::transition(
                        notifications::Key::new(server.clone(), id),
                        transition,
                        cx,
                    );
                }
            });
        }
    }

    /// The socket reached the server, which answered.
    fn reached(&mut self, cx: &mut Context<Self>) {
        self.unreachable = None;
        self._unreachable_notice = None;
        if std::mem::take(&mut self.server_unreachable) {
            cx.notify();
        }
    }

    /// The socket could not reach the server for `reason`. Once that has
    /// lasted [`UNREACHABLE_NOTICE`], the window says so while the socket
    /// goes on trying.
    fn not_reached(&mut self, reason: Unreachable, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let since = self.unreachable.as_ref().map_or(now, |(since, _)| *since);
        self.unreachable = Some((since, reason));
        if self._unreachable_notice.is_some() || self.server_unreachable {
            return;
        }
        let wait = UNREACHABLE_NOTICE.saturating_sub(now.saturating_duration_since(since));
        self._unreachable_notice = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this._unreachable_notice = None;
                if this.unreachable.is_some() {
                    this.server_unreachable = true;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Why the server has been unreachable long enough for the window to
    /// say so, while it is.
    pub fn server_unreachable(&self) -> Option<&Unreachable> {
        self.unreachable
            .as_ref()
            .filter(|_| self.server_unreachable)
            .map(|(_, reason)| reason)
    }

    /// The socket was refused or closed: it opens again after a wait, and
    /// the list is read again once it does.
    fn went_down(&mut self, cx: &mut Context<Self>) {
        self._watchdog = None;
        self.baselines.clear();
        self.refresh_on_open = true;
        let was_open = self.opened_at.is_some();
        self.reopen_later(cx);
        if was_open {
            self.poll_refresh(cx);
        }
        self.poll_health(cx);
    }

    /// While the socket is down, asks after the open session's host every
    /// [`HEALTH_POLL`], waiting twice as long after each failed ask up to
    /// [`HEALTH_POLL_MAX`] (`useRunnerHealth.ts:113-170`). The socket
    /// opening again ends it.
    fn poll_health(&mut self, cx: &mut Context<Self>) {
        if self._health_poll.is_some() {
            return;
        }
        let Some(origin) = self.live_origin().cloned() else {
            return;
        };
        self._health_poll = Some(cx.spawn(async move |this, cx| {
            let mut wait = HEALTH_POLL;
            loop {
                cx.background_executor().timer(wait).await;
                let asked = this.update(cx, |this, _| {
                    this.is_live(&origin)
                        .then(|| this.selected.clone().map(|id| (this.source.clone(), id)))
                });
                let Ok(Some(asked)) = asked else {
                    return;
                };
                let Some((source, id)) = asked else {
                    wait = HEALTH_POLL;
                    continue;
                };
                let ids = vec![id];
                let answer = cx
                    .background_spawn(async move { source.host_liveness(&ids) })
                    .await;
                wait = match answer {
                    Ok(liveness) => {
                        let taken = this.update(cx, |this, cx| {
                            if this.is_live(&origin) && this.take_liveness(liveness) {
                                cx.notify();
                            }
                        });
                        if taken.is_err() {
                            return;
                        }
                        HEALTH_POLL
                    }
                    Err(_) => (wait * 2).min(HEALTH_POLL_MAX),
                };
            }
        }));
    }

    /// Takes what a health poll said of each session's host; whether any
    /// changed.
    fn take_liveness(&mut self, liveness: HashMap<String, bool>) -> bool {
        let mut moved = false;
        for (id, online) in liveness {
            moved |= self.host_liveness.insert(id, online) != Some(online);
        }
        moved
    }

    /// Whether one of the list's menus is open: a row's, a project's or the
    /// filter.
    pub fn menu_open(&self) -> bool {
        self.row_menu.is_some() || self.project_menu.is_some() || self.filter.open
    }

    /// Whether the host of the session `id` is connected, as the socket or
    /// the health poll last said, else as its list row says.
    pub fn host_online(&self, id: &str) -> Option<bool> {
        self.host_liveness
            .get(id)
            .copied()
            .or_else(|| self.listed_row(id).and_then(|row| row.host_online))
    }

    /// Expects a frame within [`WATCHDOG`]; with none, opens the socket
    /// again (`armWatchdog`, `sessionUpdatesSocket.ts:271-298`).
    fn arm_watchdog(&mut self, cx: &mut Context<Self>) {
        let Some(origin) = self.live_origin().cloned() else {
            return;
        };
        self._watchdog = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WATCHDOG).await;
            this.update(cx, |this, cx| {
                if !this.is_live(&origin) {
                    return;
                }
                this._watchdog = None;
                this.opened_at = None;
                this.failed_openings = 0;
                this.refresh_on_open = true;
                this.poll_refresh(cx);
                if let Some(live) = &this.live {
                    live.reconnect();
                }
            })
            .ok();
        }));
    }

    /// Opens the socket again after the wait the failed openings so far
    /// call for. A socket that stayed open [`live::HEALTHY_CONNECTION`]
    /// starts the waits over (`sessionUpdatesSocket.ts:253-263`).
    fn reopen_later(&mut self, cx: &mut Context<Self>) {
        let Some(origin) = self.live_origin().cloned() else {
            return;
        };
        let now = cx.background_executor().now();
        if self
            .opened_at
            .take()
            .is_some_and(|opened| now - opened >= live::HEALTHY_CONNECTION)
        {
            self.failed_openings = 0;
        }
        self.failed_openings += 1;
        let delay = live::reconnect_delay(self.failed_openings, live::jitter());
        self._reconnect = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, _| {
                if let Some(live) = this.live.as_ref().filter(|live| live.is_current(&origin)) {
                    live.reconnect();
                }
            })
            .ok();
        }));
    }

    /// Reads the list again every [`REFRESH_ONLINE`] while the socket is
    /// open and every [`REFRESH_OFFLINE`] while it is not, counting from
    /// now.
    fn poll_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(origin) = self.live_origin().cloned() else {
            return;
        };
        let every = if self.opened_at.is_some() {
            REFRESH_ONLINE
        } else {
            REFRESH_OFFLINE
        };
        self._refresh_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(every).await;
                let polled = this.update(cx, |this, cx| {
                    if this.is_live(&origin) {
                        this.refresh(cx);
                    }
                });
                if polled.is_err() {
                    return;
                }
            }
        }));
    }

    /// Reads the list again soon after rows left it, to fill the gap they
    /// left: [`REFILL_DEBOUNCE`] after the last of them, and no sooner than
    /// [`REFILL_GAP`] after the last read (`listReconcileScheduler.ts:16-28`,
    /// `SessionUpdatesProvider.tsx:288-302, 593-623`).
    fn refill_soon(&mut self, cx: &mut Context<Self>) {
        let Some(origin) = self.live_origin().cloned() else {
            return;
        };
        let now = cx.background_executor().now();
        let at = self
            .refreshed_at
            .map_or(now, |refreshed| refreshed + REFILL_GAP)
            .max(now + REFILL_DEBOUNCE);
        self._refill = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(at - now).await;
            this.update(cx, |this, cx| {
                if this.is_live(&origin) {
                    this._refill = None;
                    this.refresh(cx);
                }
            })
            .ok();
        }));
    }

    /// Reads again, from the top, as many rows of each list as were read,
    /// up to [`model::MAX_REFRESH`], with the pins, the folders and the
    /// open folders' rows, and takes them in place of what they cover
    /// (`refreshScopeWindow`, `lib/sidebarData.ts:34-70`). So sessions
    /// created or deleted while the socket missed them come and go, and a
    /// short run the socket never reported ends on its latest state.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let ListState::Loaded(first) = &self.state else {
            return;
        };
        let Some(origin) = self.live_origin().cloned() else {
            return;
        };
        let display = self.display();
        let page = SessionsQuery::PAGE_SIZE;
        let mine = first.mine.refresh_limit(page);
        let mine = (display.list_query().limited(mine), mine);
        let shared = display
            .shared_query()
            .zip(first.shared.as_ref())
            .map(|(query, pages)| {
                let limit = pages.refresh_limit(page);
                (query.limited(limit), limit)
            });
        let folders: Vec<(String, SessionsQuery, u32)> = self
            .folders
            .iter()
            .filter(|(name, _)| self.open.contains(*name))
            .filter_map(|(name, folder)| match folder {
                FolderState::Loaded(folder) => {
                    let limit = folder.pages.refresh_limit(SessionsQuery::FOLDER_PAGE_SIZE);
                    let query = display.folder_query(name).limited(limit);
                    Some((name.clone(), query, limit))
                }
                _ => None,
            })
            .collect();
        let source = self.source.clone();
        self.since_read.clear();
        self.refreshed_at = Some(cx.background_executor().now());
        let work = cx.background_spawn(async move {
            let projects = source.projects()?;
            let mine = (source.sessions(&mine.0)?, mine.1);
            let shared = match shared {
                Some((query, limit)) => Some((source.sessions(&query)?, limit)),
                None => None,
            };
            let pinned = source.pins()?;
            let folders = folders
                .into_iter()
                .map(|(name, query, limit)| Ok((name, source.sessions(&query)?, limit)))
                .collect::<Result<Vec<_>, LoadError>>()?;
            Ok::<_, LoadError>(Refreshed {
                projects,
                mine,
                shared,
                pinned,
                folders,
            })
        });
        self._refresh = Some(cx.spawn(async move |this, cx| {
            let refreshed = work.await;
            this.update(cx, |this, cx| this.take_refresh(&origin, refreshed, cx))
                .ok();
        }));
    }

    /// Takes a refresh, unless it was started for older live updates.
    fn take_refresh(
        &mut self,
        origin: &LiveOrigin,
        refreshed: Result<Refreshed, LoadError>,
        cx: &mut Context<Self>,
    ) {
        if !self.is_live(origin) {
            return;
        }
        if let Ok(refreshed) = &refreshed {
            let rows = refreshed
                .mine
                .0
                .data
                .iter()
                .chain(refreshed.shared.iter().flat_map(|(page, _)| &page.data))
                .chain(&refreshed.pinned)
                .chain(refreshed.folders.iter().flat_map(|(_, page, _)| &page.data));
            self.reconcile_pending(rows, cx);
        }
        if let (Ok(refreshed), Some(id)) = (&refreshed, self.selected.clone()) {
            let seen: Vec<SessionRow> = refreshed
                .mine
                .0
                .data
                .iter()
                .chain(refreshed.shared.iter().flat_map(|(page, _)| &page.data))
                .chain(&refreshed.pinned)
                .chain(refreshed.folders.iter().flat_map(|(_, page, _)| &page.data))
                .filter(|row| row.id == id)
                .cloned()
                .collect();
            let missing = seen.is_empty() && !self.since_read.contains_key(&id);
            if !self
                .display()
                .keeps_selected(&id, &UpdateFrame::Changed(seen))
            {
                self.select(None, cx);
            } else if missing {
                self.confirm_selected(id, cx);
            }
        }
        let display = self.display();
        let ListState::Loaded(first) = &mut self.state else {
            return;
        };
        let viewer = self.server.user_id();
        let departures = &self.departures;
        match refreshed {
            Ok(refreshed) => {
                let page = SessionsQuery::PAGE_SIZE;
                first.projects = refreshed.projects;
                let (mine, limit) = refreshed.mine;
                let mine = departures.filter(mine, |row| display.keeps(row));
                first.mine.refresh(mine, limit, page);
                if let (Some((shared, limit)), Some(pages)) =
                    (refreshed.shared, first.shared.as_mut())
                {
                    pages.refresh(departures.filter(shared, |row| !row.archived), limit, page);
                }
                first.pinned = refreshed.pinned;
                first
                    .pinned
                    .retain(|row| !row.archived && departures.admits(row));
                for (name, rows, limit) in refreshed.folders {
                    let project = first.projects.iter().find(|project| project.name == name);
                    let rows = departures.filter(rows, |row| {
                        project.is_none_or(|project| display.keeps_in(row, project, viewer))
                    });
                    if let Some(FolderState::Loaded(folder)) = self.folders.get_mut(&name) {
                        folder
                            .pages
                            .refresh(rows, limit, SessionsQuery::FOLDER_PAGE_SIZE);
                    }
                }
                self.refresh_failed = None;
                self.replay_since_read();
                self.rows_changed(cx);
            }
            Err(LoadError::Ended(ended)) => {
                self.refresh_failed = Some(LoadError::Ended(ended.clone()));
                cx.emit(SessionSidebarEvent::SignInEnded(ended));
            }
            Err(error) => self.refresh_failed = Some(error),
        }
        cx.notify();
    }

    /// Asks the server whether the selected session `id`, which a read of
    /// the lists left out, is still there: deleted, or archived while the
    /// list shows live sessions, it is no longer selected. Any other
    /// answer, or none, keeps it.
    fn confirm_selected(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(origin) = self.live_origin().cloned() else {
            return;
        };
        let source = self.source.clone();
        let work = cx.background_spawn({
            let id = id.clone();
            async move { source.session(&id) }
        });
        self._confirm = Some(cx.spawn(async move |this, cx| {
            let found = work.await;
            this.update(cx, |this, cx| {
                if !this.is_live(&origin) || this.selected.as_deref() != Some(id.as_str()) {
                    return;
                }
                let gone = match found {
                    Ok(row) => row.archived && this.display() != Display::Archived,
                    Err(LoadError::Request(error)) => error.is_not_found(),
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(SessionSidebarEvent::SignInEnded(ended));
                        false
                    }
                };
                if gone {
                    this.select(None, cx);
                }
            })
            .ok();
        }));
    }

    /// Plays the rows frames brought since the list was last read over
    /// what that read returned: a frame's copy wins over a row read no
    /// later than it, and a session discovered meanwhile stays listed.
    fn replay_since_read(&mut self) {
        if self.since_read.is_empty() {
            return;
        }
        let rows: Vec<SessionRow> = self
            .since_read
            .values()
            .filter(|row| self.departures.admits(row))
            .cloned()
            .collect();
        self.merge_rows(&rows, true);
    }

    /// Updates the rows the list holds from one frame. A snapshot or a
    /// change replaces rows in place, drops the ones that left a list
    /// (archived, taken out of the archive, filed elsewhere) and adds the
    /// ones that joined one within the pages read; a removal drops the rows
    /// everywhere.
    fn apply_frame(&mut self, frame: UpdateFrame) -> model::Merged {
        match frame {
            UpdateFrame::Snapshot(rows) | UpdateFrame::Changed(rows) => {
                self.merge_rows(&rows, false)
            }
            UpdateFrame::Removed(ids) => {
                let ListState::Loaded(first) = &mut self.state else {
                    return model::Merged::default();
                };
                let mut any = first.mine.remove(&ids);
                any |= first
                    .shared
                    .as_mut()
                    .is_some_and(|shared| shared.remove(&ids));
                any |= model::remove(&mut first.pinned, &ids);
                for folder in self.folders.values_mut() {
                    if let FolderState::Loaded(folder) = folder {
                        any |= folder.pages.remove(&ids);
                    }
                }
                model::Merged {
                    changed: any,
                    left: any,
                }
            }
            UpdateFrame::Heartbeat | UpdateFrame::HostsChanged | UpdateFrame::Other => {
                model::Merged::default()
            }
        }
    }

    /// Merges `rows` into every list; `replayed`, only where they are no
    /// older than the rows read since. A sub-agent's row never joins a
    /// list: the lists hold top-level sessions only
    /// (`SessionUpdatesProvider.tsx:265-274`).
    fn merge_rows(&mut self, rows: &[SessionRow], replayed: bool) -> model::Merged {
        let ListState::Loaded(first) = &mut self.state else {
            return model::Merged::default();
        };
        let top_level: Vec<SessionRow>;
        let rows = if rows.iter().any(|row| row.parent_session_id.is_some()) {
            top_level = rows
                .iter()
                .filter(|row| row.parent_session_id.is_none())
                .cloned()
                .collect();
            top_level.as_slice()
        } else {
            rows
        };
        let display = self.display.unwrap_or_default();
        let viewer = self.server.user_id();
        let mut merged = first.mine.merge(
            rows,
            replayed,
            |row| display.keeps(row),
            |row| display.discovers(row, viewer),
        );
        if let Some(shared) = first.shared.as_mut() {
            merged |= shared.merge(
                rows,
                replayed,
                |row| !row.archived,
                |row| display.discovers_shared(row, viewer),
            );
        }
        merged |= model::merge_pins(&mut first.pinned, rows, replayed);
        for (name, folder) in &mut self.folders {
            let FolderState::Loaded(folder) = folder else {
                continue;
            };
            let Some(project) = first.projects.iter().find(|project| &project.name == name) else {
                continue;
            };
            merged |= folder.pages.merge(
                rows,
                replayed,
                |row| display.keeps_in(row, project, viewer),
                |row| display.discovers_in(row, project, viewer),
            );
        }
        merged
    }

    /// Shows the saved mutes over the rows and folders held: the value of a
    /// save still running or in its grace wins. With `read`, they were just
    /// read from the server, and one that said otherwise is noted.
    fn paint_mutes(&mut self, read: bool) {
        let ListState::Loaded(first) = &mut self.state else {
            return;
        };
        let saved: Vec<Project> = self.project_mutes.values().cloned().collect();
        for project in saved {
            if read
                && let Some(listed) = first
                    .projects
                    .iter()
                    .find(|listed| listed.name == project.name)
            {
                self.project_mutes.read(&project.name, listed);
            }
            model::upsert_project(&mut first.projects, project);
        }
        let mutes = &mut self.mutes;
        let mut paint = |row: &mut SessionRow| {
            if let Some(muted) = mutes.value(&row.id).copied() {
                if read {
                    mutes.read(&row.id, &model::is_muted_alone(row));
                }
                model::set_muted_alone(row, muted);
            }
        };
        first.pinned.iter_mut().for_each(&mut paint);
        first.mine.rows_mut().iter_mut().for_each(&mut paint);
        if let Some(shared) = first.shared.as_mut() {
            shared.rows_mut().iter_mut().for_each(&mut paint);
        }
        for folder in self.folders.values_mut() {
            if let FolderState::Loaded(folder) = folder {
                folder.pages.rows_mut().iter_mut().for_each(&mut paint);
            }
        }
    }

    /// The held row `id` and the folders, if the list holds it.
    fn held(&self, id: &str) -> Option<(&SessionRow, &[Project])> {
        let ListState::Loaded(first) = &self.state else {
            return None;
        };
        let row = self.held_rows().into_iter().find(|row| row.id == id)?;
        Some((row, first.projects.as_slice()))
    }

    /// The items of `row`'s menu. Mute shows only where the server keeps a
    /// mute per viewer (`Sidebar.tsx:5771-5772`). An unread row offers Mark
    /// as read, muted or not; a read row, or the open one not marked unread,
    /// Mark as unread unless it is muted (`Sidebar.tsx:5788-5813, 6574`). Stop session shows where the runner can
    /// be stopped, and works for the owner only (`Sidebar.tsx:5884-5911`).
    fn row_actions(&self, row: &SessionRow, projects: &[Project]) -> Vec<RowAction> {
        let mute = self
            .info
            .as_ref()
            .is_some_and(|info| info.session_mute)
            .then(|| RowAction::Mute(model::mute_item(row, projects, self.viewer())));
        let read = if self.row_unread(row) {
            Some(RowAction::MarkRead)
        } else {
            (!model::is_muted(row, projects, self.viewer())).then_some(RowAction::MarkUnread)
        };
        let stop = (model::can_stop(row) && !self.runner_stopped.contains(&row.id)).then(|| {
            RowAction::StopSession {
                owned: model::is_owned(row, self.viewer()),
                stopping: self.stops.contains_key(&row.id),
            }
        });
        (self.own_window.as_deref() != Some(row.id.as_str()))
            .then_some(RowAction::OpenInNewWindow)
            .into_iter()
            .chain(mute)
            .chain(read)
            .chain(stop)
            .chain([RowAction::Archive])
            .collect()
    }

    fn held_actions(&self, id: &str) -> Vec<RowAction> {
        self.held(id)
            .map(|(row, projects)| self.row_actions(row, projects))
            .unwrap_or_default()
    }

    /// Opens the menu of the session `id` with nothing highlighted, from
    /// the pointer and the keyboard alike, as the design shows it; the
    /// arrows then move in. A second press closes it.
    fn toggle_row_menu(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.row_menu.as_ref().is_some_and(|menu| menu.id == id) {
            self.close_row_menu(window, cx);
            return;
        }
        self.row_menu = Some(RowMenu {
            id,
            highlighted: None,
        });
        self.row_menu_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the row menu and gives focus back to its button, as a Radix
    /// menu returns it to its trigger.
    fn close_row_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.row_menu.take() else {
            return;
        };
        if let Some(focus) = self.actions_focus.get(&menu.id) {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn highlight_row_action(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.row_menu
            && menu.highlighted != Some(at)
        {
            menu.highlighted = Some(at);
            cx.notify();
        }
    }

    /// The row menu's keys, as Radix's menu takes them: the arrows, Home
    /// and End move the highlight over the items that work, Enter or Space
    /// picks it, Escape and Tab close.
    fn row_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.row_menu.clone() else {
            return;
        };
        let actions = self.held_actions(&menu.id);
        let enabled: Vec<usize> = (0..actions.len())
            .filter(|at| actions[*at].enabled())
            .collect();
        let place = menu
            .highlighted
            .and_then(|at| enabled.iter().position(|enabled| *enabled == at));
        let next = match event.keystroke.key.as_str() {
            "down" => place.map_or(Some(0), |place| Some((place + 1) % enabled.len())),
            "up" => Some(place.map_or(enabled.len().wrapping_sub(1), |place| {
                place.checked_sub(1).unwrap_or(enabled.len() - 1)
            })),
            "home" => Some(0),
            "end" => Some(enabled.len().wrapping_sub(1)),
            "enter" | "space" => {
                if let Some(action) = menu.highlighted.and_then(|at| actions.get(at)) {
                    self.pick_row_action(menu.id, *action, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "escape" | "tab" => {
                self.close_row_menu(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if let Some(at) = next.and_then(|place| enabled.get(place)) {
            self.highlight_row_action(*at, cx);
        }
        cx.stop_propagation();
    }

    fn pick_row_action(
        &mut self,
        id: String,
        action: RowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !action.enabled() {
            return;
        }
        self.close_row_menu(window, cx);
        match action {
            RowAction::Mute(item) => self.set_muted(id, item == MuteItem::Mute, window, cx),
            RowAction::MarkUnread => {
                self.mark_unread(&id, cx);
            }
            RowAction::MarkRead => {
                self.mark_read(&id, cx);
            }
            RowAction::StopSession { .. } => self.confirm_stop(id, window, cx),
            RowAction::OpenInNewWindow => cx.emit(SessionSidebarEvent::OpenInNewWindow(id)),
            _ => {}
        }
    }

    /// Mutes or unmutes the session `id` for the viewer: the row changes at
    /// once and the server is told; if it refuses, the row goes back and a
    /// toast says so. A session saves one mute at a time
    /// (`useSetConversationMuted`, `useConversations.ts:2376-2417`).
    fn set_muted(&mut self, id: String, muted: bool, window: &mut Window, cx: &mut Context<Self>) {
        let generation = match self.mutes.begin(&id, Some(muted)) {
            Ok(generation) => generation,
            Err(StillSaving) => {
                window.push_notification(toast(shared(t!("sessions.still_saving"))), cx);
                return;
            }
        };
        self.paint_mutes(false);
        cx.notify();
        let source = self.source.clone();
        let work = cx.background_spawn({
            let id = id.clone();
            async move { source.set_muted(&id, muted) }
        });
        let epoch = self.epoch;
        let task = cx.spawn_in(window, {
            let id = id.clone();
            async move |this, cx| {
                let saved = work.await;
                this.update_in(cx, |this, window, cx| {
                    if this.epoch != epoch {
                        return;
                    }
                    let settled = match &saved {
                        Ok(row) => model::is_muted_alone(row),
                        Err(_) => !muted,
                    };
                    this.mutes.settle(&id, generation, Some(settled));
                    this.paint_mutes(false);
                    if let Err(error) = saved {
                        let failed = if muted {
                            t!("sessions.mute_failed")
                        } else {
                            t!("sessions.unmute_failed")
                        };
                        window.push_notification(toast(shared(failed)), cx);
                        if let LoadError::Ended(ended) = error {
                            cx.emit(SessionSidebarEvent::SignInEnded(ended));
                        }
                    }
                    this.end_grace_later(id, generation, cx);
                    cx.notify();
                })
                .ok();
            }
        });
        self._mute_saves.insert(id, task);
    }

    /// Lets rows read from the server show their own mute again once the
    /// save's grace ends, and reads the list again if one said otherwise
    /// meanwhile (`sessionMute.ts:181-208`).
    fn end_grace_later(&mut self, id: String, generation: u64, cx: &mut Context<Self>) {
        let task = cx.spawn({
            let id = id.clone();
            async move |this, cx| {
                cx.background_executor().timer(mute::GRACE).await;
                this.update(cx, |this, cx| {
                    if this.mutes.expire(&id, generation) {
                        this.refresh(cx);
                    }
                })
                .ok();
            }
        });
        self._mute_grace.insert(id, task);
    }

    /// A session's row: its title, then the users icon when it is shared
    /// and the row's one marker (`Sidebar.tsx:6585-6830, 7144-7186`). While
    /// the pill shows, the title keeps a fixed reserve at its end and the
    /// pill and the users icon sit at fixed places over it. A
    /// click, or Enter or Space once Tab reaches it, selects it; the
    /// selected row takes the active tint (`--sidebar-active`). While the
    /// pointer is over it, its button has keyboard focus or its menu is
    /// open, its trailing buttons take the place of those icons
    /// (`Sidebar.tsx:7188-7340`).
    fn session_row(
        &self,
        row: &SessionRow,
        projects: &[Project],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let viewer = self.viewer();
        let selected = self.selected.as_deref() == Some(row.id.as_str());
        let title = self
            .title_of(row)
            .unwrap_or_else(|| t!("sessions.untitled").to_string());
        let muted = model::is_muted(row, projects, viewer);
        let marker = model::row_marker(row, self.row_unread(row), muted);
        let sharing = model::sharing(row, viewer).map(|sharing| match sharing {
            Sharing::WithOthers => t!("sessions.shared_with_others"),
            Sharing::WithYou => t!("sessions.shared_with_you"),
        });
        let focus = self.row_focus.get(&row.id).cloned();
        let menu = self
            .row_menu
            .as_ref()
            .filter(|menu| menu.id == row.id)
            .map(|menu| menu.highlighted);
        let keyboard = window.last_input_was_keyboard()
            && [self.row_focus.get(&row.id), self.actions_focus.get(&row.id)]
                .into_iter()
                .flatten()
                .any(|focus| focus.is_focused(window));
        let buttons_shown =
            menu.is_some() || keyboard || self.hovered.as_deref() == Some(row.id.as_str());
        let colors = AppColors::of(cx);
        let theme = cx.theme();
        let (muted_fg, hover) = (theme.muted_foreground, theme.muted);
        let fg = if muted {
            muted_fg
        } else if selected {
            colors.sidebar_active_foreground
        } else {
            theme.foreground
        };
        let session = row.id.clone();
        let hovered = row.id.clone();
        let trailing = !buttons_shown && (marker.is_some() || sharing.is_some());
        let awaiting = matches!(marker, Some(RowMarker::Status(RowStatus::NeedsResponse(_))));
        let shared_icon = |sharing: SharedString| {
            div()
                .id(SharedString::from(format!("session-shared-{}", row.id)))
                .flex()
                .flex_shrink_0()
                .justify_center()
                .child(lucide("users").size(px(14.)).text_color(muted_fg))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(sharing.clone()).build(window, cx)
                })
        };
        let probe = selected.then(|| self.reveal_probe(&row.id, cx));
        let marker_element = |marker: RowMarker| match marker {
            RowMarker::Status(status) => status_badge(&row.id, status, cx).into_any_element(),
            RowMarker::Unread => unread_dot(&row.id, cx).into_any_element(),
            RowMarker::Muted => div()
                .id(SharedString::from(format!("session-muted-{}", row.id)))
                .test_support()
                .role(Role::Image)
                .aria_label(shared(t!("sessions.muted")))
                .flex_shrink_0()
                .child(lucide("bell-off").size(px(14.)).text_color(muted_fg))
                .into_any_element(),
        };
        let slot_top = px((ROW_HEIGHT - STATUS_SLOT) / 2.);
        // A row with neither the pill nor the users icon lays its marker
        // after the title; otherwise the title keeps the official reserve
        // and the users icon and marker sit at fixed places over it
        // (`TRAILING_SLOT_LAYOUT`, `Sidebar.tsx:462-467, 7144-7186`).
        let in_flow = !awaiting && sharing.is_none();
        let (reserve, shared_inset) = match (awaiting, &sharing, &marker) {
            (true, Some(_), _) => (Some(PILL_SHARED_RESERVE), PILL_RESERVE),
            (true, None, _) => (Some(PILL_RESERVE), PILL_RESERVE),
            (false, Some(_), Some(_)) => (Some(MARKER_SHARED_RESERVE), MARKER_RESERVE),
            (false, Some(_), None) => (Some(MARKER_RESERVE), PILL_INSET),
            (false, None, _) => (None, 0.),
        };
        let marker_inset = if awaiting { PILL_INSET } else { ROW_INSET };
        let branch = model::row_branch(row, &self.shown).map(|branch| {
            row_meta(&row.id, branch, cx)
                .pe(px(reserve.unwrap_or(ROW_INSET)), cx)
                .text_color(muted_fg)
        });
        div()
            .id(SharedString::from(format!("session-row-{}", row.id)))
            .test_support()
            .role(Role::ListItem)
            .aria_label(title.clone())
            .aria_selected(selected)
            .children(probe)
            .when_some(sharing.clone(), |this, sharing| {
                this.aria_description(shared(sharing))
            })
            .when_some(focus, |this, focus| this.track_focus(&focus))
            .relative()
            .rounded(px(ROW_RADIUS))
            .map(|this| {
                if selected {
                    this.bg(colors.sidebar_active)
                } else {
                    this.hover(move |style| style.bg(hover))
                        .focus_visible(move |style| style.bg(hover))
                }
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let now = over.then(|| hovered.clone());
                if *over || this.hovered.as_ref() == Some(&hovered) {
                    this.hovered = now;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.choose(session.clone(), cx)))
            .child(
                row_frame(ROW_INSET, cx)
                    .text_color(fg)
                    .map(|this| match (buttons_shown, reserve) {
                        (true, _) => this.pe(px(ROW_BUTTONS_RESERVE), cx),
                        (false, Some(reserve)) => this.pe(px(reserve), cx),
                        (false, None) => this,
                    })
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .when(trailing && in_flow, |this| {
                        this.children(marker.clone().map(marker_element))
                    }),
            )
            .children(branch)
            .when(trailing && !in_flow, |this| {
                this.children(sharing.map(|sharing| {
                    shared_icon(shared(sharing))
                        .absolute()
                        .top(slot_top)
                        .inset_e(px(shared_inset), cx)
                        .w(px(SHARED_BOX))
                        .h(px(STATUS_SLOT))
                        .items_center()
                }))
                .children(marker.map(|marker| {
                    div()
                        .absolute()
                        .top(slot_top)
                        .inset_e(px(marker_inset), cx)
                        .flex()
                        .h(px(STATUS_SLOT))
                        .items_center()
                        .child(marker_element(marker))
                }))
            })
            .child(self.row_buttons(row, projects, buttons_shown, menu, window, cx))
    }

    /// The session being started: italic, with the running spinner, and no
    /// buttons until the server names it.
    fn pending_row(&self, row: &SessionRow, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = self.selected.as_deref() == Some(row.id.as_str());
        let title = row.title.clone().unwrap_or_default();
        let colors = AppColors::of(cx);
        let theme = cx.theme();
        let hover = theme.muted;
        let fg = if selected {
            colors.sidebar_active_foreground
        } else {
            theme.foreground
        };
        let session = row.id.clone();
        let probe = selected.then(|| self.reveal_probe(&row.id, cx));
        div()
            .id(SharedString::from(format!("session-row-{}", row.id)))
            .test_support()
            .role(Role::ListItem)
            .aria_label(shared(title.clone()))
            .aria_selected(selected)
            .children(probe)
            .relative()
            .rounded(px(ROW_RADIUS))
            .map(|this| {
                if selected {
                    this.bg(colors.sidebar_active)
                } else {
                    this.hover(move |style| style.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| this.choose(session.clone(), cx)))
            .child(
                row_frame(ROW_INSET, cx)
                    .text_color(fg)
                    .child(div().flex_1().min_w_0().truncate().italic().child(title))
                    .child(status_badge(&row.id, RowStatus::Running, cx)),
            )
    }

    /// A row's trailing buttons: Pin and Archive, disabled until their
    /// specs, and the actions button that opens the row's menu. They are
    /// always laid out, so Tab reaches the actions button after its row,
    /// and show only when [`Self::session_row`] says so.
    fn row_buttons(
        &self,
        row: &SessionRow,
        projects: &[Project],
        shown: bool,
        menu: Option<Option<usize>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let rtl = l10n::is_rtl(cx);
        let open = menu.is_some();
        let theme = cx.theme();
        let (muted, muted_fg, fg) = (theme.muted, theme.muted_foreground, theme.foreground);
        let hover = if theme.is_dark() {
            muted.opacity(0.5)
        } else {
            muted
        };
        let quiet = |id: String, icon: &str, label: SharedString, tooltip: SharedString| {
            Button::new(SharedString::from(id))
                .ghost()
                .size(px(ROW_BUTTON))
                .rounded(px(ROW_RADIUS))
                .icon(lucide(icon).size(px(ROW_BUTTON_ICON)))
                .text_color(muted_fg)
                .accessibility_label(label)
                .tooltip(tooltip)
                .disabled(true)
        };
        let id = row.id.clone();
        let mut trigger = Button::new(SharedString::from(format!("session-actions-{}", row.id)))
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(if open { fg } else { muted_fg })
                    .hover(if open { transparent_black() } else { hover })
                    .active(transparent_black()),
            )
            .size(px(ROW_BUTTON - 2.))
            .rounded(px(ROW_RADIUS))
            .icon(Icon::new(IconName::Ellipsis).size(px(ROW_BUTTON_ICON)))
            .aria_expanded(open)
            .accessibility_label(shared(t!("sessions.actions")))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.toggle_row_menu(id.clone(), window, cx);
            }));
        if let Some(focus) = self.actions_focus.get(&row.id) {
            trigger = trigger.track_focus(focus);
        }
        l10n::row(cx)
            .absolute()
            .top(px((ROW_HEIGHT - ROW_BUTTON) / 2.))
            .inset_e(px(ROW_BUTTONS_INSET), cx)
            .items_center()
            .gap(px(ROW_BUTTON_GAP))
            .when(!shown, |this| this.opacity(0.))
            .child(quiet(
                format!("session-pin-{}", row.id),
                "pin",
                shared(t!("sessions.pin_conversation")),
                shared(t!("sessions.pin")),
            ))
            .child(quiet(
                format!("session-archive-{}", row.id),
                "archive",
                shared(t!("sessions.archive_conversation")),
                shared(t!("sessions.archive")),
            ))
            .child(
                div()
                    .relative()
                    .size(px(ROW_BUTTON))
                    .child(
                        div()
                            .m(px(1.))
                            .size(px(ROW_BUTTON - 2.))
                            .rounded(px(ROW_RADIUS))
                            .when(open, |this| this.bg(muted))
                            .child(trigger),
                    )
                    .when_some(menu, |this, highlighted| {
                        this.child(
                            div()
                                .absolute()
                                .top(px(ROW_BUTTON + menu::OFFSET))
                                .inset_e(px(0.), cx)
                                .size_0()
                                .child(
                                    deferred(
                                        anchored()
                                            .anchor(if rtl {
                                                Anchor::TopLeft
                                            } else {
                                                Anchor::TopRight
                                            })
                                            .snap_to_window_with_margin(px(4.))
                                            .child(self.render_row_menu(
                                                row,
                                                projects,
                                                highlighted,
                                                window,
                                                cx,
                                            )),
                                    )
                                    .with_priority(2),
                                ),
                        )
                    }),
            )
    }

    /// The row's menu: Open in new window, the mute item, Mark as unread or
    /// Mark as read, a separator, Stop session and Archive, as the design
    /// lists them.
    fn render_row_menu(
        &self,
        row: &SessionRow,
        projects: &[Project],
        highlighted: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let separator = 2. * menu::SEPARATOR_MARGIN + 1.;
        let mut rhythm = menu::Rhythm::default();
        let mut surface = menu::surface("session-menu".into(), ROW_MENU_MIN_WIDTH, cx)
            .track_focus(&self.row_menu_focus)
            .on_key_down(cx.listener(Self::row_menu_key));
        let mut separated = false;
        for (at, action) in self.row_actions(row, projects).into_iter().enumerate() {
            if action.ends_session() && !std::mem::replace(&mut separated, true) {
                rhythm.next(separator, window);
                surface = surface.child(menu::separator(
                    menu::SEPARATOR_MARGIN,
                    menu::SEPARATOR_MARGIN,
                    cx,
                ));
            }
            let height = rhythm.next(menu::ROW_HEIGHT, window);
            surface = surface.child(self.row_menu_item(
                &row.id,
                at,
                action,
                highlighted == Some(at),
                height,
                cx,
            ));
        }
        surface
    }

    fn row_menu_item(
        &self,
        id: &str,
        at: usize,
        action: RowAction,
        highlighted: bool,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (item, icon, label) = match action {
            RowAction::OpenInNewWindow => (
                "open-window",
                lucide("app-window"),
                t!("sessions.open_in_new_window"),
            ),
            RowAction::Mute(MuteItem::Mute) => ("mute", lucide("bell-off"), t!("sessions.mute")),
            RowAction::Mute(MuteItem::Unmute) => {
                ("mute", Icon::new(IconName::Bell), t!("sessions.unmute"))
            }
            RowAction::Mute(MuteItem::MutedWithProject) => (
                "mute",
                Icon::new(IconName::Bell),
                t!("sessions.muted_with_project"),
            ),
            RowAction::MarkUnread => ("mark-unread", lucide("mail"), t!("sessions.mark_as_unread")),
            RowAction::MarkRead => (
                "mark-read",
                lucide("mail-open"),
                t!("sessions.mark_as_read"),
            ),
            RowAction::StopSession { .. } => {
                ("stop", lucide("circle-stop"), t!("sessions.stop_session"))
            }
            RowAction::Archive => ("archive", lucide("archive"), t!("sessions.archive")),
        };
        let label = shared(label);
        let destructive = matches!(action, RowAction::StopSession { owned: true, .. });
        let (fg, icon_fg) = if destructive {
            (theme.danger, theme.danger)
        } else {
            (theme.popover_foreground, theme.muted_foreground)
        };
        let enabled = action.enabled();
        let fill = menu::highlight(cx);
        let session = id.to_owned();
        let not_owner = matches!(action, RowAction::StopSession { owned: false, .. })
            .then(|| shared(t!("sessions.stop_not_owner")));
        let element = l10n::row(cx)
            .id(SharedString::from(format!("session-menu-{item}")))
            .test_support()
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .flex_shrink_0()
            .h(height)
            .items_center()
            .gap(px(menu::ICON_GAP))
            .px(px(menu::ROW_INSET))
            .rounded(px(menu::ROW_RADIUS))
            .text_size(px(menu::ROW_TEXT))
            .line_height(px(menu::ROW_LINE))
            .text_start(cx)
            .text_color(fg)
            .child(
                icon.size(px(ROW_BUTTON_ICON))
                    .flex_shrink_0()
                    .text_color(icon_fg),
            )
            .child(label)
            .when_some(not_owner.clone(), |this, why| {
                this.w_full().aria_description(why)
            })
            .when(enabled, |this| {
                this.aria_selected(highlighted)
                    .when(highlighted, |this| this.bg(fill))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.highlight_row_action(at, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_row_action(session.clone(), action, window, cx);
                    }))
            })
            .when(!enabled, |this| this.opacity(0.5))
            .a11y_disabled(!enabled);
        match not_owner {
            Some(why) => Button::new(SharedString::from(format!("session-menu-{item}-why")))
                .ghost()
                .disabled(true)
                .tooltip(why)
                .tooltip_placement(Placement::Left)
                .w_full()
                .h(height)
                .p_0()
                .child(element)
                .into_any_element(),
            None => element.into_any_element(),
        }
    }

    fn render_loaded(
        &self,
        first: &FirstLoad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let viewer = self.viewer();
        let display = self.display();
        let rows = first.rows();
        let mut sections = Vec::new();
        if !first.pinned.is_empty() {
            sections.push(
                section("section-pinned", t!("sessions.pinned").into(), cx)
                    .children(
                        first
                            .pinned
                            .iter()
                            .map(|row| self.session_row(row, &first.projects, window, cx)),
                    )
                    .into_any_element(),
            );
        }
        if display.shows_projects() {
            let mut projects = section("section-projects", t!("sessions.projects").into(), cx)
                .child(self.filter_button(window, cx));
            if first.projects.is_empty() {
                projects =
                    projects.child(quiet_line("projects-empty", t!("sessions.no_projects"), cx));
            } else {
                let mut folders = Vec::new();
                for project in &first.projects {
                    folders.push(
                        self.render_folder(project, &first.projects, &first.pinned, window, cx)
                            .into_any_element(),
                    );
                }
                projects = projects.child(v_flex().gap(px(FOLDER_GAP)).children(folders));
            }
            sections.push(projects.into_any_element());
        }
        let failed = matches!(self.more, More::Failed) || self.refresh_failed.is_some();
        let shared_rows = model::shared(&rows, &first.pinned, viewer);
        if display == Display::Shared || (display == Display::All && !shared_rows.is_empty()) {
            let mut list = section("section-shared", t!("sessions.shared").into(), cx);
            if display == Display::Shared {
                list = list.child(self.filter_button(window, cx));
            }
            if shared_rows.is_empty() && !first.has_more() {
                list = list.child(quiet_line("shared-empty", t!("sessions.no_sessions"), cx));
            } else {
                list = list.children(
                    shared_rows
                        .iter()
                        .map(|row| self.session_row(row, &first.projects, window, cx)),
                );
            }
            if failed && display == Display::Shared {
                list = list.child(self.more_failed(shared_rows.is_empty(), cx));
            }
            sections.push(list.into_any_element());
        }
        if display != Display::Shared {
            let listed = model::listed(display, &rows, &first.projects, &first.pinned, viewer);
            let mut sessions = section("section-sessions", t!("sessions.sessions").into(), cx);
            let pending = self
                .pending
                .as_ref()
                .filter(|(token, _)| !rows.iter().any(|row| created_by(row, token)))
                .map(|(_, row)| self.pending_row(row, cx));
            if listed.is_empty() && !first.has_more() && pending.is_none() {
                sessions =
                    sessions.child(quiet_line("sessions-empty", t!("sessions.no_sessions"), cx));
            } else {
                sessions = sessions.children(pending).children(
                    listed
                        .iter()
                        .map(|row| self.session_row(row, &first.projects, window, cx)),
                );
            }
            if failed {
                sessions = sessions.child(self.more_failed(listed.is_empty(), cx));
            }
            sections.push(sessions.into_any_element());
        }
        if first.has_more() {
            sections.push(self.load_more_button(cx).into_any_element());
        }
        sections
    }

    /// `Some sessions could not be loaded.` and `Retry`, after the rows read
    /// so far, when the next page or a refresh failed; with no rows, a
    /// failed refresh says `Failed to load: <message>` instead
    /// (`Sidebar.tsx:3648-3660`). `Retry` reads again what failed.
    fn more_failed(&self, empty: bool, cx: &mut Context<Self>) -> Div {
        let text = match &self.refresh_failed {
            Some(error) if empty => failed_to_load(error),
            _ => shared(t!("sessions.some_failed")),
        };
        load_status(
            "sessions-more-error",
            text,
            "sessions-more-retry",
            cx.listener(|this, _, window, cx| {
                if this.refresh_failed.is_some() {
                    this.refresh(cx);
                }
                if matches!(this.more, More::Failed) {
                    this.load_more(false, window, cx);
                }
            }),
            cx,
        )
    }

    /// The end of the list while the server has more: `Load more`, or
    /// `Loading…` while the next page loads (`InfiniteScrollSentinel.tsx`).
    /// Until the automatic loads run out, the next page loads on its own as
    /// this comes within [`NEAR_END`] of the list's viewport.
    fn load_more_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let fetching = matches!(self.more, More::Fetching);
        let watch = !fetching && self.auto_loads < model::AUTO_LOADS;
        let text = shared(if fetching {
            t!("sessions.loading")
        } else {
            t!("sessions.load_more")
        });
        let theme = cx.theme();
        let sidebar = cx.entity().downgrade();
        div()
            .relative()
            .w_full()
            .child(
                Button::new("sessions-load-more")
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(transparent_black())
                            .foreground(theme.muted_foreground)
                            .hover(if fetching {
                                transparent_black()
                            } else {
                                theme.muted
                            })
                            .active(theme.muted),
                    )
                    .w_full()
                    .h(px(LOAD_MORE_HEIGHT))
                    .px(px(ROW_INSET))
                    .rounded(px(ROW_RADIUS))
                    .when(fetching, |this| this.opacity(0.5))
                    .accessibility_label(text.clone())
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .text_size(px(SMALL_TEXT))
                            .when(fetching, |this| this.child(spinner()))
                            .child(text),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.load_more(false, window, cx))),
            )
            .when(watch, |this| {
                this.child(
                    canvas(
                        move |bounds, window, cx| {
                            let viewport = window.content_mask().bounds;
                            let near = px(NEAR_END);
                            if bounds.top() <= viewport.bottom() + near
                                && bounds.bottom() >= viewport.top() - near
                            {
                                window.defer(cx, move |window, cx| {
                                    sidebar
                                        .update(cx, |this, cx| this.load_more(true, window, cx))
                                        .ok();
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
            })
    }

    /// Brings the selected row `id` into view once it becomes the selected
    /// one: centred when part of it is off screen, left alone when all of
    /// it shows, so a click does not slide the list (`isRowFullyVisible`,
    /// `shell/Sidebar.tsx:6433-6441`).
    fn reveal_probe(&self, id: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pending = (self.revealed.as_deref() != Some(id)).then(|| id.to_owned());
        let sidebar = cx.entity().downgrade();
        canvas(
            move |bounds, window, cx| {
                let Some(id) = pending else {
                    return;
                };
                let viewport = window.content_mask().bounds;
                window.defer(cx, move |_, cx| {
                    sidebar
                        .update(cx, |this, cx| this.reveal(id, bounds, viewport, cx))
                        .ok();
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn reveal(
        &mut self,
        id: String,
        row: Bounds<Pixels>,
        viewport: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.selected.as_deref() != Some(id.as_str()) {
            return;
        }
        self.revealed = Some(id);
        if row.top() >= viewport.top() && row.bottom() <= viewport.bottom() {
            return;
        }
        let offset = self.scroll.offset();
        let shift = viewport.center().y - row.center().y;
        let lowest = -self.scroll.max_offset().y;
        let y = (offset.y + shift).clamp(lowest, px(0.));
        self.scroll.set_offset(gpui_kit::point(offset.x, y));
        cx.notify();
    }

    /// A folder's `Show more`, or `Loading…` while its next server page
    /// loads (`ProjectShowMoreRow`, `Sidebar.tsx:2322-2370`).
    fn show_more_button(
        &self,
        name: &str,
        fetching: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let text = shared(if fetching {
            t!("sessions.loading")
        } else {
            t!("sessions.show_more")
        });
        let theme = cx.theme();
        let project = name.to_owned();
        Button::new(SharedString::from(format!("project-show-more-{name}")))
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(theme.muted_foreground)
                    .hover(theme.muted)
                    .hover_foreground(theme.foreground)
                    .active(theme.muted),
            )
            .w_full()
            .h(px(ROW_HEIGHT))
            .px(px(ROW_INSET))
            .rounded(px(ROW_RADIUS))
            .accessibility_label(text.clone())
            .child(
                l10n::row(cx)
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .text_size(px(ROW_TEXT))
                    .line_height(px(20.))
                    .when(fetching, |this| this.child(spinner()))
                    .child(text),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.show_more(&project, window, cx)))
    }

    /// The filter button at the end of the Projects heading (of Shared with
    /// me on that Display), and its menu while open.
    fn filter_button(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.filter.open;
        let rtl = l10n::is_rtl(cx);
        let theme = cx.theme();
        let (muted, muted_fg, fg) = (theme.muted, theme.muted_foreground, theme.foreground);
        // Ghost buttons tint half as much on hover in dark mode
        // (`dark:hover:bg-muted/50`), fully while their menu is open.
        let hover = if theme.is_dark() {
            muted.opacity(0.5)
        } else {
            muted
        };
        // The official ghost `icon-xs` button is 24 px with a transparent
        // 1 px border its background stays inside (`bg-clip-padding`).
        div()
            .absolute()
            .top(px(2.))
            .inset_e(px(3.), cx)
            .size(px(FILTER_BUTTON))
            .child(
                div()
                    .m(px(1.))
                    .size(px(FILTER_BUTTON - 2.))
                    .rounded(px(ROW_RADIUS))
                    .when(open, |this| this.bg(muted))
                    .child(
                        Button::new("sessions-filter-button")
                            .track_focus(&self.filter_button_focus)
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .color(transparent_black())
                                    .foreground(if open { fg } else { muted_fg })
                                    .hover(if open { transparent_black() } else { hover })
                                    .active(transparent_black()),
                            )
                            .size(px(FILTER_BUTTON - 2.))
                            .icon(lucide("list-filter").size(px(14.)))
                            .aria_expanded(open)
                            .accessibility_label(shared(t!("sessions.filter")))
                            .when(!open, |this| this.tooltip(shared(t!("sessions.filter"))))
                            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                this.toggle_filter(event.is_keyboard(), window, cx)
                            })),
                    ),
            )
            .when(open, |this| {
                this.child(menu::backdrop(
                    "sessions-filter-backdrop",
                    window,
                    cx.listener(|this, _, _, cx| this.close_filter(cx)),
                ))
                .child(
                    div()
                        .absolute()
                        .top(px(FILTER_BUTTON + menu::OFFSET))
                        .inset_e(px(0.), cx)
                        .size_0()
                        .child(
                            deferred(
                                anchored()
                                    .anchor(if rtl {
                                        Anchor::TopLeft
                                    } else {
                                        Anchor::TopRight
                                    })
                                    .snap_to_window_with_margin(px(4.))
                                    .child(self.render_filter_menu(cx)),
                            )
                            .with_priority(2),
                        ),
                )
            })
    }

    fn toggle_filter(&mut self, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.open {
            self.close_filter(cx);
            return;
        }
        self.filter = FilterMenu {
            open: true,
            highlighted: keyboard.then_some(Submenu::Display),
            ..FilterMenu::default()
        };
        self.filter_focus.focus(window, cx);
        cx.notify();
    }

    fn close_filter(&mut self, cx: &mut Context<Self>) {
        self.filter = FilterMenu::default();
        cx.notify();
    }

    fn open_submenu(&mut self, submenu: Submenu, cx: &mut Context<Self>) {
        if self.filter.submenu != Some(submenu) {
            self.filter.choice = None;
        }
        self.filter.highlighted = Some(submenu);
        self.filter.submenu = Some(submenu);
        cx.notify();
    }

    /// The Show rows the keyboard stops on: those that can be turned on,
    /// as Radix skips disabled items.
    fn show_stops() -> Vec<usize> {
        ShowField::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, field)| field.offered())
            .map(|(at, _)| at)
            .collect()
    }

    /// The filter menu's keys, as Radix's menu takes them: arrows move the
    /// highlight, the arrow toward the submenu or Enter opens it, Escape
    /// closes the submenu, then the menu.
    fn filter_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (into, back) = if l10n::is_rtl(cx) {
            ("left", "right")
        } else {
            ("right", "left")
        };
        let key = event.keystroke.key.as_str();
        match self.filter.submenu {
            Some(Submenu::Display) => {
                let choices: Vec<Display> = Display::offered(self.shared_offered).collect();
                match key {
                    "down" => {
                        self.filter.choice = Some(
                            self.filter
                                .choice
                                .map_or(0, |at| (at + 1).min(choices.len() - 1)),
                        );
                    }
                    "up" => {
                        self.filter.choice =
                            Some(self.filter.choice.map_or(0, |at| at.saturating_sub(1)));
                    }
                    "enter" | "space" => {
                        if let Some(display) = self.filter.choice.and_then(|at| choices.get(at)) {
                            self.set_display(*display, window, cx);
                            cx.stop_propagation();
                            return;
                        }
                    }
                    "escape" => self.filter.submenu = None,
                    key if key == back => self.filter.submenu = None,
                    _ => return,
                }
            }
            Some(Submenu::Show) => {
                let stops = Self::show_stops();
                let at = self
                    .filter
                    .choice
                    .and_then(|choice| stops.iter().position(|stop| *stop == choice));
                match key {
                    "down" => {
                        self.filter.choice = stops
                            .get(at.map_or(0, |at| (at + 1).min(stops.len() - 1)))
                            .copied();
                    }
                    "up" => {
                        self.filter.choice =
                            stops.get(at.map_or(0, |at| at.saturating_sub(1))).copied();
                    }
                    "enter" | "space" => {
                        if let Some(field) =
                            self.filter.choice.and_then(|at| ShowField::ALL.get(at))
                        {
                            self.toggle_shown(*field, window, cx);
                        }
                    }
                    "escape" => self.filter.submenu = None,
                    key if key == back => self.filter.submenu = None,
                    _ => return,
                }
            }
            None => match key {
                "down" => {
                    self.filter.highlighted = Some(match self.filter.highlighted {
                        None => Submenu::Display,
                        Some(_) => Submenu::Show,
                    });
                }
                "up" => self.filter.highlighted = Some(Submenu::Display),
                "enter" | "space" => {
                    self.open_submenu(self.filter.highlighted.unwrap_or(Submenu::Display), cx)
                }
                key if key == into => {
                    self.open_submenu(self.filter.highlighted.unwrap_or(Submenu::Display), cx)
                }
                "escape" => {
                    self.filter = FilterMenu::default();
                    self.filter_button_focus.focus(window, cx);
                }
                _ => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// `Grouping`, `Display`, `Ordering`, a separator, `Show`: Display and
    /// Show work, the others show in place but do nothing yet (owner
    /// decision O2).
    fn render_filter_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let display_row = self.submenu_row(
            Submenu::Display,
            "filter-display",
            MENU_ROWS[1],
            t!("sessions.filter_display").into(),
            Some(display_label(self.display())),
            cx,
        );
        let show_row = self.submenu_row(
            Submenu::Show,
            "filter-show",
            MENU_ROWS[3],
            t!("sessions.filter_show").into(),
            None,
            cx,
        );
        menu::surface("sessions-filter-menu".into(), MENU_MIN_WIDTH, cx)
            .track_focus(&self.filter_focus)
            .on_key_down(cx.listener(Self::filter_key))
            .child(
                menu_row(
                    "filter-grouping",
                    MENU_ROWS[0],
                    t!("sessions.filter_grouping").into(),
                    Some(shared(t!("sessions.grouping_default"))),
                    true,
                    false,
                    cx,
                )
                .a11y_disabled(true)
                .test_support(),
            )
            .child(display_row)
            .child(
                menu_row(
                    "filter-ordering",
                    MENU_ROWS[2],
                    t!("sessions.filter_ordering").into(),
                    Some(shared(t!("sessions.ordering_updated"))),
                    true,
                    false,
                    cx,
                )
                .a11y_disabled(true)
                .test_support(),
            )
            .child(menu::separator(
                MENU_SEPARATOR_ABOVE,
                MENU_SEPARATOR_BELOW,
                cx,
            ))
            .child(show_row)
    }

    /// A filter menu row that opens `submenu` on hover or click, with the
    /// submenu out past its end while open.
    fn submenu_row(
        &self,
        submenu: Submenu,
        id: &'static str,
        height: f32,
        label: SharedString,
        value: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = self.filter.submenu == Some(submenu);
        let highlighted = open || self.filter.highlighted == Some(submenu);
        menu_row(id, height, label, value, false, highlighted, cx)
            .test_support()
            .relative()
            .aria_expanded(open)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.open_submenu(submenu, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.open_submenu(submenu, cx)))
            .when(open, |this| {
                let content = match submenu {
                    Submenu::Display => self.render_display_menu(cx).into_any_element(),
                    Submenu::Show => self.render_show_menu(cx).into_any_element(),
                };
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .inset_e(px(-SUBMENU_OFFSET), cx)
                        .size_0()
                        .child(div().absolute().top_0().inset_s(px(0.), cx).child(content)),
                )
            })
    }

    /// The Show submenu (`Sidebar.tsx:4900-4920`): a check row per row
    /// detail, kept open on a toggle. Only Branch can be turned on yet.
    fn render_show_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (hover, muted) = (menu::highlight(cx), theme.muted_foreground);
        let rows: Vec<AnyElement> = ShowField::ALL
            .into_iter()
            .enumerate()
            .map(|(at, field)| {
                let label = show_label(field);
                let offered = field.offered();
                let checked = self.shown.contains(field);
                let highlighted = offered && self.filter.choice == Some(at);
                div()
                    .id(SharedString::from(format!("filter-show-{}", field.code())))
                    .test_support()
                    .role(Role::MenuItemCheckBox)
                    .aria_label(label.clone())
                    .aria_toggled(if checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(!offered, |this| this.opacity(0.5))
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(SUBMENU_ROWS[at.min(3)]))
                    .ps(px(menu::ROW_INSET), cx)
                    .pe(px(RADIO_ROW_END), cx)
                    .rounded(px(ROW_RADIUS))
                    .text_size(px(ROW_TEXT))
                    .when(highlighted, |this| this.bg(hover))
                    .when(offered, |this| this.hover(move |style| style.bg(hover)))
                    .child(label)
                    .when(checked, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .inset_e(px(RADIO_CHECK_INSET), cx)
                                .flex()
                                .items_center()
                                .child(
                                    Icon::new(IconName::Check)
                                        .size(px(ICON_BOX))
                                        .text_color(muted),
                                ),
                        )
                    })
                    .when(offered, |this| {
                        this.on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_shown(field, window, cx)
                        }))
                    })
                    .a11y_disabled(!offered)
                    .into_any_element()
            })
            .collect();
        menu::surface("sessions-show-menu".into(), SUBMENU_MIN_WIDTH, cx).children(rows)
    }

    /// The Display submenu: each offered choice, the current one checked.
    fn render_display_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.display();
        let theme = cx.theme();
        let (hover, muted) = (menu::highlight(cx), theme.muted_foreground);
        let rows: Vec<AnyElement> =
            Display::offered(self.shared_offered)
                .enumerate()
                .map(|(at, display)| {
                    let label = display_label(display);
                    let checked = display == current;
                    let highlighted = self.filter.choice == Some(at);
                    div()
                        .id(SharedString::from(format!(
                            "filter-display-{}",
                            display.code()
                        )))
                        .test_support()
                        .role(Role::MenuItemRadio)
                        .aria_label(label.clone())
                        .aria_toggled(if checked {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .relative()
                        .flex()
                        .items_center()
                        .h(px(SUBMENU_ROWS[at.min(3)]))
                        .ps(px(menu::ROW_INSET), cx)
                        .pe(px(RADIO_ROW_END), cx)
                        .rounded(px(ROW_RADIUS))
                        .text_size(px(ROW_TEXT))
                        .when(highlighted, |this| this.bg(hover))
                        .hover(move |style| style.bg(hover))
                        .child(label)
                        .when(checked, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .inset_e(px(RADIO_CHECK_INSET), cx)
                                    .flex()
                                    .items_center()
                                    .child(
                                        Icon::new(IconName::Check)
                                            .size(px(ICON_BOX))
                                            .text_color(muted),
                                    ),
                            )
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_display(display, window, cx)
                        }))
                        .into_any_element()
                })
                .collect();
        menu::surface("sessions-display-menu".into(), SUBMENU_MIN_WIDTH, cx).children(rows)
    }

    fn render_folder(
        &self,
        project: &Project,
        projects: &[Project],
        pinned: &[SessionRow],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = self.open.contains(&project.name);
        let header = self.folder_header(project, open, window, cx);
        let content = open.then(|| {
            let viewer = self.viewer();
            let mut footer = None;
            let body: Vec<AnyElement> = match self.folders.get(&project.name) {
                None | Some(FolderState::Loading) => vec![
                    nested_line(
                        format!("project-loading-{}", project.name),
                        t!("sessions.loading"),
                        cx,
                    )
                    .into_any_element(),
                ],
                Some(FolderState::Failed(error)) => vec![
                    nested_line(
                        format!("project-error-{}", project.name),
                        failed_to_load(error),
                        cx,
                    )
                    .into_any_element(),
                ],
                Some(FolderState::Loaded(folder)) => {
                    let display = self.display();
                    let rows =
                        model::folder_rows(display, folder.pages.rows(), project, pinned, viewer);
                    let more = rows.len() > folder.shown || folder.pages.next().is_some();
                    if rows.is_empty() && !more {
                        vec![
                            nested_line(
                                format!("project-empty-{}", project.name),
                                if display == Display::Archived {
                                    t!("sessions.no_archived")
                                } else {
                                    t!("sessions.folder_empty")
                                },
                                cx,
                            )
                            .into_any_element(),
                        ]
                    } else {
                        footer =
                            more.then(|| self.show_more_button(&project.name, folder.fetching, cx));
                        rows.iter()
                            .take(folder.shown)
                            .map(|row| {
                                self.session_row(row, projects, window, cx)
                                    .into_any_element()
                            })
                            .collect()
                    }
                }
            };
            v_flex()
                .ps(px(NESTED_INSET), cx)
                .pt(px(FOLDER_CONTENT_TOP))
                .pb(px(FOLDER_CONTENT_BOTTOM))
                .child(v_flex().gap(px(1.)).children(body))
                .children(footer)
        });
        v_flex().child(header).children(content)
    }
}

fn held_rows<'a>(
    state: &'a ListState,
    folders: &'a HashMap<String, FolderState>,
) -> Vec<&'a SessionRow> {
    let ListState::Loaded(first) = state else {
        return Vec::new();
    };
    let mut rows: Vec<&SessionRow> = first.pinned.iter().chain(first.mine.rows()).collect();
    if let Some(shared) = &first.shared {
        rows.extend(shared.rows());
    }
    for folder in folders.values() {
        if let FolderState::Loaded(folder) = folder {
            rows.extend(folder.pages.rows());
        }
    }
    rows
}

/// Sends the read marks given to it to the server's copy, one at a time in
/// order. A mark the server does not take is dropped: it is never sent
/// again, and nothing kept here changes.
fn read_mirror(source: &SessionSource, cx: &App) -> async_channel::Sender<ReadMark> {
    let (sender, receiver) = async_channel::unbounded::<ReadMark>();
    let source = source.clone();
    cx.background_spawn(async move {
        while let Ok(mark) = receiver.recv().await {
            source.put_read_state(&mark).ok();
        }
    })
    .detach();
    sender
}

/// Stores the read marks sent to it, in order, for `server`'s viewer. A
/// mark that cannot be stored is dropped: the next one carries the state.
fn read_writer(db: &Db, server: &EnteredServer, cx: &App) -> async_channel::Sender<Vec<ReadMark>> {
    let (sender, receiver) = async_channel::unbounded::<Vec<ReadMark>>();
    let (db, url, viewer): (Db, ServerUrl, String) = (
        db.clone(),
        server.url().clone(),
        server.user_id().to_owned(),
    );
    cx.background_spawn(async move {
        while let Ok(marks) = receiver.recv().await {
            store::save_read_marks(&db, &url, &viewer, &marks).ok();
        }
    })
    .detach();
    sender
}

fn folder_state(page: Result<SessionPage, LoadError>) -> FolderState {
    match page {
        Ok(page) => FolderState::Loaded(Folder {
            pages: Pages::first(page),
            shown: model::FOLDER_ROWS,
            fetching: false,
        }),
        Err(error) => FolderState::Failed(error),
    }
}

/// A toast with `message`, as `window.push_notification` shows a plain one,
/// its text readable to UI tests.
pub fn toast(message: SharedString) -> Notification {
    Notification::new().content(move |_, _, _| {
        div()
            .id("session-toast")
            .text_sm()
            .child(message.clone())
            .test_text(message.clone())
            .into_any_element()
    })
}

/// The spinning loader of `Loading…` (`Loader2Icon`, `size-3`).
fn spinner() -> gpui_kit::Svg {
    crate::spinner::spinner(px(SPINNER))
}

trait MutedExt {
    fn when_muted(self, muted: bool, cx: &App) -> Self;
}

impl MutedExt for Div {
    /// A muted project shows the bell-off icon after its name
    /// (`Sidebar.tsx:2210-2219`).
    fn when_muted(self, muted: bool, cx: &App) -> Self {
        if muted {
            self.child(
                lucide("bell-off")
                    .size(px(14.))
                    .text_color(cx.theme().muted_foreground),
            )
        } else {
            self
        }
    }
}

/// The 28 px row every sidebar entry is laid out in, starting `inset` from
/// the list's edge.
/// A row's second line under Show (`SessionMetaLine`, `Sidebar.tsx:6012-6052`):
/// the branch the session was created on, after the branch icon, in
/// caption text 8 px under the title (`gap-2`, `text-sm`, `size-3.5`).
fn row_meta(id: &str, branch: &str, cx: &App) -> Div {
    l10n::row(cx)
        .w_full()
        .min_w_0()
        .mt(px(META_GAP - (ROW_HEIGHT - ROW_LINE) / 2.))
        .mb(px((ROW_HEIGHT - ROW_LINE) / 2.))
        .ps(px(ROW_INSET), cx)
        .items_center()
        .gap(px(4.))
        .text_size(px(META_TEXT))
        .line_height(px(META_LINE))
        .child(lucide("git-branch").size(px(META_ICON)).flex_shrink_0())
        .child(
            div()
                .id(SharedString::from(format!("session-branch-{id}")))
                .test_support()
                .role(Role::Label)
                .aria_label(shared(t!("sessions.branch", branch = branch)))
                .min_w_0()
                .truncate()
                .child(branch.to_owned()),
        )
}

pub fn row_frame(inset: f32, cx: &App) -> Div {
    l10n::row(cx)
        .w_full()
        .h(px(ROW_HEIGHT))
        .items_center()
        .gap_2()
        .ps(px(inset), cx)
        .pe(px(ROW_INSET), cx)
        .rounded(px(ROW_RADIUS))
        .text_size(px(ROW_TEXT))
        .line_height(px(20.))
}

/// A Lucide icon the app bundles beyond GPUI Kit's defaults
/// (`assets::AppIcons`), by its Lucide name.
pub fn lucide(name: &str) -> Icon {
    Icon::default().path(format!("icons/{name}.svg"))
}

/// A Lucide glyph centred in its 16 px box.
pub fn icon_box(icon: impl Into<Icon>, color: gpui_kit::Hsla) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .size(px(ICON_BOX))
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size(px(14.)).text_color(color))
}

/// What a row shows at its end about its session's work, with its label
/// as the tooltip (`SessionStateBadge`, `components/SessionStateBadge.tsx`).
/// It takes the place of the muted icon.
fn status_badge(id: &str, status: RowStatus, cx: &App) -> impl IntoElement + use<> {
    status_badge_as(
        SharedString::from(format!("session-status-{id}")),
        status,
        cx,
    )
}

/// The status badge under the element id `element`.
pub fn status_badge_as(
    element: SharedString,
    status: RowStatus,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let label = shared(match &status {
        RowStatus::NeedsResponse(waiting) => waiting_label(waiting),
        RowStatus::Running => t!("sessions.status_running"),
        RowStatus::Failed => t!("sessions.status_failed"),
        RowStatus::Background => t!("sessions.status_background"),
    });
    let badge = div()
        .id(element)
        .test_support()
        .role(Role::Image)
        .aria_label(label.clone())
        .flex()
        .flex_shrink_0()
        .h(px(STATUS_SLOT))
        .items_center()
        .justify_center();
    let badge = match status {
        RowStatus::NeedsResponse(waiting) => {
            let colors = AppColors::of(cx);
            let text = shared(if waiting.is_tentative() {
                t!("sessions.may_need_input")
            } else {
                t!("sessions.needs_response")
            });
            badge
                .aria_description(text.clone())
                .px(px(PILL_PADDING))
                .rounded_full()
                .bg(colors.sidebar_active)
                .text_color(colors.sidebar_active_foreground)
                .text_size(px(SMALL_TEXT))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .child(text)
        }
        RowStatus::Running => badge
            .child(crate::spinner::spinner(px(STATUS_SPINNER)).text_color(theme.muted_foreground)),
        RowStatus::Failed => badge.child(
            lucide("circle-alert")
                .size(px(STATUS_ICON))
                .text_color(theme.danger),
        ),
        RowStatus::Background => badge.child(
            lucide("square-terminal")
                .size(px(STATUS_ICON))
                .text_color(theme.muted_foreground),
        ),
    };
    badge.tooltip(move |window, cx| {
        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
    })
}

/// The unread dot at a row's end, in the place of its status glyph, with
/// "New messages" as its name and tooltip (`SessionStateBadge.tsx:112-118`).
fn unread_dot(id: &str, cx: &App) -> impl IntoElement + use<> {
    let label = shared(t!("sessions.new_messages"));
    div()
        .id(SharedString::from(format!("session-unread-{id}")))
        .test_support()
        .role(Role::Image)
        .aria_label(label.clone())
        .flex()
        .flex_shrink_0()
        .w(px(STATUS_ICON))
        .h(px(STATUS_SLOT))
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(UNREAD_DOT))
                .rounded_full()
                .bg(AppColors::of(cx).brand_accent),
        )
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
        })
}

/// What a session waiting on the viewer waits for, in words
/// (`awaitingTooltip`, `SessionStateBadge.tsx:27-33`).
fn waiting_label(waiting: &Waiting) -> std::borrow::Cow<'static, str> {
    match waiting {
        Waiting::Terminal(_) if waiting.is_tentative() => t!("sessions.waiting_terminal_prompt"),
        Waiting::Terminal(reason) => t!("sessions.waiting_terminal", reason = reason),
        Waiting::Requests(1) => t!("sessions.waiting_requests_one"),
        Waiting::Requests(count) => t!("sessions.waiting_requests_other", count = count),
    }
}

/// A section of the list under its 28 px heading (`SectionGroup`,
/// `Sidebar.tsx:5033-5100`); its rows sit 4 px below the heading, 1 px apart.
fn section(
    id: &'static str,
    title: SharedString,
    cx: &App,
) -> impl IntoElement + gpui_kit::ParentElement + use<> {
    v_flex().id(id).test_support().relative().gap(px(1.)).child(
        l10n::row(cx)
            .id(SharedString::from(format!("{id}-heading")))
            .test_support()
            .role(Role::Heading)
            .aria_label(title.clone())
            .h(px(ROW_HEIGHT))
            .mb(px(3.))
            .relative()
            .top(px(BASELINE_SHIFT))
            .items_center()
            .ps(px(ROW_INSET), cx)
            .text_size(px(SMALL_TEXT))
            .text_color(cx.theme().muted_foreground)
            .child(title),
    )
}

/// A muted line in the place of a list's rows (`px-2 py-1 text-ui`).
fn quiet_line(id: &'static str, text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let text = text.into();
    div()
        .id(id)
        .test_support()
        .role(Role::Label)
        .aria_label(text.clone())
        .px(px(ROW_INSET))
        .py_1()
        .text_size(px(ROW_TEXT))
        .line_height(relative(1.6))
        .text_color(cx.theme().muted_foreground)
        .text_start(cx)
        .child(text)
}

fn nested_line(id: String, text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let text = text.into();
    div()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Label)
        .aria_label(text.clone())
        .child(
            row_frame(ROW_INSET, cx)
                .text_color(cx.theme().muted_foreground)
                .child(div().min_w_0().truncate().child(text)),
        )
}

/// The label of a Display choice (`SIDEBAR_FILTERS`).
fn show_label(field: ShowField) -> SharedString {
    shared(match field {
        ShowField::Harness => t!("sessions.show_harness"),
        ShowField::Project => t!("sessions.show_project"),
        ShowField::Updated => t!("sessions.show_updated"),
        ShowField::Environment => t!("sessions.show_environment"),
        ShowField::Repo => t!("sessions.show_repo"),
        ShowField::Branch => t!("sessions.show_branch"),
    })
}

fn display_label(display: Display) -> SharedString {
    shared(match display {
        Display::All => t!("sessions.display_all"),
        Display::Mine => t!("sessions.display_mine"),
        Display::Shared => t!("sessions.display_shared"),
        Display::Archived => t!("sessions.display_archived"),
    })
}

/// A submenu row of the filter menu: its label, the current value at the
/// end, and the chevron toward the submenu (`DropdownMenuSubTrigger`).
fn menu_row(
    id: &'static str,
    height: f32,
    label: SharedString,
    value: Option<SharedString>,
    disabled: bool,
    highlighted: bool,
    cx: &App,
) -> gpui_kit::Stateful<Div> {
    let theme = cx.theme();
    let (hover, muted) = (menu::highlight(cx), theme.muted_foreground);
    l10n::row(cx)
        .id(id)
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .h(px(height))
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .px(px(menu::ROW_INSET))
        .rounded(px(ROW_RADIUS))
        .text_size(px(ROW_TEXT))
        .when(disabled, |this| this.opacity(0.5))
        .when(highlighted && !disabled, |this| this.bg(hover))
        .when(!disabled, |this| this.hover(move |style| style.bg(hover)))
        .child(
            l10n::row(cx)
                .flex_1()
                .justify_between()
                .gap_2()
                .child(label)
                .children(value.map(|value| div().text_color(muted).child(value))),
        )
        .child(
            Icon::new(l10n::forward_icon(cx))
                .size(px(ICON_BOX))
                .text_color(muted),
        )
}

/// A list status line with `Retry` after its sentence, wrapping as text
/// does (`sessionStatus`, `Sidebar.tsx:3645-3656`).
fn load_status(
    id: &'static str,
    text: SharedString,
    retry_id: &'static str,
    retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let danger = cx.theme().danger;
    l10n::row(cx)
        .flex_wrap()
        .items_center()
        .gap_x(px(4.))
        .px(px(ROW_INSET))
        .py_1()
        .text_size(px(ROW_TEXT))
        .line_height(relative(1.6))
        .text_color(danger)
        .child(
            div()
                .id(id)
                .test_support()
                .role(Role::Alert)
                .aria_label(text.clone())
                .min_w_0()
                .max_w_full()
                .whitespace_normal()
                .text_start(cx)
                .child(text),
        )
        .child(
            Button::new(retry_id)
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(transparent_black())
                        .foreground(danger)
                        .hover(transparent_black())
                        .active(transparent_black()),
                )
                .h(px(22.))
                .px_0()
                .text_size(px(ROW_TEXT))
                .label(shared(t!("sessions.retry")))
                .on_click(retry),
        )
}

impl Render for SessionSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = v_flex()
            .w_full()
            .px(px(ROW_INSET))
            .pt(px(LIST_TOP))
            .pb_2()
            .gap(px(SECTION_GAP))
            .text_start(cx);
        let list = match &self.state {
            ListState::Loading => list.child(
                div()
                    .id("sessions-loading")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(shared(t!("sessions.loading_sessions")))
                    .px(px(ROW_INSET))
                    .py_1()
                    .text_size(px(SMALL_TEXT))
                    .line_height(relative(1.3))
                    .text_color(cx.theme().muted_foreground)
                    .child(shared(t!("sessions.loading_sessions"))),
            ),
            ListState::Failed(error) => list.child(load_status(
                "sessions-error",
                failed_to_load(error),
                "sessions-retry",
                cx.listener(|this, _, window, cx| this.load(window, cx)),
                cx,
            )),
            ListState::Loaded(first) => list.children(self.render_loaded(first, window, cx)),
        };
        div()
            .id("session-list")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(list)
            .when(self.row_menu.is_some(), |this| {
                this.child(menu::backdrop(
                    "session-menu-backdrop",
                    window,
                    cx.listener(|this, _, window, cx| this.close_row_menu(window, cx)),
                ))
            })
            .when(self.project_menu.is_some(), |this| {
                this.child(menu::backdrop(
                    "project-menu-backdrop",
                    window,
                    cx.listener(|this, _, window, cx| this.close_project_menu(window, cx)),
                ))
            })
    }
}
