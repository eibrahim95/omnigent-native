//! One attempt to start a session from New session: what it was started
//! with, the client create token that names it until the server does, and
//! how a session row is matched back to it (`handleCreate`,
//! `NewChatDialog.tsx:6287-7062`; `lib/tempConversationId.ts`).

use std::sync::mpsc;

use rust_i18n::t;

use super::sandbox::Repo;
use crate::composer::Draft;
use crate::composer::model::{Host, SessionContext, new_stable_id};
use crate::composer::model_choice::ModelState;
use crate::server::wire::{CreateSetup, GitStart, SessionRow};
use crate::server::{
    ApiError, CLIENT_CREATE_TOKEN_LABEL, CreateFile, ManagedCreate, RequestError, Unreachable,
};
use crate::sessions::{LoadError, SessionSource};
use crate::transcript::PendingPrompt;

/// The prefix of the id a session has before the server names it.
pub const TEMP_PREFIX: &str = "temp:";

/// What Start was pressed with.
pub struct Launch {
    /// The attempt's client create token: 32 lowercase hex digits, minted
    /// once per attempt (`crypto.randomUUID()` without dashes).
    pub token: String,
    pub agent_id: String,
    pub host_id: String,
    pub workspace: String,
    /// The worktree it starts in, if any.
    pub git: Option<GitStart>,
    /// The harness, model and Smart Routing the create asks for.
    pub setup: CreateSetup,
    /// The project New session was opened in, if any.
    pub project: Option<String>,
    pub draft: Draft,
    /// What the temp view's composer shows until the session has its own:
    /// the agent's name in the model's place, the workspace and the host
    /// as New session had them.
    pub context: SessionContext,
    /// The managed sandbox the session starts on, in place of a host.
    pub sandbox: Option<SandboxStart>,
}

/// A start on a managed sandbox the server provisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxStart {
    /// `None` on a server that names no provider.
    pub provider: Option<String>,
    pub repos: Vec<Repo>,
    /// The first message goes with the create, and the server delivers it
    /// once the sandbox is ready (`durable_initial_input`).
    pub durable: bool,
    /// The id the client gives the sandbox's host, when the server asks.
    pub host_id: Option<String>,
}

impl Launch {
    pub fn new(
        agent: (String, String),
        host: (String, bool),
        workspace: String,
        git: Option<GitStart>,
        setup: CreateSetup,
        project: Option<String>,
        draft: Draft,
    ) -> Self {
        let ((agent_id, agent_name), (host_id, online)) = (agent, host);
        let context = SessionContext {
            workspace: Some(workspace.clone()),
            branch: git.as_ref().map(|git| git.branch().to_owned()),
            model: ModelState {
                current: Some(agent_name),
                ..ModelState::default()
            },
            host: Some(Host {
                id: host_id.clone(),
                online: Some(online),
            }),
            working: true,
            ..SessionContext::default()
        };
        Self {
            token: new_stable_id(),
            agent_id,
            host_id,
            workspace,
            git,
            setup,
            project,
            draft,
            context,
            sandbox: None,
        }
    }

    /// The start on the managed sandbox `sandbox`: no host or folder of the
    /// viewer's, and none shown until the session names its own.
    pub fn on_sandbox(mut self, sandbox: SandboxStart) -> Self {
        self.host_id = String::new();
        self.workspace = String::new();
        self.git = None;
        self.context.host = None;
        self.context.workspace = None;
        self.context.branch = None;
        self.sandbox = Some(sandbox);
        self
    }

    /// Whether the server holds the first message: the shell sends nothing
    /// once the session is named.
    pub fn sends_with_create(&self) -> bool {
        self.sandbox.as_ref().is_some_and(|sandbox| sandbox.durable)
    }

    /// The id the session goes by until the server names it.
    pub fn temp_id(&self) -> String {
        format!("{TEMP_PREFIX}{}", self.token)
    }

    /// The row's and header's title while the session starts: the prompt's
    /// first line, or "New session" for files alone
    /// (`recordOptimisticTitle`, `chatStore.ts:465-542`).
    pub fn title(&self) -> String {
        title_of(&self.draft.text)
    }

    pub fn prompt(&self) -> PendingPrompt {
        PendingPrompt {
            title: self.title(),
            text: self.draft.text.clone(),
            files: self.draft.file_names(),
        }
    }
}

/// The first non-blank line of `text`, trimmed; "New session" when there
/// is none.
pub fn title_of(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| t!("sessions.untitled").to_string())
}

/// Whether `row` is the session the attempt `token` created: a root
/// session carrying the token's label (`matchOwnCreate`,
/// `NewChatDialog.tsx:6670-6672`).
pub fn created_by(row: &SessionRow, token: &str) -> bool {
    row.parent_session_id.is_none()
        && row
            .labels
            .get(CLIENT_CREATE_TOKEN_LABEL)
            .is_some_and(|label| label == token)
}

/// A create on its way to the server, sent on a thread of its own and
/// taken back on the shell's poll, as an approval's verdict is: the temp
/// view stays live while it waits, and GPUI's test scheduler takes a wake
/// from a thread of its own making for non-determinism.
pub struct Creating(mpsc::Receiver<Result<SessionRow, LoadError>>);

impl Creating {
    /// Sends the create `launch` describes.
    pub fn send(source: SessionSource, launch: &Launch) -> Self {
        let (sent, answer) = mpsc::channel();
        let (agent, host, workspace, git, setup, token) = (
            launch.agent_id.clone(),
            launch.host_id.clone(),
            launch.workspace.clone(),
            launch.git.clone(),
            launch.setup.clone(),
            launch.token.clone(),
        );
        let managed = launch.sandbox.clone().map(|sandbox| {
            let files = if sandbox.durable {
                launch.draft.files()
            } else {
                Vec::new()
            };
            (sandbox, launch.draft.text.clone(), files)
        });
        std::thread::Builder::new()
            .name("session-create".into())
            .spawn(move || {
                let created = match managed {
                    Some((sandbox, text, files)) => {
                        let files: Result<Vec<CreateFile>, String> = files
                            .into_iter()
                            .map(|(name, mime, source)| match source.read() {
                                Ok(bytes) => Ok(CreateFile { name, mime, bytes }),
                                Err(_) => Err(name),
                            })
                            .collect();
                        match files {
                            Ok(files) => source.create_managed_session(&ManagedCreate {
                                agent_id: agent,
                                provider: sandbox.provider,
                                workspaces: sandbox.repos.iter().map(Repo::workspace).collect(),
                                host_id: sandbox.host_id,
                                setup,
                                token,
                                durable: sandbox.durable,
                                text,
                                files,
                            }),
                            Err(name) => Err(LoadError::Request(RequestError::Api(ApiError {
                                status: String::new(),
                                code: String::new(),
                                message: t!("composer.read_failed", name = name).to_string(),
                            }))),
                        }
                    }
                    None => source.create_session(
                        &agent,
                        &host,
                        &workspace,
                        git.as_ref(),
                        &setup,
                        &token,
                    ),
                };
                sent.send(created).ok();
            })
            .ok();
        Self(answer)
    }

    /// The answer, once it came. A thread that ended without one leaves the
    /// create unconfirmed, as a lost answer does.
    pub fn answered(&self) -> Option<Result<SessionRow, LoadError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(LoadError::Request(
                RequestError::Unreachable(Unreachable::Other("not sent".into())),
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(parent: Option<&str>, token: Option<&str>) -> SessionRow {
        let mut row = SessionRow {
            id: "s1".to_owned(),
            parent_session_id: parent.map(str::to_owned),
            ..SessionRow::default()
        };
        if let Some(token) = token {
            row.labels
                .insert(CLIENT_CREATE_TOKEN_LABEL.to_owned(), token.to_owned());
        }
        row
    }

    #[test]
    fn a_row_is_the_attempts_when_it_is_a_root_with_its_token() {
        assert!(created_by(&row(None, Some("abc")), "abc"));
        assert!(!created_by(&row(None, Some("abd")), "abc"));
        assert!(!created_by(&row(None, None), "abc"));
        assert!(!created_by(&row(Some("p"), Some("abc")), "abc"));
    }

    #[test]
    fn the_title_is_the_prompts_first_line() {
        assert_eq!(
            title_of("\n  Fix the flaky test \nthen more"),
            "Fix the flaky test"
        );
        assert_eq!(title_of("   \n "), "New session");
    }
}
