//! The composer's rules, apart from any view: what the session shows around
//! the message box, which message an attempt sends, and how a failed attempt
//! reads.

use rust_i18n::t;

use super::model_choice::ModelState;
use crate::server::{ApiError, RequestError};
use crate::sessions::LoadError;
use crate::sub_agents::model::Pill;
use crate::transcript::model::ReadOnly;

/// The server's code for a session whose runner did not come online in
/// time (`RUNNER_UNAVAILABLE_CODE`, `lib/sendFailure.ts:3-6`).
pub const RUNNER_UNAVAILABLE: &str = "runner_unavailable";

/// The server's own words for a runner it has no context about, which the
/// official composer replaces (`RUNNER_UNAVAILABLE_TERSE_MESSAGE`,
/// `lib/sendFailure.ts:8-9`).
const RUNNER_UNAVAILABLE_TERSE: &str = "No runner bound for session";

/// What the composer shows of its session: the workspace strip above the
/// box, the host and model in its action row, and whether the agent is
/// working, which turns Send into the stop button.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionContext {
    /// The session's working directory on its host.
    pub workspace: Option<String>,
    /// The worktree branch the session was created on.
    pub branch: Option<String>,
    /// The model the session's agent runs, and the choice the harness offers.
    pub model: ModelState,
    /// The host the session is bound to.
    pub host: Option<Host>,
    /// The agent is working on a turn.
    pub working: bool,
    /// A turn runs now: a queued follow-up waits until it ends.
    pub running: bool,
    /// A request of the session's own waits for the viewer's answer in the
    /// transcript above: the box asks for that answer and Send stays
    /// locked (`hasPendingOwnElicitation`, `ChatPage.tsx:2650-2655`).
    pub waiting: bool,
    /// A question prompt of the session's own waits above, so Esc from an
    /// empty box cancels it rather than interrupting the turn
    /// (`AskUserQuestionForm.tsx:428-439`).
    pub asks: bool,
    /// Why the viewer may only read the session, which keeps them from
    /// interrupting it.
    pub read_only: Option<ReadOnly>,
    /// How many rows the transcript shows now, approval cards not
    /// counted, where a failure that happens now takes its place.
    pub rows: usize,
    /// The sub-agents the strip's pill counts.
    pub sub_agents: Pill,
    /// The name the "Chatting with sub-agent" tray shows, for a sub-agent.
    pub sub_agent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub id: String,
    /// Whether the host is connected; `None` while the server does not say.
    pub online: Option<bool>,
}

impl SessionContext {
    /// The last segment of the working directory, as the strip shows it
    /// (`pathTail`, `ComposerWorkspaceStatus.tsx`).
    pub fn workspace_name(&self) -> Option<&str> {
        let path = self.workspace.as_deref()?;
        path.split(['/', '\\'])
            .rfind(|segment| !segment.is_empty())
            .or(Some(path))
    }
}

/// One attempt to send the draft: its text, its attachments (by key, in
/// the order they were added) and the `stable_id` that names it to the
/// server. A retry of the same draft keeps the id, so the server can tell
/// it is the same message (`pendingFailedSendRestore`,
/// `ChatPage.tsx:3466-3496`; `restoredSendDraftUnchanged`,
/// `chatStore.ts:3005-3010`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub text: String,
    pub attachments: Vec<u64>,
    pub stable_id: String,
}

impl Attempt {
    /// The attempt for this draft: the failed `previous` attempt again when
    /// its text and attachments are unchanged, a new message otherwise.
    pub fn for_draft(text: &str, attachments: &[u64], previous: Option<&Attempt>) -> Self {
        match previous {
            Some(previous) if previous.text == text && previous.attachments == attachments => {
                previous.clone()
            }
            _ => Self {
                text: text.to_owned(),
                attachments: attachments.to_vec(),
                stable_id: new_stable_id(),
            },
        }
    }
}

/// Whether `text` is a message: anything but white space
/// (`hasDraft`, `ChatPage.tsx:3412-3413`).
pub fn is_message(text: &str) -> bool {
    !text.trim().is_empty()
}

/// A new message id: 32 lowercase hex digits, a UUID without its dashes
/// (`randomUUID().replace(/-/g, "")`, `chatStore.ts:3813`).
pub fn new_stable_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system random source works");
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Why a send failed, as the official error card in the transcript reads
/// it (`describeSendFailure`, `lib/sendFailure.ts:17-30`;
/// `makeClientErrorBlock`, `chatStore.ts:10966-10974`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendProblem {
    /// The server refused the message with a coded error.
    Refused { code: String, message: String },
    /// A policy blocked the message (`denied`, `chatStore.ts:3383-3388`).
    Denied,
    /// The request got no answer: the browser's `fetch` rejects with
    /// "Failed to fetch", which the official card shows as it is.
    NoAnswer,
    /// An answer that is not the v0.24.0 shape, or a file that cannot be read.
    Failed(String),
}

impl SendProblem {
    pub fn from_error(error: &LoadError) -> Self {
        match error {
            LoadError::Request(RequestError::Api(ApiError { code, message, .. })) => {
                Self::Refused {
                    code: code.clone(),
                    message: if message.is_empty() {
                        error.message()
                    } else {
                        message.clone()
                    },
                }
            }
            LoadError::Request(RequestError::Unreachable(_)) => Self::NoAnswer,
            other => Self::Failed(other.message()),
        }
    }

    /// The server's error code, empty when it gave none.
    pub fn code(&self) -> &str {
        match self {
            Self::Refused { code, .. } => code,
            Self::Denied | Self::NoAnswer | Self::Failed(_) => "",
        }
    }

    /// What the failure card says: the server's message, or the official
    /// words where the server gave none people can read.
    pub fn reason(&self) -> String {
        match (self, self.server_message()) {
            (Self::Denied, _) => t!("composer.denied").to_string(),
            (Self::NoAnswer, _) => t!("composer.no_answer").to_string(),
            (_, Some(message)) => message.to_owned(),
            (_, None) => t!("composer.runner_unavailable_detail").to_string(),
        }
    }

    /// The server's message, except the bare one of an unavailable runner,
    /// which the official composer words for people.
    pub fn server_message(&self) -> Option<&str> {
        match self {
            Self::Refused { code, message }
                if code == RUNNER_UNAVAILABLE && message == RUNNER_UNAVAILABLE_TERSE =>
            {
                None
            }
            Self::Refused { message, .. } | Self::Failed(message) => Some(message),
            Self::Denied | Self::NoAnswer => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Attempt, SendProblem, SessionContext, is_message, new_stable_id};
    use crate::server::{ApiError, RequestError, Unreachable};
    use crate::sessions::LoadError;

    #[test]
    fn a_stable_id_is_32_lowercase_hex_digits_and_new_each_time() {
        let id = new_stable_id();
        assert_eq!(id.len(), 32);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(id, new_stable_id());
    }

    #[test]
    fn a_retry_of_the_same_draft_keeps_its_id_and_a_changed_one_gets_a_new_one() {
        let first = Attempt::for_draft("Run the tests", &[0, 1], None);
        assert_eq!(
            Attempt::for_draft("Run the tests", &[0, 1], Some(&first)),
            first
        );
        let edited = Attempt::for_draft("Run the tests again", &[0, 1], Some(&first));
        assert_ne!(edited.stable_id, first.stable_id);
        assert_eq!(edited.text, "Run the tests again");
        let fewer = Attempt::for_draft("Run the tests", &[1], Some(&first));
        assert_ne!(fewer.stable_id, first.stable_id);
    }

    #[test]
    fn white_space_is_not_a_message() {
        assert!(!is_message(""));
        assert!(!is_message(" \n\t "));
        assert!(is_message(" a "));
    }

    #[test]
    fn the_strip_names_the_last_folder_of_the_workspace() {
        let context = |path: &str| SessionContext {
            workspace: Some(path.to_owned()),
            ..SessionContext::default()
        };
        assert_eq!(
            context("/home/me/src/omnigent-native").workspace_name(),
            Some("omnigent-native")
        );
        assert_eq!(context("/home/me/wt/").workspace_name(), Some("wt"));
        assert_eq!(context(r"C:\src\app").workspace_name(), Some("app"));
        assert_eq!(context("/").workspace_name(), Some("/"));
        assert_eq!(SessionContext::default().workspace_name(), None);
    }

    #[test]
    fn an_unavailable_runner_without_context_reads_the_official_words() {
        let refused = |message: &str| {
            SendProblem::from_error(&LoadError::Request(RequestError::Api(ApiError {
                status: "503 Service Unavailable".into(),
                code: "runner_unavailable".into(),
                message: message.into(),
            })))
        };
        assert_eq!(
            refused("No runner bound for session").server_message(),
            None
        );
        assert_eq!(
            refused("The host is still starting").server_message(),
            Some("The host is still starting")
        );
        assert_eq!(refused("x").code(), "runner_unavailable");
    }

    #[test]
    fn a_failure_with_no_answer_is_told_apart_from_a_refusal() {
        for unreachable in [Unreachable::Refused, Unreachable::TimedOut] {
            let problem = SendProblem::from_error(&LoadError::Request(RequestError::Unreachable(
                unreachable,
            )));
            assert_eq!(problem, SendProblem::NoAnswer);
            assert_eq!(problem.code(), "");
            assert_eq!(problem.server_message(), None);
        }
        let status = SendProblem::from_error(&LoadError::Request(RequestError::Status(
            "502 Bad Gateway".into(),
        )));
        assert_eq!(status.server_message(), Some("502 Bad Gateway"));
    }
}
