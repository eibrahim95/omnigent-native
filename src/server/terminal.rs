//! A session's terminals and the agent terminal's attach socket
//! (`routes_resources.py:1664-1782`, `terminal_attach.py` at v0.24.0).
//! Blocking, like the rest of the client: the socket is read from a thread
//! of its own.

use std::io::ErrorKind;
use std::time::Duration;

use base64::Engine as _;
use serde::Deserialize;
use tungstenite::client::IntoClientRequest as _;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::{HandshakeError, Message, WebSocket};

use super::client::{Unreachable, status_text};
use super::transport::{Stream, io_unreachable, open};
use super::{Client, RequestError};

/// How long the TCP connect and the opening handshake may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// How long [`TerminalSocket::read`] waits for a frame before it returns
/// `None`, so its caller can send between frames.
pub const TERMINAL_READ_TICK: Duration = Duration::from_millis(20);

/// The answers the official list reads as "no terminals yet"
/// (`useTerminals.ts:197`).
const SOFT_STATUSES: [&str; 4] = ["404 ", "409 ", "502 ", "503 "];

/// The largest clipboard write the official client takes
/// (`TerminalSession.ts:381-434`).
pub const CLIPBOARD_LIMIT: usize = 1024 * 1024;

/// One of a session's terminals, as the list names it (`terminals.ts:227-251`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRow {
    pub id: String,
    pub running: bool,
}

#[derive(Deserialize)]
struct TerminalList {
    #[serde(default)]
    data: Vec<WireTerminal>,
}

#[derive(Deserialize)]
struct WireTerminal {
    id: String,
    #[serde(default)]
    metadata: Option<serde_json::Value>,
}

/// One frame the server sent on the attach socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalFrame {
    /// Pane bytes, the screen seed first.
    Output(Vec<u8>),
    /// The terminal queries tmux already answers, which the client must
    /// read without answering (`TerminalQueryReplies.ts:17-29`).
    QueryReplies(Vec<String>),
    /// A copy the program in the pane asked for, decoded.
    Clipboard(Vec<u8>),
    /// A text frame this client does not read.
    Other,
}

/// Why an attach did not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttachRefusal {
    /// The server refused the viewer (`1008` before accept, an HTTP 401 or
    /// 403 on the handshake): never tried again as if it were transient.
    Unauthorized,
    /// The handshake got another HTTP answer, as `"404 Not Found"`.
    Status(String),
    /// The connection never opened.
    Unreachable(Unreachable),
}

/// Why an open attach stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalClosed {
    /// The server closed it, with its close code and reason if it sent one.
    Closed(Option<u16>, String),
    /// The connection broke.
    Broken,
}

/// How a viewer attaches: the owner writes, anyone else only reads
/// (`read_only=true`, `TerminalView.tsx:1005-1010`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachMode {
    Write,
    Read,
}

/// An open attach socket. A reading socket sends nothing: no input and no
/// size, whatever the view above it asks.
pub struct TerminalSocket {
    socket: WebSocket<Stream>,
    mode: AttachMode,
}

impl Client {
    /// The session's terminals (`GET /v1/sessions/{id}/resources/terminals`,
    /// `useTerminals.ts:255-273`). A 404, 409, 502 or 503 is no terminal yet.
    pub fn terminals(&self, session_id: &str) -> Result<Vec<TerminalRow>, RequestError> {
        let path = format!(
            "v1/sessions/{}/resources/terminals?order=asc&limit=1000",
            segment(session_id)
        );
        let list = match self.get_json::<TerminalList>(&path) {
            Ok(list) => list,
            Err(RequestError::Status(status))
                if SOFT_STATUSES.iter().any(|soft| status.starts_with(soft)) =>
            {
                return Ok(Vec::new());
            }
            Err(RequestError::Api(error))
                if SOFT_STATUSES
                    .iter()
                    .any(|soft| error.status.starts_with(soft)) =>
            {
                return Ok(Vec::new());
            }
            Err(error) => return Err(error),
        };
        Ok(list
            .data
            .into_iter()
            .map(|terminal| TerminalRow {
                running: terminal
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.get("running"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                id: terminal.id,
            })
            .collect())
    }

    /// Opens the attach socket of `terminal_id` for writing, sending the
    /// bearer in a header and never in the address, as the server reads it
    /// (`auth.py:660-695`).
    pub fn attach_terminal(
        &self,
        session_id: &str,
        terminal_id: &str,
        mode: AttachMode,
    ) -> Result<TerminalSocket, AttachRefusal> {
        self.open_attach(
            session_id,
            terminal_id,
            mode,
            OPEN_TIMEOUT,
            ureq::Proxy::try_from_env(),
        )
    }

    fn open_attach(
        &self,
        session_id: &str,
        terminal_id: &str,
        mode: AttachMode,
        timeout: Duration,
        proxy: Option<ureq::Proxy>,
    ) -> Result<TerminalSocket, AttachRefusal> {
        let url = attach_url(self.base().as_str(), session_id, terminal_id, mode);
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|_| AttachRefusal::Unreachable(Unreachable::Other(String::new())))?;
        if let Some(token) = self.bearer() {
            let value = format!("Bearer {token}")
                .parse()
                .map_err(|_| AttachRefusal::Unauthorized)?;
            request.headers_mut().insert("authorization", value);
        }
        let stream = open(&url, timeout, proxy.as_ref()).map_err(AttachRefusal::Unreachable)?;
        match tungstenite::client::client(request, stream) {
            Ok((socket, _)) => {
                socket
                    .get_ref()
                    .tcp()
                    .set_read_timeout(Some(TERMINAL_READ_TICK))
                    .map_err(|_| AttachRefusal::Unreachable(Unreachable::Other(String::new())))?;
                Ok(TerminalSocket { socket, mode })
            }
            Err(HandshakeError::Failure(tungstenite::Error::Http(response))) => {
                match response.status().as_u16() {
                    401 | 403 => Err(AttachRefusal::Unauthorized),
                    status => Err(AttachRefusal::Status(status_text(status))),
                }
            }
            Err(HandshakeError::Failure(tungstenite::Error::Io(error))) => {
                Err(AttachRefusal::Unreachable(io_unreachable(&error)))
            }
            Err(HandshakeError::Interrupted(_)) => {
                Err(AttachRefusal::Unreachable(Unreachable::TimedOut))
            }
            Err(_) => Err(AttachRefusal::Unreachable(
                Unreachable::Other(String::new()),
            )),
        }
    }
}

impl TerminalSocket {
    /// Tells the server the grid's size; tmux resizes the pane to it
    /// (`control_bridge.py:895-906`).
    pub fn resize(&mut self, columns: u16, rows: u16) -> Result<(), TerminalClosed> {
        if self.mode == AttachMode::Read {
            return Ok(());
        }
        let frame = serde_json::json!({"type": "resize", "cols": columns, "rows": rows});
        self.socket
            .send(Message::text(frame.to_string()))
            .map_err(socket_error)
    }

    /// Sends keystrokes, a paste or a mouse report as a binary frame.
    pub fn input(&mut self, bytes: &[u8]) -> Result<(), TerminalClosed> {
        if self.mode == AttachMode::Read {
            return Ok(());
        }
        self.socket
            .send(Message::binary(bytes.to_vec()))
            .map_err(socket_error)
    }

    /// The next frame, or `None` when none came within [`TERMINAL_READ_TICK`].
    pub fn read(&mut self) -> Result<Option<TerminalFrame>, TerminalClosed> {
        match self.socket.read() {
            Ok(Message::Binary(bytes)) => Ok(Some(TerminalFrame::Output(bytes.to_vec()))),
            Ok(Message::Text(text)) => Ok(Some(TerminalFrame::parse(text.as_str()))),
            Ok(Message::Close(frame)) => Err(match frame {
                Some(frame) => TerminalClosed::Closed(
                    Some(u16::from(frame.code)),
                    frame.reason.as_str().to_owned(),
                ),
                None => TerminalClosed::Closed(Some(u16::from(CloseCode::Status)), String::new()),
            }),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                Ok(None)
            }
            Err(error) => Err(socket_error(error)),
        }
    }

    /// Closes the socket normally, without waiting for the server's answer.
    pub fn close(mut self) {
        self.socket.close(None).ok();
        self.socket.flush().ok();
    }
}

impl TerminalFrame {
    /// Reads one text frame. A frame this client cannot read is `Other`,
    /// as the official client ignores it (`TerminalSession.ts:836`).
    pub fn parse(text: &str) -> Self {
        #[derive(Deserialize)]
        #[serde(tag = "type", rename_all = "kebab-case")]
        enum Wire {
            TmuxReplies {
                #[serde(default)]
                queries: Vec<String>,
            },
            ClipboardWrite {
                encoding: String,
                data: String,
            },
            #[serde(other)]
            Other,
        }
        match serde_json::from_str::<Wire>(text) {
            Ok(Wire::TmuxReplies { queries }) => Self::QueryReplies(queries),
            Ok(Wire::ClipboardWrite { encoding, data }) if encoding == "base64" => {
                match clipboard_bytes(&data) {
                    Some(bytes) => Self::Clipboard(bytes),
                    None => Self::Other,
                }
            }
            _ => Self::Other,
        }
    }
}

/// The bytes of a canonical base64 payload of at most [`CLIPBOARD_LIMIT`]
/// bytes (`TerminalSession.ts:409-427`).
fn clipboard_bytes(data: &str) -> Option<Vec<u8>> {
    let engine = base64::engine::general_purpose::STANDARD;
    let bytes = engine.decode(data).ok()?;
    (bytes.len() <= CLIPBOARD_LIMIT && engine.encode(&bytes) == data).then_some(bytes)
}

/// `ws://` or `wss://` for the server's origin, with no query: the attach
/// is for writing, and the server learns the size from the first frame.
fn attach_url(origin: &str, session_id: &str, terminal_id: &str, mode: AttachMode) -> url::Url {
    let path = format!(
        "v1/sessions/{}/resources/terminals/{}/attach",
        segment(session_id),
        segment(terminal_id)
    );
    let mut url = url::Url::parse(origin)
        .and_then(|origin| origin.join(&path))
        .expect("a server origin joins a path");
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme).ok();
    if mode == AttachMode::Read {
        url.set_query(Some("read_only=true"));
    }
    url
}

fn segment(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

fn socket_error(error: tungstenite::Error) -> TerminalClosed {
    match error {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => {
            TerminalClosed::Closed(None, String::new())
        }
        _ => TerminalClosed::Broken,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attach_address_carries_no_query_and_follows_the_scheme() {
        let url = attach_url(
            "https://example.com/",
            "s 1",
            "terminal_tui_main",
            AttachMode::Write,
        );
        assert_eq!(
            url.as_str(),
            "wss://example.com/v1/sessions/s%201/resources/terminals/terminal_tui_main/attach"
        );
        assert!(
            attach_url("http://127.0.0.1:7160/", "a", "b", AttachMode::Write)
                .as_str()
                .starts_with("ws://")
        );
    }

    #[test]
    fn a_reader_asks_for_read_only_and_nothing_else() {
        assert_eq!(
            attach_url("http://127.0.0.1:7160/", "a", "b", AttachMode::Read).as_str(),
            "ws://127.0.0.1:7160/v1/sessions/a/resources/terminals/b/attach?read_only=true"
        );
    }

    #[test]
    fn text_frames_read_as_the_official_client_reads_them() {
        assert_eq!(
            TerminalFrame::parse(r#"{"type":"tmux-replies","queries":["da1","dsr:6"]}"#),
            TerminalFrame::QueryReplies(vec!["da1".into(), "dsr:6".into()])
        );
        assert_eq!(
            TerminalFrame::parse(r#"{"type":"clipboard-write","encoding":"base64","data":"aGk="}"#),
            TerminalFrame::Clipboard(b"hi".to_vec())
        );
        for other in [
            r#"{"type":"clipboard-write","encoding":"base64","data":"aGk"}"#,
            r#"{"type":"clipboard-write","encoding":"utf8","data":"hi"}"#,
            r#"{"type":"something-new"}"#,
            "not json",
        ] {
            assert_eq!(TerminalFrame::parse(other), TerminalFrame::Other, "{other}");
        }
    }
}
