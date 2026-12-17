use std::collections::HashMap;
use std::io::ErrorKind;
use std::time::Duration;

use serde::Deserialize as _;
use serde::de::DeserializeOwned;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use super::elicitation::Verdict;
use super::wire::{
    AgentPage, ApiErrorBody, CreateSetup, DirectoryEntry, DirectoryPage, ErrorBody, GitStart,
    HarnessInfo, HarnessList, Health, Host, HostList, HostModelOptions, HostWorktree,
    HostWorktreeList, Info, InputBlock, ItemPage, Login, Manifest, Me, ModelOption, NativeToken,
    PostedEvent, Project, ProjectRecord, SessionPage, SessionRow, SessionSnapshot, Tokens,
    UploadedFile,
};
use super::{ServerUrl, SessionsQuery};
use crate::compatibility::Compatibility;

/// How long one request may take, as the official shell waits for the
/// server's document (`serverResponseTimeoutMs`, main.js:779).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the manifest may take, as the official desktop waits for it
/// (`MANIFEST_FETCH_TIMEOUT_MS`, url.js:452).
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Tells the server this client sends the message again once its offline
/// host is back (`HOST_OFFLINE_HOLD_HEADER`, `sessionsApi.ts:1838`).
const HOLD_WHEN_HOST_OFFLINE: &str = "x-omnigent-hold-when-host-offline";

/// How long a send may take. The server waits about 30 s for the session's
/// runner before it refuses with `runner_unavailable`, and the official
/// client sets no limit of its own, so a send outlasts that wait.
const SEND_TIMEOUT: Duration = Duration::from_secs(120);

/// How long a create may take. The server starts the session's runner
/// before it answers, and the official client sets no limit of its own
/// (`createSession`, `lib/sessionsApi.ts:690`), so a create gets a
/// send's time.
const CREATE_TIMEOUT: Duration = SEND_TIMEOUT;

/// How long one upload may take. An image may be 50 MB (`attachments.ts:28-33`)
/// and the official client sets no limit, so an upload gets more time than
/// a read.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// The label that mutes a session for the viewer (`MUTED_LABEL_KEY`,
/// `lib/sessionMute.ts`).
pub const MUTED_LABEL: &str = "omnigent.muted";
/// The label that ties a created session to the attempt that asked for it
/// (`CLIENT_CREATE_TOKEN_LABEL`, `lib/tempConversationId.ts`).
pub const CLIENT_CREATE_TOKEN_LABEL: &str = "omnigent.client_create_token";

/// Where a server publishes its manifest, at the origin root (url.js:485-493).
pub const MANIFEST_PATH: &str = "/.well-known/omnigent.json";

/// A blocking client for one server. It sends no cookie, Origin or identity
/// header. An accounts-mode server gets the access token as a bearer, and
/// never the `ap_session` cookie, which the server would read first.
#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    base: ServerUrl,
    bearer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestError {
    /// The request never got an HTTP answer.
    Unreachable(Unreachable),
    /// The server answered with a status of 300 or more, as `"502 Bad Gateway"`.
    Status(String),
    /// A 401: the server did not accept the bearer, or needs one.
    Unauthorized,
    /// A 2xx answer whose body is not the v0.24.0 shape.
    UnexpectedBody,
    /// The server refused the request with a v1 API error body, such as a
    /// 400 `stale_cursor`.
    Api(ApiError),
}

/// A `{"error": {"code", "message"}}` answer, with its status as the
/// official app shows it (`400 Bad Request`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub status: String,
    pub code: String,
    pub message: String,
}

impl RequestError {
    /// Whether the server answered 404: what it asked for does not exist,
    /// or is not the viewer's to see.
    pub fn is_not_found(&self) -> bool {
        match self {
            Self::Status(status) | Self::Api(ApiError { status, .. }) => status.starts_with("404 "),
            _ => false,
        }
    }
}

impl ApiError {
    /// The code of a cursor whose session was deleted: the official list
    /// restarts without it (`hooks/useScopeCache.ts`).
    pub const STALE_CURSOR: &str = "stale_cursor";
}

/// Why `GET /.well-known/omnigent.json` gave no manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// The server answered, but not with a v1 manifest: a 404, a redirect,
    /// a body that is not JSON or not a manifest, or `manifest_version`
    /// below 1. The official desktop reads all of these as "no manifest"
    /// (url.js:455-531).
    Missing,
    /// No answer, or an error status other than 404.
    Request(RequestError),
}

/// Why `POST /auth/login` did not sign in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginError {
    /// A 401, with the server's own message. v0.24.0 sends the same
    /// "invalid username or password" for a wrong password and an unknown user.
    Rejected(String),
    Request(RequestError),
}

/// Why `POST /oauth/token` did not renew the access token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshError {
    /// The grant is dead and must be discarded: `invalid_grant` (revoked,
    /// password changed, unknown) or a server without the endpoint.
    Ended,
    /// `expired_token`: the grant passed its 30-day limit.
    Expired,
    /// No answer: the server could not be reached. The grant stays.
    Transient(RequestError),
    /// An answer that says nothing about the grant, such as a 5xx or a 400
    /// without a grant error. The grant stays, but asking again may not help.
    Failed(RequestError),
}

/// Why `POST /auth/native-token` did not trade the browser's code for tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeTokenError {
    /// The server answered, but not with tokens: any status but 200, as
    /// `"400 Bad Request"`, or a 200 without a token. The code is spent
    /// either way.
    Rejected(String),
    /// No answer.
    Request(RequestError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unreachable {
    Refused,
    HostNotFound,
    TimedOut,
    Tls(String),
    Other(String),
}

impl Client {
    pub fn new(base: ServerUrl) -> Self {
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .tls_config(tls)
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), LookupResolver);
        Self {
            agent,
            base,
            bearer: None,
        }
    }

    /// The same client sending `Authorization: Bearer <token>`.
    pub fn with_bearer(&self, token: impl Into<String>) -> Self {
        Self {
            bearer: Some(token.into()),
            ..self.clone()
        }
    }

    pub fn base(&self) -> &ServerUrl {
        &self.base
    }

    pub(crate) fn bearer(&self) -> Option<&str> {
        self.bearer.as_deref()
    }

    /// `GET /v1/info`, with how it compares with the v0.24.0 baseline.
    pub fn info(&self) -> Result<Info, RequestError> {
        let body: serde_json::Value = self.get_json("v1/info")?;
        let mut info = Info::deserialize(&body).map_err(|_| RequestError::UnexpectedBody)?;
        info.compatibility = Compatibility::of(&body);
        Ok(info)
    }

    /// The server's manifest, fetched without following redirects, as the
    /// official desktop fetches it (url.js:497-505).
    pub fn manifest(&self) -> Result<Manifest, ManifestError> {
        let response = self
            .agent
            .get(self.base.join(MANIFEST_PATH))
            .header("accept", "application/json")
            .config()
            .timeout_global(Some(MANIFEST_TIMEOUT))
            .build()
            .call()
            .map_err(|error| ManifestError::Request(request_error(error)))?;
        let status = response.status().as_u16();
        match status {
            200..=299 => {}
            300..=399 | 404 => return Err(ManifestError::Missing),
            _ => return Err(ManifestError::Request(status_error(status))),
        }
        let json = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().contains("json"));
        if !json {
            return Err(ManifestError::Missing);
        }
        match read_json::<Manifest>(response) {
            Ok(manifest) if manifest.manifest_version >= 1. => Ok(manifest),
            Ok(_) | Err(RequestError::UnexpectedBody) => Err(ManifestError::Missing),
            Err(error) => Err(ManifestError::Request(error)),
        }
    }

    pub fn me(&self) -> Result<Me, RequestError> {
        self.get_json("v1/me")
    }

    /// One page of sessions.
    pub fn sessions(&self, query: &SessionsQuery) -> Result<SessionPage, RequestError> {
        self.get_json(&query.target())
    }

    /// The session `id` without its items or usage, as the official chat
    /// opens a session before it reads the items page by page
    /// (`getSessionSlim`, `sessionsApi.ts:1618-1636`; `include_items=false`
    /// returns `items=[]`, `routes_core.py:2590-2595`). Liveness stays: the
    /// composer reads the host's from it.
    pub fn session_slim(&self, id: &str) -> Result<SessionSnapshot, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        self.get_json(&format!(
            "v1/sessions/{id}?include_items=false&include_usage=false"
        ))
    }

    /// The sub-agents under the session `id`, down to `max_depth` levels,
    /// each with its own parent and depth (`GET
    /// /v1/sessions/{id}/child_sessions?descendants=true`,
    /// `routes_items.py:301-412`), as one list page of rows.
    pub fn child_sessions(&self, id: &str, max_depth: usize) -> Result<ItemPage, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        self.get_json(&format!(
            "v1/sessions/{id}/child_sessions?descendants=true&max_depth={max_depth}&limit=1000"
        ))
    }

    /// The changed files of the session `id`'s environment `env`
    /// (`GET /v1/sessions/{id}/resources/environments/{env}/changes`,
    /// `routes_resources.py:3331-3366`).
    pub fn changed_files(&self, id: &str, env: &str) -> Result<ItemPage, RequestError> {
        self.get_json(&format!(
            "v1/sessions/{}/resources/environments/{}/changes",
            segment(id),
            segment(env)
        ))
    }

    /// One unary call of the session `id`'s workspace API
    /// (`POST /v1/sessions/{id}/workspace/{service}/{method}`,
    /// `routes_resources.py:3086-3197`), in Connect's JSON form. A Connect
    /// refusal reads as [`RequestError::Api`] with its Connect code; the
    /// route's own refusals (`404` with the API off) with their `detail`.
    pub fn workspace_call(
        &self,
        id: &str,
        method: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, RequestError> {
        let mut request = self
            .agent
            .post(self.base.join(&workspace_path(id, method)))
            .header("content-type", "application/json")
            .header("connect-protocol-version", "1");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request
            .send(body.to_string().as_bytes())
            .map_err(request_error)?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(WORKSPACE_LIMIT)
            .read_to_string()
            .map_err(request_error)?;
        match status {
            200..=299 => serde_json::from_str(&text).map_err(|_| RequestError::UnexpectedBody),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(workspace_refusal(status, &text)),
        }
    }

    /// A streamed read of the session `id`'s workspace API (`ReadFile`,
    /// `ReadBaseFile`): the file's bytes, at most `limit` of them, and
    /// whether the file holds more.
    pub fn workspace_read(
        &self,
        id: &str,
        method: &str,
        body: &serde_json::Value,
        limit: usize,
    ) -> Result<WorkspaceRead, RequestError> {
        let mut request = self
            .agent
            .post(self.base.join(&workspace_path(id, method)))
            .header("content-type", "application/connect+json")
            .header("connect-protocol-version", "1");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request
            .send(&envelope(body.to_string().as_bytes())[..])
            .map_err(request_error)?;
        let status = response.status().as_u16();
        let raw = response
            .body_mut()
            .with_config()
            .limit(limit as u64 * 2 + WORKSPACE_LIMIT)
            .read_to_vec()
            .map_err(request_error)?;
        match status {
            200..=299 => read_envelopes(&raw, limit),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(workspace_refusal(status, &String::from_utf8_lossy(&raw))),
        }
    }

    /// The file `path` of the session `id`'s environment `env` before and
    /// after its change (`GET …/environments/{env}/diff/{path}`,
    /// `routes_resources.py:3368-3402`); `None` when the answer is longer
    /// than `limit` bytes.
    pub fn file_diff(
        &self,
        id: &str,
        env: &str,
        path: &str,
        limit: u64,
    ) -> Result<Option<serde_json::Value>, RequestError> {
        let path = path.split('/').map(segment).collect::<Vec<_>>().join("/");
        let mut request = self
            .agent
            .get(self.base.join(&format!(
                "v1/sessions/{}/resources/environments/{}/diff/{path}",
                segment(id),
                segment(env)
            )))
            .header("accept", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => match response
                .body_mut()
                .with_config()
                .limit(limit)
                .read_to_string()
            {
                Ok(text) => serde_json::from_str(&text)
                    .map(Some)
                    .map_err(|_| RequestError::UnexpectedBody),
                Err(ureq::Error::BodyExceedsLimit(_)) => Ok(None),
                Err(error) => Err(request_error(error)),
            },
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(api_error(status, response).unwrap_or_else(|| status_error(status))),
        }
    }

    /// The newest `limit` items of the session `id` older than the item
    /// `after`, or the newest of all without it, newest first
    /// (`fetchSessionItemsPage`, `sessionsApi.ts:1725-1736`: within a
    /// descending scan, "older than the cursor" is `after` it).
    pub fn session_items(
        &self,
        id: &str,
        limit: usize,
        after: Option<&str>,
    ) -> Result<ItemPage, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("limit", &limit.to_string());
        query.append_pair("order", "desc");
        if let Some(after) = after {
            query.append_pair("after", after);
        }
        self.get_json(&format!("v1/sessions/{id}/items?{}", query.finish()))
    }

    /// `GET /v1/sessions/{id}`, without its items, usage or liveness: the
    /// cheapest read of one session (`routes_core.py:2564-2620`).
    pub fn session(&self, id: &str) -> Result<SessionRow, RequestError> {
        self.get_json(&format!(
            "v1/sessions/{id}?include_items=false&include_liveness=false&include_live_status=false&include_usage=false"
        ))
    }

    /// Sends the viewer's message, `content`, to the existing session `id`,
    /// as the official composer does (`postEvent`, `sessionsApi.ts:1847-1886`;
    /// `chatStore.ts:3362-3374`): a `message` event whose `stable_id` lets
    /// the server tell a resend of the same message apart, and the header
    /// that asks the server to hold it while the host is offline. The
    /// server answers `202` once it has taken the message; as the official
    /// client (`res.ok`), any 2xx counts, and an answer whose body is not
    /// the expected JSON fails the send, as the official `res.json()` does.
    pub fn send_message(
        &self,
        id: &str,
        content: &[InputBlock],
        stable_id: &str,
    ) -> Result<PostedEvent, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let body = serde_json::json!({
            "type": "message",
            "data": {
                "role": "user",
                "content": content,
                "stable_id": stable_id,
            },
        });
        let mut request = self
            .post(&format!("v1/sessions/{id}/events"))
            .config()
            .timeout_global(Some(SEND_TIMEOUT))
            .build()
            .header("content-type", "application/json")
            .header(HOLD_WHEN_HOST_OFFLINE, "on");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.send(body.to_string()).map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => read_json(response),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                Err(refusal_in(status, &text).unwrap_or_else(|| status_error(status)))
            }
        }
    }

    /// Stops the session `id`'s runner, as the official row menu does
    /// (`stopSession`, `sessionsApi.ts:1936-1938`): a `stop_session` event
    /// with empty data. Only the owner may send it. The server answers `202`
    /// once the runner is stopped, and refuses with `503 runner_unavailable`
    /// when the stop did not land (`routes_events.py:2296-2465`). As the
    /// official client (`postEvent`), any 2xx with a JSON body counts.
    pub fn stop_session(&self, id: &str) -> Result<(), RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let body = serde_json::json!({"type": "stop_session", "data": {}});
        let mut request = self
            .post(&format!("v1/sessions/{id}/events"))
            .config()
            .timeout_global(Some(SEND_TIMEOUT))
            .build()
            .header("content-type", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.send(body.to_string()).map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => read_json::<PostedEvent>(response).map(|_| ()),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                Err(refusal_in(status, &text).unwrap_or_else(|| status_error(status)))
            }
        }
    }

    /// Asks the session `id` to interrupt its current turn, as the official
    /// main chat does (`interrupt`, `sessionsApi.ts:1922-1927`;
    /// `chatStore.ts:3906-3912`): an `interrupt` event with no response id,
    /// which only a Codex side chat needs (`routes_events.py:2205-2248`).
    /// The server answers `202 {"queued": false}` even when the turn could
    /// not be reached, so the answer is no proof the turn stopped.
    pub fn interrupt(&self, id: &str) -> Result<PostedEvent, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        self.post_json(
            &format!("v1/sessions/{id}/events"),
            &serde_json::json!({"type": "interrupt", "data": {}}),
        )
    }

    /// Asks the session `id` to come back after its harness stopped, as the
    /// official terminal's Resume session does (`MainTerminalView.tsx:588-597`): a
    /// `retry_session` event with empty data. The server answers `202` with
    /// how it recovered (`runner_relaunched` or `native_terminal_ready`).
    pub fn retry_session(&self, id: &str) -> Result<(), RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        self.post_json::<serde_json::Value>(
            &format!("v1/sessions/{id}/events"),
            &serde_json::json!({"type": "retry_session", "data": {}}),
        )
        .map(|_| ())
    }

    /// Uploads one file to the session `id`, as the official composer does
    /// before it sends the message that names it (`uploadFile`,
    /// `filesApi.ts:17-53`): a `multipart/form-data` body with one part,
    /// `file`, carrying the file's name and type. No Origin header goes with
    /// it: the route refuses an untrusted Origin and lets an absent one
    /// through (`require_trusted_origin`). The server answers `201`; as the
    /// official client (`res.ok`), any 2xx counts, if it names the stored
    /// file's id, without which no message can refer to it.
    pub fn upload_file(
        &self,
        id: &str,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> Result<UploadedFile, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let boundary = multipart_boundary();
        let body = multipart_file(&boundary, filename, content_type, bytes);
        let mut request = self
            .post(&format!("v1/sessions/{id}/resources/files"))
            .config()
            .timeout_global(Some(UPLOAD_TIMEOUT))
            .build()
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            );
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.send(&body[..]).map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => match read_json::<UploadedFile>(response)? {
                file if file.id.is_empty() => Err(RequestError::UnexpectedBody),
                file => Ok(file),
            },
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                Err(refusal_in(status, &text).unwrap_or_else(|| status_error(status)))
            }
        }
    }

    /// The stored file `file_id` of the session `id` and its content type
    /// (`GET /v1/sessions/{id}/resources/files/{file_id}/content`, as the
    /// official `SessionImage` reads a sent image). A file over `limit`
    /// bytes is [`RequestError::UnexpectedBody`].
    pub fn file_content(
        &self,
        id: &str,
        file_id: &str,
        limit: u64,
    ) -> Result<(String, Vec<u8>), RequestError> {
        let mut request = self.agent.get(self.base.join(&format!(
            "v1/sessions/{}/resources/files/{}/content",
            segment(id),
            segment(file_id)
        )));
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => {
                let kind = response
                    .headers()
                    .get("content-type")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                match response.body_mut().with_config().limit(limit).read_to_vec() {
                    Ok(bytes) => Ok((kind, bytes)),
                    Err(ureq::Error::BodyExceedsLimit(_)) => Err(RequestError::UnexpectedBody),
                    Err(error) => Err(request_error(error)),
                }
            }
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(status_error(status)),
        }
    }

    /// Mutes or unmutes the session `id` for the viewer alone, through its
    /// `omnigent.muted` label: `"1"` mutes it, `""` removes the mute
    /// (`routes_core.py:3858-3864, 4072-4073`). The answer is the session as
    /// the server now has it.
    pub fn set_session_muted(&self, id: &str, muted: bool) -> Result<SessionRow, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let value = if muted { "1" } else { "" };
        let body = serde_json::json!({ "labels": { MUTED_LABEL: value } });
        self.patch_json(&format!("v1/sessions/{id}"), &body)
    }

    /// Asks the session `id` to run `model` from its next turn on
    /// (`PATCH /v1/sessions/{id}` with `model_override`, `sessionsApi.ts:1438-1514`).
    /// The answer is the session as the server now has it: the override is
    /// taken, while `llm_model` still names the model that ran last
    /// (`routes_core.py:4588-4613`). A refusal carries the server's own
    /// reason, such as an `invalid model_override` 400.
    pub fn set_model(&self, id: &str, model: &str) -> Result<SessionSnapshot, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let body = serde_json::json!({ "model_override": model });
        let mut request = self
            .agent
            .patch(self.base.join(&format!("v1/sessions/{id}")))
            .header("accept", "application/json")
            .header("content-type", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.send(body.to_string()).map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => read_json(response),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                Err(refusal_in(status, &text).unwrap_or_else(|| status_error(status)))
            }
        }
    }

    /// Tells the server what the viewer last saw of the session `id`, in
    /// unix seconds, and whether they marked it unread
    /// (`PUT /v1/sessions/{id}/read-state`, `routes_core.py:2523-2560`). The
    /// server keeps it in memory and answers `204`.
    pub fn put_read_state(
        &self,
        id: &str,
        last_seen: i64,
        unread: bool,
    ) -> Result<(), RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let body = serde_json::json!({ "last_seen": last_seen, "unread": unread });
        let mut request = self
            .agent
            .put(self.base.join(&format!("v1/sessions/{id}/read-state")))
            .header("accept", "application/json")
            .header("content-type", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = request.send(body.to_string()).map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(api_error(status, response).unwrap_or_else(|| status_error(status))),
        }
    }

    /// Answers the elicitation `elicitation_id` of the session `id` with
    /// `verdict`, and a question prompt's answers as `content`, keyed by
    /// question (`routes_elicitations.py:74-141`). The server answers `202
    /// {"queued": false}` for the first verdict and for every later one,
    /// so any success status is success.
    pub fn resolve_elicitation(
        &self,
        id: &str,
        elicitation_id: &str,
        verdict: Verdict,
        content: Option<&serde_json::Map<String, serde_json::Value>>,
    ) -> Result<(), RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let elicitation: String =
            url::form_urlencoded::byte_serialize(elicitation_id.as_bytes()).collect();
        let body = match content {
            Some(content) => serde_json::json!({ "action": verdict.action(), "content": content }),
            None => serde_json::json!({ "action": verdict.action() }),
        };
        let mut request = self
            .agent
            .post(self.base.join(&format!(
                "v1/sessions/{id}/elicitations/{elicitation}/resolve"
            )))
            .header("accept", "application/json")
            .header("content-type", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = request.send(body.to_string()).map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(api_error(status, response).unwrap_or_else(|| status_error(status))),
        }
    }

    /// Every agent a session can start with, following `last_id` while the
    /// server has more, and the names the deployment hides
    /// (`fetchAgentCatalog`, `useAvailableAgents.ts:166-186`).
    pub fn agents(&self) -> Result<AgentPage, RequestError> {
        let mut all = AgentPage::default();
        let mut after: Option<String> = None;
        for _ in 0..AGENT_PAGES {
            let target = match &after {
                Some(cursor) => {
                    let cursor: String =
                        url::form_urlencoded::byte_serialize(cursor.as_bytes()).collect();
                    format!("v1/agents?after={cursor}")
                }
                None => "v1/agents".to_owned(),
            };
            let page: AgentPage = self.get_json(&target)?;
            all.data.extend(page.data);
            all.suppressed_agent_names
                .extend(page.suppressed_agent_names);
            match page.last_id {
                Some(last) if page.has_more && after.as_deref() != Some(last.as_str()) => {
                    after = Some(last)
                }
                _ => break,
            }
        }
        Ok(all)
    }

    /// Creates a session for `agent_id` on the personal host `host_id`, in
    /// `workspace`, labelled with the attempt's client create `token`
    /// (`POST /v1/sessions`, `NewChatDialog.tsx:6674-6789`). The first
    /// message is not part of it: it is sent once the id is known. Both
    /// v0.24.0 success shapes give the id: a session's `id`, or the bundle
    /// create's `session_id` (`CreatedSessionResponse`, `schemas.py:2198`).
    /// The answer comes back as the session's row, as far as it reads as
    /// one. A refusal is an [`ApiError`] whose message is the one the
    /// official client shows ([`create_refusal_in`]), or the bare status
    /// when the body names none. No answer, or a 2xx without an id, leaves
    /// the outcome unknown: the server may have created the session.
    pub fn create_session(
        &self,
        agent_id: &str,
        host_id: &str,
        workspace: &str,
        git: Option<&GitStart>,
        setup: &CreateSetup,
        token: &str,
    ) -> Result<SessionRow, RequestError> {
        let mut body = serde_json::json!({
            "agent_id": agent_id,
            "host_id": host_id,
            "workspace": workspace,
            "labels": {},
        });
        if let Some(git) = git {
            body["git"] = git.to_json();
        }
        setup.apply(&mut body);
        body["labels"][CLIENT_CREATE_TOKEN_LABEL] = token.into();
        let mut request = self
            .post("v1/sessions")
            .config()
            .timeout_global(Some(CREATE_TIMEOUT))
            .build()
            .header("content-type", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = request.send(body.to_string()).map_err(request_error)?;
        self.created(response)
    }

    /// Creates a session on a managed sandbox the server provisions, as the
    /// official New session does (`NewChatDialog.tsx:6674-6790`): the
    /// provider, the repositories to clone, the host id the client names,
    /// and, when the server keeps it, the first message, which it delivers
    /// once the sandbox is ready. With attachments the body is a
    /// `multipart/form-data` form, `metadata` and one `initial_files` part
    /// per file, which the server puts before the text
    /// (`routes_core.py:752-777`); without, it is the same JSON.
    pub fn create_managed_session(
        &self,
        create: &ManagedCreate,
    ) -> Result<SessionRow, RequestError> {
        let mut body = serde_json::json!({
            "agent_id": create.agent_id,
            "host_type": "managed",
            "workspaces": create.workspaces,
            "labels": {},
        });
        if let Some(provider) = &create.provider {
            body["sandbox_provider"] = provider.as_str().into();
        }
        if let Some(host) = &create.host_id {
            body["host_id"] = host.as_str().into();
        }
        create.setup.apply(&mut body);
        body["labels"][CLIENT_CREATE_TOKEN_LABEL] = create.token.as_str().into();
        if create.durable {
            let content: Vec<serde_json::Value> = (!create.text.trim().is_empty())
                .then(|| serde_json::json!({"type": "input_text", "text": create.text}))
                .into_iter()
                .collect();
            body["initial_input"] = serde_json::json!({
                "type": "message",
                "data": {"role": "user", "content": content},
            });
        }
        let (content_type, payload) = if create.durable && !create.files.is_empty() {
            let boundary = multipart_boundary();
            let mut payload = Vec::new();
            multipart_part(
                &mut payload,
                &boundary,
                "metadata",
                None,
                body.to_string().as_bytes(),
            );
            for file in &create.files {
                multipart_part(
                    &mut payload,
                    &boundary,
                    "initial_files",
                    Some((&file.name, &file.mime)),
                    &file.bytes,
                );
            }
            payload.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            (format!("multipart/form-data; boundary={boundary}"), payload)
        } else {
            ("application/json".to_owned(), body.to_string().into_bytes())
        };
        let mut request = self
            .post("v1/sessions")
            .config()
            .timeout_global(Some(UPLOAD_TIMEOUT))
            .build()
            .header("content-type", content_type);
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = request.send(&payload[..]).map_err(request_error)?;
        self.created(response)
    }

    /// The session a create's answer names, or why the server refused it.
    fn created(
        &self,
        mut response: ureq::http::Response<ureq::Body>,
    ) -> Result<SessionRow, RequestError> {
        match response.status().as_u16() {
            200..=299 => {
                let created: serde_json::Value = read_json(response)?;
                let id = created_id(&created).ok_or(RequestError::UnexpectedBody)?;
                let row = serde_json::from_value::<SessionRow>(created).unwrap_or_default();
                Ok(SessionRow { id, ..row })
            }
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                Err(create_refusal_in(status, &text).unwrap_or_else(|| status_error(status)))
            }
        }
    }

    /// The harnesses the server knows, with their names
    /// (`GET /v1/harnesses`, `lib/agentLabels.ts:89-112`).
    pub fn harnesses(&self) -> Result<Vec<HarnessInfo>, RequestError> {
        self.get_json::<HarnessList>("v1/harnesses")
            .map(|list| list.data)
    }

    /// The models `harness` offers on the host `host_id` before launch
    /// (`fetchHostModelOptions`, `hooks/useHosts.ts:157-174`). A refusal
    /// carries the server's `detail`, and an empty list that names its
    /// reason is that reason.
    pub fn host_model_options(
        &self,
        host_id: &str,
        harness: &str,
    ) -> Result<Vec<ModelOption>, RequestError> {
        let segment = |value: &str| {
            url::form_urlencoded::byte_serialize(value.as_bytes())
                .collect::<String>()
                .replace('+', "%20")
        };
        let target = format!(
            "v1/hosts/{}/harnesses/{}/model-options",
            segment(host_id),
            segment(harness)
        );
        let mut request = self
            .agent
            .get(self.base.join(&target))
            .header("accept", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => {
                let options: HostModelOptions = read_json(response)?;
                match options.error {
                    Some(message) if options.models.is_empty() => {
                        Err(RequestError::Api(ApiError {
                            status: status_text(200),
                            code: String::new(),
                            message,
                        }))
                    }
                    _ => Ok(options.models),
                }
            }
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                Err(listing_refusal(status, &text))
            }
        }
    }

    /// The hosts the viewer can start sessions on (`GET /v1/hosts`,
    /// `hooks/useHosts.ts`).
    pub fn hosts(&self) -> Result<Vec<Host>, RequestError> {
        self.get_json::<HostList>("v1/hosts").map(|list| list.hosts)
    }

    /// Whether the host of each of the sessions `ids` is connected now, for
    /// the sessions that have a host (`GET /health?session_ids=`,
    /// `app.py:3888-3957`; `useRunnerHealth.ts:131-160`).
    pub fn host_liveness(&self, ids: &[String]) -> Result<HashMap<String, bool>, RequestError> {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("session_ids", &ids.join(","));
        let health = self.get_json::<Health>(&format!("health?{}", query.finish()))?;
        Ok(health
            .sessions
            .into_iter()
            .filter_map(|(id, liveness)| Some((id, liveness.host_online?)))
            .collect())
    }

    /// Every entry of the directory `path` on the host `host_id`, `""` for
    /// the host's home, following each page's last path while the host has
    /// more, up to the official cap (`fetchHostFilesystem`,
    /// `useHostFilesystem.ts:182-215`). A refusal keeps its status: a 404
    /// is a path that does not exist or is not a directory, and any other
    /// carries the server's `detail` when it sent one.
    pub fn host_directory(&self, host_id: &str, path: &str) -> Result<Directory, RequestError> {
        let base = host_filesystem_path(host_id, path);
        let mut directory = Directory::default();
        let mut after: Option<String> = None;
        for page in 0..DIRECTORY_PAGES {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            query.append_pair("limit", &DIRECTORY_PAGE_SIZE.to_string());
            if let Some(after) = &after {
                query.append_pair("after", after);
            }
            let target = format!("{base}?{}", query.finish());
            let mut request = self
                .agent
                .get(self.base.join(&target))
                .header("accept", "application/json");
            if let Some(token) = &self.bearer {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let mut response = request.call().map_err(request_error)?;
            let listed: DirectoryPage = match response.status().as_u16() {
                200..=299 => read_json(response)?,
                401 if self.bearer.is_some() => return Err(RequestError::Unauthorized),
                status => {
                    let text = response.body_mut().read_to_string().unwrap_or_default();
                    return Err(listing_refusal(status, &text));
                }
            };
            let last = listed.data.last().map(|entry| entry.path.clone());
            directory.entries.extend(listed.data);
            match last {
                Some(last) if listed.has_more => {
                    after = Some(last);
                    directory.truncated = page == DIRECTORY_PAGES - 1;
                }
                _ => break,
            }
        }
        Ok(directory)
    }

    /// The worktrees of the repository holding `path` on the host
    /// `host_id`, the main one among them; `None` when `path` is not in a
    /// Git repository, which the host answers with a 400
    /// (`fetchHostWorktrees`, `hooks/useHostWorktrees.ts:205-222`).
    pub fn host_worktrees(
        &self,
        host_id: &str,
        path: &str,
    ) -> Result<Option<Vec<HostWorktree>>, RequestError> {
        let host = url::form_urlencoded::byte_serialize(host_id.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("path", path)
            .finish();
        let mut request = self
            .agent
            .get(
                self.base
                    .join(&format!("v1/hosts/{host}/worktrees?{query}")),
            )
            .header("accept", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let mut response = request.call().map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => read_json::<HostWorktreeList>(response).map(|list| Some(list.data)),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            400 => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                if not_a_repository(&text) {
                    Ok(None)
                } else {
                    Err(listing_refusal(400, &text))
                }
            }
            status => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                Err(listing_refusal(status, &text))
            }
        }
    }

    /// The project folders, in the server's order.
    pub fn projects(&self) -> Result<Vec<Project>, RequestError> {
        self.get_json("v1/sessions/projects")
    }

    /// `GET /v1/projects/{id}`: the project with its whole stored config.
    pub fn project(&self, id: &str) -> Result<ProjectRecord, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        self.get_json(&format!("v1/projects/{id}"))
    }

    /// `POST /v1/projects` with only its name, as the official client makes
    /// a project of a folder that is only a label (`projectsApi.ts:119-127`).
    pub fn create_project(&self, name: &str) -> Result<ProjectRecord, RequestError> {
        self.post_json("v1/projects", &serde_json::json!({ "name": name }))
    }

    /// `PATCH /v1/projects/{id}` with `config`, which replaces the stored
    /// one whole (`schemas.py:6550-6565`).
    pub fn set_project_config(
        &self,
        id: &str,
        config: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ProjectRecord, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        self.patch_json(
            &format!("v1/projects/{id}"),
            &serde_json::json!({ "config": config }),
        )
    }

    /// Signs in with a username and password and asks for a refresh grant,
    /// as the CLI does (`omnigent login`).
    pub fn login(&self, username: &str, password: &str) -> Result<Login, LoginError> {
        let body = serde_json::json!({
            "username": username,
            "password": password,
            "issue_refresh": true,
        });
        let response = self
            .post("auth/login")
            .header("content-type", "application/json")
            .send(body.to_string())
            .map_err(|error| LoginError::Request(request_error(error)))?;
        match response.status().as_u16() {
            200..=299 => read_json(response).map_err(LoginError::Request),
            401 => match error_body(response) {
                Some(error) => Err(LoginError::Rejected(error)),
                None => Err(LoginError::Request(status_error(401))),
            },
            status => Err(LoginError::Request(status_error(status))),
        }
    }

    /// Trades the refresh grant for a new access token.
    pub fn refresh(&self, grant: &str) -> Result<Tokens, RefreshError> {
        let response = self
            .post("oauth/token")
            .send_form([("grant_type", "refresh_token"), ("refresh_token", grant)])
            .map_err(|error| RefreshError::Transient(request_error(error)))?;
        match response.status().as_u16() {
            200..=299 => read_json(response).map_err(|error| match error {
                RequestError::Unreachable(_) => RefreshError::Transient(error),
                _ => RefreshError::Failed(error),
            }),
            404 => Err(RefreshError::Ended),
            status @ (400 | 401) => match error_body(response).as_deref() {
                Some("expired_token") => Err(RefreshError::Expired),
                Some("invalid_grant") => Err(RefreshError::Ended),
                _ => Err(RefreshError::Failed(status_error(status))),
            },
            status => Err(RefreshError::Failed(status_error(status))),
        }
    }

    /// Asks the server to revoke the refresh grant, as the official shell's
    /// sign-out does (`POST /oauth/revoke`, `oidc-credentials.js:240-254`;
    /// `routes/device_auth.py:582-610`). The server answers 200 for a grant
    /// it does not know, too.
    pub fn revoke(&self, grant: &str) -> Result<(), RequestError> {
        let response = self
            .post("oauth/revoke")
            .send_form([("refresh_token", grant)])
            .map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            status => Err(status_error(status)),
        }
    }

    /// Trades the one-time code a browser sign-in delivered to `redirect_uri`
    /// for an access token and a refresh grant, proving the attempt with its
    /// PKCE `verifier`.
    pub fn native_token(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<NativeToken, NativeTokenError> {
        let response = self
            .post("auth/native-token")
            .send_form([
                ("code", code),
                ("code_verifier", verifier),
                ("redirect_uri", redirect_uri),
            ])
            .map_err(|error| NativeTokenError::Request(request_error(error)))?;
        match response.status().as_u16() {
            200 => match read_json::<NativeToken>(response) {
                Ok(tokens) if !tokens.token.is_empty() => Ok(tokens),
                Ok(_) | Err(RequestError::UnexpectedBody) => {
                    Err(NativeTokenError::Rejected(status_text(200)))
                }
                Err(error) => Err(NativeTokenError::Request(error)),
            },
            status => Err(NativeTokenError::Rejected(status_text(status))),
        }
    }

    fn post(&self, path: &str) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        self.agent
            .post(self.base.join(path))
            .header("accept", "application/json")
    }

    fn patch_json<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<T, RequestError> {
        self.send_json(self.agent.patch(self.base.join(path)), body)
    }

    fn post_json<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<T, RequestError> {
        self.send_json(self.agent.post(self.base.join(path)), body)
    }

    fn send_json<T: DeserializeOwned>(
        &self,
        request: ureq::RequestBuilder<ureq::typestate::WithBody>,
        body: &serde_json::Value,
    ) -> Result<T, RequestError> {
        let mut request = request
            .header("accept", "application/json")
            .header("content-type", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = request.send(body.to_string()).map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => read_json(response),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(api_error(status, response).unwrap_or_else(|| status_error(status))),
        }
    }

    pub(super) fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, RequestError> {
        let mut request = self
            .agent
            .get(self.base.join(path))
            .header("accept", "application/json");
        if let Some(token) = &self.bearer {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = request.call().map_err(request_error)?;
        match response.status().as_u16() {
            200..=299 => read_json(response),
            401 if self.bearer.is_some() => Err(RequestError::Unauthorized),
            status => Err(api_error(status, response).unwrap_or_else(|| status_error(status))),
        }
    }
}

/// The v1 API error body of a refused request, if it has one.
fn api_error(status: u16, mut response: ureq::http::Response<ureq::Body>) -> Option<RequestError> {
    let text = response.body_mut().read_to_string().ok()?;
    api_error_in(status, &text)
}

/// The v1 API error in `text`, the body of a refused request, if it is one.
pub(super) fn api_error_in(status: u16, text: &str) -> Option<RequestError> {
    let body = serde_json::from_str::<ApiErrorBody>(text).ok()?;
    let RequestError::Status(status) = status_error(status) else {
        return None;
    };
    Some(RequestError::Api(ApiError {
        status,
        code: body.error.code,
        message: body.error.message,
    }))
}

/// The reason in `text`, the body of a refused send or upload, read as the
/// official client reads it (`apiErrorFromResponse`, `sessionsApi.ts:515-538`):
/// the message is the v1 API error's `error.message`, else a string
/// `detail` (FastAPI's), else a top-level string `message`; a `detail` list
/// (a 422's validation errors) is not meant for the user and is skipped. The
/// code is `error.code`, else a top-level `error_code`. `None` when the body
/// has neither, so the status line stands in.
pub(super) fn refusal_in(status: u16, text: &str) -> Option<RequestError> {
    let body = serde_json::from_str::<serde_json::Value>(text).ok()?;
    let string = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let error = body.get("error");
    let message = string(error.and_then(|error| error.get("message")))
        .or_else(|| string(body.get("detail")))
        .or_else(|| string(body.get("message")));
    let code = string(error.and_then(|error| error.get("code")))
        .or_else(|| string(body.get("error_code")));
    if message.is_none() && code.is_none() {
        return None;
    }
    let RequestError::Status(status) = status_error(status) else {
        return None;
    };
    Some(RequestError::Api(ApiError {
        status,
        code: code.unwrap_or_default(),
        message: message.unwrap_or_default(),
    }))
}

/// The session id in a create's 2xx body: `id`, else `session_id`.
pub(crate) fn created_id(body: &serde_json::Value) -> Option<String> {
    ["id", "session_id"]
        .iter()
        .filter_map(|key| body.get(key).and_then(serde_json::Value::as_str))
        .find(|id| !id.is_empty())
        .map(str::to_owned)
}

/// The refusal in `text`, the body of a refused create, with the message
/// the official client shows (`describeCreateError`,
/// `NewChatDialog.tsx:868-905`): the first of a string `detail`,
/// `detail.message`, `detail[0].msg`, `message`, a string `error` and
/// `error.message`. `None` when the body names none of them.
pub(crate) fn create_refusal_in(status: u16, text: &str) -> Option<RequestError> {
    let body = serde_json::from_str::<serde_json::Value>(text).ok()?;
    let string = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
    };
    let detail = body.get("detail");
    let error = body.get("error");
    let message = string(detail)
        .or_else(|| string(detail.and_then(|detail| detail.get("message"))))
        .or_else(|| string(detail.and_then(|detail| detail.get(0)?.get("msg"))))
        .or_else(|| string(body.get("message")))
        .or_else(|| string(error))
        .or_else(|| string(error.and_then(|error| error.get("message"))))?;
    let code = string(error.and_then(|error| error.get("code"))).unwrap_or_default();
    let RequestError::Status(status) = status_error(status) else {
        return None;
    };
    Some(RequestError::Api(ApiError {
        status,
        code,
        message,
    }))
}

/// A host directory as listed, and whether the page cap cut it short.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Directory {
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
}

/// The pages of agents read at most, against a cursor that never ends.
const AGENT_PAGES: usize = 50;
/// The official listing's page size and page cap (`useHostFilesystem.ts:163-166`).
const DIRECTORY_PAGE_SIZE: usize = 1000;
const DIRECTORY_PAGES: usize = 50;

/// `v1/hosts/{id}/filesystem` for the home (`""`), `…/filesystem/` for the
/// root, and `…/filesystem/<path>` with each segment encoded and the leading
/// slash dropped for any other absolute path (`buildHostFilesystemUrl`,
/// `useHostFilesystem.ts:54-83`).
pub(crate) fn host_filesystem_path(host_id: &str, path: &str) -> String {
    let segment = |text: &str| -> String {
        url::form_urlencoded::byte_serialize(text.as_bytes())
            .collect::<String>()
            .replace('+', "%20")
    };
    let base = format!("v1/hosts/{}/filesystem", segment(host_id));
    if path.is_empty() {
        return base;
    }
    let stripped = path.strip_prefix('/').unwrap_or(path);
    let encoded: Vec<String> = stripped.split('/').map(segment).collect();
    format!("{base}/{}", encoded.join("/"))
}

/// Whether a refused worktree listing says the folder is not in a Git
/// repository (`/not a git (?:repo|repository)/i`).
fn not_a_repository(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("not a git repo")
}

/// A refused listing: its status, with the server's string `detail` as the
/// message when it sent one (`describeListError`, `useHostFilesystem.ts:105-122`).
fn listing_refusal(status: u16, text: &str) -> RequestError {
    let detail = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|body| body.get("detail")?.as_str().map(str::to_owned))
        .filter(|detail| !detail.is_empty());
    match (detail, status_error(status)) {
        (Some(message), RequestError::Status(status)) => RequestError::Api(ApiError {
            status,
            code: String::new(),
            message,
        }),
        (_, error) => error,
    }
}

/// A managed sandbox create: what [`Client::create_managed_session`] sends.
#[derive(Clone, Debug, Default)]
pub struct ManagedCreate {
    pub agent_id: String,
    /// `None` on a server that names no provider.
    pub provider: Option<String>,
    /// The repositories to clone, each `<url>[#<branch>]`; none for an
    /// empty workspace (`sandboxRepositories.ts:151-155`).
    pub workspaces: Vec<String>,
    /// The id of the host to be, when the server asks the client for it.
    pub host_id: Option<String>,
    pub setup: CreateSetup,
    pub token: String,
    /// Whether the first message goes with the create.
    pub durable: bool,
    pub text: String,
    pub files: Vec<CreateFile>,
}

/// An attachment sent with a managed create.
#[derive(Clone, Debug, Default)]
pub struct CreateFile {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// A boundary no file is likely to hold: a browser's form boundary is
/// random in the same way.
fn multipart_boundary() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system random source works");
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("----OmnigentFormBoundary{hex}")
}

/// A `multipart/form-data` body with the one part `file` (RFC 7578).
fn multipart_file(boundary: &str, filename: &str, content_type: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(bytes.len() + 256);
    multipart_part(
        &mut body,
        boundary,
        "file",
        Some((filename, content_type)),
        bytes,
    );
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

/// Appends the part `name` to a `multipart/form-data` body: a field, or a
/// file with its name and type. The file name is quoted as browsers quote
/// it: `"`, CR and LF are percent-encoded and everything else, UTF-8
/// included, is sent as is.
fn multipart_part(
    body: &mut Vec<u8>,
    boundary: &str,
    name: &str,
    file: Option<(&str, &str)>,
    bytes: &[u8],
) {
    let head = match file {
        Some((filename, content_type)) => {
            let quoted = filename
                .replace('"', "%22")
                .replace('\r', "%0D")
                .replace('\n', "%0A");
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{quoted}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
        }
        None => format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n"),
    };
    body.extend_from_slice(head.as_bytes());
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n");
}

fn request_error(error: ureq::Error) -> RequestError {
    RequestError::Unreachable(unreachable(error))
}

/// The body of a 2xx answer. A body cut off on the way is a network failure.
fn read_json<T: DeserializeOwned>(
    mut response: ureq::http::Response<ureq::Body>,
) -> Result<T, RequestError> {
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(request_error)?;
    serde_json::from_str(&text).map_err(|_| RequestError::UnexpectedBody)
}

/// The `error` of a `{"error": "..."}` body, if the body can be read as one.
fn error_body(mut response: ureq::http::Response<ureq::Body>) -> Option<String> {
    let text = response.body_mut().read_to_string().ok()?;
    serde_json::from_str::<ErrorBody>(&text)
        .ok()
        .map(|body| body.error)
}

pub(super) fn status_error(status: u16) -> RequestError {
    RequestError::Status(status_text(status))
}

/// The status as the official app shows it: `502 Bad Gateway`.
pub(crate) fn status_text(status: u16) -> String {
    let reason = ureq::http::StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason());
    match reason {
        Some(reason) => format!("{status} {reason}"),
        None => format!("HTTP {status}"),
    }
}

/// The system resolver, except that a failed name lookup, which the
/// standard library reports as an I/O error, is `Error::HostNotFound`.
#[derive(Debug)]
struct LookupResolver;

impl Resolver for LookupResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        match DefaultResolver::default().resolve(uri, config, timeout) {
            Err(ureq::Error::Io(_)) => Err(ureq::Error::HostNotFound),
            other => other,
        }
    }
}

fn unreachable(error: ureq::Error) -> Unreachable {
    match error {
        ureq::Error::Io(io) if io.kind() == ErrorKind::ConnectionRefused => Unreachable::Refused,
        ureq::Error::Io(io) if rustls_error(&io).is_some() => Unreachable::Tls(
            rustls_error(&io)
                .map(ToString::to_string)
                .unwrap_or_default(),
        ),
        ureq::Error::Io(io) if io.kind() == ErrorKind::TimedOut => Unreachable::TimedOut,
        ureq::Error::HostNotFound => Unreachable::HostNotFound,
        ureq::Error::Timeout(_) => Unreachable::TimedOut,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Unreachable::Tls(error.to_string()),
        ureq::Error::Io(io) => Unreachable::Other(io.to_string()),
        other => Unreachable::Other(other.to_string()),
    }
}

/// The handshake error rustls wraps in the I/O error it returns while
/// completing the handshake.
fn rustls_error(io: &std::io::Error) -> Option<&rustls::Error> {
    io.get_ref()?.downcast_ref::<rustls::Error>()
}

/// `text` as one path segment of a URL.
/// The most bytes of a unary workspace answer the app reads: a listing
/// stays under 8 MiB (`LISTING_TOO_LARGE`, `workspace_git/runner.py:38`).
const WORKSPACE_LIMIT: u64 = 9 << 20;

const WORKSPACE_SERVICE: &str = "omnigent.api.workspace.v1alpha1.WorkspaceService";

fn workspace_path(id: &str, method: &str) -> String {
    format!(
        "v1/sessions/{}/workspace/{WORKSPACE_SERVICE}/{method}",
        segment(id)
    )
}

/// A streamed read's content (`ReadFileResponse`, `ReadBaseFileResponse`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceRead {
    pub bytes: Vec<u8>,
    /// The file holds more than was sent, or more than the limit.
    pub truncated: bool,
}

/// One Connect envelope: flags, a big-endian length, the message.
fn envelope(message: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(message.len() + 5);
    framed.push(0);
    framed.extend_from_slice(&(message.len() as u32).to_be_bytes());
    framed.extend_from_slice(message);
    framed
}

/// The content of a Connect JSON stream (`connectrpc/_protocol_connect.py`):
/// the `data` of each message, base64, joined; the end message's `error`
/// is a refusal.
pub(super) fn read_envelopes(raw: &[u8], limit: usize) -> Result<WorkspaceRead, RequestError> {
    use base64::Engine as _;
    let mut read = WorkspaceRead::default();
    let mut rest = raw;
    while rest.len() >= 5 {
        let flags = rest[0];
        let length = u32::from_be_bytes([rest[1], rest[2], rest[3], rest[4]]) as usize;
        let Some(message) = rest.get(5..5 + length) else {
            return Err(RequestError::UnexpectedBody);
        };
        rest = &rest[5 + length..];
        let value: serde_json::Value =
            serde_json::from_slice(message).map_err(|_| RequestError::UnexpectedBody)?;
        if flags & 0x02 != 0 {
            if let Some(error) = value.get("error") {
                return Err(connect_error("200 OK", error));
            }
            return Ok(read);
        }
        if value
            .pointer("/metadata/truncated")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            read.truncated = true;
        }
        if let Some(data) = value.get("data").and_then(serde_json::Value::as_str) {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|_| RequestError::UnexpectedBody)?;
            read.bytes.extend_from_slice(&bytes);
            if read.bytes.len() > limit {
                read.bytes.truncate(limit);
                read.truncated = true;
            }
        }
    }
    Err(RequestError::UnexpectedBody)
}

fn connect_error(status: &str, error: &serde_json::Value) -> RequestError {
    let text = |key: &str| {
        error
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    RequestError::Api(ApiError {
        status: status.to_owned(),
        code: text("code"),
        message: text("message"),
    })
}

/// A refused workspace call: a Connect error (`{"code", "message"}`), else
/// the route's own refusal, else the status.
fn workspace_refusal(status: u16, text: &str) -> RequestError {
    let line = match status_error(status) {
        RequestError::Status(line) => line,
        other => return other,
    };
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(body) if body.get("code").is_some_and(serde_json::Value::is_string) => {
            connect_error(&line, &body)
        }
        _ => refusal_in(status, text).unwrap_or(RequestError::Status(line)),
    }
}

fn segment(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(flags: u8, message: &str) -> Vec<u8> {
        let mut framed = vec![flags];
        framed.extend_from_slice(&(message.len() as u32).to_be_bytes());
        framed.extend_from_slice(message.as_bytes());
        framed
    }

    #[test]
    fn a_streamed_read_joins_its_data_and_ends_at_the_end_message() {
        let mut raw = frame(
            0,
            r#"{"metadata": {"size": "6", "encoding": "CONTENT_ENCODING_UTF8"}}"#,
        );
        raw.extend(frame(0, r#"{"data": "aGVs"}"#));
        raw.extend(frame(0, r#"{"data": "bG8K"}"#));
        raw.extend(frame(2, "{}"));
        let read = read_envelopes(&raw, 100).unwrap();
        assert_eq!(read.bytes, b"hello\n");
        assert!(!read.truncated);
        assert_eq!(
            read_envelopes(&raw, 3).unwrap(),
            WorkspaceRead {
                bytes: b"hel".to_vec(),
                truncated: true
            }
        );
        let large = frame(0, r#"{"metadata": {"size": "0", "truncated": true}}"#);
        assert!(
            read_envelopes(&[large, frame(2, "{}")].concat(), 100)
                .unwrap()
                .truncated
        );
    }

    #[test]
    fn a_stream_error_and_a_cut_stream_are_refusals() {
        let refused = frame(
            2,
            r#"{"error": {"code": "failed_precondition", "message": "moved"}}"#,
        );
        match read_envelopes(&refused, 100) {
            Err(RequestError::Api(api)) => assert_eq!(api.code, "failed_precondition"),
            other => panic!("a refusal, got {other:?}"),
        }
        let cut = frame(0, r#"{"data": "aGVs"}"#);
        assert_eq!(read_envelopes(&cut, 100), Err(RequestError::UnexpectedBody));
    }

    #[test]
    fn a_connect_error_keeps_its_code_and_a_route_refusal_its_detail() {
        match workspace_refusal(
            501,
            r#"{"code": "unimplemented", "message": "The session's host needs an update"}"#,
        ) {
            RequestError::Api(api) => {
                assert_eq!(
                    (api.status.as_str(), api.code.as_str()),
                    ("501 Not Implemented", "unimplemented")
                );
            }
            other => panic!("a Connect error, got {other:?}"),
        }
        assert!(
            workspace_refusal(404, r#"{"detail": "The workspace API is disabled"}"#).is_not_found()
        );
    }

    #[test]
    fn a_file_name_is_quoted_as_a_browser_quotes_it() {
        let body = multipart_file("b", "a \"q\"\r\n.txt", "text/plain", b"hi");
        assert_eq!(
            String::from_utf8(body).unwrap(),
            "--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a %22q%22%0D%0A.txt\"\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b--\r\n"
        );
        assert_ne!(multipart_boundary(), multipart_boundary());
    }

    #[test]
    fn a_refused_create_shows_the_message_the_official_client_shows() {
        let message = |status, body| match create_refusal_in(status, body) {
            Some(RequestError::Api(api)) => Some((api.status, api.message)),
            _ => None,
        };
        let missing = r#"{"error":{"code":"invalid_input","message":"workspace path does not exist on host 'linux': /tmp/doomed"}}"#;
        assert_eq!(
            message(400, missing),
            Some((
                "400 Bad Request".to_owned(),
                "workspace path does not exist on host 'linux': /tmp/doomed".to_owned()
            ))
        );
        assert_eq!(
            message(404, r#"{"detail":"host not found"}"#).map(|m| m.1),
            Some("host not found".to_owned())
        );
        assert_eq!(
            message(
                422,
                r#"{"detail":[{"type":"missing","loc":["agent_id"],"msg":"Field required"}]}"#
            )
            .map(|m| m.1),
            Some("Field required".to_owned())
        );
        assert_eq!(
            message(409, r#"{"detail":{"message":"busy"},"message":"other"}"#).map(|m| m.1),
            Some("busy".to_owned())
        );
        assert_eq!(
            message(500, r#"{"error":"boom"}"#).map(|m| m.1),
            Some("boom".to_owned())
        );
        assert_eq!(message(502, "<html>bad gateway</html>"), None);
        assert_eq!(message(400, r#"{"detail":[]}"#), None);
    }

    #[test]
    fn a_created_session_is_named_by_id_or_session_id() {
        let id = |body: &str| created_id(&serde_json::from_str(body).unwrap());
        assert_eq!(
            id(r#"{"id":"abc","status":"idle"}"#),
            Some("abc".to_owned())
        );
        assert_eq!(
            id(r#"{"session_id":"def","agent_id":"a","agent_name":"x"}"#),
            Some("def".to_owned())
        );
        assert_eq!(
            id(r#"{"id":"","session_id":"ghi"}"#),
            Some("ghi".to_owned())
        );
        assert_eq!(id(r#"{"status":"idle"}"#), None);
    }

    #[test]
    fn a_host_path_is_listed_under_its_encoded_segments() {
        assert_eq!(host_filesystem_path("h1", ""), "v1/hosts/h1/filesystem");
        assert_eq!(host_filesystem_path("h1", "/"), "v1/hosts/h1/filesystem/");
        assert_eq!(
            host_filesystem_path("h1", "/tmp/my dir/a#b"),
            "v1/hosts/h1/filesystem/tmp/my%20dir/a%23b"
        );
    }

    #[test]
    fn a_refused_listing_keeps_its_status_and_detail() {
        let RequestError::Api(api) = listing_refusal(404, r#"{"detail":"path does not exist"}"#)
        else {
            panic!("the detail");
        };
        assert_eq!(api.status, "404 Not Found");
        assert_eq!(api.message, "path does not exist");
        assert_eq!(
            listing_refusal(
                409,
                r#"{"error":{"code":"conflict","message":"host is offline"}}"#
            ),
            RequestError::Status("409 Conflict".into())
        );
    }

    #[test]
    fn a_refused_send_reads_either_error_shape() {
        let Some(RequestError::Api(api)) = refusal_in(
            503,
            r#"{"error":{"code":"runner_unavailable","message":"No runner bound for session"}}"#,
        ) else {
            panic!("the v1 error");
        };
        assert_eq!(api.code, "runner_unavailable");
        assert_eq!(api.message, "No runner bound for session");
        let Some(RequestError::Api(api)) = refusal_in(
            403,
            r#"{"detail":"Forbidden: this endpoint requires a trusted Origin header."}"#,
        ) else {
            panic!("the FastAPI detail");
        };
        assert_eq!(api.code, "");
        assert_eq!(
            api.message,
            "Forbidden: this endpoint requires a trusted Origin header."
        );
        assert!(refusal_in(422, r#"{"detail":[{"msg":"Field required"}]}"#).is_none());
        assert!(refusal_in(502, "<html>Bad gateway</html>").is_none());
    }

    #[test]
    fn a_refused_send_reads_a_top_level_message_and_error_code_too() {
        let Some(RequestError::Api(api)) = refusal_in(
            400,
            r#"{"message":"Session is archived","error_code":"session_archived"}"#,
        ) else {
            panic!("the top-level message");
        };
        assert_eq!(api.message, "Session is archived");
        assert_eq!(api.code, "session_archived");
        let Some(RequestError::Api(api)) = refusal_in(
            422,
            r#"{"detail":[{"msg":"Field required"}],"message":"Invalid event"}"#,
        ) else {
            panic!("the message past a detail list");
        };
        assert_eq!(api.message, "Invalid event");
        let Some(RequestError::Api(api)) =
            refusal_in(409, r#"{"detail":"Busy","message":"Other"}"#)
        else {
            panic!("the detail first");
        };
        assert_eq!(api.message, "Busy");
        assert!(refusal_in(400, r#"{"message":""}"#).is_none());
    }
}
