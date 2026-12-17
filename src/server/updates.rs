//! `WS /v1/sessions/updates`: the server's live session-list updates
//! (`routes_core.py:3297-3568` at v0.24.0). Blocking, like the rest of the
//! client; read it from a thread of its own.

use std::io::ErrorKind;
use std::time::Duration;

use serde::Deserialize;
use tungstenite::client::IntoClientRequest as _;
use tungstenite::{HandshakeError, Message, WebSocket};

use super::client::{Unreachable, status_text};
#[cfg(test)]
use super::transport::tunnels;
use super::transport::{Stream, io_unreachable, open};
use super::wire::SessionRow;
use super::{Client, RequestError};

/// The path of the socket, under the server's origin.
pub const UPDATES_PATH: &str = "v1/sessions/updates";

/// How long the TCP connect and the opening handshake may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// How long [`UpdatesSocket::read`] waits for a frame before it returns
/// `None`, so its caller can act between frames.
pub const READ_TICK: Duration = Duration::from_millis(50);

/// One frame the server sent. Every frame, whatever it holds, shows the
/// connection is alive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateFrame {
    /// The watched sessions the viewer can read, in answer to a watch. It
    /// is not the whole list: an id it leaves out is not gone.
    Snapshot(Vec<SessionRow>),
    /// Watched sessions that changed, or a session that just became the
    /// viewer's to see (created, forked or shared elsewhere), watched or not.
    Changed(Vec<SessionRow>),
    /// Watched sessions that were deleted or that the viewer can no longer read.
    Removed(Vec<String>),
    /// Sent after 30 s with nothing else to send.
    Heartbeat,
    /// A host came online, went offline or changed: the frame says nothing
    /// more, so the hosts are read again (`announce_hosts_changed`,
    /// `app.py:5810-5832`; `SessionUpdatesProvider.tsx:577-580`).
    HostsChanged,
    /// `access_changed`, `projects_changed`, or a frame this client does
    /// not read.
    Other,
}

/// Why an open socket stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatesError {
    /// The server closed it, with its close code if it sent one (1012 on a
    /// server restart, 1000 when its stream task ends).
    Closed(Option<u16>),
    /// The connection broke.
    Broken(String),
}

/// An open session-updates socket.
pub struct UpdatesSocket {
    socket: WebSocket<Stream>,
}

impl Client {
    /// Opens `ws(s)://<origin>/v1/sessions/updates`, sending the bearer if
    /// the client has one and no Origin, as a native client should
    /// (`ws_origin.py:292-347`). A refused handshake is an HTTP status, never
    /// a close code: a 403 with a bearer is [`RequestError::Unauthorized`].
    pub fn session_updates(&self) -> Result<UpdatesSocket, RequestError> {
        self.open_updates(OPEN_TIMEOUT, ureq::Proxy::try_from_env())
    }

    /// Opens the socket, giving the connection and the handshake `timeout`
    /// each, through `proxy`'s CONNECT tunnel unless the proxy is not
    /// for this host.
    fn open_updates(
        &self,
        timeout: Duration,
        proxy: Option<ureq::Proxy>,
    ) -> Result<UpdatesSocket, RequestError> {
        let url = updates_url(self.base().as_str());
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|error| unreachable_other(error.to_string()))?;
        if let Some(token) = self.bearer() {
            let value = format!("Bearer {token}")
                .parse()
                .map_err(|_| RequestError::Unauthorized)?;
            request.headers_mut().insert("authorization", value);
        }
        let stream = open(&url, timeout, proxy.as_ref()).map_err(RequestError::Unreachable)?;
        match tungstenite::client::client(request, stream) {
            Ok((socket, _)) => {
                socket
                    .get_ref()
                    .tcp()
                    .set_read_timeout(Some(READ_TICK))
                    .map_err(|error| unreachable_other(error.to_string()))?;
                Ok(UpdatesSocket { socket })
            }
            Err(HandshakeError::Failure(tungstenite::Error::Http(response))) => {
                match response.status().as_u16() {
                    403 if self.bearer().is_some() => Err(RequestError::Unauthorized),
                    status => Err(RequestError::Status(status_text(status))),
                }
            }
            Err(HandshakeError::Failure(tungstenite::Error::Io(error))) => {
                Err(RequestError::Unreachable(io_unreachable(&error)))
            }
            Err(HandshakeError::Interrupted(_)) => {
                Err(RequestError::Unreachable(Unreachable::TimedOut))
            }
            Err(error) => Err(unreachable_other(error.to_string())),
        }
    }
}

impl UpdatesSocket {
    /// Replaces the watched set with `ids`; the server answers with one
    /// snapshot. Send only ids read from list rows: one that is not a
    /// 32-character hex id ends the server's stream.
    pub fn watch(&mut self, ids: &[String]) -> Result<(), UpdatesError> {
        let frame = serde_json::json!({"type": "watch", "session_ids": ids});
        self.socket
            .send(Message::text(frame.to_string()))
            .map_err(socket_error)
    }

    /// The next frame, or `None` when none came within [`READ_TICK`].
    pub fn read(&mut self) -> Result<Option<UpdateFrame>, UpdatesError> {
        match self.socket.read() {
            Ok(Message::Text(text)) => Ok(Some(UpdateFrame::parse(text.as_str()))),
            Ok(Message::Close(frame)) => Err(UpdatesError::Closed(
                frame.map(|frame| u16::from(frame.code)),
            )),
            Ok(_) => Ok(Some(UpdateFrame::Other)),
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

impl UpdateFrame {
    /// Reads one text frame. A frame this client cannot read is `Other`:
    /// it still shows the connection is alive.
    pub fn parse(text: &str) -> Self {
        #[derive(Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Wire {
            Snapshot {
                items: Vec<SessionRow>,
            },
            Changed {
                items: Vec<SessionRow>,
            },
            Removed {
                ids: Vec<String>,
            },
            Heartbeat,
            HostsChanged,
            #[serde(other)]
            Other,
        }
        match serde_json::from_str::<Wire>(text) {
            Ok(Wire::Snapshot { items }) => Self::Snapshot(items),
            Ok(Wire::Changed { items }) => Self::Changed(items),
            Ok(Wire::Removed { ids }) => Self::Removed(ids),
            Ok(Wire::Heartbeat) => Self::Heartbeat,
            Ok(Wire::HostsChanged) => Self::HostsChanged,
            Ok(Wire::Other) | Err(_) => Self::Other,
        }
    }
}

/// `ws://` for an `http://` origin, `wss://` for an `https://` one.
fn updates_url(origin: &str) -> url::Url {
    let mut url = url::Url::parse(origin)
        .and_then(|origin| origin.join(UPDATES_PATH))
        .expect("a server origin joins a path");
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme).ok();
    url
}

fn unreachable_other(detail: String) -> RequestError {
    RequestError::Unreachable(Unreachable::Other(detail))
}

fn socket_error(error: tungstenite::Error) -> UpdatesError {
    match error {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => {
            UpdatesError::Closed(None)
        }
        other => UpdatesError::Broken(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::{UpdateFrame, tunnels, updates_url};
    use crate::server::{Client, RequestError, ServerUrl, Unreachable};

    /// A CONNECT proxy on 127.0.0.1 that records the head of the request it
    /// gets, answers `status`, and on 200 serves a WebSocket handshake
    /// itself, as the server at the tunnel's end would.
    fn proxy(status: u16) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address").to_string();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let recorded = heads.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut head = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push(line.trim_end().to_owned());
                }
                recorded.lock().unwrap().push(head.join("\n"));
                let mut stream = stream;
                use std::io::Write as _;
                write!(stream, "HTTP/1.1 {status} Whatever\r\n\r\n").ok();
                if status == 200 {
                    tungstenite::accept(stream).ok();
                }
            }
        });
        (address, heads)
    }

    fn client(origin: &str) -> Client {
        Client::new(ServerUrl::parse(origin).expect("server URL"))
    }

    #[test]
    fn the_socket_goes_through_an_http_proxy_tunnel_with_its_credentials() {
        let (address, heads) = proxy(200);
        let proxy = ureq::Proxy::new(&format!("http://user:secret@{address}")).expect("proxy");
        let opened = client("https://omnigent.example.com")
            .with_bearer("access-1")
            .open_updates(Duration::from_secs(5), Some(proxy));
        assert!(
            matches!(opened, Err(RequestError::Unreachable(_))),
            "TLS starts inside the tunnel, where the proxy has no certificate"
        );
        let heads = heads.lock().unwrap().clone();
        assert_eq!(heads.len(), 1);
        let lines: Vec<&str> = heads[0].lines().collect();
        assert_eq!(lines[0], "CONNECT omnigent.example.com:443 HTTP/1.1");
        assert!(lines.contains(&"Host: omnigent.example.com:443"));
        assert!(lines.contains(&"Proxy-Authorization: Basic dXNlcjpzZWNyZXQ="));
    }

    #[test]
    fn a_plain_socket_opens_through_the_tunnel() {
        let (address, heads) = proxy(200);
        let proxy = ureq::Proxy::new(&format!("http://{address}")).expect("proxy");
        let opened = client("http://omnigent.internal:6767")
            .open_updates(Duration::from_secs(5), Some(proxy));
        assert!(opened.is_ok(), "{:?}", opened.err());
        let heads = heads.lock().unwrap().clone();
        assert_eq!(
            heads[0].lines().next(),
            Some("CONNECT omnigent.internal:6767 HTTP/1.1")
        );
        assert!(!heads[0].contains("Proxy-Authorization"));
    }

    #[test]
    fn a_proxy_that_refuses_the_tunnel_leaves_the_server_unreached() {
        let (address, _) = proxy(407);
        let proxy = ureq::Proxy::new(&format!("http://{address}")).expect("proxy");
        let opened = client("http://omnigent.internal:6767")
            .open_updates(Duration::from_secs(5), Some(proxy));
        assert_eq!(
            opened.err(),
            Some(RequestError::Unreachable(Unreachable::Other(
                "proxy refused the tunnel: 407".into()
            )))
        );
    }

    #[test]
    fn no_proxy_and_socks_proxies_connect_directly() {
        let url = updates_url("http://127.0.0.1:6767/");
        let http = ureq::Proxy::builder(ureq::ProxyProtocol::Http)
            .host("proxy.example.com")
            .port(3128)
            .build()
            .expect("proxy");
        assert!(tunnels(&http, &url));
        let bypassed = ureq::Proxy::builder(ureq::ProxyProtocol::Http)
            .host("proxy.example.com")
            .port(3128)
            .no_proxy("127.0.0.1")
            .build()
            .expect("proxy");
        assert!(!tunnels(&bypassed, &url));
        let socks = ureq::Proxy::new("socks5://proxy.example.com:1080").expect("proxy");
        assert!(!tunnels(&socks, &url));
    }

    #[test]
    fn a_handshake_the_server_never_answers_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let origin = format!("http://{}", listener.local_addr().expect("address"));
        let held = std::thread::spawn(move || listener.accept().map(|(stream, _)| stream));
        let opened = client(&origin).open_updates(Duration::from_millis(200), None);
        assert_eq!(
            opened.err(),
            Some(RequestError::Unreachable(Unreachable::TimedOut))
        );
        drop(held.join());
    }

    #[test]
    fn the_socket_lives_under_the_origin_with_the_matching_ws_scheme() {
        assert_eq!(
            updates_url("http://127.0.0.1:6952/").as_str(),
            "ws://127.0.0.1:6952/v1/sessions/updates"
        );
        assert_eq!(
            updates_url("https://omnigent.example.com/").as_str(),
            "wss://omnigent.example.com/v1/sessions/updates"
        );
    }

    #[test]
    fn frames_this_client_does_not_read_are_other() {
        assert_eq!(
            UpdateFrame::parse(r#"{"type":"heartbeat"}"#),
            UpdateFrame::Heartbeat
        );
        assert_eq!(
            UpdateFrame::parse(r#"{"type":"hosts_changed"}"#),
            UpdateFrame::HostsChanged
        );
        assert_eq!(
            UpdateFrame::parse(r#"{"type":"projects_changed"}"#),
            UpdateFrame::Other
        );
        assert_eq!(UpdateFrame::parse("not json"), UpdateFrame::Other);
        assert_eq!(
            UpdateFrame::parse(r#"{"type":"removed","ids":["a"]}"#),
            UpdateFrame::Removed(vec!["a".into()])
        );
    }
}
