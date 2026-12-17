//! When a session's live change is worth a notice, and how the notice
//! reads (`useIdleNotifications.ts`, `lib/idleTransitions.ts`,
//! `lib/lastAssistantText.ts` at v0.24.0).

use std::collections::HashMap;
use std::time::Duration;

use crate::server::wire::{SessionRow, SessionStatus};

/// How long a session must stay idle after a turn ends before the end is
/// told (`IDLE_SETTLE_MS`, `useIdleNotifications.ts:73`).
pub const SETTLE: Duration = Duration::from_secs(10);

/// The longest completion body, in characters, with its ellipsis
/// (`DEFAULT_MAX_CHARS`, `lib/lastAssistantText.ts:26`).
pub const REPLY_MAX_CHARS: usize = 160;

/// A session's last observed status and count of pending requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    status: Option<SessionStatus>,
    pending: u32,
}

impl Seen {
    fn of(row: &SessionRow) -> Self {
        Self {
            status: row.status,
            pending: row.pending_elicitations_count.unwrap_or(0),
        }
    }
}

/// What one live change of a session means for its notices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    /// More requests wait on the viewer than before
    /// (`detectNewElicitations`, `lib/idleTransitions.ts:68-80`).
    AsksForInput,
    /// A running session went idle or failed
    /// (`detectIdleTransitions`, `:38-48`).
    TurnEnded,
    /// The session runs again, which ends any settle under way.
    Resumed,
}

/// The rows last observed on one session-updates socket. A snapshot only
/// records them; a live change against a recorded row is a transition. A
/// reconnect forgets them all, so nothing is told across it.
#[derive(Debug, Default)]
pub struct Baselines {
    seen: HashMap<String, Seen>,
}

impl Baselines {
    /// Records `row` as it is, telling nothing: a snapshot, a replay, or the
    /// first sight of a session.
    pub fn seed(&mut self, row: &SessionRow) {
        self.seen.insert(row.id.clone(), Seen::of(row));
    }

    /// Forgets every row, at a reconnect or a change of server.
    pub fn clear(&mut self) {
        self.seen.clear();
    }

    /// Takes `row` from a live change: what changed since it was last
    /// recorded, if anything worth a notice. An archived session, or one
    /// first seen now, tells nothing.
    pub fn live(&mut self, row: &SessionRow) -> Option<Transition> {
        let now = Seen::of(row);
        let before = self.seen.insert(row.id.clone(), now)?;
        if row.archived {
            return None;
        }
        if now.pending > before.pending {
            Some(Transition::AsksForInput)
        } else if before.status == Some(SessionStatus::Running) && finished(now.status) {
            Some(Transition::TurnEnded)
        } else if now.status == Some(SessionStatus::Running) {
            Some(Transition::Resumed)
        } else {
            None
        }
    }
}

/// Whether `status` ends a turn (`TERMINAL_STATUSES`,
/// `lib/idleTransitions.ts:19`).
pub fn finished(status: Option<SessionStatus>) -> bool {
    matches!(status, Some(SessionStatus::Idle | SessionStatus::Failed))
}

/// The notice's title: the session's name, after the server's in brackets
/// when windows show more than one server (`omnigent:notify`,
/// `electron/src/main.js:5818-5823`).
pub fn title(session: &str, server: Option<&str>) -> String {
    match server {
        Some(server) => format!("[{server}] {session}"),
        None => session.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(status: &str, pending: u32, archived: bool) -> SessionRow {
        serde_json::from_value(json!({
            "id": "s",
            "status": status,
            "pending_elicitations_count": pending,
            "archived": archived,
            "created_at": 1,
            "updated_at": 2,
        }))
        .expect("row")
    }

    #[test]
    fn only_a_live_change_against_a_recorded_row_tells_anything() {
        let mut seen = Baselines::default();
        assert_eq!(seen.live(&row("running", 0, false)), None);
        assert_eq!(
            seen.live(&row("idle", 0, false)),
            Some(Transition::TurnEnded)
        );
        seen.clear();
        assert_eq!(seen.live(&row("running", 1, false)), None);
        seen.seed(&row("idle", 0, false));
        assert_eq!(seen.live(&row("idle", 0, false)), None);
    }

    #[test]
    fn more_requests_ask_for_input_before_anything_else() {
        let mut seen = Baselines::default();
        seen.seed(&row("running", 0, false));
        assert_eq!(
            seen.live(&row("idle", 1, false)),
            Some(Transition::AsksForInput)
        );
        assert_eq!(seen.live(&row("idle", 0, false)), None);
        assert_eq!(
            seen.live(&row("running", 0, false)),
            Some(Transition::Resumed)
        );
        assert_eq!(
            seen.live(&row("failed", 0, false)),
            Some(Transition::TurnEnded)
        );
    }

    #[test]
    fn an_archived_session_tells_nothing() {
        let mut seen = Baselines::default();
        seen.seed(&row("running", 0, true));
        assert_eq!(seen.live(&row("idle", 1, true)), None);
    }

    #[test]
    fn the_server_prefixes_the_title_only_when_named() {
        assert_eq!(title("Fix tests", None), "Fix tests");
        assert_eq!(
            title("Fix tests", Some("Work (work.example.test)")),
            "[Work (work.example.test)] Fix tests"
        );
    }
}
