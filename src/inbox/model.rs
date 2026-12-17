//! What the Inbox lists and counts, from the session rows the list holds,
//! the viewer's read and mute state, and the requests the sessions wait on
//! (`lib/inbox.ts`, `pages/InboxPage.tsx` at v0.24.0).

use std::collections::{HashMap, HashSet};

use jiff::{Timestamp, ZonedDateTime};
use serde_json::Value;

use crate::server::elicitation::ElicitationRequest;
use crate::server::wire::{SessionRow, SessionStatus};
use crate::sessions::model;

/// How far back the newest session items are read for an unread
/// session's latest output (`PREVIEW_SCAN_ITEMS`, `InboxPage.tsx:217`).
pub const PREVIEW_SCAN_ITEMS: usize = 12;

/// The longest latest-output preview, in characters, with its ellipsis
/// (`PREVIEW_MAX_CHARS`, `InboxPage.tsx:225`).
pub const PREVIEW_MAX_CHARS: usize = 280;

/// The most non-empty lines a preview keeps (`previewText`,
/// `lib/lastAssistantText.ts:122-140`).
const PREVIEW_MAX_LINES: usize = 3;

/// Within this many seconds an entry is "Just now" (`JUST_NOW_MS`,
/// `lib/inbox.ts:171`).
const JUST_NOW: i64 = 5 * 60;

/// One session the list holds, as the Inbox weighs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub row: SessionRow,
    /// Whether the session reads as unread where the list shows it.
    pub unread: bool,
    /// Whether the session is muted, on its own or with its project.
    pub muted: bool,
    /// Whether the session is open in front of the viewer, in a focused
    /// window.
    pub viewed: bool,
}

impl Candidate {
    fn pending(&self) -> u32 {
        if self.row.archived {
            0
        } else {
            self.row.pending_elicitations_count.unwrap_or(0)
        }
    }

    /// Whether the session counts at all: neither muted nor in front of
    /// the viewer.
    fn counts(&self) -> bool {
        !self.muted && !self.viewed
    }

    /// Whether the session lists as unread: unread, neither muted nor
    /// archived, and waiting on no request, which lists in its place
    /// (`unreadSessionItems`, `lib/inbox.ts:79-96`).
    fn lists_unread(&self) -> bool {
        self.unread
            && !self.muted
            && !self.row.archived
            && self.row.pending_elicitations_count.unwrap_or(0) == 0
    }
}

/// The sessions the app's icon badge counts: each one, once, that waits
/// on a request or reads as unread, unless it is archived, muted, or in
/// front of the viewer (`computeUnreadBadgeIds`,
/// `lib/idleTransitions.ts:111-127`).
pub fn badge_sessions(candidates: &[Candidate]) -> Vec<String> {
    candidates
        .iter()
        .filter(|candidate| {
            candidate.counts()
                && !candidate.row.archived
                && (candidate.pending() > 0 || candidate.unread)
        })
        .map(|candidate| candidate.row.id.clone())
        .collect()
}

/// The sessions among `candidates` that wait on requests, whose requests
/// the Inbox reads: each with the `updated_at` and count its row has, which
/// say when to read them again.
pub fn waiting(candidates: &[Candidate]) -> Vec<(String, i64, u32)> {
    candidates
        .iter()
        .filter(|candidate| candidate.pending() > 0)
        .map(|candidate| {
            (
                candidate.row.id.clone(),
                candidate.row.updated_at,
                candidate.pending(),
            )
        })
        .collect()
}

/// The sessions among `candidates` that list as unread, whose latest
/// output the Inbox reads, each with its row's `updated_at`.
pub fn unread(candidates: &[Candidate]) -> Vec<(String, i64)> {
    candidates
        .iter()
        .filter(|candidate| candidate.lists_unread())
        .map(|candidate| (candidate.row.id.clone(), candidate.row.updated_at))
        .collect()
}

/// What needs the viewer: each pending request once, counted from the
/// rows' `pending_elicitations_count` (`sumPendingApprovals`,
/// `lib/inbox.ts:159-166`), and each unread session once. A muted session,
/// or the one in front of the viewer, counts nothing
/// (`computeUnreadBadgeIds`, `lib/idleTransitions.ts:118-133`). The sidebar
/// and the Inbox header both show it, whatever the tab.
pub fn attention(candidates: &[Candidate]) -> usize {
    counted_requests(candidates) as usize + counted_unread(candidates)
}

/// The requests [`attention`] counts.
pub fn counted_requests(candidates: &[Candidate]) -> u32 {
    candidates
        .iter()
        .filter(|candidate| candidate.counts())
        .map(Candidate::pending)
        .sum()
}

/// The unread sessions [`attention`] counts.
pub fn counted_unread(candidates: &[Candidate]) -> usize {
    candidates
        .iter()
        .filter(|candidate| candidate.counts() && candidate.lists_unread())
        .count()
}

/// What an entry is, by its tile and label (`InboxPage.tsx:873-947`,
/// `lib/inbox.ts:95`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A request to approve or reject.
    Approval,
    /// A question prompt.
    Question,
    /// An unread session whose last turn ended.
    Done,
    /// An unread session that failed.
    Error,
}

impl Kind {
    pub fn awaits_response(self) -> bool {
        matches!(self, Kind::Approval | Kind::Question)
    }
}

/// One Inbox entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub session: String,
    /// The request a request entry opens at.
    pub request: Option<String>,
    pub kind: Kind,
    /// The session's name, `None` for the untitled label.
    pub title: Option<String>,
    /// The request's message, or the session's latest output; empty while
    /// not known.
    pub preview: String,
    /// Unix seconds, the session row's `updated_at`.
    pub at: i64,
    /// Whether it shows the unread dot: unread entries do, requests never.
    pub unread: bool,
}

impl Entry {
    /// The id the entry's row is found by.
    pub fn key(&self) -> String {
        match &self.request {
            Some(request) => format!("{}:{request}", self.session),
            None => self.session.clone(),
        }
    }
}

/// The entries for `candidates`: each pending request `requests` holds for
/// a session still waiting on one, once by its id with the newest row
/// winning (`collectApprovalItems`, `lib/inbox.ts:47-65`), and each unread
/// session waiting on none, with its latest output from `previews`. Newest
/// first; equal times keep the list's order.
pub fn entries(
    candidates: &[Candidate],
    requests: &HashMap<String, Vec<ElicitationRequest>>,
    previews: &HashMap<String, String>,
) -> Vec<Entry> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut list: Vec<Entry> = Vec::new();
    for candidate in candidates {
        let row = &candidate.row;
        if candidate.pending() > 0 {
            for request in requests.get(&row.id).into_iter().flatten() {
                let entry = Entry {
                    session: row.id.clone(),
                    request: Some(request.id.clone()),
                    kind: if request.questions.is_some() {
                        Kind::Question
                    } else {
                        Kind::Approval
                    },
                    title: model::palette_title(row),
                    preview: request.message.clone(),
                    at: row.updated_at,
                    unread: false,
                };
                match seen.get(&request.id) {
                    Some(&at) if list[at].at >= entry.at => {}
                    Some(&at) => list[at] = entry,
                    None => {
                        seen.insert(request.id.clone(), list.len());
                        list.push(entry);
                    }
                }
            }
        } else if candidate.lists_unread() {
            list.push(Entry {
                session: row.id.clone(),
                request: None,
                kind: if row.status == Some(SessionStatus::Failed) {
                    Kind::Error
                } else {
                    Kind::Done
                },
                title: model::palette_title(row),
                preview: previews.get(&row.id).cloned().unwrap_or_default(),
                at: row.updated_at,
                unread: true,
            });
        }
    }
    let mut deduped = HashSet::new();
    list.retain(|entry| deduped.insert(entry.key()));
    list.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    list
}

/// The Inbox's tabs, in order (`InboxPage.tsx:190-195`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Unread,
    Awaiting,
}

impl Filter {
    pub const ALL: [Filter; 3] = [Filter::All, Filter::Unread, Filter::Awaiting];

    /// The stored name, as the official preference stores it
    /// (`lib/inboxFilterPreferences.ts:5-41`).
    pub fn code(self) -> &'static str {
        match self {
            Filter::All => "all",
            Filter::Unread => "unread",
            Filter::Awaiting => "awaiting",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|filter| filter.code() == code)
    }

    /// Whether the tab lists `entry`: requests under All and Awaiting
    /// response, unread sessions under All and Unread (`InboxPage.tsx:358-361`).
    pub fn keeps(self, entry: &Entry) -> bool {
        match self {
            Filter::All => true,
            Filter::Unread => !entry.kind.awaits_response(),
            Filter::Awaiting => entry.kind.awaits_response(),
        }
    }
}

/// The recency group an entry lists under (`inboxTimeGroup`,
/// `lib/inbox.ts:168-190`); days are the viewer's calendar days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    JustNow,
    EarlierToday,
    Yesterday,
    ThisWeek,
    Older,
}

impl Group {
    pub fn code(self) -> &'static str {
        match self {
            Group::JustNow => "just_now",
            Group::EarlierToday => "earlier_today",
            Group::Yesterday => "yesterday",
            Group::ThisWeek => "this_week",
            Group::Older => "older",
        }
    }

    pub fn of(at: i64, now: &ZonedDateTime) -> Self {
        if now.timestamp().as_second() - at < JUST_NOW {
            return Group::JustNow;
        }
        let Ok(stamp) = Timestamp::from_second(at) else {
            return Group::Older;
        };
        let day = stamp.to_zoned_datetime(now.time_zone().clone()).date();
        let today = now.date();
        let back = |days: i64| {
            today
                .checked_sub(jiff::Span::new().days(days))
                .unwrap_or(today)
        };
        if day >= today {
            Group::EarlierToday
        } else if day >= back(1) {
            Group::Yesterday
        } else if day >= back(6) {
            Group::ThisWeek
        } else {
            Group::Older
        }
    }
}

/// `entries`, newest first, split into their recency groups in order
/// (`groupInboxEntries`, `lib/inbox.ts:192-208`).
pub fn grouped<'a>(entries: &[&'a Entry], now: &ZonedDateTime) -> Vec<(Group, Vec<&'a Entry>)> {
    let mut groups: Vec<(Group, Vec<&Entry>)> = Vec::new();
    for entry in entries {
        let group = Group::of(entry.at, now);
        match groups.last_mut() {
            Some((last, list)) if *last == group => list.push(entry),
            _ => groups.push((group, vec![entry])),
        }
    }
    groups
}

/// A session's latest output from its newest `items` (newest first, as the
/// items page reads them): the newest assistant text or error headline,
/// condensed (`latestOutput`, `lib/lastAssistantText.ts:90-120`).
pub fn latest_output(items: &[Value]) -> Option<String> {
    items
        .iter()
        .find_map(|item| assistant_text(item).or_else(|| error_text(item)))
        .map(|text| preview_text(&text, PREVIEW_MAX_CHARS))
}

/// The newest assistant text among a session's newest `items` (newest
/// first), cut to `max_chars` (`fetchLastAssistantText`,
/// `lib/lastAssistantText.ts:180-215`). An error item is not a reply.
pub fn last_reply(items: &[Value], max_chars: usize) -> Option<String> {
    items
        .iter()
        .find_map(assistant_text)
        .map(|text| preview_text(&text, max_chars))
}

fn assistant_text(item: &Value) -> Option<String> {
    if item["type"] != "message" || item["role"] != "assistant" {
        return None;
    }
    let text: String = item["content"]
        .as_array()?
        .iter()
        .filter(|block| block["type"] == "output_text")
        .filter_map(|block| block["text"].as_str())
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn error_text(item: &Value) -> Option<String> {
    if item["type"] != "error" || item["level"] == "info" {
        return None;
    }
    [&item["title"], &item["message"]]
        .into_iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|text| !text.is_empty())
        .map(str::to_owned)
}

/// The first few non-empty lines of `text`, cut with an ellipsis past the
/// budget of `max_chars` (`previewText`, `lib/lastAssistantText.ts:122-140`).
fn preview_text(text: &str, max_chars: usize) -> String {
    let preview = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(PREVIEW_MAX_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if preview.chars().count() > max_chars {
        let kept: String = preview.chars().take(max_chars - 1).collect();
        format!("{}…", kept.trim_end())
    } else {
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;
    use serde_json::json;

    /// 2026-12-15 12:00:00 UTC.
    const NOON: i64 = 1_797_336_000;

    fn row(id: &str, updated_at: i64, pending: u32) -> SessionRow {
        serde_json::from_value(json!({
            "id": id,
            "title": format!("Session {id}"),
            "created_at": 1,
            "updated_at": updated_at,
            "pending_elicitations_count": pending,
            "status": "idle",
        }))
        .expect("a row")
    }

    fn candidate(row: SessionRow, unread: bool, muted: bool) -> Candidate {
        Candidate {
            row,
            unread,
            muted,
            viewed: false,
        }
    }

    fn request(id: &str, message: &str) -> ElicitationRequest {
        ElicitationRequest::from_event(&json!({
            "elicitation_id": id,
            "params": {"message": message, "phase": "tool_call"},
        }))
        .expect("a request")
    }

    fn at(second: i64) -> ZonedDateTime {
        Timestamp::from_second(second)
            .expect("a time")
            .to_zoned_datetime(TimeZone::UTC)
    }

    #[test]
    fn each_request_and_each_unread_session_counts_once() {
        let candidates = vec![
            candidate(row("a", 10, 2), true, false),
            candidate(row("b", 9, 0), true, false),
            candidate(row("c", 8, 0), false, false),
        ];
        assert_eq!(attention(&candidates), 3, "two requests and one unread");
    }

    #[test]
    fn mute_hides_unread_and_uncounts_requests_and_archive_hides_both() {
        let mut archived = row("d", 7, 1);
        archived.archived = true;
        let candidates = vec![
            candidate(row("a", 10, 1), true, true),
            candidate(row("b", 9, 0), true, true),
            candidate(archived, true, false),
        ];
        assert_eq!(attention(&candidates), 0);
        let requests = HashMap::from([
            ("a".to_owned(), vec![request("e1", "Approve?")]),
            ("d".to_owned(), vec![request("e2", "Archived?")]),
        ]);
        let listed = entries(&candidates, &requests, &HashMap::new());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].request.as_deref(), Some("e1"));
    }

    #[test]
    fn a_request_stands_in_for_its_sessions_unread_row() {
        let candidates = vec![candidate(row("a", 10, 1), true, false)];
        let requests = HashMap::from([("a".to_owned(), vec![request("e1", "Approve?")])]);
        let listed = entries(&candidates, &requests, &HashMap::new());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].kind, Kind::Approval);
        assert!(!listed[0].unread);
        assert_eq!(attention(&candidates), 1);
    }

    #[test]
    fn a_request_seen_on_two_sessions_lists_once_with_the_newer() {
        let candidates = vec![
            candidate(row("parent", 5, 1), false, false),
            candidate(row("child", 9, 1), false, false),
        ];
        let requests = HashMap::from([
            ("parent".to_owned(), vec![request("e1", "Approve?")]),
            ("child".to_owned(), vec![request("e1", "Approve?")]),
        ]);
        let listed = entries(&candidates, &requests, &HashMap::new());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].session, "child");
    }

    #[test]
    fn entries_list_newest_first_and_tabs_split_them() {
        let candidates = vec![
            candidate(row("old", 5, 0), true, false),
            candidate(row("new", 9, 1), false, false),
        ];
        let requests = HashMap::from([("new".to_owned(), vec![request("e1", "Approve?")])]);
        let previews = HashMap::from([("old".to_owned(), "Done it.".to_owned())]);
        let listed = entries(&candidates, &requests, &previews);
        assert_eq!(
            listed
                .iter()
                .map(|e| e.session.as_str())
                .collect::<Vec<_>>(),
            ["new", "old"]
        );
        assert_eq!(listed[1].preview, "Done it.");
        assert!(Filter::Awaiting.keeps(&listed[0]) && !Filter::Awaiting.keeps(&listed[1]));
        assert!(Filter::Unread.keeps(&listed[1]) && !Filter::Unread.keeps(&listed[0]));
        assert_eq!(Filter::from_code("awaiting"), Some(Filter::Awaiting));
    }

    #[test]
    fn groups_follow_the_calendar_day() {
        let now = at(NOON);
        assert_eq!(Group::of(NOON - 60, &now), Group::JustNow);
        assert_eq!(Group::of(NOON - 3600, &now), Group::EarlierToday);
        assert_eq!(Group::of(NOON - 13 * 3600, &now), Group::Yesterday);
        assert_eq!(Group::of(NOON - 3 * 86_400, &now), Group::ThisWeek);
        assert_eq!(Group::of(NOON - 7 * 86_400, &now), Group::Older);
    }

    #[test]
    fn latest_output_reads_the_newest_text_or_error() {
        let items = vec![
            json!({"type": "function_call"}),
            json!({"type": "message", "role": "assistant", "content": [
                {"type": "output_text", "text": "\n First line\n\nSecond\nThird\nFourth"}
            ]}),
        ];
        assert_eq!(
            latest_output(&items).as_deref(),
            Some("First line\nSecond\nThird")
        );
        let failed = vec![json!({"type": "error", "level": "error", "title": "Out of credits"})];
        assert_eq!(latest_output(&failed).as_deref(), Some("Out of credits"));
        assert_eq!(
            latest_output(&[json!({"type": "error", "level": "info", "message": "x"})]),
            None
        );
        let long = "x".repeat(400);
        let cut = preview_text(&long, PREVIEW_MAX_CHARS);
        assert_eq!(cut.chars().count(), PREVIEW_MAX_CHARS);
        assert!(cut.ends_with('…'));
    }
}
