use std::sync::mpsc;
use std::time::{Duration, Instant};

use async_channel::Receiver;

use super::model::Transcript;
use crate::server::stream::SessionEvent;
use crate::server::wire::ItemPage;
use crate::server::{ApiError, RequestError};
use crate::sessions::{LoadError, SessionSource};

/// How many items a page of history holds: the newest page on opening, as
/// each older one (`SESSION_HISTORY_PAGE_SIZE`, `OLDER_HISTORY_PAGE_ITEMS`,
/// `sessionsApi.ts:1800-1807`).
pub const PAGE_ITEMS: usize = 100;

/// Reads the session `id` through `source` as the official chat opens it:
/// its slim snapshot (`GET /v1/sessions/{id}?include_items=false`), then
/// its newest page of items (`GET /v1/sessions/{id}/items?limit=100&order=desc`),
/// never the older history. The official chat sends both at once; here
/// they go one after the other, so a sign-in that must be renewed is
/// renewed once. Blocking: run it in `cx.background_spawn`.
pub fn load(source: &SessionSource, id: &str) -> Result<Transcript, LoadError> {
    let snapshot = source.call(|client| client.session_slim(id))?;
    let page = source.call(|client| client.session_items(id, PAGE_ITEMS, None))?;
    Ok(Transcript::opened(snapshot, &page))
}

/// Reads the page of the session `id`'s items older than the item
/// `after` through `source`, newest first
/// (`GET /v1/sessions/{id}/items?limit=100&order=desc&after=…`, as
/// `loadMoreHistory` reads it, `chatStore.ts:4514-4575`). Blocking: run it
/// in `cx.background_spawn`.
pub fn older(source: &SessionSource, id: &str, after: &str) -> Result<ItemPage, LoadError> {
    source.call(|client| client.session_items(id, PAGE_ITEMS, Some(after)))
}

/// Whether the server says the session does not exist.
pub fn is_not_found(error: &LoadError) -> bool {
    matches!(
        error,
        LoadError::Request(RequestError::Api(ApiError { status, .. })) | LoadError::Request(RequestError::Status(status))
            if status.starts_with("404")
    )
}

/// Whether asking again may help: no answer, a server error, a timeout or
/// throttling (`isRetryableRequestError`, `lib/queryRetry.ts:27-35`).
pub fn is_retryable(error: &LoadError) -> bool {
    let status = match error {
        LoadError::Request(RequestError::Api(ApiError { status, .. }))
        | LoadError::Request(RequestError::Status(status)) => status,
        LoadError::Request(RequestError::Unauthorized) => return false,
        LoadError::Request(_) => return true,
        LoadError::Ended(_) => return false,
    };
    let code: u16 = status
        .split_whitespace()
        .next()
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    code >= 500 || matches!(code, 408 | 425 | 429)
}

/// What the stream thread reports: that the stream opened, an event, or
/// the stream's end.
pub enum Followed {
    Opened,
    Event(SessionEvent),
    Ended(StreamEnd),
}

/// How the session's stream ended. Only [`StreamEnd::Closed`] and
/// [`StreamEnd::Refused`] are final; the page opens the stream again after
/// the others (`startStreamPump`, `chatStore.ts:7352-7690`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamEnd {
    /// `data: [DONE]`: the server closed the session's stream on purpose
    /// (`server_closed`, `chatStore.ts:8814`).
    Closed,
    /// The open stream ended without `[DONE]`, broke, or sent no bytes for
    /// the stall limit (`SSE_STALL_TIMEOUT_MS`, `lib/sse.ts:109`).
    Dropped,
    /// The stream did not open: the server could not be reached, or
    /// answered with an error that asking again may mend.
    Unopened,
    /// The server refused to open the stream.
    Refused(Refusal),
    /// The server answered with something other than an event stream, such
    /// as an auth proxy's sign-in page or a redirect to it
    /// (`chatStore.ts:7553-7577`).
    NotStream,
}

impl StreamEnd {
    /// How the stream ended when it could not be opened with `error`. A
    /// redirect counts as no event stream: the official `fetch` follows it
    /// to a page that is none, such as an auth proxy's sign-in.
    fn unopened(error: &LoadError) -> Self {
        match error {
            LoadError::Request(RequestError::UnexpectedBody) => Self::NotStream,
            LoadError::Request(RequestError::Api(ApiError { status, .. }))
            | LoadError::Request(RequestError::Status(status))
                if status.starts_with('3') =>
            {
                Self::NotStream
            }
            error => Refusal::of(error).map_or(Self::Unopened, Self::Refused),
        }
    }
}

/// Why the server refused a stream (`chatStore.ts:7521-7547`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 401, or a sign-in the app no longer holds.
    Unauthorized,
    /// 403.
    Forbidden,
    /// 404.
    NotFound,
}

impl Refusal {
    /// The HTTP status the refusal stands for.
    pub fn status(self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
        }
    }
}

impl Refusal {
    /// The refusal `error` stands for, if it is one.
    pub fn of(error: &LoadError) -> Option<Self> {
        let status = match error {
            LoadError::Request(RequestError::Unauthorized) | LoadError::Ended(_) => {
                return Some(Self::Unauthorized);
            }
            LoadError::Request(RequestError::Api(ApiError { status, .. }))
            | LoadError::Request(RequestError::Status(status)) => status,
            LoadError::Request(_) => return None,
        };
        match status.split_whitespace().next() {
            Some("401") => Some(Self::Unauthorized),
            Some("403") => Some(Self::Forbidden),
            Some("404") => Some(Self::NotFound),
            _ => None,
        }
    }
}

/// The open session's live events, read from its stream on a thread of its
/// own. Dropping it stops the thread, which closes the stream within
/// [`crate::server::stream::READ_TICK`]: nothing it read reaches anyone after.
pub struct Follow {
    events: Receiver<Followed>,
    opened: Option<mpsc::Receiver<bool>>,
}

/// Opens the session `id`'s stream on a new thread. A stream that sends no
/// bytes for `stall`, heartbeats included, counts as dropped.
pub fn follow(source: SessionSource, id: String, stall: Duration) -> Follow {
    let (sent, events) = async_channel::unbounded();
    let (signal, opened) = mpsc::channel();
    std::thread::Builder::new()
        .name("session-stream".into())
        .spawn(move || {
            let stream = source.session_stream(&id);
            signal.send(stream.is_ok()).ok();
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(error) => {
                    sent.try_send(Followed::Ended(StreamEnd::unopened(&error)))
                        .ok();
                    return;
                }
            };
            if sent.try_send(Followed::Opened).is_err() {
                return;
            }
            let mut heard = Instant::now();
            let end = loop {
                if sent.is_closed() {
                    return;
                }
                match stream.read() {
                    Ok(Some(SessionEvent::Done)) => break StreamEnd::Closed,
                    Ok(Some(event)) => {
                        if sent.try_send(Followed::Event(event)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(_) => break StreamEnd::Dropped,
                }
                if stream.heard() {
                    heard = Instant::now();
                } else if heard.elapsed() >= stall {
                    break StreamEnd::Dropped;
                }
            };
            sent.try_send(Followed::Ended(end)).ok();
        })
        .ok();
    Follow {
        events,
        opened: Some(opened),
    }
}

impl Follow {
    /// Waits, blocking, until the stream answered or failed to, at most
    /// `limit`, so a snapshot read after it misses nothing the stream
    /// sends (the server keeps no history for a late subscriber,
    /// `helpers.py:10692-10696`). Only the first call waits: a stream is
    /// opened once. Says whether the stream opened, or may still: false
    /// only when its opening failed.
    pub fn wait_opened(&mut self) -> impl FnOnce(Duration) -> bool + Send + 'static {
        let opened = self.opened.take();
        move |limit| opened.is_none_or(|opened| opened.recv_timeout(limit).unwrap_or(true))
    }

    /// What the stream reported next, if anything came.
    pub fn try_next(&self) -> Option<Followed> {
        self.events.try_recv().ok()
    }
}

impl Drop for Follow {
    fn drop(&mut self) {
        self.events.close();
    }
}
