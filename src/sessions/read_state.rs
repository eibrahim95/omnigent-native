//! Which sessions the viewer has seen: a last-seen point per session and
//! the sessions marked unread, kept per server and viewer, and moved only
//! while the open session is in front of the viewer
//! (`useUnseenConversations.ts`).

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::server::wire::{SessionRow, SessionStatus};

/// How many sessions not marked unread keep their last-seen point: the
/// ones seen last (`MAX_BASELINES`, `useUnseenConversations.ts:75-88`).
pub const KEPT_READ_SESSIONS: usize = 1000;

/// The time now in unix seconds, as the server writes `updated_at`.
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// One session's read state as it is stored, and as the server's copy
/// takes it (`PUT /v1/sessions/{id}/read-state`): the last-seen point in
/// unix seconds and whether the viewer marked it unread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadMark {
    pub session: String,
    pub last_seen: i64,
    pub unread: bool,
}

/// What taking in the list rows changed: the baselines of the sessions
/// seen for the first time this run, which stay on this device
/// (`seedReadState` sends nothing), and the open session seen further.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Observed {
    pub seeded: Vec<ReadMark>,
    pub seen: Vec<ReadMark>,
}

/// The open session: the `updated_at` its list row had when last looked
/// at, and whether a marked unread was cleared on coming back to it.
#[derive(Debug)]
struct Visit {
    session: String,
    updated_at: Option<i64>,
    came_back: bool,
}

/// The read state of one server and viewer for this run of the app. Each
/// change returns the [`ReadMark`]s to store.
#[derive(Debug)]
pub struct ReadState {
    last_seen: HashMap<String, i64>,
    unread: HashSet<String>,
    /// The sessions given their first-observation baseline this run.
    seeded: HashSet<String>,
    /// The sessions seeded before the stored state was taken in, and not
    /// changed since: the stored state, once read, seeds them again.
    provisional: HashSet<String>,
    /// Whether the stored state was taken in.
    restored: bool,
    /// Whether a list was observed: nothing is marked seen before.
    observed: bool,
    visit: Option<Visit>,
    window_active: bool,
    shown: bool,
}

impl ReadState {
    /// Read state with nothing known yet, in a window that is `window_active`
    /// or not, with the open session's page shown.
    pub fn new(window_active: bool) -> Self {
        Self {
            last_seen: HashMap::new(),
            unread: HashSet::new(),
            seeded: HashSet::new(),
            provisional: HashSet::new(),
            restored: false,
            observed: false,
            visit: None,
            window_active,
            shown: true,
        }
    }

    /// Forgets the sessions of the server or viewer left, keeping whether
    /// the window is active and the session page shown.
    pub fn reset(&mut self) {
        *self = Self {
            window_active: self.window_active,
            shown: self.shown,
            ..Self::new(false)
        };
    }

    pub fn is_restored(&self) -> bool {
        self.restored
    }

    /// Takes in the stored marks. What this run decided already wins; a
    /// session only seeded before is seeded again at the next observation.
    pub fn restore(&mut self, stored: Vec<ReadMark>) {
        self.restored = true;
        for session in std::mem::take(&mut self.provisional) {
            self.seeded.remove(&session);
            self.last_seen.remove(&session);
            self.unread.remove(&session);
        }
        for mark in stored {
            if self.seeded.contains(&mark.session) || self.last_seen.contains_key(&mark.session) {
                continue;
            }
            if mark.unread {
                self.unread.insert(mark.session.clone());
            }
            self.last_seen.insert(mark.session, mark.last_seen);
        }
    }

    /// Takes the list rows as they are now, at `now`: each session seen for
    /// the first time this run gets its baseline, and the open session is
    /// marked seen through its newest update while it is viewed.
    pub fn observe<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a SessionRow>,
        now: i64,
    ) -> Observed {
        self.observed = true;
        let mut observed = Observed::default();
        let mut open_updated = None;
        for row in rows {
            observed.seeded.extend(self.seed(row));
            if self
                .visit
                .as_ref()
                .is_some_and(|visit| visit.session == row.id)
            {
                open_updated = Some(row.updated_at);
            }
        }
        if let (Some(updated_at), Some(visit)) = (open_updated, self.visit.as_mut())
            && visit.updated_at != Some(updated_at)
        {
            visit.updated_at = Some(updated_at);
            if self.viewing() {
                observed.seen.extend(self.mark_open_seen(now));
            }
        }
        observed
    }

    /// Opens `session`, or none, at `now`, leaving the one open before.
    pub fn open(&mut self, session: Option<&str>, now: i64) -> Vec<ReadMark> {
        if self.visit.as_ref().map(|visit| visit.session.as_str()) == session {
            return Vec::new();
        }
        let mut marks = Vec::new();
        if self.viewing() {
            marks.extend(self.mark_open_seen(now));
        }
        self.visit = session.map(|session| Visit {
            session: session.to_owned(),
            updated_at: None,
            came_back: false,
        });
        if self.viewing() {
            marks.extend(self.come_back(now));
        }
        marks
    }

    /// Whether the window has focus, from `now`.
    pub fn set_window_active(&mut self, active: bool, now: i64) -> Vec<ReadMark> {
        if self.window_active == active {
            return Vec::new();
        }
        self.window_active = active;
        if self.viewing() {
            self.come_back(now)
        } else {
            Vec::new()
        }
    }

    /// Whether the open session's page is shown, from `now`. Hiding it in
    /// a focused window leaves it seen through now.
    pub fn set_shown(&mut self, shown: bool, now: i64) -> Vec<ReadMark> {
        if self.shown == shown {
            return Vec::new();
        }
        let was_viewing = self.viewing();
        self.shown = shown;
        if was_viewing {
            self.mark_open_seen(now).into_iter().collect()
        } else if self.viewing() {
            self.come_back(now)
        } else {
            Vec::new()
        }
    }

    /// Marks `session`, last updated at `updated_at`, unread
    /// (`markConversationUnread`, `useUnseenConversations.ts:315-321`): its
    /// last-seen point goes to just before that update. On the open session
    /// it holds through updates and focus until the viewer comes back to it.
    pub fn mark_unread(&mut self, session: &str, updated_at: i64) -> ReadMark {
        self.provisional.remove(session);
        self.unread.insert(session.to_owned());
        self.last_seen
            .insert(session.to_owned(), updated_at.saturating_sub(1));
        if let Some(visit) = self.visit.as_mut().filter(|visit| visit.session == session) {
            visit.came_back = true;
        }
        self.mark_of(session)
    }

    /// Marks `session`, last updated at `updated_at`, read at `now`
    /// (`markConversationRead`, `:332-342`): the mark goes and it is seen
    /// through the later of now and that update, never back. `None` when
    /// that changes nothing.
    pub fn mark_read(&mut self, session: &str, updated_at: i64, now: i64) -> Option<ReadMark> {
        self.provisional.remove(session);
        let stored = self.last_seen.get(session).copied();
        let seen = stored.map_or(now.max(updated_at), |stored| {
            stored.max(now.max(updated_at))
        });
        let cleared = self.unread.remove(session);
        if !cleared && stored == Some(seen) {
            return None;
        }
        self.last_seen.insert(session.to_owned(), seen);
        Some(self.mark_of(session))
    }

    /// Whether `row` is unread: marked unread, or finished with an update
    /// newer than the viewer last saw. A running session, or one in a
    /// status this app does not know, is not unread by its updates.
    pub fn is_unread(&self, row: &SessionRow) -> bool {
        let finished = matches!(
            row.status,
            Some(SessionStatus::Idle | SessionStatus::Waiting | SessionStatus::Failed)
        );
        self.is_marked_unread(&row.id)
            || finished
                && self
                    .last_seen
                    .get(&row.id)
                    .is_some_and(|seen| row.updated_at > *seen)
    }

    /// Whether the viewer marked `session` unread.
    pub fn is_marked_unread(&self, session: &str) -> bool {
        self.unread.contains(session)
    }

    /// The point, in unix seconds, through which the viewer saw `session`.
    pub fn last_seen(&self, session: &str) -> Option<i64> {
        self.last_seen.get(session).copied()
    }

    fn viewing(&self) -> bool {
        self.window_active && self.shown
    }

    /// Whether the open session is in front of the viewer: the window is
    /// focused and shows its page.
    pub fn is_viewing(&self) -> bool {
        self.viewing() && self.visit.is_some()
    }

    /// The first-observation baseline (`seedReadState`,
    /// `useUnseenConversations.ts:150-179`): the later of the stored and the
    /// server's last-seen, else the row's `updated_at`, so a session first
    /// seen now is not unread for existing. The server's unread flag counts
    /// only for a session with nothing stored: it never undoes a decision
    /// made here.
    fn seed(&mut self, row: &SessionRow) -> Option<ReadMark> {
        if !self.seeded.insert(row.id.clone()) {
            return None;
        }
        if !self.restored {
            self.provisional.insert(row.id.clone());
        }
        let stored = self.last_seen.get(&row.id).copied();
        let baseline = match (stored, row.viewer_last_seen) {
            (Some(stored), Some(server)) => stored.max(server),
            (Some(stored), None) => stored,
            (None, Some(server)) => server,
            (None, None) => row.updated_at,
        };
        let flagged = stored.is_none() && row.viewer_unread && self.unread.insert(row.id.clone());
        if stored == Some(baseline) && !flagged {
            return None;
        }
        self.last_seen.insert(row.id.clone(), baseline);
        Some(self.mark_of(&row.id))
    }

    /// Coming back to the open session in front of the viewer: a marked
    /// unread clears once per visit, then the session is seen.
    fn come_back(&mut self, now: i64) -> Vec<ReadMark> {
        let mut marks = Vec::new();
        let Some(visit) = self.visit.as_mut() else {
            return marks;
        };
        if !std::mem::replace(&mut visit.came_back, true) {
            let session = visit.session.clone();
            if self.last_seen.contains_key(&session) && self.unread.remove(&session) {
                self.provisional.remove(&session);
                marks.push(self.mark_of(&session));
            }
        }
        marks.extend(self.mark_open_seen(now));
        marks
    }

    /// Marks the open session seen through `now` or its newest update,
    /// whichever is later (`useMarkConversationSeen`, `:444-488`).
    fn mark_open_seen(&mut self, now: i64) -> Option<ReadMark> {
        let visit = self.visit.as_ref()?;
        let at = now.max(visit.updated_at?);
        let session = visit.session.clone();
        self.mark_seen(&session, at)
    }

    /// Moves `session`'s last-seen point to `at` (`markConversationSeen`,
    /// `:245-262`): never before a list was observed, never back, and never
    /// while the viewer has it marked unread.
    fn mark_seen(&mut self, session: &str, at: i64) -> Option<ReadMark> {
        if !self.observed
            || self.unread.contains(session)
            || self.last_seen.get(session).is_some_and(|seen| *seen >= at)
        {
            return None;
        }
        self.provisional.remove(session);
        self.last_seen.insert(session.to_owned(), at);
        Some(self.mark_of(session))
    }

    fn mark_of(&self, session: &str) -> ReadMark {
        ReadMark {
            session: session.to_owned(),
            last_seen: self.last_seen.get(session).copied().unwrap_or_default(),
            unread: self.unread.contains(session),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Observed, ReadMark, ReadState};
    use crate::server::wire::{SessionRow, SessionStatus};

    fn row(id: &str, status: Option<SessionStatus>, updated_at: i64) -> SessionRow {
        SessionRow {
            id: id.into(),
            status,
            updated_at,
            ..SessionRow::default()
        }
    }

    fn idle(id: &str, updated_at: i64) -> SessionRow {
        row(id, Some(SessionStatus::Idle), updated_at)
    }

    fn mark(session: &str, last_seen: i64, unread: bool) -> ReadMark {
        ReadMark {
            session: session.into(),
            last_seen,
            unread,
        }
    }

    #[test]
    fn nothing_is_marked_seen_before_a_list_is_observed() {
        let mut state = ReadState::new(true);
        state.restore(vec![mark("a", 10, false)]);
        assert!(state.open(Some("a"), 50).is_empty());
        assert_eq!(state.last_seen("a"), Some(10));

        assert_eq!(
            state.observe([&idle("a", 20)], 50).seen,
            [mark("a", 50, false)]
        );
    }

    #[test]
    fn the_baseline_is_the_later_of_the_stored_and_the_servers_last_seen() {
        let mut state = ReadState::new(false);
        state.restore(vec![mark("a", 30, false), mark("b", 30, false)]);
        let mut a = idle("a", 40);
        a.viewer_last_seen = Some(20);
        let mut b = idle("b", 40);
        b.viewer_last_seen = Some(35);
        let mut c = idle("c", 40);
        c.viewer_last_seen = Some(25);
        let marks = state.observe([&a, &b, &c, &idle("d", 40)], 100).seeded;
        assert_eq!(
            marks,
            [
                mark("b", 35, false),
                mark("c", 25, false),
                mark("d", 40, false)
            ]
        );
        assert!(state.is_unread(&a) && state.is_unread(&b) && state.is_unread(&c));
        assert!(!state.is_unread(&idle("d", 40)));
    }

    #[test]
    fn a_session_is_seeded_once_per_run() {
        let mut state = ReadState::new(false);
        state.observe([&idle("a", 10)], 100);
        assert_eq!(state.observe([&idle("a", 20)], 100), Observed::default());
        assert!(state.is_unread(&idle("a", 20)));
    }

    #[test]
    fn the_servers_unread_flag_counts_only_for_a_session_with_nothing_stored() {
        let mut state = ReadState::new(false);
        state.restore(vec![mark("a", 10, false)]);
        let mut a = idle("a", 10);
        a.viewer_unread = true;
        let mut b = idle("b", 10);
        b.viewer_unread = true;
        assert_eq!(state.observe([&a, &b], 100).seeded, [mark("b", 10, true)]);
        assert!(!state.is_unread(&a));
        assert!(state.is_unread(&b));
    }

    #[test]
    fn only_a_finished_session_is_unread_by_a_newer_update() {
        let mut state = ReadState::new(false);
        state.restore(vec![mark("a", 10, false)]);
        state.observe([&idle("a", 10)], 100);
        assert!(state.is_unread(&row("a", Some(SessionStatus::Failed), 11)));
        assert!(state.is_unread(&row("a", Some(SessionStatus::Waiting), 11)));
        assert!(!state.is_unread(&row("a", Some(SessionStatus::Running), 11)));
        assert!(!state.is_unread(&row("a", Some(SessionStatus::Unknown), 11)));
        assert!(!state.is_unread(&row("a", None, 11)));
        assert!(!state.is_unread(&idle("a", 10)));
        assert!(!state.is_unread(&idle("unknown", 11)));
    }

    #[test]
    fn a_session_marked_unread_is_unread_whatever_its_status_and_is_not_marked_seen() {
        let mut state = ReadState::new(false);
        state.restore(vec![mark("a", 10, true)]);
        state.observe([&idle("a", 10)], 100);
        assert!(state.is_unread(&row("a", Some(SessionStatus::Running), 5)));
        state.set_shown(false, 100);
        state.open(Some("a"), 100);
        assert!(state.set_window_active(true, 100).is_empty());
        assert_eq!(state.last_seen("a"), Some(10));
    }

    #[test]
    fn last_seen_never_moves_back() {
        let mut state = ReadState::new(true);
        state.observe([&idle("a", 10)], 100);
        assert_eq!(state.open(Some("a"), 100), []);
        assert_eq!(
            state.observe([&idle("a", 10)], 100).seen,
            [mark("a", 100, false)]
        );
        assert_eq!(state.observe([&idle("a", 11)], 90).seen, []);
        assert!(state.open(None, 50).is_empty());
        assert_eq!(state.last_seen("a"), Some(100));
    }

    #[test]
    fn a_marked_unread_clears_once_per_visit_in_front_of_the_viewer() {
        let mut state = ReadState::new(false);
        state.restore(vec![mark("a", 10, true)]);
        state.observe([&idle("a", 10)], 100);
        state.open(Some("a"), 100);
        state.observe([&idle("a", 10)], 100);
        assert!(state.is_marked_unread("a"));
        assert_eq!(
            state.set_window_active(true, 100),
            [mark("a", 10, false), mark("a", 100, false)]
        );
        assert!(!state.is_marked_unread("a"));
    }

    #[test]
    fn marking_unread_sets_the_flag_and_last_seen_just_before_the_newest_update() {
        let mut state = ReadState::new(false);
        state.restore(vec![mark("a", 500, false)]);
        state.observe([&idle("a", 100)], 600);
        assert_eq!(state.mark_unread("a", 100), mark("a", 99, true));
        assert!(state.is_unread(&idle("a", 100)));
        assert!(state.is_unread(&row("a", Some(SessionStatus::Running), 100)));
    }

    #[test]
    fn the_open_session_marked_unread_stays_unread_through_activity_and_refocus() {
        let mut state = ReadState::new(true);
        state.observe([&idle("a", 100)], 200);
        state.open(Some("a"), 200);
        state.mark_unread("a", 100);
        assert!(state.observe([&idle("a", 300)], 400).seen.is_empty());
        assert!(state.set_window_active(false, 410).is_empty());
        assert!(state.set_window_active(true, 420).is_empty());
        assert!(state.set_shown(false, 430).is_empty());
        assert!(state.set_shown(true, 440).is_empty());
        assert!(state.is_marked_unread("a"));

        assert!(state.open(None, 450).is_empty());
        assert!(state.is_marked_unread("a"));
        assert_eq!(state.open(Some("a"), 460), [mark("a", 99, false)]);
        assert_eq!(
            state.observe([&idle("a", 300)], 470).seen,
            [mark("a", 470, false)]
        );
    }

    #[test]
    fn marking_read_clears_the_flag_and_sees_the_session_through_now_or_its_newest_update() {
        let mut state = ReadState::new(false);
        state.observe([&idle("a", 100), &idle("b", 100)], 100);
        state.mark_unread("a", 100);
        assert_eq!(state.mark_read("a", 100, 150), Some(mark("a", 150, false)));
        assert!(!state.is_unread(&idle("a", 100)));
        assert_eq!(state.mark_read("b", 300, 150), Some(mark("b", 300, false)));
        assert_eq!(state.mark_read("b", 300, 150), None);
        assert_eq!(state.mark_read("b", 200, 250), None);
        assert_eq!(state.last_seen("b"), Some(300));
    }

    #[test]
    fn hiding_the_open_session_in_a_focused_window_sees_it_through_now() {
        let mut state = ReadState::new(true);
        state.observe([&idle("a", 10)], 20);
        state.open(Some("a"), 20);
        state.observe([&idle("a", 10)], 20);
        assert_eq!(state.set_shown(false, 30), [mark("a", 30, false)]);
        assert!(state.set_window_active(false, 40).is_empty());
        assert!(state.set_window_active(true, 50).is_empty());
        assert_eq!(state.set_shown(true, 60), [mark("a", 60, false)]);
    }
}
