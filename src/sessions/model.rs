use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::server::wire::{Project, SessionPage, SessionRow, SessionStatus};
use crate::server::{MUTED_LABEL, SearchScope, SessionsQuery, UpdateFrame, Visibility};

/// The label key that files a session into a project by name, the
/// pre-`project_id` way (`PROJECT_LABEL_KEY`, `shell/sidebarNav.ts`).
const PROJECT_LABEL: &str = "omni_project";
/// The label that holds a pin's time in milliseconds.
const PINNED_LABEL: &str = "omnigent.pinned";
/// The rows a folder shows before `Show more`
/// (`PROJECT_FOLDER_PAGE_SIZE`, `lib/projectFolderPaginationPreferences.ts`).
pub const FOLDER_ROWS: usize = 5;
/// The pages the main list reads on its own as its end comes near, before
/// it waits for `Load more` (`appConfig.ts` `maxAutoLoads`).
pub const AUTO_LOADS: usize = 3;

/// The rows the palette shows for an empty query
/// (`IDLE_SESSION_LIMIT`, `shell/usePaletteSessionSearch.ts`).
pub const RECENT_ROWS: usize = 5;
/// The rows of each palette search group per page (`SEARCH_GROUP_PAGE_SIZE`).
pub const SEARCH_PAGE_SIZE: u32 = 8;

/// A detail the filter menu's Show can add to each row (`SidebarShowField`,
/// `lib/sidebarViewPreferences.ts:7-8`), in the menu's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShowField {
    Harness,
    Project,
    Updated,
    Environment,
    Repo,
    Branch,
}

impl ShowField {
    pub const ALL: [Self; 6] = [
        Self::Harness,
        Self::Project,
        Self::Updated,
        Self::Environment,
        Self::Repo,
        Self::Branch,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Harness => "harness",
            Self::Project => "project",
            Self::Updated => "updated",
            Self::Environment => "environment",
            Self::Repo => "repo",
            Self::Branch => "branch",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.code() == code)
    }

    /// Whether the field can be turned on yet: Branch only, the others
    /// show in place until their specs.
    pub fn offered(self) -> bool {
        self == Self::Branch
    }
}

/// The row details turned on under Show; none by default
/// (`DEFAULT_SIDEBAR_VIEW`, `lib/sidebarViewPreferences.ts:45-49`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown(Vec<ShowField>);

impl Shown {
    pub fn contains(&self, field: ShowField) -> bool {
        self.0.contains(&field)
    }

    /// These details with `field` turned on or off, kept in the menu's
    /// order as the official app keeps them.
    pub fn with(&self, field: ShowField, on: bool) -> Self {
        Self(
            ShowField::ALL
                .into_iter()
                .filter(|each| {
                    if *each == field {
                        on
                    } else {
                        self.contains(*each)
                    }
                })
                .collect(),
        )
    }

    /// The codes, comma-separated, as the store keeps them.
    pub fn codes(&self) -> String {
        self.0
            .iter()
            .map(|field| field.code())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The details `codes` names; an unknown or not yet offered code is
    /// dropped on its own, as the official app falls back field by field.
    pub fn from_codes(codes: &str) -> Self {
        let named: Vec<ShowField> = codes
            .split(',')
            .filter_map(ShowField::from_code)
            .filter(|field| field.offered())
            .collect();
        Self(
            ShowField::ALL
                .into_iter()
                .filter(|field| named.contains(field))
                .collect(),
        )
    }
}

/// The branch a row shows under Show → Branch: the one the session was
/// created on, as the server recorded it, and nothing when none was.
/// Unlike the official row (`useSessionBranch`, `shell/sessionRowMeta.tsx:69-87`),
/// it never falls back to the workspace's live checkout.
pub fn row_branch<'a>(row: &'a SessionRow, shown: &Shown) -> Option<&'a str> {
    shown
        .contains(ShowField::Branch)
        .then_some(row.git_branch.as_deref())
        .flatten()
        .filter(|branch| !branch.is_empty())
}

/// Which sessions the list shows, the filter menu's Display choice
/// (`SessionFilter`, `lib/sessionFilterPreferences.ts`). My sessions is the
/// default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Display {
    All,
    #[default]
    Mine,
    Shared,
    Archived,
}

impl Display {
    /// The choices in the menu's order (`SIDEBAR_FILTERS`,
    /// `shell/sidebarViewCommands.ts`).
    pub const CHOICES: [Self; 4] = [Self::All, Self::Mine, Self::Shared, Self::Archived];

    pub fn code(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mine => "mine",
            Self::Shared => "shared",
            Self::Archived => "archived",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::CHOICES
            .into_iter()
            .find(|display| display.code() == code)
    }

    /// The choices offered: `Shared with me` only where other people's
    /// sessions can be (`sidebarFilters`, `shell/sidebarViewCommands.ts:72-78`).
    pub fn offered(shared_offered: bool) -> impl Iterator<Item = Self> {
        Self::CHOICES
            .into_iter()
            .filter(move |display| shared_offered || *display != Self::Shared)
    }

    /// This choice, or the default when it is not offered
    /// (`availableTab`, `Sidebar.tsx:1004`).
    pub fn or_offered(self, shared_offered: bool) -> Self {
        if self == Self::Shared && !shared_offered {
            Self::default()
        } else {
            self
        }
    }

    /// The main list: the viewer's own sessions on All and My sessions,
    /// the shared ones on Shared with me, the archived ones on Archived.
    pub fn list_query(self) -> SessionsQuery {
        let visibility = match self {
            Self::All | Self::Mine => Visibility::Mine,
            Self::Shared => Visibility::Shared,
            Self::Archived => Visibility::Archived,
        };
        SessionsQuery::page(visibility, SessionsQuery::PAGE_SIZE)
    }

    /// The second list All reads: the sessions shared with the viewer
    /// (`useSidebarData.tsx:124-145`).
    pub fn shared_query(self) -> Option<SessionsQuery> {
        (self == Self::All)
            .then(|| SessionsQuery::page(Visibility::Shared, SessionsQuery::PAGE_SIZE))
    }

    /// The sessions of the folder `project`: its archived ones too on
    /// Archived (`useConversations.ts:2999-3030`).
    pub fn folder_query(self, project: &str) -> SessionsQuery {
        match self {
            Self::Archived => SessionsQuery::page(Visibility::All, SessionsQuery::FOLDER_PAGE_SIZE)
                .in_project(project)
                .including_archived(),
            _ => SessionsQuery::page(Visibility::Mine, SessionsQuery::FOLDER_PAGE_SIZE)
                .in_project(project),
        }
    }

    /// Shared with me lists only others' sessions, so it has no folders
    /// (`projectsSectionShown`, `Sidebar.tsx:3701`).
    pub fn shows_projects(self) -> bool {
        self != Self::Shared
    }

    /// Archived lists only archived sessions; the other choices only live ones.
    fn lists(self, row: &SessionRow) -> bool {
        row.archived == (self == Self::Archived)
    }

    /// Whether the main list keeps a row it holds once the row changed: an
    /// archived session leaves every list but Archived, and Archived loses
    /// the sessions taken out of the archive (`violatesKnownMembership`,
    /// `sessionListCache.ts:207-222`).
    pub fn keeps(self, row: &SessionRow) -> bool {
        self.lists(row)
    }

    /// Whether the open folder of `project` keeps a row it holds once the
    /// row changed: the session is still filed there, and live unless the
    /// folder lists archived sessions too.
    pub fn keeps_in(self, row: &SessionRow, project: &Project, viewer: &str) -> bool {
        belongs_to(row, project, viewer) && (self == Self::Archived || !row.archived)
    }

    /// Whether the session `selected` stays selected after `frame`: not
    /// once it is deleted, or archived while the list shows live sessions.
    /// Taken out of the archive on Archived, it is only filtered out.
    pub fn keeps_selected(self, selected: &str, frame: &UpdateFrame) -> bool {
        match frame {
            UpdateFrame::Removed(ids) => !ids.iter().any(|id| id == selected),
            UpdateFrame::Snapshot(rows) | UpdateFrame::Changed(rows) => !rows
                .iter()
                .rev()
                .find(|row| row.id == selected)
                .is_some_and(|row| row.archived && self != Self::Archived),
            UpdateFrame::Heartbeat | UpdateFrame::HostsChanged | UpdateFrame::Other => true,
        }
    }

    /// Whether a session the server just made visible joins the main list:
    /// a live session of the list's owner (`insertNewRowsIntoPages`,
    /// `SessionUpdatesProvider.tsx:189-204`). Archived gains rows only by
    /// reading its list again.
    pub fn discovers(self, row: &SessionRow, viewer: &str) -> bool {
        !row.archived
            && match self {
                Self::All | Self::Mine => is_owned(row, viewer),
                Self::Shared => !is_owned(row, viewer),
                Self::Archived => false,
            }
    }

    /// Whether a session the server just made visible joins the shared list
    /// All reads next to the main one.
    pub fn discovers_shared(self, row: &SessionRow, viewer: &str) -> bool {
        self == Self::All && !row.archived && !is_owned(row, viewer)
    }

    /// Whether a session the server just made visible joins the open folder
    /// of `project`.
    pub fn discovers_in(self, row: &SessionRow, project: &Project, viewer: &str) -> bool {
        self != Self::Archived && !row.archived && belongs_to(row, project, viewer)
    }
}

/// The most rows a refresh reads again in one request
/// (`maxRefreshSessions`, `appConfig.ts:29-37`).
pub const MAX_REFRESH: u32 = 100;

/// The rows of one list read so far, page after page, and the cursor of
/// the next page while the server has more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pages {
    rows: Vec<SessionRow>,
    next: Option<String>,
    /// The pages read since the first.
    read: u32,
}

impl Pages {
    pub fn first(page: SessionPage) -> Self {
        let mut pages = Self::default();
        pages.push(page);
        pages
    }

    /// Adds the page that follows the ones read so far. A session already
    /// read keeps its first place: one updated between two reads moves up
    /// and the next page lists it again (`dedupeConversationsById`).
    pub fn push(&mut self, page: SessionPage) {
        self.read += 1;
        self.next = page.last_id.filter(|_| page.has_more);
        let read: HashSet<String> = self.rows.iter().map(|row| row.id.clone()).collect();
        self.rows
            .extend(page.data.into_iter().filter(|row| !read.contains(&row.id)));
    }

    pub fn rows(&self) -> &[SessionRow] {
        &self.rows
    }

    pub fn rows_mut(&mut self) -> &mut [SessionRow] {
        &mut self.rows
    }

    /// The `after` cursor of the next page, while the server has more.
    pub fn next(&self) -> Option<&str> {
        self.next.as_deref()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.rows.iter().any(|row| row.id == id)
    }

    /// Drops the rows with `ids`. Whether any was read.
    pub fn remove(&mut self, ids: &[String]) -> bool {
        remove(&mut self.rows, ids)
    }

    /// Keeps only the rows `keep` accepts; the cursor stays.
    pub fn retain(&mut self, keep: impl Fn(&SessionRow) -> bool) {
        self.rows.retain(keep);
    }

    /// Updates the rows read with `changed` in place and drops the ones
    /// `keeps` no longer accepts; adds a row not read when `joins` accepts
    /// it and it sorts before the last row read, since a later one comes
    /// with its own page (`mergeItemsIntoPages`, `sessionListCache.ts:334-395`).
    /// The next page's cursor stays. `replayed` rows came before the rows
    /// read last and pass over a row read since that is newer than them.
    pub fn merge(
        &mut self,
        changed: &[SessionRow],
        replayed: bool,
        keeps: impl Fn(&SessionRow) -> bool,
        joins: impl Fn(&SessionRow) -> bool,
    ) -> Merged {
        let mut merged = Merged::default();
        for row in changed {
            if let Some(place) = self.rows.iter().position(|read| read.id == row.id) {
                if replayed && self.rows[place].updated_at > row.updated_at {
                    continue;
                }
                if keeps(row) {
                    merged.changed |= self.rows[place] != *row;
                    self.rows[place] = row.clone();
                } else {
                    self.rows.remove(place);
                    merged.changed = true;
                    merged.left = true;
                }
            } else if joins(row) && self.within(row) {
                self.rows.insert(0, row.clone());
                merged.changed = true;
            }
        }
        merged
    }

    /// Whether `row` sorts among the rows read so far: always once the
    /// server has no more, else before the row the next page starts after.
    fn within(&self, row: &SessionRow) -> bool {
        let Some(cursor) = &self.next else {
            return true;
        };
        self.rows
            .iter()
            .find(|read| &read.id == cursor)
            .or(self.rows.last())
            .is_none_or(|last| by_update(row, last) == Ordering::Less)
    }

    /// How many rows a refresh of pages of `page_size` reads again from the
    /// top: the pages read so far, up to [`MAX_REFRESH`]
    /// (`useScopeCache.ts:52-56`).
    pub fn refresh_limit(&self, page_size: u32) -> u32 {
        (self.read.max(1) * page_size).min(MAX_REFRESH)
    }

    /// Takes `page`, the first `limit` rows read again, in place of what
    /// it covers (`refreshScopeWindow`, `lib/sidebarData.ts:34-70`): when
    /// it covers every page read, it is the whole list and its cursor;
    /// otherwise the rows older than its last one stay, with their cursor
    /// when the page reaches them. A row the list holds newer than the
    /// page's copy, from an update that came while the page was read,
    /// stays as it is.
    pub fn refresh(&mut self, page: SessionPage, limit: u32, page_size: u32) {
        let incoming: Vec<SessionRow> = page
            .data
            .into_iter()
            .map(
                |row| match self.rows.iter().find(|held| held.id == row.id) {
                    Some(held) if held.updated_at > row.updated_at => held.clone(),
                    _ => row,
                },
            )
            .collect();
        if self.read * page_size <= limit || !page.has_more {
            self.rows = incoming;
            self.next = page.last_id.filter(|_| page.has_more);
            return;
        }
        let boundary = page
            .last_id
            .as_ref()
            .and_then(|last| incoming.iter().find(|row| &row.id == last))
            .or(incoming.last())
            .cloned();
        let Some(boundary) = boundary else {
            return;
        };
        let reaches = self.contains(&boundary.id);
        let fresh: HashSet<&str> = incoming.iter().map(|row| row.id.as_str()).collect();
        let older: Vec<SessionRow> = self
            .rows
            .iter()
            .filter(|row| {
                !fresh.contains(row.id.as_str()) && by_update(row, &boundary) == Ordering::Greater
            })
            .cloned()
            .collect();
        self.rows = incoming.into_iter().chain(older).collect();
        if !reaches {
            self.next = page.last_id;
        }
    }
}

/// What merging rows into a list did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    /// Some row changed, joined or left.
    pub changed: bool,
    /// Some row left the list, so it may be short of a row it should hold.
    pub left: bool,
}

impl std::ops::BitOrAssign for Merged {
    fn bitor_assign(&mut self, other: Self) {
        self.changed |= other.changed;
        self.left |= other.left;
    }
}

/// Drops the rows with `ids` from `rows`. Whether any was there.
pub fn remove(rows: &mut Vec<SessionRow>, ids: &[String]) -> bool {
    let before = rows.len();
    rows.retain(|row| !ids.contains(&row.id));
    rows.len() != before
}

/// Updates the pinned rows with `changed` in place and drops the ones
/// archived or no longer pinned (`SessionUpdatesProvider.tsx:234-260`). A
/// session in no family keeps the pin it was read with, as the official
/// app keeps an optimistic pin; a family's row takes its labels from the
/// update, whose family says whether it is pinned. `replayed` rows pass
/// over a row read since that is newer than them.
pub fn merge_pins(pinned: &mut Vec<SessionRow>, changed: &[SessionRow], replayed: bool) -> Merged {
    let mut merged = Merged::default();
    for row in pinned.iter_mut() {
        let Some(new) = changed.iter().rev().find(|new| new.id == row.id) else {
            continue;
        };
        if replayed && row.updated_at > new.updated_at {
            continue;
        }
        let mut new = new.clone();
        if row.family.is_none() && new.family.is_none() {
            match row.labels.get(PINNED_LABEL) {
                Some(pin) => new.labels.insert(PINNED_LABEL.to_owned(), pin.clone()),
                None => new.labels.remove(PINNED_LABEL),
            };
        }
        merged.changed |= *row != new;
        *row = new;
    }
    let before = pinned.len();
    pinned.retain(|row| {
        !row.archived
            && (row.family.as_ref().is_some_and(|family| family.pinned)
                || row.labels.contains_key(PINNED_LABEL))
    });
    if pinned.len() != before {
        merged.changed = true;
        merged.left = true;
    }
    merged
}

/// The sessions the live updates saw leave the live lists: archived, as
/// of the row's `updated_at`, or deleted. A list read before that, taken
/// after it, must not bring them back (`isSessionArchiving`,
/// `SessionUpdatesProvider.tsx:111-120`, guards the same race).
#[derive(Clone, Debug, Default)]
pub struct Departures(HashMap<String, Option<i64>>);

impl Departures {
    /// Notes the sessions `frame` archives or removes.
    pub fn note(&mut self, frame: &UpdateFrame) {
        match frame {
            UpdateFrame::Removed(ids) => {
                for id in ids {
                    self.0.insert(id.clone(), None);
                }
            }
            UpdateFrame::Snapshot(rows) | UpdateFrame::Changed(rows) => {
                for row in rows.iter().filter(|row| row.archived) {
                    let at = self.0.entry(row.id.clone()).or_insert(Some(row.updated_at));
                    if let Some(at) = at {
                        *at = (*at).max(row.updated_at);
                    }
                }
            }
            UpdateFrame::Heartbeat | UpdateFrame::HostsChanged | UpdateFrame::Other => {}
        }
    }

    /// Whether a row read again may be listed: not a deleted session, and
    /// not a live copy older than the archive.
    pub fn admits(&self, row: &SessionRow) -> bool {
        match self.0.get(&row.id) {
            None => true,
            Some(None) => false,
            Some(Some(at)) => row.archived || row.updated_at > *at,
        }
    }

    /// `page` without the rows `keeps` refuses or these departures hold
    /// back; its cursor stays.
    pub fn filter(
        &self,
        mut page: SessionPage,
        keeps: impl Fn(&SessionRow) -> bool,
    ) -> SessionPage {
        page.data.retain(|row| keeps(row) && self.admits(row));
        page
    }
}

/// What a row shows at its end about its session's work, from the row's
/// fields alone (`getSessionState`, `hooks/useSessionState.ts:30-52`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowStatus {
    /// The session waits on the viewer: the Needs response pill. It wins
    /// over the run status, which goes on underneath.
    NeedsResponse(Waiting),
    /// A turn is running: the spinner.
    Running,
    /// The session failed: the alert circle.
    Failed,
    /// Work outlives the last turn: the terminal glyph.
    Background,
}

/// What a session waiting on the viewer waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// This many requests (approvals, questions) are pending.
    Requests(u32),
    /// The agent's terminal is blocked, for this reason.
    Terminal(String),
}

/// The `blocked_on` reason the runner infers from the terminal's screen,
/// so the row only says the session may need input (`lib/events.ts:575`).
pub const TERMINAL_PROMPT: &str = "terminal prompt";

impl Waiting {
    /// Whether the session only may need input: its terminal shows what
    /// looks like a prompt.
    pub fn is_tentative(&self) -> bool {
        matches!(self, Waiting::Terminal(reason) if reason == TERMINAL_PROMPT)
    }
}

pub fn row_status(row: &SessionRow) -> Option<RowStatus> {
    let running = row.status == Some(SessionStatus::Running);
    let pending = row.pending_elicitations_count.unwrap_or(0);
    if pending > 0 {
        Some(RowStatus::NeedsResponse(Waiting::Requests(pending)))
    } else if let Some(reason) = row
        .blocked_on
        .clone()
        .filter(|reason| running && !reason.is_empty())
    {
        Some(RowStatus::NeedsResponse(Waiting::Terminal(reason)))
    } else if running {
        Some(RowStatus::Running)
    } else if row.status == Some(SessionStatus::Failed) {
        Some(RowStatus::Failed)
    } else if row.background_work_running == Some(true) {
        Some(RowStatus::Background)
    } else {
        None
    }
}

/// What fills a row's one trailing slot (`renderSessionIndicator`,
/// `Sidebar.tsx:6568-6614`): its status, the unread dot where no status or
/// only background work would show (`withUnreadState`,
/// `useSessionState.ts:57-61`), else the muted bell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowMarker {
    Status(RowStatus),
    /// The session has news the viewer has not seen and is not muted.
    Unread,
    /// The session is muted, on its own or with its project.
    Muted,
}

/// What row `row` shows at its end when it is `unread` and `muted` or not.
pub fn row_marker(row: &SessionRow, unread: bool, muted: bool) -> Option<RowMarker> {
    match row_status(row) {
        None | Some(RowStatus::Background) if unread && !muted => Some(RowMarker::Unread),
        Some(status) => Some(RowMarker::Status(status)),
        None => muted.then_some(RowMarker::Muted),
    }
}

/// What a folder's `Show more` does when `shown` of its `rows` show: five
/// more rows, and whether to read the next server page because the rows
/// read so far ran out (`hooks/useSidebarDisplayPagination.ts`).
pub fn show_more(shown: usize, rows: usize, more_on_server: bool) -> (usize, bool) {
    let next = shown.max(rows.min(shown) + FOLDER_ROWS);
    (next, rows <= shown && more_on_server)
}

/// The wrappers whose runner can stop the harness itself, with no host
/// (`STOPPABLE_WRAPPERS`, `lib/sessionStop.ts:13-16`).
const STOPPABLE_WRAPPERS: [&str; 2] = ["claude-code-native-ui", "devin-native-ui"];

/// Whether the row menu offers Stop session for `row`: its runner can be
/// stopped, because a host spawned it or its wrapper stops the harness
/// itself (`isSessionStoppable`, `lib/sessionStop.ts:24-32`), and it is not
/// known to be offline already (`canStop`, `shell/Sidebar.tsx:6489-6499`).
/// The session's turn status plays no part.
pub fn can_stop(row: &SessionRow) -> bool {
    let present = |value: &Option<String>| value.as_deref().is_some_and(|value| !value.is_empty());
    let wrapper = row
        .labels
        .get("omnigent.wrapper")
        .is_some_and(|wrapper| STOPPABLE_WRAPPERS.contains(&wrapper.as_str()));
    let host_spawned = present(&row.host_id) && present(&row.runner_id);
    (wrapper || host_spawned) && row.runner_online != Some(false)
}

/// Whether the viewer owns `row`. A row with no owner, as on a single-user
/// server, is the viewer's (`isOwnedByViewer`, `shell/sidebarNav.ts:175-185`).
pub fn is_owned(row: &SessionRow, viewer: &str) -> bool {
    row.owner.as_deref().is_none_or(|owner| owner == viewer)
}

/// Whether `row` is filed in `project`: owned, and carrying the project's id
/// or its name as the `omni_project` label (`sessionBelongsToProject`).
pub fn belongs_to(row: &SessionRow, project: &Project, viewer: &str) -> bool {
    is_owned(row, viewer)
        && (project
            .id
            .as_ref()
            .is_some_and(|id| row.project_id.as_ref() == Some(id))
            || row.labels.get(PROJECT_LABEL) == Some(&project.name))
}

/// How a row shows that others can see it: an owned row the viewer shares,
/// or someone else's row shared with the viewer (`Sidebar.tsx:5991-6008`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharing {
    WithOthers,
    WithYou,
}

pub fn sharing(row: &SessionRow, viewer: &str) -> Option<Sharing> {
    if !is_owned(row, viewer) {
        Some(Sharing::WithYou)
    } else if row.shared_with_others == Some(true) {
        Some(Sharing::WithOthers)
    } else {
        None
    }
}

/// Whether `row` is muted, on its own or by a muted project it is filed in
/// (`isConversationMuted`, `lib/sessionMute.ts:144-146`).
pub fn is_muted(row: &SessionRow, projects: &[Project], viewer: &str) -> bool {
    is_muted_alone(row) || is_muted_by_project(row, projects, viewer)
}

/// Whether the viewer muted `row` itself: its `omnigent.muted` label holds
/// anything (`isSessionMuted`).
pub fn is_muted_alone(row: &SessionRow) -> bool {
    row.labels
        .get(MUTED_LABEL)
        .is_some_and(|value| !value.is_empty())
}

/// Whether `row` is filed in a muted project, whatever its own label says.
pub fn is_muted_by_project(row: &SessionRow, projects: &[Project], viewer: &str) -> bool {
    projects
        .iter()
        .any(|project| project.muted && belongs_to(row, project, viewer))
}

/// Gives `row` the viewer's own mute, or takes it away, as the server
/// stores it: `"1"`, or no label.
pub fn set_muted_alone(row: &mut SessionRow, muted: bool) {
    if muted {
        row.labels.insert(MUTED_LABEL.to_owned(), "1".to_owned());
    } else {
        row.labels.remove(MUTED_LABEL);
    }
}

/// The row menu's mute item (`Sidebar.tsx:5771-5786`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuteItem {
    Mute,
    Unmute,
    /// Disabled: the mute comes from the project, and is changed there.
    MutedWithProject,
}

pub fn mute_item(row: &SessionRow, projects: &[Project], viewer: &str) -> MuteItem {
    if is_muted_by_project(row, projects, viewer) {
        MuteItem::MutedWithProject
    } else if is_muted_alone(row) {
        MuteItem::Unmute
    } else {
        MuteItem::Mute
    }
}

/// Whether `project` is muted for the menu that changes it: only a project
/// stored with an id can be (`useMutedProjects`, `sessionMute.ts:53-71`).
pub fn is_project_muted(project: &Project) -> bool {
    project.muted && project.id.is_some()
}

/// `config` with `muted` set to `true`, or with the key gone, every other
/// stored default kept (`Sidebar.tsx:7727-7731`).
pub fn with_muted(
    mut config: serde_json::Map<String, serde_json::Value>,
    muted: bool,
) -> serde_json::Map<String, serde_json::Value> {
    if muted {
        config.insert("muted".to_owned(), serde_json::Value::Bool(true));
    } else {
        config.remove("muted");
    }
    config
}

/// Puts the project the server saved into `projects` in place of the one
/// of its name, or after them all (`useConversations.ts:3326-3338`).
pub fn upsert_project(projects: &mut Vec<Project>, saved: Project) {
    match projects
        .iter_mut()
        .find(|project| project.name == saved.name)
    {
        Some(project) => *project = saved,
        None => projects.push(saved),
    }
}

/// Newest update first, ties by id descending (`sortConversations`,
/// `shell/sidebarNav.ts:318-357`).
fn by_update(a: &SessionRow, b: &SessionRow) -> Ordering {
    b.updated_at
        .cmp(&a.updated_at)
        .then_with(|| b.id.cmp(&a.id))
}

/// When the row was pinned: its family's pin, else its own
/// (`useConversations.ts:1926-1927`).
fn pin_time(row: &SessionRow) -> i64 {
    row.family
        .as_ref()
        .and_then(|family| family.pinned_at.as_ref())
        .or(row.labels.get(PINNED_LABEL))
        .and_then(|time| time.parse().ok())
        .unwrap_or_default()
}

/// The pinned rows of both the viewer and others, most recently pinned
/// first, ties by id descending (`useConversations.ts:1849-1936`).
pub fn pinned(mine: Vec<SessionRow>, shared: Vec<SessionRow>) -> Vec<SessionRow> {
    let mut seen = HashSet::new();
    let mut rows: Vec<SessionRow> = mine
        .into_iter()
        .chain(shared)
        .filter(|row| seen.insert(row.id.clone()))
        .collect();
    rows.sort_by(|a, b| pin_time(b).cmp(&pin_time(a)).then_with(|| b.id.cmp(&a.id)));
    rows
}

/// The rows of the Sessions section: the viewer's own, in no folder and not
/// pinned (`Sidebar.tsx:2700-2880`).
pub fn unfiled(
    mine: &[SessionRow],
    projects: &[Project],
    pinned: &[SessionRow],
    viewer: &str,
) -> Vec<SessionRow> {
    let pinned: HashSet<&str> = pinned.iter().map(|row| row.id.as_str()).collect();
    let mut rows: Vec<SessionRow> = mine
        .iter()
        .filter(|row| is_owned(row, viewer) && !pinned.contains(row.id.as_str()))
        .filter(|row| {
            !projects
                .iter()
                .any(|project| belongs_to(row, project, viewer))
        })
        .cloned()
        .collect();
    rows.sort_by(by_update);
    rows
}

/// The rows of the Shared with me section: others' sessions, not pinned,
/// newest first (`splitShared`, `Sidebar.tsx:2900`).
pub fn shared(rows: &[SessionRow], pinned: &[SessionRow], viewer: &str) -> Vec<SessionRow> {
    let pinned: HashSet<&str> = pinned.iter().map(|row| row.id.as_str()).collect();
    let mut seen = HashSet::new();
    let mut shared: Vec<SessionRow> = rows
        .iter()
        .filter(|row| !is_owned(row, viewer) && !row.archived && !pinned.contains(row.id.as_str()))
        .filter(|row| seen.insert(row.id.clone()))
        .cloned()
        .collect();
    shared.sort_by(by_update);
    shared
}

/// The rows of the Sessions section for `display`: the viewer's own, in no
/// folder and not pinned, archived ones only on Archived
/// (`tabScoped`, `Sidebar.tsx:2799-2806`).
pub fn listed(
    display: Display,
    rows: &[SessionRow],
    projects: &[Project],
    pinned: &[SessionRow],
    viewer: &str,
) -> Vec<SessionRow> {
    let live: Vec<SessionRow> = rows
        .iter()
        .filter(|row| display.lists(row))
        .cloned()
        .collect();
    unfiled(&live, projects, pinned, viewer)
}

/// The rows of an open folder among those fetched for it: its own sessions,
/// not pinned, newest first, archived ones only on Archived
/// (`Sidebar.tsx:2025-2035`, `2142-2149`, `2820-2830`).
pub fn folder_rows(
    display: Display,
    fetched: &[SessionRow],
    project: &Project,
    pinned: &[SessionRow],
    viewer: &str,
) -> Vec<SessionRow> {
    let pinned: HashSet<&str> = pinned.iter().map(|row| row.id.as_str()).collect();
    let mut rows: Vec<SessionRow> = fetched
        .iter()
        .filter(|row| belongs_to(row, project, viewer) && !pinned.contains(row.id.as_str()))
        .filter(|row| display.lists(row))
        .cloned()
        .collect();
    rows.sort_by(by_update);
    rows
}

/// The query of one palette search group: every session, archived ones
/// too, eight at a time (`usePaletteSessionSearch.ts`, `useSessionSearch`).
pub fn search_query(text: &str, scope: SearchScope) -> SessionsQuery {
    SessionsQuery::page(Visibility::All, SEARCH_PAGE_SIZE)
        .search(text, scope)
        .including_archived()
}

/// The palette's list while its query is empty: every session, archived
/// ones too (`useConversations("", true)`).
pub fn recent_query() -> SessionsQuery {
    SessionsQuery::page(Visibility::All, SessionsQuery::PAGE_SIZE).including_archived()
}

/// The five most recently updated of `rows`, each once
/// (`paletteSessions` with `newestFirst`, then `IDLE_SESSION_LIMIT`).
pub fn recent(rows: &[SessionRow]) -> Vec<SessionRow> {
    let mut seen = HashSet::new();
    let mut rows: Vec<SessionRow> = rows
        .iter()
        .filter(|row| seen.insert(row.id.clone()))
        .cloned()
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.updated_at));
    rows.truncate(RECENT_ROWS);
    rows
}

/// `rows` each once, leaving out the ids in `shown`; the In messages group
/// drops sessions the Sessions group already lists.
pub fn excluding(rows: &[SessionRow], shown: &[SessionRow]) -> Vec<SessionRow> {
    let mut seen: HashSet<&str> = shown.iter().map(|row| row.id.as_str()).collect();
    rows.iter()
        .filter(|row| seen.insert(row.id.as_str()))
        .cloned()
        .collect()
}

/// The project a palette row names under its title: the project with its
/// id, else its `omni_project` label (`paletteRows`).
pub fn project_of<'a>(row: &'a SessionRow, projects: &'a [Project]) -> Option<&'a str> {
    row.project_id
        .as_ref()
        .and_then(|id| {
            projects
                .iter()
                .find(|project| project.id.as_ref() == Some(id))
                .map(|project| project.name.as_str())
        })
        .or_else(|| row.labels.get(PROJECT_LABEL).map(String::as_str))
}

/// The `omnigent.wrapper` label of a native coding agent's session and the
/// agent's name (`lib/nativeCodingAgents.ts`, `NATIVE_CODING_AGENTS`).
const NATIVE_WRAPPERS: [(&str, &str); 12] = [
    ("claude-code-native-ui", "Claude Code"),
    ("codex-native-ui", "Codex"),
    ("opencode-native-ui", "OpenCode"),
    ("devin-native-ui", "Devin"),
    ("cursor-native-ui", "Cursor"),
    ("pi-native-ui", "Pi"),
    ("kiro-native-ui", "Kiro"),
    ("antigravity-native-ui", "Antigravity"),
    ("goose-native-ui", "Goose"),
    ("qwen-native-ui", "Qwen Code"),
    ("kimi-native-ui", "Kimi"),
    ("hermes-native-ui", "Hermes"),
];
const WRAPPER_LABEL: &str = "omnigent.wrapper";

/// The native coding agent that runs `row`, by its wrapper label.
fn native_agent(row: &SessionRow) -> Option<&'static str> {
    let wrapper = row.labels.get(WRAPPER_LABEL)?;
    NATIVE_WRAPPERS
        .iter()
        .find(|(label, _)| label == wrapper)
        .map(|(_, name)| *name)
}

/// A session's name in the palette: its title, else its native agent's
/// name, else `None` for the untitled label (`conversationDisplayLabel`).
pub fn palette_title(row: &SessionRow) -> Option<String> {
    row.title
        .clone()
        .filter(|title| !title.is_empty())
        .or_else(|| native_agent(row).map(str::to_owned))
}

/// The agent the palette names at a row's end: the native agent, else the
/// row's `agent_name`, else `None` for `Other` (`getConversationAgentType`).
pub fn agent_of(row: &SessionRow) -> Option<String> {
    native_agent(row)
        .map(str::to_owned)
        .or_else(|| row.agent_name.clone().filter(|name| !name.is_empty()))
}

/// The byte ranges of `text` that match `query` as typed, case aside,
/// for drawing them bold (`HighlightedText`, `shell/CommandPalette.tsx:48-70`).
pub fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    let query: Vec<char> = query.trim().chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut wanted = query.iter();
        let mut end = start;
        let mut matched = true;
        'scan: for (offset, ch) in text[start..].char_indices() {
            for lower in ch.to_lowercase() {
                match wanted.next() {
                    Some(&want) if want == lower => {}
                    Some(_) => {
                        matched = false;
                        break 'scan;
                    }
                    None => break 'scan,
                }
            }
            end = start + offset + ch.len_utf8();
            if wanted.len() == 0 {
                break;
            }
        }
        if matched && wanted.len() == 0 && end > start {
            found.push(start..end);
            start = end;
        } else {
            start += text[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    found
}

/// The name the footer shows for the viewer (`SidebarServerPicker.tsx:177`).
pub fn viewer_name(viewer: &str) -> Option<&str> {
    (viewer != "local").then_some(viewer)
}

/// The local viewer's avatar initials: the official badge of `Local user`,
/// whatever language the name is shown in.
pub const LOCAL_INITIALS: &str = "LU";

/// The avatar's initials for the viewer `viewer` (a user id, or `local`).
pub fn viewer_initials(viewer: &str) -> String {
    viewer_name(viewer).map_or_else(|| LOCAL_INITIALS.to_owned(), initials)
}

/// The avatar's initials for a display name, as `lib/userBadge.ts` makes
/// them from the name with its spaces turned to dots: `Local user` gives
/// `LU`, `alice` gives `A`.
pub fn initials(name: &str) -> String {
    let dotted = name.split_whitespace().collect::<Vec<_>>().join(".");
    let local = dotted.split('@').next().unwrap_or_default();
    let segments: Vec<&str> = local
        .split(['.', '_', '-', '+'])
        .filter(|segment| !segment.is_empty())
        .collect();
    let first = |text: &str| text.chars().next().map(String::from).unwrap_or_default();
    match segments.as_slice() {
        [] => first(local),
        [only] => first(only),
        [a, b, ..] => first(a) + &first(b),
    }
    .to_uppercase()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        Departures, Display, Merged, MuteItem, Pages, RowMarker, RowStatus, Waiting, initials,
        is_muted, is_muted_alone, is_project_muted, matches, merge_pins, mute_item, row_marker,
        row_status, set_muted_alone, upsert_project, viewer_initials, with_muted,
    };
    use super::{ShowField, Shown, row_branch};
    #[test]
    fn show_starts_empty_and_keeps_the_menu_order() {
        let shown = Shown::default();
        assert!(!shown.contains(ShowField::Branch));
        let branch = shown.with(ShowField::Branch, true);
        assert!(branch.contains(ShowField::Branch));
        assert_eq!(branch.codes(), "branch");
        assert_eq!(Shown::from_codes("branch"), branch);
        assert_eq!(branch.with(ShowField::Branch, false), Shown::default());
        assert_eq!(
            Shown::from_codes("nonsense,harness,branch"),
            branch,
            "an unknown or not yet offered field is dropped on its own"
        );
        assert_eq!(Shown::from_codes(""), Shown::default());
    }

    #[test]
    fn a_row_shows_only_the_branch_the_server_recorded() {
        let on = Shown::default().with(ShowField::Branch, true);
        let mut row = SessionRow {
            git_branch: Some("feature/login-redirect".into()),
            ..SessionRow::default()
        };
        assert_eq!(row_branch(&row, &on), Some("feature/login-redirect"));
        assert_eq!(row_branch(&row, &Shown::default()), None);
        row.git_branch = None;
        assert_eq!(row_branch(&row, &on), None);
        row.git_branch = Some(String::new());
        assert_eq!(row_branch(&row, &on), None);
    }
    use crate::server::UpdateFrame;
    use crate::server::wire::{Project, SessionFamily, SessionPage, SessionRow, SessionStatus};

    fn timed(id: &str, updated_at: i64) -> SessionRow {
        SessionRow {
            id: id.into(),
            title: Some(id.into()),
            updated_at,
            ..SessionRow::default()
        }
    }

    fn page_of(rows: Vec<SessionRow>, has_more: bool) -> SessionPage {
        SessionPage {
            last_id: rows.last().map(|row| row.id.clone()),
            data: rows,
            has_more,
        }
    }

    #[test]
    fn a_refresh_of_every_page_read_is_the_whole_list() {
        let mut pages = Pages::first(page_of(vec![timed("c", 3), timed("b", 2)], true));
        assert_eq!(pages.refresh_limit(2), 2);
        pages.refresh(page_of(vec![timed("d", 4), timed("c", 3)], true), 2, 2);
        assert_eq!(ids(&pages), ["d", "c"]);
        assert_eq!(pages.next(), Some("c"));
        pages.refresh(page_of(vec![timed("c", 3)], false), 2, 2);
        assert_eq!(ids(&pages), ["c"]);
        assert_eq!(pages.next(), None);
    }

    #[test]
    fn a_refresh_shorter_than_the_pages_read_keeps_the_older_rows_and_their_cursor() {
        let mut pages = Pages::first(page_of(vec![timed("f", 6), timed("e", 5)], true));
        pages.push(page_of(vec![timed("d", 4), timed("c", 3)], true));
        pages.push(page_of(vec![timed("b", 2), timed("a", 1)], true));
        assert_eq!(pages.refresh_limit(2), 6);
        assert_eq!(pages.refresh_limit(60), 100);
        // A new "g" pushes "d" below the two rows read again.
        pages.refresh(page_of(vec![timed("g", 7), timed("f", 6)], true), 2, 2);
        assert_eq!(ids(&pages), ["g", "f", "e", "d", "c", "b", "a"]);
        assert_eq!(pages.next(), Some("a"));
        // "e" was deleted: it is gone from above the boundary.
        pages.refresh(page_of(vec![timed("g", 7), timed("d", 4)], true), 2, 2);
        assert_eq!(ids(&pages), ["g", "d", "c", "b", "a"]);
    }

    #[test]
    fn a_refresh_keeps_a_row_updated_since_it_was_read() {
        let mut pages = Pages::first(page_of(vec![timed("b", 9), timed("a", 1)], false));
        pages.refresh(page_of(vec![timed("b", 5), timed("a", 2)], false), 30, 30);
        let times: Vec<i64> = pages.rows().iter().map(|row| row.updated_at).collect();
        assert_eq!(times, [9, 2]);
    }

    #[test]
    fn display_offers_shared_with_me_only_off_this_machine() {
        assert_eq!(
            Display::offered(false).collect::<Vec<_>>(),
            [Display::All, Display::Mine, Display::Archived]
        );
        assert_eq!(
            Display::offered(true).collect::<Vec<_>>(),
            [
                Display::All,
                Display::Mine,
                Display::Shared,
                Display::Archived
            ]
        );
        assert_eq!(Display::Shared.or_offered(false), Display::Mine);
        assert_eq!(Display::Shared.or_offered(true), Display::Shared);
        assert_eq!(Display::Archived.or_offered(false), Display::Archived);
    }

    #[test]
    fn matches_are_literal_and_ignore_case() {
        let text = "Fix SSE Reconnect after reconnect";
        let found: Vec<&str> = matches(text, "reconnect")
            .into_iter()
            .map(|range| &text[range])
            .collect();
        assert_eq!(found, ["Reconnect", "reconnect"]);
        assert!(matches("a.b", "a*b").is_empty());
        assert_eq!(
            matches("a.b", "."),
            vec![std::ops::Range { start: 1, end: 2 }]
        );
        assert!(matches("anything", "  ").is_empty());
        assert_eq!(matches("Ünïcode ünï", "ÜNÏ"), [0..5, 10..15]);
    }

    fn row(project_id: Option<&str>, labels: &[(&str, &str)]) -> SessionRow {
        SessionRow {
            id: "s1".into(),
            project_id: project_id.map(Into::into),
            labels: labels
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect::<HashMap<_, _>>(),
            ..SessionRow::default()
        }
    }

    #[test]
    fn a_session_is_muted_by_its_label_or_its_muted_project() {
        let infra = Project {
            id: Some("p1".into()),
            name: "infra".into(),
            muted: true,
            ..Project::default()
        };
        let docs = Project {
            id: Some("p2".into()),
            name: "docs".into(),
            ..Project::default()
        };
        let projects = [infra, docs];
        assert!(is_muted(&row(Some("p1"), &[]), &projects, "local"));
        assert!(is_muted(
            &row(None, &[("omni_project", "infra")]),
            &projects,
            "local"
        ));
        assert!(is_muted(
            &row(None, &[("omnigent.muted", "1")]),
            &projects,
            "local"
        ));
        assert!(!is_muted(&row(Some("p2"), &[]), &projects, "local"));
        assert!(!is_muted(&row(None, &[]), &projects, "local"));
    }

    #[test]
    fn the_mute_item_says_whose_mute_it_is() {
        let projects = [Project {
            id: Some("p1".into()),
            name: "infra".into(),
            muted: true,
            ..Project::default()
        }];
        assert_eq!(
            mute_item(&row(Some("p2"), &[]), &projects, "local"),
            MuteItem::Mute
        );
        assert_eq!(
            mute_item(&row(None, &[("omnigent.muted", "1")]), &projects, "local"),
            MuteItem::Unmute
        );
        assert_eq!(
            mute_item(
                &row(Some("p1"), &[("omnigent.muted", "1")]),
                &projects,
                "local"
            ),
            MuteItem::MutedWithProject,
            "the project's mute wins over the session's own"
        );
        let mut shared = row(Some("p1"), &[]);
        shared.owner = Some("bob".into());
        assert_eq!(
            mute_item(&shared, &projects, "local"),
            MuteItem::Mute,
            "a project mutes only its owner's sessions"
        );
    }

    #[test]
    fn a_project_mute_keeps_every_other_stored_default() {
        let config = serde_json::json!({"icon": "x", "default_agent": "hello_world"});
        let config = config.as_object().unwrap().clone();
        let muted = with_muted(config.clone(), true);
        assert_eq!(
            serde_json::Value::Object(muted.clone()),
            serde_json::json!({"icon": "x", "default_agent": "hello_world", "muted": true})
        );
        assert_eq!(with_muted(muted, false), config);
        assert!(with_muted(serde_json::Map::new(), false).is_empty());
    }

    #[test]
    fn a_saved_project_takes_the_place_of_its_name() {
        let mut projects = vec![
            Project {
                id: None,
                name: "legacy".into(),
                ..Project::default()
            },
            Project {
                id: Some("p2".into()),
                name: "docs".into(),
                ..Project::default()
            },
        ];
        let saved = Project {
            id: Some("p9".into()),
            name: "legacy".into(),
            muted: true,
            ..Project::default()
        };
        assert!(!is_project_muted(&projects[0]));
        upsert_project(&mut projects, saved.clone());
        assert_eq!(projects[0], saved);
        assert!(is_project_muted(&projects[0]));
        assert_eq!(projects.len(), 2);
        upsert_project(
            &mut projects,
            Project {
                id: Some("p3".into()),
                name: "new".into(),
                ..Project::default()
            },
        );
        assert_eq!(projects[2].name, "new");
    }

    #[test]
    fn a_project_unmute_leaves_the_sessions_own_mute() {
        let mut projects = vec![Project {
            id: Some("p1".into()),
            name: "infra".into(),
            muted: true,
            ..Project::default()
        }];
        let own = row(Some("p1"), &[("omnigent.muted", "1")]);
        let member = row(Some("p1"), &[]);
        assert_eq!(
            mute_item(&own, &projects, "local"),
            MuteItem::MutedWithProject
        );
        assert!(is_muted(&member, &projects, "local"));
        projects[0].muted = false;
        assert_eq!(mute_item(&own, &projects, "local"), MuteItem::Unmute);
        assert_eq!(mute_item(&member, &projects, "local"), MuteItem::Mute);
    }

    #[test]
    fn muting_alone_writes_the_label_the_server_keeps() {
        let mut session = row(None, &[]);
        set_muted_alone(&mut session, true);
        assert_eq!(
            session.labels.get("omnigent.muted").map(String::as_str),
            Some("1")
        );
        assert!(is_muted_alone(&session));
        set_muted_alone(&mut session, false);
        assert!(!session.labels.contains_key("omnigent.muted"));
    }

    #[test]
    fn initials_follow_the_official_user_badge() {
        assert_eq!(initials("Local user"), "LU");
        assert_eq!(initials("alice"), "A");
        assert_eq!(initials("alice.smith@example.com"), "AS");
        assert_eq!(initials("bob_jones"), "BJ");
    }

    #[test]
    fn the_local_viewer_s_initials_do_not_follow_the_shown_language() {
        assert_eq!(viewer_initials("local"), "LU");
        assert_eq!(viewer_initials("alice.smith@example.com"), "AS");
        assert_eq!(initials("المستخدم المحلي"), "اا");
    }

    fn page(ids: &[&str], has_more: bool) -> SessionPage {
        SessionPage {
            data: ids
                .iter()
                .map(|id| SessionRow {
                    id: (*id).into(),
                    ..SessionRow::default()
                })
                .collect(),
            last_id: ids.last().map(|id| (*id).into()),
            has_more,
        }
    }

    #[test]
    fn a_session_that_moved_between_pages_is_kept_once() {
        let mut pages = Pages::first(page(&["s3", "s2", "s1"], true));
        pages.push(page(&["s1", "s0"], false));
        let ids: Vec<&str> = pages.rows().iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["s3", "s2", "s1", "s0"]);
        assert_eq!(pages.next(), None);
    }

    fn titled(id: &str, title: &str, updated_at: i64) -> SessionRow {
        SessionRow {
            id: id.into(),
            title: Some(title.into()),
            updated_at,
            ..SessionRow::default()
        }
    }

    fn ids(pages: &Pages) -> Vec<&str> {
        pages.rows().iter().map(|row| row.id.as_str()).collect()
    }

    #[test]
    fn removed_ids_leave_the_rows_read_and_keep_the_cursor() {
        let mut pages = Pages::first(page(&["s3", "s2", "s1"], true));
        assert!(pages.remove(&["s2".to_owned(), "s7".to_owned()]));
        assert_eq!(ids(&pages), ["s3", "s1"]);
        assert_eq!(pages.next(), Some("s1"));
        assert!(!pages.remove(&["s7".to_owned()]));
    }

    #[test]
    fn a_discovered_session_is_added_once() {
        let mut pages = Pages::first(page(&["s2", "s1"], false));
        pages.merge(&[titled("s9", "new", 9)], false, |_| true, |_| true);
        pages.merge(&[titled("s9", "new again", 10)], false, |_| true, |_| true);
        assert_eq!(ids(&pages), ["s9", "s2", "s1"]);
        assert_eq!(pages.rows()[0].title.as_deref(), Some("new again"));
    }

    #[test]
    fn a_new_session_joins_the_lists_that_show_it() {
        let own = SessionRow {
            owner: Some("alice".into()),
            ..titled("s9", "new", 9)
        };
        let others = SessionRow {
            owner: Some("bob".into()),
            ..own.clone()
        };
        let archived = SessionRow {
            archived: true,
            ..own.clone()
        };
        assert!(Display::Mine.discovers(&own, "alice"));
        assert!(Display::All.discovers(&own, "alice"));
        assert!(!Display::Mine.discovers(&others, "alice"));
        assert!(Display::Shared.discovers(&others, "alice"));
        assert!(!Display::Shared.discovers(&own, "alice"));
        assert!(!Display::Mine.discovers(&archived, "alice"));
        assert!(!Display::Archived.discovers(&archived, "alice"));
        assert!(Display::All.discovers_shared(&others, "alice"));
        assert!(!Display::Mine.discovers_shared(&others, "alice"));
        let infra = Project {
            id: Some("p1".into()),
            name: "infra".into(),
            ..Project::default()
        };
        let filed = SessionRow {
            project_id: Some("p1".into()),
            ..own.clone()
        };
        assert!(Display::Mine.discovers_in(&filed, &infra, "alice"));
        assert!(!Display::Mine.discovers_in(&own, &infra, "alice"));
        assert!(!Display::Archived.discovers_in(&filed, &infra, "alice"));
    }

    fn owned(id: &str, updated_at: i64) -> SessionRow {
        SessionRow {
            owner: Some("alice".into()),
            ..titled(id, id, updated_at)
        }
    }

    fn dated_page(rows: &[SessionRow], has_more: bool) -> SessionPage {
        SessionPage {
            data: rows.to_vec(),
            last_id: rows.last().map(|row| row.id.clone()),
            has_more,
        }
    }

    #[test]
    fn an_archived_session_leaves_every_live_list_and_an_unarchived_one_leaves_archived() {
        let live = owned("s1", 5);
        let archived = SessionRow {
            archived: true,
            ..live.clone()
        };
        for display in [Display::All, Display::Mine, Display::Shared] {
            assert!(display.keeps(&live), "{display:?}");
            assert!(!display.keeps(&archived), "{display:?}");
        }
        assert!(Display::Archived.keeps(&archived));
        assert!(!Display::Archived.keeps(&live));
    }

    #[test]
    fn a_pin_keeps_its_time_and_leaves_pinned_once_archived() {
        let pin = |id: &str, time: &str| SessionRow {
            labels: [("omnigent.pinned".to_owned(), time.to_owned())].into(),
            ..owned(id, 5)
        };
        let mut pinned = vec![pin("s1", "100"), pin("s2", "200")];
        let renamed = titled("s1", "renamed", 6);
        let archived = SessionRow {
            archived: true,
            ..pin("s2", "200")
        };
        assert!(merge_pins(&mut pinned, &[renamed], false).changed);
        assert_eq!(pinned[0].title.as_deref(), Some("renamed"));
        assert_eq!(
            pinned[0].labels.get("omnigent.pinned").map(String::as_str),
            Some("100"),
            "a session in no family keeps the pin it was read with"
        );
        let merged = merge_pins(&mut pinned, &[archived], false);
        assert_eq!(
            merged,
            Merged {
                changed: true,
                left: true
            }
        );
        assert_eq!(pinned.len(), 1);
        assert!(!merge_pins(&mut pinned, &[owned("s9", 1)], false).changed);
    }

    #[test]
    fn a_family_row_takes_its_pin_from_the_update_and_leaves_pinned_once_unpinned() {
        let family = |pinned: bool| {
            Some(SessionFamily {
                id: "f1".into(),
                pinned,
                pinned_at: pinned.then(|| "300".into()),
            })
        };
        let row = SessionRow {
            family: family(true),
            labels: [("omnigent.pinned".to_owned(), "100".to_owned())].into(),
            ..owned("s1", 5)
        };
        let mut pinned = vec![row.clone()];
        let renamed = SessionRow {
            title: Some("renamed".into()),
            ..row.clone()
        };
        assert!(merge_pins(&mut pinned, &[renamed], false).changed);
        assert_eq!(pinned[0].title.as_deref(), Some("renamed"));
        let unpinned = SessionRow {
            family: family(false),
            labels: HashMap::new(),
            ..row
        };
        let merged = merge_pins(&mut pinned, &[unpinned], false);
        assert_eq!(
            merged,
            Merged {
                changed: true,
                left: true
            }
        );
        assert!(pinned.is_empty());
    }

    #[test]
    fn a_replayed_row_passes_over_a_row_read_since_that_is_newer() {
        let mut pages = Pages::first(dated_page(&[owned("s2", 20), owned("s1", 10)], false));
        let older = titled("s2", "older", 15);
        let renamed = SessionRow {
            title: Some("renamed".into()),
            ..owned("s1", 10)
        };
        let merged = pages.merge(&[older, renamed], true, |_| true, |_| true);
        assert!(merged.changed);
        assert_eq!(pages.rows()[0].title.as_deref(), Some("s2"));
        assert_eq!(
            pages.rows()[1].title.as_deref(),
            Some("renamed"),
            "a rename keeps updated_at, and the frame's copy wins"
        );
        let mut pinned = vec![owned("s3", 30)];
        pinned[0]
            .labels
            .insert("omnigent.pinned".into(), "1".into());
        assert!(!merge_pins(&mut pinned, &[titled("s3", "older", 25)], true).changed);
    }

    #[test]
    fn a_folder_keeps_its_own_sessions_and_archived_ones_only_on_archived() {
        let infra = Project {
            id: Some("p1".into()),
            name: "infra".into(),
            ..Project::default()
        };
        let filed = SessionRow {
            project_id: Some("p1".into()),
            ..owned("s1", 5)
        };
        let moved = SessionRow {
            project_id: Some("p2".into()),
            ..filed.clone()
        };
        let archived = SessionRow {
            archived: true,
            ..filed.clone()
        };
        assert!(Display::Mine.keeps_in(&filed, &infra, "alice"));
        assert!(!Display::Mine.keeps_in(&moved, &infra, "alice"));
        assert!(!Display::Mine.keeps_in(&archived, &infra, "alice"));
        assert!(Display::Archived.keeps_in(&archived, &infra, "alice"));
        assert!(Display::Archived.keeps_in(&filed, &infra, "alice"));
        assert!(!Display::Archived.keeps_in(&moved, &infra, "alice"));
    }

    #[test]
    fn a_merge_updates_in_place_drops_what_no_longer_belongs_and_keeps_the_cursor() {
        let mut pages = Pages::first(dated_page(
            &[owned("s3", 30), owned("s2", 20), owned("s1", 10)],
            true,
        ));
        let renamed = titled("s3", "renamed", 30);
        let archived = SessionRow {
            archived: true,
            ..owned("s2", 25)
        };
        let merged = pages.merge(&[renamed, archived], false, |row| !row.archived, |_| false);
        assert_eq!(
            merged,
            Merged {
                changed: true,
                left: true
            }
        );
        assert_eq!(ids(&pages), ["s3", "s1"]);
        assert_eq!(pages.rows()[0].title.as_deref(), Some("renamed"));
        assert_eq!(
            pages.next(),
            Some("s1"),
            "the next page starts where it did"
        );
        assert!(
            !pages
                .merge(&[owned("s9", 1)], false, |_| true, |_| false)
                .changed
        );
    }

    #[test]
    fn a_merge_adds_only_rows_that_sort_within_the_pages_read() {
        let mut pages = Pages::first(dated_page(&[owned("s3", 30), owned("s2", 20)], true));
        assert_eq!(
            pages.merge(&[owned("s9", 40)], false, |_| true, |_| true),
            Merged {
                changed: true,
                left: false
            }
        );
        assert!(
            !pages
                .merge(&[owned("s0", 5)], false, |_| true, |_| true)
                .changed,
            "an older session waits for its own page"
        );
        assert_eq!(ids(&pages), ["s9", "s3", "s2"]);
        pages.push(dated_page(&[owned("s0", 5)], false));
        assert!(
            pages
                .merge(&[owned("s4", 1)], false, |_| true, |_| true)
                .changed
        );
        assert_eq!(
            ids(&pages),
            ["s4", "s9", "s3", "s2", "s0"],
            "every session is read once the server has no more"
        );
        assert!(
            !pages
                .merge(&[owned("s8", 50)], false, |_| true, |_| false)
                .changed
        );
    }

    #[test]
    fn a_page_read_after_a_merge_lists_each_session_once() {
        let mut pages = Pages::first(dated_page(&[owned("s3", 30), owned("s2", 20)], true));
        pages.merge(
            &[
                owned("s1", 40),
                SessionRow {
                    archived: true,
                    ..owned("s3", 35)
                },
            ],
            false,
            |row: &SessionRow| !row.archived,
            |_| true,
        );
        pages.push(dated_page(&[owned("s1", 40), owned("s0", 5)], false));
        assert_eq!(ids(&pages), ["s1", "s2", "s0"]);
    }

    #[test]
    fn a_selection_clears_only_when_its_session_is_archived_or_removed() {
        let live = owned("s1", 5);
        let archived = SessionRow {
            archived: true,
            ..live.clone()
        };
        let other = owned("s2", 5);
        let keeps = |display: Display, frame: UpdateFrame| display.keeps_selected("s1", &frame);
        assert!(!keeps(
            Display::Mine,
            UpdateFrame::Removed(vec!["s1".into()])
        ));
        assert!(!keeps(
            Display::Archived,
            UpdateFrame::Removed(vec!["s1".into()])
        ));
        assert!(!keeps(
            Display::Mine,
            UpdateFrame::Changed(vec![archived.clone()])
        ));
        assert!(!keeps(
            Display::All,
            UpdateFrame::Snapshot(vec![archived.clone()])
        ));
        assert!(keeps(
            Display::Archived,
            UpdateFrame::Changed(vec![archived])
        ));
        assert!(
            keeps(Display::Archived, UpdateFrame::Changed(vec![live.clone()])),
            "taken out of the archive it is only filtered out"
        );
        assert!(keeps(Display::Mine, UpdateFrame::Changed(vec![live])));
        assert!(keeps(
            Display::Mine,
            UpdateFrame::Removed(vec!["s2".into()])
        ));
        assert!(keeps(Display::Mine, UpdateFrame::Snapshot(vec![other])));
        assert!(
            keeps(Display::Mine, UpdateFrame::Snapshot(Vec::new())),
            "a snapshot that leaves it out does not remove it"
        );
        assert!(keeps(Display::Mine, UpdateFrame::Heartbeat));
    }

    #[test]
    fn a_refresh_read_before_an_archive_or_a_delete_does_not_bring_the_session_back() {
        let mut departures = Departures::default();
        let archived = SessionRow {
            archived: true,
            ..owned("s1", 50)
        };
        departures.note(&UpdateFrame::Changed(vec![
            archived.clone(),
            owned("s2", 60),
        ]));
        departures.note(&UpdateFrame::Removed(vec!["s3".into()]));
        assert!(
            !departures.admits(&owned("s1", 40)),
            "read before the archive"
        );
        assert!(
            departures.admits(&owned("s1", 70)),
            "taken out of the archive since"
        );
        assert!(departures.admits(&archived), "Archived still lists it");
        assert!(departures.admits(&owned("s2", 40)));
        assert!(!departures.admits(&owned("s3", 99)));
        assert!(!departures.admits(&SessionRow {
            archived: true,
            ..owned("s3", 99)
        }));
        let page = SessionPage {
            data: vec![owned("s1", 40), archived, owned("s2", 60), owned("s3", 1)],
            last_id: Some("s3".into()),
            has_more: true,
        };
        let page = departures.filter(page, |row| !row.archived);
        assert_eq!(
            page.data
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["s2"]
        );
        assert_eq!(page.last_id.as_deref(), Some("s3"), "the cursor stays");
    }

    fn with_status(status: Option<SessionStatus>) -> SessionRow {
        SessionRow {
            status,
            ..SessionRow::default()
        }
    }

    #[test]
    fn a_row_shows_running_then_failed_then_background_work() {
        assert_eq!(
            row_status(&with_status(Some(SessionStatus::Running))),
            Some(RowStatus::Running)
        );
        assert_eq!(
            row_status(&with_status(Some(SessionStatus::Failed))),
            Some(RowStatus::Failed)
        );
        assert_eq!(row_status(&with_status(Some(SessionStatus::Idle))), None);
        assert_eq!(row_status(&with_status(None)), None);
        let background = SessionRow {
            background_work_running: Some(true),
            ..with_status(Some(SessionStatus::Idle))
        };
        assert_eq!(row_status(&background), Some(RowStatus::Background));
        let failed_with_background = SessionRow {
            background_work_running: Some(true),
            ..with_status(Some(SessionStatus::Failed))
        };
        assert_eq!(row_status(&failed_with_background), Some(RowStatus::Failed));
    }

    #[test]
    fn a_row_waiting_on_the_viewer_needs_a_response_whatever_its_run_status() {
        let prompts = |status, count| SessionRow {
            pending_elicitations_count: Some(count),
            ..with_status(Some(status))
        };
        assert_eq!(
            row_status(&prompts(SessionStatus::Running, 2)),
            Some(RowStatus::NeedsResponse(Waiting::Requests(2)))
        );
        assert_eq!(
            row_status(&prompts(SessionStatus::Idle, 1)),
            Some(RowStatus::NeedsResponse(Waiting::Requests(1)))
        );
        assert_eq!(
            row_status(&prompts(SessionStatus::Running, 0)),
            Some(RowStatus::Running)
        );
        let blocked = |status, reason: &str| SessionRow {
            blocked_on: Some(reason.into()),
            ..with_status(Some(status))
        };
        let terminal = row_status(&blocked(SessionStatus::Running, "terminal prompt"));
        assert_eq!(
            terminal,
            Some(RowStatus::NeedsResponse(Waiting::Terminal(
                "terminal prompt".into()
            )))
        );
        assert!(
            matches!(terminal, Some(RowStatus::NeedsResponse(waiting)) if waiting.is_tentative())
        );
        assert!(!Waiting::Terminal("permission prompt".into()).is_tentative());
        assert_eq!(
            row_status(&blocked(SessionStatus::Idle, "terminal prompt")),
            None
        );
    }

    #[test]
    fn an_unread_unmuted_row_shows_the_dot_only_where_no_status_or_background_work_shows() {
        let idle = with_status(Some(SessionStatus::Idle));
        assert_eq!(row_marker(&idle, false, false), None);
        assert_eq!(row_marker(&idle, true, false), Some(RowMarker::Unread));
        let background = SessionRow {
            background_work_running: Some(true),
            ..idle.clone()
        };
        assert_eq!(
            row_marker(&background, true, false),
            Some(RowMarker::Unread)
        );
        assert_eq!(
            row_marker(&background, false, false),
            Some(RowMarker::Status(RowStatus::Background))
        );
        let failed = with_status(Some(SessionStatus::Failed));
        assert_eq!(
            row_marker(&failed, true, false),
            Some(RowMarker::Status(RowStatus::Failed))
        );
        let running = with_status(Some(SessionStatus::Running));
        assert_eq!(
            row_marker(&running, true, false),
            Some(RowMarker::Status(RowStatus::Running))
        );
        let waiting = SessionRow {
            pending_elicitations_count: Some(1),
            ..idle.clone()
        };
        for (unread, muted) in [(true, false), (false, false), (true, true), (false, true)] {
            assert_eq!(
                row_marker(&waiting, unread, muted),
                Some(RowMarker::Status(RowStatus::NeedsResponse(
                    Waiting::Requests(1)
                ))),
                "unread {unread}, muted {muted}"
            );
        }
    }

    #[test]
    fn a_muted_row_shows_the_bell_only_where_nothing_else_shows() {
        let idle = with_status(Some(SessionStatus::Idle));
        assert_eq!(row_marker(&idle, true, true), Some(RowMarker::Muted));
        assert_eq!(row_marker(&idle, false, true), Some(RowMarker::Muted));
        let background = SessionRow {
            background_work_running: Some(true),
            ..idle
        };
        assert_eq!(
            row_marker(&background, true, true),
            Some(RowMarker::Status(RowStatus::Background))
        );
        assert_eq!(
            row_marker(&with_status(Some(SessionStatus::Running)), false, true),
            Some(RowMarker::Status(RowStatus::Running))
        );
    }
}
