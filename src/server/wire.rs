//! Response bodies of the v0.24.0 API, holding only the fields the app reads.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::compatibility::Compatibility;

/// `GET /.well-known/omnigent.json`, the unauthenticated manifest a server
/// publishes before any sign-in. Unknown fields are ignored, as the
/// official client ignores them (`url.js:455-531`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct Manifest {
    /// The envelope version. Clients gate on `>= 1`, never on equality.
    pub manifest_version: f64,
    /// `None` unless `auth` is an object whose `mode` is a string: a missing
    /// or malformed `auth` names no mode, as the official `parseManifestAuth`
    /// reads it (`url.js:400-403`), rather than spoiling the manifest.
    #[serde(default, deserialize_with = "lenient_auth")]
    pub auth: Option<ManifestAuth>,
    /// The operator's display name for the deployment (`branding.server_name`,
    /// `app.py:4020-4021`, `:4064`), `null` when unset; anything but a string names nothing, as the official
    /// `sanitizeServerName` reads it (`url.js:427-428`).
    #[serde(default, deserialize_with = "lenient_name")]
    pub server_name: Option<String>,
}

fn lenient_name<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_str().map(str::to_owned))
}

fn lenient_auth<'de, D>(deserializer: D) -> Result<Option<ManifestAuth>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .get("mode")
        .and_then(serde_json::Value::as_str)
        .map(|mode| ManifestAuth {
            mode: mode.to_owned(),
        }))
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ManifestAuth {
    /// `header`, `accounts`, `oidc`, `custom` or `none` at v0.24.0
    /// (`auth.py:816-832`).
    pub mode: String,
}

/// `GET /v1/info`. `single_user` and `accounts_enabled` are required: every
/// v0.24.0 server sends both, and an answer without them is not Omnigent.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Info {
    /// True only on a server that runs with `OMNIGENT_LOCAL_SINGLE_USER`,
    /// which `omnigent server` sets for a loopback bind with header auth.
    pub single_user: bool,
    pub accounts_enabled: bool,
    pub login_url: Option<String>,
    /// An accounts server with no admin account yet, which offers only its
    /// Create-admin form.
    #[serde(default)]
    pub needs_setup: bool,
    /// Anything but a string names no version, so a malformed one is
    /// unknown rather than a reason to refuse the server.
    #[serde(default, deserialize_with = "lenient_name")]
    pub server_version: Option<String>,
    /// The server searches titles and message content separately
    /// (`search_scope`); without it the palette sends one mixed search.
    #[serde(default)]
    pub session_search_scope: bool,
    /// The server keeps a session's mute per viewer (`session_mute`,
    /// `app.py:340-346`). Anything but `true`, absent included, is an older
    /// server, which would show the label to every collaborator
    /// (`lib/capabilities.ts:801-802`).
    #[serde(default, deserialize_with = "only_true")]
    pub session_mute: bool,
    /// `GET /v1/sessions/projects` reports each project's `muted`
    /// (`project_mute`).
    #[serde(default, deserialize_with = "only_true")]
    pub project_mute: bool,
    /// The server routes a session's harness and model by itself
    /// (`smart_routing_enabled`, `lib/capabilities.ts:213-222`).
    #[serde(default, deserialize_with = "only_true")]
    pub smart_routing_enabled: bool,
    /// Which routers can answer: the deployment's own (`external`) and the
    /// built-in one (`oss`).
    #[serde(default)]
    pub smart_routing_sources: RoutingSources,
    /// The server's feature flags (`features`, `app.py:4246`).
    #[serde(default)]
    pub features: Features,
    /// The server launches sessions on sandboxes it provisions
    /// (`managed_sandboxes_enabled`, `app.py:4142-4147`); New session offers
    /// them only then (`NewChatDialog.tsx:2827-2831`).
    #[serde(default, deserialize_with = "only_true")]
    pub managed_sandboxes_enabled: bool,
    /// The managed create carries the first message, which the server
    /// delivers once the sandbox is ready (`durable_initial_input`).
    #[serde(default, deserialize_with = "only_true")]
    pub durable_initial_input: bool,
    /// The provider of a single-provider server, `None` when it names none.
    #[serde(default, deserialize_with = "lenient_name")]
    pub sandbox_provider: Option<String>,
    /// Every provider the server offers, one New session row each
    /// (`sandboxProviderOptions`, `lib/capabilities.ts:938-949`).
    #[serde(default, deserialize_with = "lenient_names")]
    pub sandbox_providers: Vec<String>,
    /// What each provider can do, by provider.
    #[serde(default, deserialize_with = "lenient_capabilities")]
    pub sandbox_provider_capabilities: HashMap<String, SandboxCapabilities>,
    /// The client names the sandbox's host before it exists
    /// (`request_managed_sandbox_host_id`, `managedSandboxHost.ts:15-21`).
    #[serde(default, deserialize_with = "only_true")]
    pub request_managed_sandbox_host_id: bool,
    /// How the whole answer compares with the v0.24.0 baseline, filled in by
    /// [`Client::info`](super::Client::info).
    #[serde(skip)]
    pub compatibility: Compatibility,
}

/// One provider's entry in `sandbox_provider_capabilities`.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct SandboxCapabilities {
    /// The sandbox clones several repositories side by side
    /// (`capabilities.ts:157-176`).
    #[serde(default, deserialize_with = "only_true")]
    pub multi_repo: bool,
}

fn lenient_names<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(serde_json::Value::as_str)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

fn lenient_capabilities<'de, D>(
    deserializer: D,
) -> Result<HashMap<String, SandboxCapabilities>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_object()
        .map(|providers| {
            providers
                .iter()
                .filter_map(|(name, entry)| {
                    serde_json::from_value(entry.clone())
                        .ok()
                        .map(|capabilities| (name.clone(), capabilities))
                })
                .collect()
        })
        .unwrap_or_default())
}

/// `features` in `GET /v1/info`: a flag is on only when it is `true`
/// (`isFeatureEnabled`, `lib/capabilities.ts:648-658`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Features {
    /// The server serves the workspace API (`feature_flags.py:323-329`).
    #[serde(default, deserialize_with = "only_true")]
    pub workspace_api_server_access: bool,
}

/// `smart_routing_sources` in `GET /v1/info`.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct RoutingSources {
    #[serde(default, deserialize_with = "only_true")]
    pub external: bool,
    #[serde(default, deserialize_with = "only_true")]
    pub oss: bool,
}

impl RoutingSources {
    pub fn new(external: bool, oss: bool) -> Self {
        Self { external, oss }
    }
}

fn only_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value == serde_json::Value::Bool(true))
}

/// `GET /v1/me`. A single-user server answers `{"user_id":"local","is_admin":true}`,
/// and a header-mode server with no identity `{"user_id":null,"is_admin":false}`,
/// so `is_admin` is required.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Me {
    pub user_id: Option<String>,
    pub is_admin: bool,
}

/// `POST /auth/login` with `issue_refresh`: the access token, its lifetime
/// in seconds, the user, and the refresh grant. The server omits
/// `refresh_token` when it could not issue one.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Login {
    pub token: String,
    pub expires_in: u64,
    pub user: LoginUser,
    pub refresh_token: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct LoginUser {
    pub id: String,
}

/// `POST /oauth/token` with `grant_type=refresh_token`. A v0.24.0 login grant
/// comes back unchanged; a different value replaces the stored one.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tokens {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: Option<String>,
}

/// One page of `GET /v1/sessions`. The server leaves out null fields, so
/// every optional field has a default.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionPage {
    pub data: Vec<SessionRow>,
    #[serde(default)]
    pub last_id: Option<String>,
    #[serde(default)]
    pub has_more: bool,
}

/// A session as the list returns it, holding the fields the sidebar reads.
/// `created_at` and `updated_at` are unix seconds; `owner` is the owner's
/// user id, absent on some servers for the viewer's own sessions.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionRow {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub labels: HashMap<String, String>,
    #[serde(default)]
    pub shared_with_others: Option<bool>,
    #[serde(default)]
    pub agent_name: Option<String>,
    #[serde(default)]
    pub search_snippet: Option<String>,
    #[serde(default)]
    pub permission_level: Option<u8>,
    /// The runner bound to the session, if any.
    #[serde(default)]
    pub runner_id: Option<String>,
    /// The host that launched the session's runner, if one did.
    #[serde(default)]
    pub host_id: Option<String>,
    /// The session this one was forked or spawned from; `None` for a root
    /// session, as a new one is.
    #[serde(default)]
    pub parent_session_id: Option<String>,
    /// Whether the session's runner is connected; absent when not known.
    #[serde(default)]
    pub runner_online: Option<bool>,
    /// Whether the session's host is connected; absent when not known or
    /// when the session has no host (`SessionListItem.host_online`,
    /// `schemas.py:3950`).
    #[serde(default)]
    pub host_online: Option<bool>,
    #[serde(default)]
    pub status: Option<SessionStatus>,
    /// Work that outlives the last turn, such as a background shell.
    #[serde(default)]
    pub background_work_running: Option<bool>,
    /// Approval prompts waiting for the viewer.
    #[serde(default)]
    pub pending_elicitations_count: Option<u32>,
    /// Why a running session waits in its terminal, if it does.
    #[serde(default)]
    pub blocked_on: Option<String>,
    /// The family the session belongs to, if any.
    #[serde(default)]
    pub family: Option<SessionFamily>,
    /// The server's copy of the viewer's last-seen point, in unix seconds;
    /// absent until a client sent one to this server process
    /// (`schemas.py:3914-3964`).
    #[serde(default)]
    pub viewer_last_seen: Option<i64>,
    /// The server's copy of the viewer's unread mark.
    #[serde(default)]
    pub viewer_unread: bool,
    /// The branch the session was created on, if it was; absent when none
    /// was recorded (`schemas.py:3960`).
    #[serde(default)]
    pub git_branch: Option<String>,
}

/// A family of sessions (`SessionFamily`, `schemas.py:2350-2355`), which
/// carries its own pin.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionFamily {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub pinned_at: Option<String>,
}

/// A session's lifecycle status (`SessionListItem.status`, `schemas.py:3942`).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SessionStatus {
    Idle,
    Running,
    Waiting,
    Failed,
    /// A status newer than v0.24.0.
    #[serde(other)]
    Unknown,
}

/// A project folder from `GET /v1/sessions/projects`. `id` is null for a
/// project that exists only as the `omni_project` label of its sessions.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Project {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub muted: bool,
}

/// A project as `GET`, `POST` and `PATCH /v1/projects` answer it
/// (`routes/projects.py:43-56`): its `config` holds every stored default,
/// and a `PATCH` replaces it whole. A missing or `null` config is empty, as
/// the official client reads it (`config ?? {}`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    #[serde(default, deserialize_with = "config_or_empty")]
    pub config: serde_json::Map<String, serde_json::Value>,
}

impl ProjectRecord {
    /// The project as `GET /v1/sessions/projects` lists it: muted only by a
    /// `muted` that is `true` (`schemas.py:6496-6515`).
    pub fn summary(&self) -> Project {
        Project {
            id: Some(self.id.clone()),
            name: self.name.clone(),
            icon: self
                .config
                .get("icon")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            muted: self.config.get("muted") == Some(&serde_json::Value::Bool(true)),
        }
    }
}

fn config_or_empty<'de, D>(
    deserializer: D,
) -> Result<serde_json::Map<String, serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(
        match Option::<serde_json::Value>::deserialize(deserializer)? {
            Some(serde_json::Value::Object(config)) => config,
            _ => serde_json::Map::new(),
        },
    )
}

/// The `{"error": {"code": "...", "message": "..."}}` body the v1 API sends
/// with a rejected request, such as a 400 `stale_cursor`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct ApiErrorBody {
    pub error: ApiErrorDetail,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct ApiErrorDetail {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

/// `POST /auth/native-token`: the access token and its lifetime in seconds,
/// and the refresh grant, which the server omits when it could not issue one.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct NativeToken {
    pub token: String,
    pub expires_in: u64,
    pub refresh_token: Option<String>,
}

/// The `{"error": "..."}` body of a rejected login or refresh.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct ErrorBody {
    pub error: String,
}

/// `GET /v1/sessions/{id}`: the session and its newest 100 committed items,
/// oldest first (`orchestration.py:15411-15425`). Only the fields the
/// transcript reads.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct SessionSnapshot {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub status: Option<SessionStatus>,
    /// Unix seconds.
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub labels: HashMap<String, String>,
    /// The agent's name, which names the agent in a turn's failure.
    #[serde(default)]
    pub agent_name: Option<String>,
    /// The session that delegated to this one, for a sub-agent.
    #[serde(default)]
    pub parent_session_id: Option<String>,
    /// A sub-agent's name as its parent gave it.
    #[serde(default)]
    pub sub_agent_name: Option<String>,
    /// The response a running session is working on.
    #[serde(default)]
    pub active_response_id: Option<String>,
    /// The session's working directory on its host.
    #[serde(default)]
    pub workspace: Option<String>,
    /// The worktree branch the session was created on, if it was.
    #[serde(default)]
    pub git_branch: Option<String>,
    /// The model the session's agent runs.
    #[serde(default)]
    pub llm_model: Option<String>,
    /// The model the viewer asked for, which the next turn takes; `None`
    /// keeps the agent's own.
    #[serde(default)]
    pub model_override: Option<String>,
    /// The models the session's harness offers to switch to, in the
    /// server's order; empty when it offers none
    /// (`_fetch_model_options`, `orchestration.py:14876-14990`).
    #[serde(default)]
    pub model_options: Vec<ModelOption>,
    /// The host the session is bound to, and whether it is connected now.
    #[serde(default)]
    pub host_id: Option<String>,
    #[serde(default)]
    pub host_online: Option<bool>,
    /// Whether the session's runner is connected; absent when not known.
    #[serde(default)]
    pub runner_online: Option<bool>,
    /// The viewer's access to the session: read 1, edit 2, manage 3,
    /// owner 4 (`server/auth.py:154-157`).
    #[serde(default)]
    pub permission_level: Option<u8>,
    #[serde(default)]
    pub items: Vec<SnapshotItem>,
    /// The elicitations waiting for an answer, each a whole
    /// `response.elicitation_request` event (`chatStore.ts:5393-5400`).
    #[serde(default)]
    pub pending_elicitations: Vec<serde_json::Value>,
    /// Where the launch of the session's managed sandbox stands, until it
    /// is ready; a failed launch keeps its status (`helpers.py:5946-5951`).
    #[serde(default)]
    pub sandbox_status: Option<SandboxStatus>,
    /// The first messages the server holds until the sandbox is ready.
    #[serde(default)]
    pub pending_inputs: Vec<StartupInput>,
    /// The held messages the server could not deliver.
    #[serde(default)]
    pub failed_inputs: Vec<StartupInput>,
}

/// A managed sandbox's launch stage (`SandboxStatus`, `schemas.py:2234-2274`):
/// `provisioning`, `action_required`, `cloning`, `starting`, `connecting`,
/// `ready` or `failed`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct SandboxStatus {
    pub stage: String,
    /// Why the launch failed, for `failed`.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
}

impl SandboxStatus {
    pub fn new(stage: &str, error: Option<&str>) -> Self {
        Self {
            stage: stage.to_owned(),
            error: error.map(str::to_owned),
            provider: None,
        }
    }

    pub fn failed(&self) -> bool {
        self.stage == "failed"
    }
}

/// A first message the server holds for a managed sandbox, or could not
/// deliver (`PendingInput`): its attachments, then its text.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct StartupInput {
    #[serde(default)]
    pub pending_id: String,
    #[serde(default)]
    pub content: Vec<serde_json::Value>,
}

impl StartupInput {
    pub fn new(pending_id: &str, text: &str, files: &[&str]) -> Self {
        let mut content: Vec<serde_json::Value> = files
            .iter()
            .map(|name| serde_json::json!({"type": "input_file", "filename": name}))
            .collect();
        content.push(serde_json::json!({"type": "input_text", "text": text}));
        Self {
            pending_id: pending_id.to_owned(),
            content,
        }
    }

    /// The message's text blocks, one after another.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter(|block| block["type"] == "input_text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The names of its attachments.
    pub fn files(&self) -> Vec<String> {
        self.content
            .iter()
            .filter(|block| block["type"] == "input_file" || block["type"] == "input_image")
            .map(|block| block["filename"].as_str().unwrap_or_default().to_owned())
            .collect()
    }
}

/// One block of a message's content, in the order the official composer
/// sends them: the attachments, then the text (`chatStore.ts:3314-3317`).
/// An attachment is named by the id its upload returned, an image as
/// `input_image` and anything else as `input_file` (`chatStore.ts:2112-2114`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputBlock {
    InputText { text: String },
    InputImage { file_id: String, filename: String },
    InputFile { file_id: String, filename: String },
}

/// `POST /v1/sessions/{id}/resources/files`' answer to an upload
/// (`201`, a `session.resource`, `routes_resources.py:2237-2262`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct UploadedFile {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub metadata: UploadedFileMetadata,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct UploadedFileMetadata {
    #[serde(default)]
    pub filename: Option<String>,
}

impl UploadedFile {
    /// The name the server stored the file under, which a recompressed
    /// image changes (`photo.png` to `photo.jpg`), as the official client
    /// reads it (`filesApi.ts:38-52`).
    pub fn filename(&self) -> &str {
        self.metadata
            .filename
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.name)
    }
}

/// `POST /v1/sessions/{id}/events`' answer to a message the server took
/// (`202 {"queued": true, "item_id": …}`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct PostedEvent {
    #[serde(default)]
    pub queued: bool,
    #[serde(default)]
    pub item_id: Option<String>,
    /// A policy refused the message: the server kept nothing.
    #[serde(default)]
    pub denied: bool,
}

/// One item of a snapshot. The snapshot nests each item's type-specific
/// fields under `data` (`{id, type, status, response_id, created_at,
/// data}`), where the item list (`GET /v1/sessions/{id}/items`) sends them
/// flat; the web client flattens it with `{...rest, ...data}`
/// (`sessionsApi.ts:1822-1830`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct SnapshotItem {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub response_id: Option<String>,
    /// Unix seconds.
    #[serde(default)]
    pub created_at: Option<f64>,
    #[serde(default)]
    pub data: serde_json::Value,
}

/// One page of a session's committed items (`GET /v1/sessions/{id}/items`,
/// `routes_items.py:175-240`): each item flat, its type-specific fields
/// beside its id, in the order asked for. `last_id` is the cursor of the
/// next page in that order, and `has_more` says whether one is left.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct ItemPage {
    #[serde(default)]
    pub data: Vec<serde_json::Value>,
    #[serde(default)]
    pub first_id: Option<String>,
    #[serde(default)]
    pub last_id: Option<String>,
    #[serde(default)]
    pub has_more: bool,
}

/// One page of `GET /v1/agents`, the agents a session can start with
/// (`routes/agents.py`; `fetchAgentCatalog`, `useAvailableAgents.ts:166-186`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentPage {
    #[serde(default)]
    pub data: Vec<Agent>,
    #[serde(default)]
    pub last_id: Option<String>,
    #[serde(default)]
    pub has_more: bool,
    /// Packaged agents the deployment hides from pickers.
    #[serde(default)]
    pub suppressed_agent_names: Vec<String>,
}

/// An agent as `GET /v1/agents` lists it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Agent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Whether the server ships it; `None` on servers that do not say.
    #[serde(default)]
    pub builtin: Option<bool>,
}

impl Agent {
    pub fn new(id: &str, name: &str, harness: Option<&str>, builtin: Option<bool>) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            harness: harness.map(str::to_owned),
            description: None,
            builtin,
        }
    }
}

/// `GET /health?session_ids=`: each listed session's liveness
/// (`app.py:3888-3957`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Health {
    #[serde(default)]
    pub sessions: HashMap<String, Liveness>,
}

/// One session's liveness in [`Health`]: whether its host is connected,
/// `None` when it has no host.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Liveness {
    #[serde(default)]
    pub host_online: Option<bool>,
}

/// `GET /v1/hosts`: the hosts the viewer can start sessions on.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostList {
    #[serde(default)]
    pub hosts: Vec<Host>,
}

/// A host as `GET /v1/hosts` lists it, most recently updated first.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct Host {
    pub host_id: String,
    pub name: String,
    /// `online` or `offline`.
    #[serde(default)]
    pub status: String,
    /// Set on a managed sandbox host, which New session does not offer.
    #[serde(default)]
    pub sandbox_provider: Option<String>,
    /// Each harness the host knows and how ready it is: `true`, `false`, or
    /// a reason such as `"needs-auth"` (`hooks/useHosts.ts:15-52`).
    #[serde(default, deserialize_with = "null_as_empty")]
    pub configured_harnesses: std::collections::BTreeMap<String, serde_json::Value>,
    /// Whether each harness reaches its models through the gateway the
    /// deployment's router answers for; a managed sandbox host sends `null`.
    #[serde(default, deserialize_with = "null_as_empty")]
    pub gateway_inference: std::collections::BTreeMap<String, serde_json::Value>,
}

fn null_as_empty<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

impl Host {
    pub fn new(host_id: &str, name: &str, online: bool) -> Self {
        Self {
            host_id: host_id.to_owned(),
            name: name.to_owned(),
            status: if online { "online" } else { "offline" }.to_owned(),
            sandbox_provider: None,
            configured_harnesses: Default::default(),
            gateway_inference: Default::default(),
        }
    }

    pub fn is_online(&self) -> bool {
        self.status == "online"
    }
}

/// A model a session's harness offers (`NativeModelOption`,
/// `schemas.py:334-346`), written in camelCase on the wire.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelOption {
    pub id: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, rename = "displayName")]
    pub display_name: Option<String>,
    /// The harness runs this one when no model is picked. The server sends
    /// `null` for every other model.
    #[serde(default, rename = "isDefault", deserialize_with = "only_true")]
    pub is_default: bool,
    /// The efforts the model takes, in the catalog's order
    /// (`NativeReasoningEffortOption`, `schemas.py:325-331`).
    #[serde(
        default,
        rename = "supportedReasoningEfforts",
        deserialize_with = "reasoning_efforts"
    )]
    pub efforts: Vec<String>,
}

fn reasoning_efforts<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    let rows = Option::<Vec<serde_json::Value>>::deserialize(deserializer)?.unwrap_or_default();
    Ok(rows
        .iter()
        .filter_map(|row| row["reasoningEffort"].as_str())
        .filter(|effort| !effort.is_empty())
        .map(str::to_owned)
        .collect())
}

impl ModelOption {
    pub fn new(id: &str, display_name: Option<&str>) -> Self {
        Self {
            id: id.to_owned(),
            model: None,
            display_name: display_name.map(str::to_owned),
            is_default: false,
            efforts: Vec::new(),
        }
    }

    /// The name a row shows: the display name, else the model, else the id
    /// (`nativeModelLabel`, `hooks/useSessionModelLabel.ts:24-36`).
    pub fn label(&self) -> &str {
        [self.display_name.as_deref(), self.model.as_deref()]
            .into_iter()
            .flatten()
            .find(|label| !label.is_empty())
            .unwrap_or(&self.id)
    }
}

/// One worktree of a repository as its host lists it
/// (`GET /v1/hosts/{id}/worktrees`, `hooks/useHostWorktrees.ts:12-33`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostWorktree {
    pub path: String,
    /// The checked-out branch; `None` on a detached HEAD.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub is_main: bool,
    #[serde(default)]
    pub detached: bool,
    /// Unix seconds of the worktree's HEAD commit.
    #[serde(default)]
    pub updated_at: Option<i64>,
}

impl HostWorktree {
    pub fn new(path: &str, branch: Option<&str>, is_main: bool) -> Self {
        Self {
            path: path.to_owned(),
            branch: branch.map(str::to_owned),
            is_main,
            detached: branch.is_none(),
            updated_at: None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct HostWorktreeList {
    #[serde(default)]
    pub data: Vec<HostWorktree>,
}

/// The worktree a session is created with (`SessionGitOptions`,
/// `schemas.py:1550-1610`): a new branch from an optional base, a fresh
/// worktree for a branch that exists, or a worktree already on the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitStart {
    NewBranch { name: String, base: Option<String> },
    ExistingBranch { name: String },
    ExistingWorktree { branch: String },
}

impl GitStart {
    /// The branch the session's worktree is on.
    pub fn branch(&self) -> &str {
        match self {
            Self::NewBranch { name, .. } | Self::ExistingBranch { name } => name,
            Self::ExistingWorktree { branch } => branch,
        }
    }

    /// The request's `git` object; a blank base is left out.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::NewBranch { name, base } => match base.as_deref().map(str::trim) {
                Some(base) if !base.is_empty() => {
                    serde_json::json!({ "branch_name": name, "base_branch": base })
                }
                _ => serde_json::json!({ "branch_name": name }),
            },
            Self::ExistingBranch { name } => {
                serde_json::json!({ "branch_name": name, "existing_branch": true })
            }
            Self::ExistingWorktree { branch } => {
                serde_json::json!({ "branch_name": branch, "existing_worktree": true })
            }
        }
    }
}

/// One page of a host directory (`GET /v1/hosts/{id}/filesystem[/<path>]`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct DirectoryPage {
    #[serde(default)]
    pub data: Vec<DirectoryEntry>,
    #[serde(default)]
    pub has_more: bool,
}

/// One entry of a host directory, with its absolute path on the host.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[non_exhaustive]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
    /// `directory`, `file` or `other`.
    #[serde(rename = "type", default)]
    pub kind: String,
    /// Unix seconds.
    #[serde(default)]
    pub modified_at: f64,
}

impl DirectoryEntry {
    pub fn new(name: &str, path: &str, directory: bool, modified_at: f64) -> Self {
        Self {
            name: name.to_owned(),
            path: path.to_owned(),
            kind: if directory { "directory" } else { "file" }.to_owned(),
            modified_at,
        }
    }

    pub fn is_directory(&self) -> bool {
        self.kind == "directory"
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionPage, SessionSnapshot, SessionStatus};

    #[test]
    fn a_snapshot_reads_the_models_the_server_marks_with_a_null_default() {
        let captured = include_str!(
            "../../tests/fixtures/v0.24.0/session_snapshot_claude_terminal_running.http"
        );
        let body = &captured[captured.find("\n{").expect("a JSON body") + 1..];
        let snapshot: SessionSnapshot = serde_json::from_str(body).expect("a session snapshot");
        let defaults: Vec<_> = snapshot
            .model_options
            .iter()
            .map(|option| (option.id.as_str(), option.is_default))
            .collect();
        assert_eq!(
            defaults,
            [
                ("sonnet", true),
                ("fable", false),
                ("opus", false),
                ("haiku", false),
            ]
        );
    }

    #[test]
    fn a_listed_row_names_what_its_session_waits_for_in_the_terminal() {
        let captured = include_str!(
            "../../tests/fixtures/v0.24.0/sessions_list_external_status_permission_prompt.http"
        );
        let body = &captured[captured.find("\n{").expect("a JSON body") + 1..];
        let page: SessionPage = serde_json::from_str(body).expect("a session page");
        let parked: Vec<_> = page
            .data
            .iter()
            .map(|row| (row.status, row.blocked_on.as_deref()))
            .collect();
        assert_eq!(
            parked,
            [
                (Some(SessionStatus::Running), Some("permission prompt")),
                (Some(SessionStatus::Idle), None),
                (Some(SessionStatus::Idle), None),
            ]
        );
    }
}

/// One harness of `GET /v1/harnesses`: its id and the name pickers show.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessInfo {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
}

impl HarnessInfo {
    pub fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: Some(label.to_owned()),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub(crate) struct HarnessList {
    #[serde(default)]
    pub data: Vec<HarnessInfo>,
}

/// `GET /v1/hosts/{host}/harnesses/{harness}/model-options`: the models a
/// harness on a host offers before launch (`HostModelOptionsResponse`,
/// `routes/hosts.py:809-820`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostModelOptions {
    #[serde(default)]
    pub models: Vec<ModelOption>,
    #[serde(default)]
    pub error: Option<String>,
}

/// What New session asks the create to run besides the agent: the wrapper
/// labels of a harness, a model, the harness, and Smart Routing
/// (`NewChatDialog.tsx:6674-6772`). Every field left unset is omitted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreateSetup {
    pub labels: Vec<(String, String)>,
    pub model_override: Option<String>,
    pub harness_override: Option<String>,
    /// `cost_control_mode_override: "on"`.
    pub routing: bool,
    /// The first prompt, which the router reads to choose.
    pub smart_routing_message: Option<String>,
    pub reasoning_effort: Option<String>,
}

impl CreateSetup {
    pub fn apply(&self, body: &mut serde_json::Value) {
        for (key, value) in &self.labels {
            body["labels"][key] = serde_json::Value::String(value.clone());
        }
        if let Some(model) = &self.model_override {
            body["model_override"] = model.clone().into();
        }
        if let Some(harness) = &self.harness_override {
            body["harness_override"] = harness.clone().into();
        }
        if self.routing {
            body["cost_control_mode_override"] = "on".into();
        }
        if let Some(message) = &self.smart_routing_message {
            body["smart_routing_message"] = message.clone().into();
        }
        if let Some(effort) = &self.reasoning_effort {
            body["reasoning_effort"] = effort.clone().into();
        }
    }
}
