//! `GET /v1/sessions/{id}/stream`: one session's live events as
//! server-sent events (`routes/_sessions/helpers.py:10680-10810` at
//! v0.24.0). Blocking, like the rest of the client; read it from a thread
//! of its own.

use std::io::{ErrorKind, Read as _, Write as _};
use std::time::Duration;

use serde_json::Value;

use super::client::{api_error_in, status_error};
use super::elicitation::{ElicitationRequest, ElicitationResolution};
use super::transport::{Stream, io_unreachable, open};
use super::wire::{SandboxStatus, SessionStatus};
use super::{Client, RequestError, Unreachable};

/// How long the connection and the answer's head may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// How long [`SessionStream::read`] waits for bytes before it returns
/// `None`, so its caller can act between events.
pub const READ_TICK: Duration = Duration::from_millis(50);

/// The longest head or refusal body read before giving up on it.
const HEAD_LIMIT: usize = 64 * 1024;

/// One event of the stream, as the official web client reads it
/// (`parseEvent`, `web/src/lib/sse.ts:400-1233`).
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    /// `session.status`: the session started or stopped working, naming
    /// the response it reports on when the server says, and what it waits
    /// for in the agent's terminal while it is parked there. Every edge
    /// carries the current reason, so an edge without one means the
    /// session no longer waits there (`chatStore.ts:9929-9934`).
    Status {
        status: SessionStatus,
        response_id: Option<String>,
        blocked_on: Option<String>,
    },
    /// `response.created`, `response.queued` or `response.in_progress`: a
    /// response with this id began.
    ResponseStarted(String),
    /// `response.completed` or `response.failed`.
    ResponseEnded(String),
    /// `response.cancelled` or `response.incomplete`: the response was
    /// stopped before it finished.
    ResponseStopped { id: String, cancelled: bool },
    /// `session.interrupted`: the server took an interrupt. It does not say
    /// the turn ended.
    Interrupted,
    /// `response.output_text.delta`. `message_id` and `index` are set only
    /// by terminal-observed harnesses; the in-process ones send null.
    TextDelta {
        delta: String,
        message_id: Option<String>,
        index: Option<u64>,
    },
    /// `response.output_item.done`: a committed item, flat
    /// (`{id, type, response_id?, created_at?, role, content, ...}`).
    ItemDone(Value),
    /// `session.input.consumed`: a user input the session took, with the
    /// id it is stored under and its nested item data.
    InputConsumed {
        item_id: String,
        kind: String,
        data: Value,
    },
    /// `response.elicitation_request`: the agent waits for the viewer.
    ElicitationRequest(ElicitationRequest),
    /// `response.elicitation_resolved`: the request was settled.
    ElicitationResolved(ElicitationResolution),
    /// `session.model`: the model a turn ran on, as the harness reported
    /// it (`orchestration.py:2210-2238`).
    Model(String),
    /// `session.model_options`: the harness's model list changed; the
    /// snapshot holds the new one (`chatStore.ts:10549-10554`).
    ModelOptions,
    /// `session.created`: the session delegated to a new sub-agent
    /// (`lib/sse.ts:892-903`).
    ChildCreated { child_id: String },
    /// `session.child_session.updated`: some of a sub-agent's list fields
    /// changed; `fields` holds only those (`lib/sse.ts:953-964`).
    ChildUpdated { child_id: String, fields: Value },
    /// `session.changed_files.invalidated`: the files of the environment
    /// `environment_id` changed, and its list is to be read again
    /// (`routes_events.py:4363-4369`, `helpers.py:6053-6075`).
    ChangedFiles { environment_id: String },
    /// `session.sandbox_status`: the session's managed sandbox reached a
    /// launch stage (`SessionSandboxStatusEvent`, `schemas.py:4835-4866`).
    SandboxStatus(SandboxStatus),
    /// `data: [DONE]`: the session was closed on purpose.
    Done,
    /// An event this client does not read, or one it cannot parse.
    Other,
}

impl SessionEvent {
    /// Reads one event from its `event:` name and its `data:` text. An
    /// event that is malformed, or that this client does not know, is
    /// `Other`, and the stream goes on (`sse.ts:1231-1232`).
    pub fn parse(name: Option<&str>, data: &str) -> Self {
        if data.trim() == "[DONE]" {
            return Self::Done;
        }
        let Some(name) = name else {
            return Self::Other;
        };
        let Ok(json) = serde_json::from_str::<Value>(data) else {
            return Self::Other;
        };
        let string = |value: &Value| value.as_str().map(str::to_owned);
        let response_id = || string(&json["response"]["id"]);
        match name {
            "session.status" => serde_json::from_value::<SessionStatus>(json["status"].clone())
                .map(|status| Self::Status {
                    status,
                    response_id: string(&json["response_id"]),
                    blocked_on: string(&json["blocked_on"]).filter(|reason| !reason.is_empty()),
                })
                .unwrap_or(Self::Other),
            "session.interrupted" => Self::Interrupted,
            "response.created" | "response.queued" | "response.in_progress" => {
                response_id().map_or(Self::Other, Self::ResponseStarted)
            }
            "response.completed" | "response.failed" => {
                response_id().map_or(Self::Other, Self::ResponseEnded)
            }
            "response.incomplete" | "response.cancelled" => {
                response_id().map_or(Self::Other, |id| Self::ResponseStopped {
                    id,
                    cancelled: name == "response.cancelled",
                })
            }
            "response.output_text.delta" => match json["delta"].as_str() {
                Some(delta) => Self::TextDelta {
                    delta: delta.to_owned(),
                    message_id: string(&json["message_id"]),
                    index: json["index"].as_u64(),
                },
                None => Self::Other,
            },
            "response.output_item.done" if json["item"].is_object() => {
                Self::ItemDone(json["item"].clone())
            }
            "session.input.consumed" => {
                let inner = &json["data"];
                match (string(&inner["item_id"]), string(&inner["type"])) {
                    (Some(item_id), Some(kind)) if !item_id.is_empty() => Self::InputConsumed {
                        item_id,
                        kind,
                        data: inner["data"].clone(),
                    },
                    _ => Self::Other,
                }
            }
            "session.model" => string(&json["model"])
                .filter(|model| !model.is_empty())
                .map_or(Self::Other, Self::Model),
            "session.model_options" => Self::ModelOptions,
            "session.sandbox_status" => serde_json::from_value::<SandboxStatus>(json.clone())
                .ok()
                .filter(|status| !status.stage.is_empty())
                .map_or(Self::Other, Self::SandboxStatus),
            "session.created" => match string(&json["child_session_id"]) {
                Some(child_id) => Self::ChildCreated { child_id },
                None => Self::Other,
            },
            "session.changed_files.invalidated" => Self::ChangedFiles {
                environment_id: string(&json["environment_id"])
                    .unwrap_or_else(|| crate::changes::model::ENVIRONMENT.to_owned()),
            },
            "session.child_session.updated" => {
                match (string(&json["child_session_id"]), &json["child"]) {
                    (Some(child_id), fields) if fields.is_object() => Self::ChildUpdated {
                        child_id,
                        fields: fields.clone(),
                    },
                    _ => Self::Other,
                }
            }
            "response.elicitation_request" => {
                ElicitationRequest::from_event(&json).map_or(Self::Other, Self::ElicitationRequest)
            }
            "response.elicitation_resolved" => ElicitationResolution::from_event(&json)
                .map_or(Self::Other, Self::ElicitationResolved),
            _ => Self::Other,
        }
    }
}

/// Why an open stream stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamError {
    /// The server ended the answer.
    Closed,
    /// The connection broke.
    Broken(String),
}

/// An open session stream.
pub struct SessionStream {
    stream: Stream,
    body: Body,
    events: EventReader,
    ended: bool,
    /// Whether bytes came since [`SessionStream::heard`] was last asked.
    heard: bool,
}

impl Client {
    /// Opens the session `id`'s stream as the official web client does
    /// (`accept: text/event-stream`, `cache-control: no-cache`), with the
    /// bearer if the client has one. A 200 that is no event stream, such as
    /// an auth proxy's sign-in page, is [`RequestError::UnexpectedBody`].
    pub fn session_stream(&self, id: &str) -> Result<SessionStream, RequestError> {
        let id: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
        let url = url::Url::parse(&self.base().join(&format!("v1/sessions/{id}/stream")))
            .map_err(|error| RequestError::Unreachable(Unreachable::Other(error.to_string())))?;
        let mut stream = open(&url, OPEN_TIMEOUT, ureq::Proxy::try_from_env().as_ref())
            .map_err(RequestError::Unreachable)?;
        let mut request = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\naccept: text/event-stream\r\ncache-control: no-cache\r\n",
            url.path(),
            self.base().authority()
        );
        if let Some(token) = self.bearer() {
            request.push_str(&format!("authorization: Bearer {token}\r\n"));
        }
        request.push_str("\r\n");
        stream
            .write_all(request.as_bytes())
            .and_then(|()| stream.flush())
            .map_err(|error| RequestError::Unreachable(io_unreachable(&error)))?;
        let (head, rest) = read_head(&mut stream)?;
        let mut body = Body::of(&head);
        if head.status != 200 {
            let text = refusal(&mut stream, &mut body, rest);
            return Err(match head.status {
                401 if self.bearer().is_some() => RequestError::Unauthorized,
                status => api_error_in(status, &text).unwrap_or_else(|| status_error(status)),
            });
        }
        if !head.content_type.contains("text/event-stream") {
            return Err(RequestError::UnexpectedBody);
        }
        stream
            .tcp()
            .set_read_timeout(Some(READ_TICK))
            .map_err(|error| RequestError::Unreachable(io_unreachable(&error)))?;
        let mut events = EventReader::default();
        let mut ended = false;
        let mut decoded = Vec::new();
        ended |= body.decode(&rest, &mut decoded);
        events.push(&decoded);
        Ok(SessionStream {
            stream,
            body,
            events,
            ended,
            heard: true,
        })
    }
}

impl SessionStream {
    /// The next event, or `None` when none came within [`READ_TICK`].
    pub fn read(&mut self) -> Result<Option<SessionEvent>, StreamError> {
        loop {
            if let Some(event) = self.events.next() {
                return Ok(Some(event));
            }
            if self.ended {
                return Err(StreamError::Closed);
            }
            let mut buffer = [0u8; 8192];
            match self.stream.read(&mut buffer) {
                Ok(0) => {
                    self.ended = true;
                }
                Ok(read) => {
                    self.heard = true;
                    let mut decoded = Vec::new();
                    self.ended |= self.body.decode(&buffer[..read], &mut decoded);
                    self.events.push(&decoded);
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    return Ok(None);
                }
                Err(error) => return Err(StreamError::Broken(error.to_string())),
            }
        }
    }
}

impl SessionStream {
    /// Whether any bytes came since the last call, a heartbeat's or a
    /// comment's included, whole events or not (the official stall guard's
    /// `onActivity`, `lib/sse.ts:142-172`).
    pub fn heard(&mut self) -> bool {
        std::mem::take(&mut self.heard)
    }
}

struct Head {
    status: u16,
    chunked: bool,
    length: Option<usize>,
    content_type: String,
}

/// Reads the answer's head, returning it and the body bytes read with it.
fn read_head(stream: &mut Stream) -> Result<(Head, Vec<u8>), RequestError> {
    let mut raw = Vec::new();
    let mut buffer = [0u8; 4096];
    let end = loop {
        if let Some(at) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if raw.len() > HEAD_LIMIT {
            return Err(RequestError::Unreachable(Unreachable::Other(
                "answer head too long".into(),
            )));
        }
        match stream.read(&mut buffer) {
            Ok(0) => {
                return Err(RequestError::Unreachable(Unreachable::Other(
                    "the server closed the connection".into(),
                )));
            }
            Ok(read) => raw.extend_from_slice(&buffer[..read]),
            Err(error) => return Err(RequestError::Unreachable(io_unreachable(&error))),
        }
    };
    let text = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or(RequestError::UnexpectedBody)?;
    let mut head = Head {
        status,
        chunked: false,
        length: None,
        content_type: String::new(),
    };
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        if name.eq_ignore_ascii_case("transfer-encoding") {
            head.chunked = value.to_ascii_lowercase().contains("chunked");
        } else if name.eq_ignore_ascii_case("content-length") {
            head.length = value.parse().ok();
        } else if name.eq_ignore_ascii_case("content-type") {
            head.content_type = value.to_ascii_lowercase();
        }
    }
    Ok((head, raw[end + 4..].to_vec()))
}

/// The body of a refused request, as far as it can be read.
fn refusal(stream: &mut Stream, body: &mut Body, rest: Vec<u8>) -> String {
    let mut text = Vec::new();
    let mut ended = body.decode(&rest, &mut text);
    let mut buffer = [0u8; 4096];
    while !ended && text.len() < HEAD_LIMIT {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => ended = body.decode(&buffer[..read], &mut text),
        }
    }
    String::from_utf8_lossy(&text).into_owned()
}

/// How the body is framed (RFC 9112 section 6).
enum Body {
    Chunked { pending: Vec<u8>, state: Chunk },
    Length(usize),
    UntilClose,
}

#[derive(Clone, Copy)]
enum Chunk {
    Size,
    Data(usize),
    DataEnd,
    Done,
}

impl Body {
    fn of(head: &Head) -> Self {
        if head.chunked {
            Self::Chunked {
                pending: Vec::new(),
                state: Chunk::Size,
            }
        } else if let Some(length) = head.length {
            Self::Length(length)
        } else {
            Self::UntilClose
        }
    }

    /// Adds the body bytes in `raw` to `out`; true once the body has ended.
    fn decode(&mut self, raw: &[u8], out: &mut Vec<u8>) -> bool {
        match self {
            Self::UntilClose => {
                out.extend_from_slice(raw);
                false
            }
            Self::Length(left) => {
                let take = raw.len().min(*left);
                out.extend_from_slice(&raw[..take]);
                *left -= take;
                *left == 0
            }
            Self::Chunked { pending, state } => {
                pending.extend_from_slice(raw);
                loop {
                    match *state {
                        Chunk::Done => return true,
                        Chunk::Size => {
                            let Some(at) = pending.windows(2).position(|w| w == b"\r\n") else {
                                return false;
                            };
                            let line = String::from_utf8_lossy(&pending[..at]).into_owned();
                            pending.drain(..at + 2);
                            let size = line.split(';').next().unwrap_or_default().trim();
                            match usize::from_str_radix(size, 16) {
                                Ok(0) => *state = Chunk::Done,
                                Ok(size) => *state = Chunk::Data(size),
                                Err(_) if size.is_empty() => {}
                                Err(_) => *state = Chunk::Done,
                            }
                        }
                        Chunk::Data(left) => {
                            if pending.is_empty() {
                                return false;
                            }
                            let take = pending.len().min(left);
                            out.extend(pending.drain(..take));
                            *state = if take == left {
                                Chunk::DataEnd
                            } else {
                                Chunk::Data(left - take)
                            };
                        }
                        Chunk::DataEnd => {
                            if pending.len() < 2 {
                                return false;
                            }
                            pending.drain(..2);
                            *state = Chunk::Size;
                        }
                    }
                }
            }
        }
    }
}

/// Splits the body into events (the HTML event-stream format): `event:`
/// names the next event, `data:` lines are joined, a blank line ends it.
#[derive(Default)]
struct EventReader {
    line: Vec<u8>,
    name: Option<String>,
    data: Vec<String>,
    ready: std::collections::VecDeque<SessionEvent>,
}

impl EventReader {
    fn push(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = String::from_utf8_lossy(&self.line)
                .trim_end_matches('\r')
                .to_owned();
            self.line.clear();
            self.take(&line);
        }
    }

    fn take(&mut self, line: &str) {
        if line.is_empty() {
            if !self.data.is_empty() {
                let data = self.data.join("\n");
                self.ready
                    .push_back(SessionEvent::parse(self.name.as_deref(), &data));
            }
            self.name = None;
            self.data.clear();
            return;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.name = Some(value.to_owned()),
            "data" => self.data.push(value.to_owned()),
            _ => {}
        }
    }

    fn next(&mut self) -> Option<SessionEvent> {
        self.ready.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::{Body, Chunk, EventReader, SessionEvent};

    #[test]
    fn chunks_split_anywhere_still_give_whole_events() {
        let event = "event: response.output_text.delta\ndata: {\"type\": \"response.output_text.delta\", \"delta\": \"Here \", \"index\": null}\n\n";
        let wire = format!("{:x}\r\n{event}\r\n0\r\n\r\n", event.len()).into_bytes();
        for split in 1..wire.len() {
            let mut body = Body::Chunked {
                pending: Vec::new(),
                state: Chunk::Size,
            };
            let mut events = EventReader::default();
            let mut out = Vec::new();
            let mut ended = body.decode(&wire[..split], &mut out);
            ended |= body.decode(&wire[split..], &mut out);
            events.push(&out);
            assert!(ended, "{split}");
            assert_eq!(
                events.next(),
                Some(SessionEvent::TextDelta {
                    delta: "Here ".into(),
                    message_id: None,
                    index: None,
                }),
                "{split}"
            );
        }
    }

    #[test]
    fn a_resolution_keeps_its_action_only_as_a_verdict_and_its_reason_only_without_one() {
        use crate::server::elicitation::{ElicitationResolution, Settled, Verdict};
        let settled = |action: &str, reason: &str| {
            let data = format!(
                r#"{{"type": "response.elicitation_resolved", "elicitation_id": "elicit_1", "action": {action}, "reason": {reason}}}"#
            );
            match SessionEvent::parse(Some("response.elicitation_resolved"), &data) {
                SessionEvent::ElicitationResolved(ElicitationResolution { id, settled }) => {
                    assert_eq!(id, "elicit_1");
                    settled
                }
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            settled(r#""accept""#, "null"),
            Settled::Verdict(Verdict::Accept)
        );
        assert_eq!(
            settled(r#""decline""#, r#""unanswered""#),
            Settled::Verdict(Verdict::Decline)
        );
        assert_eq!(settled(r#""cancel""#, "null"), Settled::Cancelled);
        assert_eq!(settled("null", r#""unanswered""#), Settled::Unanswered);
        assert_eq!(settled("null", "null"), Settled::Unknown);
        assert_eq!(settled(r#""maybe""#, "null"), Settled::Unknown);
        assert_eq!(
            SessionEvent::parse(
                Some("response.elicitation_resolved"),
                r#"{"action": "accept"}"#
            ),
            SessionEvent::Other
        );
    }

    #[test]
    fn a_status_names_what_it_waits_for_in_the_terminal_and_an_empty_reason_is_none() {
        use crate::server::wire::SessionStatus;
        let captured =
            include_str!("../../tests/fixtures/v0.24.0/sse_external_status_permission_prompt.http");
        let data = captured
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find(|data| data.contains("\"session.status\""))
            .expect("a captured status");
        assert_eq!(
            SessionEvent::parse(Some("session.status"), data),
            SessionEvent::Status {
                status: SessionStatus::Running,
                response_id: None,
                blocked_on: Some("permission prompt".into()),
            }
        );
        for reason in ["null", r#""""#] {
            assert_eq!(
                SessionEvent::parse(
                    Some("session.status"),
                    &format!(
                        r#"{{"type": "session.status", "status": "running", "blocked_on": {reason}}}"#
                    )
                ),
                SessionEvent::Status {
                    status: SessionStatus::Running,
                    response_id: None,
                    blocked_on: None,
                }
            );
        }
    }

    #[test]
    fn a_turn_names_the_model_it_runs_on() {
        let captured = include_str!("../../tests/fixtures/v0.24.0/sse_model_change_turn.sse");
        let data = captured
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find(|data| data.contains("\"session.model\""))
            .expect("a captured session.model");
        assert_eq!(
            SessionEvent::parse(Some("session.model"), data),
            SessionEvent::Model("gpt-4o".into())
        );
        assert_eq!(
            SessionEvent::parse(
                Some("session.model"),
                r#"{"type": "session.model", "model": ""}"#
            ),
            SessionEvent::Other
        );
        assert_eq!(
            SessionEvent::parse(Some("session.model_options"), "{}"),
            SessionEvent::ModelOptions
        );
    }
}
