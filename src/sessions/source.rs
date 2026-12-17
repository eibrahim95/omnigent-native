use std::collections::HashMap;

use rust_i18n::t;

use super::model::{self, Display, Pages};
use super::read_state::ReadMark;
use crate::connect::ConnectProblem;
use crate::server::elicitation::Verdict;
use crate::server::stream::SessionStream;
use crate::server::terminal::{AttachMode, AttachRefusal, TerminalRow, TerminalSocket};
use crate::server::wire::{
    AgentPage, CreateSetup, GitStart, HarnessInfo, Host, HostWorktree, Info, InputBlock,
    ModelOption, PostedEvent, Project, ProjectRecord, SessionPage, SessionRow, SessionSnapshot,
    UploadedFile,
};
use crate::server::{
    ApiError, Client, Directory, ManagedCreate, RequestError, ServerUrl, SessionsQuery,
    UpdatesSocket, Visibility,
};
use crate::shared;
use crate::sign_in::{AuthorizedError, Credentials, SignInEnded};

/// The pinned pages read in one go; the official app reads up to its pin cap
/// (`useConversations.ts:1849-1936`).
const PIN_PAGES: usize = 10;

/// How the session list reaches the server: a local single-user server
/// directly, an accounts server with the sign-in's bearer.
#[derive(Clone)]
pub enum SessionSource {
    Local(Client),
    SignedIn(Credentials),
}

#[derive(Clone, Debug)]
pub enum LoadError {
    Request(RequestError),
    /// The server no longer accepts the sign-in.
    Ended(Box<SignInEnded>),
}

impl LoadError {
    /// The `<message>` of `Failed to load: <message>`.
    pub fn message(&self) -> String {
        match self {
            Self::Request(RequestError::Api(ApiError {
                message, status, ..
            })) => {
                if message.is_empty() {
                    status.clone()
                } else {
                    message.clone()
                }
            }
            Self::Request(error) => ConnectProblem::from(error.clone()).message().to_string(),
            Self::Ended(ended) => ConnectProblem::SignInEnded(ended.clone())
                .message()
                .to_string(),
        }
    }

    fn is_stale_cursor(&self) -> bool {
        matches!(self, Self::Request(RequestError::Api(error)) if error.code == ApiError::STALE_CURSOR)
    }
}

/// What the sidebar shows before any folder is opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FirstLoad {
    pub projects: Vec<Project>,
    /// The pages of the main list read so far.
    pub mine: Pages,
    /// The pages of the sessions shared with the viewer, which All reads
    /// next to the main list.
    pub shared: Option<Pages>,
    pub pinned: Vec<SessionRow>,
}

impl FirstLoad {
    /// Every list row read so far, the main list's then the shared ones.
    pub fn rows(&self) -> Vec<SessionRow> {
        let mut rows = self.mine.rows().to_vec();
        if let Some(shared) = &self.shared {
            rows.extend_from_slice(shared.rows());
        }
        rows
    }

    /// Whether a list has a page left to read.
    pub fn has_more(&self) -> bool {
        self.mine.next().is_some()
            || self
                .shared
                .as_ref()
                .is_some_and(|shared| shared.next().is_some())
    }
}

impl SessionSource {
    pub fn local(url: ServerUrl) -> Self {
        Self::Local(Client::new(url))
    }

    /// The server the list is read from.
    pub fn server(&self) -> &ServerUrl {
        match self {
            Self::Local(client) => client.base(),
            Self::SignedIn(credentials) => credentials.server(),
        }
    }

    /// Opens the server's session-updates socket with the sign-in's
    /// current bearer. A refused bearer is
    /// `LoadError::Request(RequestError::Unauthorized)`: the socket never
    /// renews or ends the sign-in, since a 403 on its handshake can also
    /// come from a proxy or an Origin policy, and its thread may outlive
    /// the list. The list's HTTP reads decide whether the sign-in holds.
    pub fn session_updates(&self) -> Result<UpdatesSocket, LoadError> {
        let client = match self {
            Self::Local(client) => client.clone(),
            Self::SignedIn(credentials) => credentials
                .client()
                .ok_or(LoadError::Request(RequestError::Unauthorized))?,
        };
        client.session_updates().map_err(LoadError::Request)
    }

    /// Opens the session `id`'s event stream with the sign-in's current
    /// bearer. Like the updates socket, a refused stream never renews or
    /// ends the sign-in: the snapshot read decides whether it holds.
    pub fn session_stream(&self, id: &str) -> Result<SessionStream, LoadError> {
        let client = match self {
            Self::Local(client) => client.clone(),
            Self::SignedIn(credentials) => credentials
                .client()
                .ok_or(LoadError::Request(RequestError::Unauthorized))?,
        };
        client.session_stream(id).map_err(LoadError::Request)
    }

    /// The session `id`'s terminals.
    pub fn terminals(&self, id: &str) -> Result<Vec<TerminalRow>, LoadError> {
        self.call(|client| client.terminals(id))
    }

    /// Opens the attach socket of the session `id`'s terminal `terminal`
    /// with the sign-in's current bearer. Like the stream, a refused attach
    /// never renews or ends the sign-in.
    pub fn attach_terminal(
        &self,
        id: &str,
        terminal: &str,
        mode: AttachMode,
    ) -> Result<TerminalSocket, AttachRefusal> {
        let client = match self {
            Self::Local(client) => client.clone(),
            Self::SignedIn(credentials) => {
                credentials.client().ok_or(AttachRefusal::Unauthorized)?
            }
        };
        client.attach_terminal(id, terminal, mode)
    }

    /// Sends the viewer's message, `content`, to the session `id`.
    pub fn send_message(
        &self,
        id: &str,
        content: &[InputBlock],
        stable_id: &str,
    ) -> Result<PostedEvent, LoadError> {
        self.call(|client| client.send_message(id, content, stable_id))
    }

    /// Asks the session `id` to interrupt its current turn.
    pub fn interrupt(&self, id: &str) -> Result<PostedEvent, LoadError> {
        self.call(|client| client.interrupt(id))
    }

    /// Asks the session `id` to start its harness again.
    pub fn retry_session(&self, id: &str) -> Result<(), LoadError> {
        self.call(|client| client.retry_session(id))
    }

    /// Uploads one file to the session `id`, for a message to name.
    pub fn upload_file(
        &self,
        id: &str,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> Result<UploadedFile, LoadError> {
        self.call(|client| client.upload_file(id, filename, content_type, bytes))
    }

    /// Stops the session `id`'s runner. The session and its history stay.
    pub fn stop_session(&self, id: &str) -> Result<(), LoadError> {
        self.call(|client| client.stop_session(id))
    }

    /// The session `id` as the server has it now.
    pub fn session(&self, id: &str) -> Result<SessionRow, LoadError> {
        self.call(|client| client.session(id))
    }

    pub(crate) fn call<T>(
        &self,
        request: impl Fn(&Client) -> Result<T, RequestError>,
    ) -> Result<T, LoadError> {
        match self {
            Self::Local(client) => request(client).map_err(LoadError::Request),
            Self::SignedIn(credentials) => {
                credentials
                    .authorized(request)
                    .map_err(|error| match error {
                        AuthorizedError::Request(error) => LoadError::Request(error),
                        AuthorizedError::Ended(ended) => LoadError::Ended(ended),
                    })
            }
        }
    }

    /// One page of `query`. A cursor whose session is gone restarts the
    /// query from its first page, as the official list does
    /// (`lib/staleCursor.ts`).
    pub fn fetch(&self, query: &SessionsQuery) -> Result<Fetched, LoadError> {
        match self.call(|client| client.sessions(query)) {
            Err(error) if error.is_stale_cursor() && query.cursor().is_some() => {
                let restart = query.clone().from_start();
                self.call(|client| client.sessions(&restart))
                    .map(|page| Fetched {
                        page,
                        restarted: true,
                    })
            }
            other => other.map(|page| Fetched {
                page,
                restarted: false,
            }),
        }
    }

    /// One page of `query`, or its first page when its cursor went stale.
    pub fn sessions(&self, query: &SessionsQuery) -> Result<SessionPage, LoadError> {
        self.fetch(query).map(|fetched| fetched.page)
    }

    /// Every pinned session of `visibility`, following `last_id`.
    fn pinned(&self, visibility: Visibility) -> Result<Vec<SessionRow>, LoadError> {
        let first = SessionsQuery::page(visibility, SessionsQuery::PAGE_SIZE).pinned();
        let mut query = first.clone();
        let mut rows = Vec::new();
        for _ in 0..PIN_PAGES {
            let Fetched { page, restarted } = self.fetch(&query)?;
            if restarted {
                rows.clear();
            }
            rows.extend(page.data);
            match page.last_id {
                Some(last) if page.has_more => query = first.clone().after(last),
                _ => break,
            }
        }
        Ok(rows)
    }

    /// Mirrors `mark` to the server's copy of the viewer's read state.
    pub fn put_read_state(&self, mark: &ReadMark) -> Result<(), LoadError> {
        self.call(|client| client.put_read_state(&mark.session, mark.last_seen, mark.unread))
    }

    /// The project folders.
    pub fn projects(&self) -> Result<Vec<Project>, LoadError> {
        self.call(Client::projects)
    }

    /// Every pin of the viewer and of others, in pin order.
    pub fn pins(&self) -> Result<Vec<SessionRow>, LoadError> {
        Ok(model::pinned(
            self.pinned(Visibility::Mine)?,
            self.pinned(Visibility::Shared)?,
        ))
    }

    /// The folders, the first page of `display`'s lists and every pin, as
    /// the official sidebar loads them (`hooks/useSidebarData.tsx`).
    pub fn first_load(&self, display: Display) -> Result<FirstLoad, LoadError> {
        let projects = self.projects()?;
        let mine = Pages::first(self.sessions(&display.list_query())?);
        let shared = match display.shared_query() {
            Some(query) => Some(Pages::first(self.sessions(&query)?)),
            None => None,
        };
        let pinned = self.pins()?;
        Ok(FirstLoad {
            projects,
            mine,
            shared,
            pinned,
        })
    }

    /// Every agent a session can start with, and the names the deployment
    /// hides from pickers.
    pub fn agents(&self) -> Result<AgentPage, LoadError> {
        self.call(Client::agents)
    }

    /// Creates a session for `agent_id` on `host_id` in `workspace`,
    /// labelled with the attempt's create `token`, and returns its id.
    pub fn create_session(
        &self,
        agent_id: &str,
        host_id: &str,
        workspace: &str,
        git: Option<&GitStart>,
        setup: &CreateSetup,
        token: &str,
    ) -> Result<SessionRow, LoadError> {
        self.call(|client| client.create_session(agent_id, host_id, workspace, git, setup, token))
    }

    /// Creates a session on a managed sandbox.
    pub fn create_managed_session(&self, create: &ManagedCreate) -> Result<SessionRow, LoadError> {
        self.call(|client| client.create_managed_session(create))
    }

    /// The harnesses the server knows, with their names.
    pub fn harnesses(&self) -> Result<Vec<HarnessInfo>, LoadError> {
        self.call(Client::harnesses)
    }

    /// The models `harness` offers on the host `host_id` before launch.
    pub fn host_model_options(
        &self,
        host_id: &str,
        harness: &str,
    ) -> Result<Vec<ModelOption>, LoadError> {
        self.call(|client| client.host_model_options(host_id, harness))
    }

    /// The worktrees of the repository holding `path` on the host, or
    /// `None` outside Git.
    pub fn host_worktrees(
        &self,
        host_id: &str,
        path: &str,
    ) -> Result<Option<Vec<HostWorktree>>, LoadError> {
        self.call(|client| client.host_worktrees(host_id, path))
    }

    /// The hosts the viewer can start sessions on.
    pub fn hosts(&self) -> Result<Vec<Host>, LoadError> {
        self.call(Client::hosts)
    }

    /// The stored file `file_id` of the session `id`, with its content type.
    pub fn file_content(
        &self,
        id: &str,
        file_id: &str,
        limit: u64,
    ) -> Result<(String, Vec<u8>), LoadError> {
        self.call(|client| client.file_content(id, file_id, limit))
    }

    /// Whether the host of each of the sessions `ids` is connected now.
    pub fn host_liveness(&self, ids: &[String]) -> Result<HashMap<String, bool>, LoadError> {
        self.call(|client| client.host_liveness(ids))
    }

    /// The directory `path` on the host `host_id`, `""` for its home.
    pub fn host_directory(&self, host_id: &str, path: &str) -> Result<Directory, LoadError> {
        self.call(|client| client.host_directory(host_id, path))
    }

    /// What the server can do (`GET /v1/info`).
    pub fn info(&self) -> Result<Info, LoadError> {
        self.call(Client::info)
    }

    /// Mutes or unmutes the session `id` for the viewer, and returns the
    /// session as the server now has it.
    pub fn set_muted(&self, id: &str, muted: bool) -> Result<SessionRow, LoadError> {
        self.call(|client| client.set_session_muted(id, muted))
    }

    /// Asks the session `id` to run `model` from its next turn on.
    pub fn set_model(&self, id: &str, model: &str) -> Result<SessionSnapshot, LoadError> {
        self.call(|client| client.set_model(id, model))
    }

    /// The session `id` as the server has it now, without its items.
    pub fn session_slim(&self, id: &str) -> Result<SessionSnapshot, LoadError> {
        self.call(|client| client.session_slim(id))
    }

    /// The sub-agents under the session `id`, down to `max_depth` levels.
    pub fn child_sessions(
        &self,
        id: &str,
        max_depth: usize,
    ) -> Result<Vec<serde_json::Value>, LoadError> {
        self.call(|client| client.child_sessions(id, max_depth))
            .map(|page| page.data)
    }

    /// The changed files of the session `id`'s environment `env`.
    pub fn changed_files(&self, id: &str, env: &str) -> Result<Vec<serde_json::Value>, LoadError> {
        self.call(|client| client.changed_files(id, env))
            .map(|page| page.data)
    }

    /// One unary call of the session `id`'s workspace API.
    pub fn workspace_call(
        &self,
        id: &str,
        method: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, LoadError> {
        self.call(|client| client.workspace_call(id, method, body))
    }

    /// A streamed read of the session `id`'s workspace API, at most `limit`
    /// bytes.
    pub fn workspace_read(
        &self,
        id: &str,
        method: &str,
        body: &serde_json::Value,
        limit: usize,
    ) -> Result<crate::server::WorkspaceRead, LoadError> {
        self.call(|client| client.workspace_read(id, method, body, limit))
    }

    /// The file `path` of the session `id`'s environment `env` before and
    /// after its change; `None` when the answer is longer than `limit`.
    pub fn file_diff(
        &self,
        id: &str,
        env: &str,
        path: &str,
        limit: u64,
    ) -> Result<Option<serde_json::Value>, LoadError> {
        self.call(|client| client.file_diff(id, env, path, limit))
    }

    /// Answers the elicitation `elicitation_id` of the session `id`.
    pub fn resolve_elicitation(
        &self,
        id: &str,
        elicitation_id: &str,
        verdict: Verdict,
        content: Option<&serde_json::Map<String, serde_json::Value>>,
    ) -> Result<(), LoadError> {
        self.call(|client| client.resolve_elicitation(id, elicitation_id, verdict, content))
    }

    /// The whole stored config of the project `id`.
    pub fn project_config(
        &self,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, LoadError> {
        self.call(|client| client.project(id))
            .map(|project| project.config)
    }

    /// Stores `config` as the whole config of the project `name`. A project
    /// that is only a label (`id` `None`) is made first, under its name, and
    /// its sessions stay filed by that label (`useUpdateProjectConfig`,
    /// `useConversations.ts:3305-3319`). When the server already holds a
    /// project of that name, that project takes the mute over its own
    /// stored config.
    pub fn save_project_config(
        &self,
        id: Option<&str>,
        name: &str,
        config: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ProjectRecord, NotSaved> {
        let (known, id, config) = match id {
            Some(id) => (None, id.to_owned(), config.clone()),
            None => match self.call(|client| client.create_project(name)) {
                Ok(made) => {
                    let id = made.id.clone();
                    (Some(Box::new(made)), id, config.clone())
                }
                Err(error) if is_already_exists(&error) => {
                    let Some(found) = self.project_named(name).map_err(NotSaved::from)? else {
                        return Err(NotSaved::from(error));
                    };
                    let muted = config.get("muted") == Some(&serde_json::Value::Bool(true));
                    let config = model::with_muted(found.config.clone(), muted);
                    let id = found.id.clone();
                    (Some(Box::new(found)), id, config)
                }
                Err(error) => return Err(NotSaved::from(error)),
            },
        };
        self.call(|client| client.set_project_config(&id, &config))
            .map_err(|error| NotSaved { known, error })
    }

    /// The project the server holds under `name`, with its stored config,
    /// if the folders list one with an id.
    fn project_named(&self, name: &str) -> Result<Option<ProjectRecord>, LoadError> {
        let id = self
            .projects()?
            .into_iter()
            .find(|project| project.name == name)
            .and_then(|project| project.id);
        id.map(|id| self.call(|client| client.project(&id)))
            .transpose()
    }

    /// Whether the server searches titles and message content apart
    /// (`session_search_scope` in `GET /v1/info`).
    pub fn searches_by_scope(&self) -> Result<bool, LoadError> {
        self.call(Client::info)
            .map(|info| info.session_search_scope)
    }
}

/// A project config the server did not store, and the project the save
/// made or found on the way, if any, so the next try stores it there.
#[derive(Debug)]
pub struct NotSaved {
    pub known: Option<Box<ProjectRecord>>,
    pub error: LoadError,
}

impl From<LoadError> for NotSaved {
    fn from(error: LoadError) -> Self {
        Self { known: None, error }
    }
}

/// Whether the server refused to make a project because one of its name
/// exists (`409 already_exists`, `project_post_legacy2_duplicate.http`).
fn is_already_exists(error: &LoadError) -> bool {
    matches!(
        error,
        LoadError::Request(RequestError::Api(ApiError { status, code, .. }))
            if status.starts_with("409") && code == "already_exists"
    )
}

/// A page as read, and whether it is the first page again because the
/// cursor asked for went stale.
#[derive(Clone, Debug)]
pub struct Fetched {
    pub page: SessionPage,
    pub restarted: bool,
}

impl Fetched {
    /// Adds the page to `pages`, or starts them over with it.
    pub fn add_to(self, pages: &mut Pages) {
        if self.restarted {
            *pages = Pages::first(self.page);
        } else {
            pages.push(self.page);
        }
    }
}

/// `Failed to load: <message>`.
pub fn failed_to_load(error: &LoadError) -> gpui_kit::SharedString {
    shared(t!("sessions.failed_to_load", message = error.message()))
}
