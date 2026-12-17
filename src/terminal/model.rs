//! The agent terminal's rules: which sessions offer it, which of their
//! terminals it is, and how an attach that closed goes on.

use std::collections::HashMap;
use std::time::Duration;

use crate::server::terminal::TerminalRow;

/// The label that makes a session terminal-first (`TerminalFirstContext.tsx:8-23`).
pub const UI_LABEL: &str = "omnigent.ui";

/// The ids of the agent terminals the native harnesses start, in the
/// official order (`AGENT_TERMINAL_IDS`, `useTerminals.ts:61-75`).
pub const AGENT_TERMINAL_IDS: [&str; 13] = [
    "terminal_tui_main",
    "terminal_claude_main",
    "terminal_codex_main",
    "terminal_opencode_main",
    "terminal_pi_main",
    "terminal_cursor_main",
    "terminal_kiro_main",
    "terminal_goose_main",
    "terminal_qwen_main",
    "terminal_antigravity_main",
    "terminal_kimi_main",
    "terminal_hermes_main",
    "terminal_devin_main",
];

/// The waits before each redial of a transport failure: 15 tries over about
/// five minutes (`RECONNECT_BACKOFF_MS`, `TerminalView.tsx:88-94`).
pub const BACKOFF: [Duration; 15] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
    Duration::from_secs(30),
];

/// An attach open this long before it closed starts the waits over
/// (`RECONNECT_STABLE_MS`, `TerminalView.tsx:103`).
pub const STABLE: Duration = Duration::from_secs(30);

/// The lines of history the terminal keeps above its screen. The official
/// xterm keeps 20 000; half of that bounds the grid's memory on a wide pane.
pub const SCROLLBACK: usize = 10_000;

/// The close code of a refused viewer (`terminal_attach.py:372-410`).
pub const DENIED: u16 = 1008;

/// Whether the session is terminal-first, so its header offers the
/// Chat/Terminal switch.
pub fn is_terminal_first(labels: &HashMap<String, String>) -> bool {
    labels.get(UI_LABEL).is_some_and(|ui| ui == "terminal")
}

/// The session's agent terminal: the first listed terminal whose id is an
/// agent terminal's. A user shell is never taken in its place
/// (`useTerminals.ts:90-105`).
pub fn agent_terminal(rows: &[TerminalRow]) -> Option<&TerminalRow> {
    rows.iter()
        .find(|row| AGENT_TERMINAL_IDS.contains(&row.id.as_str()))
}

/// What a close means for the attach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseKind {
    /// A server restart, a runner not yet connected or a broken
    /// connection: dial again after a wait (`isUnexpectedTerminalClose`,
    /// `TerminalSession.ts:225-235`; `4400`, `TerminalView.tsx:108-112`).
    Retry,
    /// Closed for good: the terminal ended (`4404`), was detached (`4405`),
    /// failed (`4500`), refused the viewer (`1008`) or closed normally.
    Final,
}

impl CloseKind {
    /// The meaning of close code `code`; no code is a broken connection.
    pub fn of(code: Option<u16>) -> Self {
        match code {
            None | Some(1001 | 1005 | 1006 | 1011 | 1012 | 1013 | 1014 | 4400) => Self::Retry,
            Some(_) => Self::Final,
        }
    }
}

/// The wait before redial number `attempt` (from 0), or `None` once the
/// waits are spent and the closed state stays.
pub fn retry_delay(attempt: usize) -> Option<Duration> {
    BACKOFF.get(attempt).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> TerminalRow {
        TerminalRow {
            id: id.into(),
            running: true,
        }
    }

    #[test]
    fn only_the_terminal_ui_label_makes_a_session_terminal_first() {
        let mut labels = HashMap::new();
        assert!(!is_terminal_first(&labels));
        labels.insert(UI_LABEL.to_owned(), "chat".to_owned());
        assert!(!is_terminal_first(&labels));
        labels.insert(UI_LABEL.to_owned(), "terminal".to_owned());
        assert!(is_terminal_first(&labels));
    }

    #[test]
    fn the_agent_terminal_is_the_first_listed_agent_id_and_never_a_shell() {
        let rows = [
            row("terminal_shell_1"),
            row("terminal_claude_main"),
            row("terminal_tui_main"),
        ];
        assert_eq!(agent_terminal(&rows).unwrap().id, "terminal_claude_main");
        assert!(agent_terminal(&[row("terminal_shell_1")]).is_none());
    }

    #[test]
    fn transport_failures_retry_and_definitive_closes_do_not() {
        for code in [
            None,
            Some(1001),
            Some(1006),
            Some(1012),
            Some(1013),
            Some(4400),
        ] {
            assert_eq!(CloseKind::of(code), CloseKind::Retry, "{code:?}");
        }
        for code in [1000, 1008, 4404, 4405, 4500, 4999] {
            assert_eq!(CloseKind::of(Some(code)), CloseKind::Final, "{code}");
        }
    }

    #[test]
    fn the_waits_follow_the_official_schedule_and_then_stop() {
        assert_eq!(retry_delay(0), Some(Duration::from_millis(500)));
        assert_eq!(retry_delay(5), Some(Duration::from_secs(15)));
        assert_eq!(retry_delay(14), Some(Duration::from_secs(30)));
        assert_eq!(retry_delay(15), None);
        let total: Duration = BACKOFF.iter().sum();
        assert!(total > Duration::from_secs(290) && total < Duration::from_secs(330));
    }
}
