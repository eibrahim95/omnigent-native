//! The loopback listener the server's sign-in sends the browser back to,
//! answering as the official desktop app's does (`loopback-oauth.js` and the
//! pages in `oidc-credentials.js` at v0.24.0).

use std::collections::HashMap;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What the browser brought back for the attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Callback {
    /// The one-time code to exchange.
    Code(String),
    /// The server or the identity provider ended the sign-in, as with
    /// `access_denied`; `description` is its explanation, when it gave one.
    Error {
        error: String,
        description: Option<String>,
    },
    /// The state matched but no code came with it.
    NoCode,
}

pub const CALLBACK_PATH: &str = "/callback";

/// The page shown in the browser tab once the code arrived. It does not say
/// that sign-in succeeded: the app exchanges the code afterwards.
pub const RECEIVED_PAGE: &str = "<html><body style=\"font-family:system-ui;text-align:center;padding:60px\"><h2>Sign-in received</h2><p>Return to Omnigent to finish connecting, then close this tab.</p></body></html>";
pub const FAILED_PAGE: &str = "<html><body style=\"font-family:system-ui;text-align:center;padding:60px\"><h2>Sign-in was not completed</h2><p>Close this tab and try connecting again in Omnigent.</p></body></html>";
pub const INCOMPLETE_PAGE: &str = "<html><body style=\"font-family:system-ui;text-align:center;padding:60px\"><h2>Sign-in could not be completed</h2><p>Close this tab and try connecting again in Omnigent.</p></body></html>";
pub const MISMATCH_TEXT: &str = "This callback does not match the current sign-in.";

/// How often the listener looks for a connection, and so how long it may
/// take to notice it was closed.
const POLL: Duration = Duration::from_millis(20);
/// How often the app looks for the callback the listener received.
pub const CALLBACK_POLL: Duration = Duration::from_millis(50);
/// How long a connection may take to send its whole request head. Each
/// connection is read on its own, so a slow one never holds up another.
const HEAD_WAIT: Duration = Duration::from_secs(3);
const MAX_REQUEST_HEAD: usize = 16 * 1024;

/// A listener on `127.0.0.1` at a port the system picked, waiting for the
/// one callback that carries the attempt's state. A callback with another
/// state, or another path, is answered and the wait goes on; the matching
/// one ends it, closes the port and drops every other connection still
/// sending its request. Closing or dropping the listener does the same.
pub struct CallbackListener {
    shared: Arc<Mutex<Shared>>,
    redirect_uri: String,
    received: async_channel::Receiver<Callback>,
}

/// The port and the connections still sending their request; `listener`
/// is `None` once the attempt has ended.
struct Shared {
    listener: Option<TcpListener>,
    reading: HashMap<u64, TcpStream>,
    next: u64,
}

impl Shared {
    /// Ends the wait unless it already ended, keeping connection `keep`
    /// open to be answered. Reports whether this call ended it.
    fn end(&mut self, keep: Option<u64>) -> bool {
        if self.listener.take().is_none() {
            return false;
        }
        for (id, stream) in self.reading.drain() {
            if Some(id) != keep {
                stream.shutdown(Shutdown::Both).ok();
            }
        }
        true
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

impl CallbackListener {
    pub fn bind(state: String) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Mutex::new(Shared {
            listener: Some(listener),
            reading: HashMap::new(),
            next: 0,
        }));
        let (sender, received) = async_channel::bounded(1);
        let waiting = shared.clone();
        std::thread::spawn(move || wait(&waiting, &Arc::<str>::from(state), &sender));
        Ok(Self {
            shared,
            redirect_uri: format!("http://127.0.0.1:{port}{CALLBACK_PATH}"),
            received,
        })
    }

    /// `http://127.0.0.1:<port>/callback`.
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// The matching callback, once it has come. The listener's own thread
    /// never wakes the caller, so a UI test stays on its one thread: poll.
    pub fn try_callback(&self) -> Option<Callback> {
        self.received.try_recv().ok()
    }

    pub fn close(&self) {
        lock(&self.shared).end(None);
    }
}

impl Drop for CallbackListener {
    fn drop(&mut self) {
        self.close();
    }
}

fn wait(shared: &Arc<Mutex<Shared>>, state: &Arc<str>, sender: &async_channel::Sender<Callback>) {
    loop {
        let accepted = {
            let mut guard = lock(shared);
            let Some(listener) = guard.listener.as_ref() else {
                return;
            };
            match listener.accept() {
                Ok((stream, _)) => stream.try_clone().map(|reading| {
                    let id = guard.next;
                    guard.next += 1;
                    guard.reading.insert(id, reading);
                    (id, stream)
                }),
                Err(error) => Err(error),
            }
        };
        match accepted {
            Ok((id, stream)) => {
                let (shared, state, sender) = (shared.clone(), state.clone(), sender.clone());
                std::thread::spawn(move || {
                    answer(&stream, &state, |callback| {
                        if lock(&shared).end(Some(id)) {
                            sender.try_send(callback).ok();
                            true
                        } else {
                            false
                        }
                    });
                    lock(&shared).reading.remove(&id);
                });
            }
            Err(_) => std::thread::sleep(POLL),
        }
    }
}

/// Answers one request. A callback for the attempt is handed to `end`,
/// which closes the port, before its page is sent; when `end` reports the
/// attempt had already ended, the connection is dropped unanswered.
fn answer(stream: &TcpStream, state: &str, end: impl FnOnce(Callback) -> bool) {
    let Some(target) = read_target(stream) else {
        respond(stream, "404 Not Found", None, "");
        return;
    };
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).ok();
    let Some(url) = url.filter(|url| url.path() == CALLBACK_PATH) else {
        respond(stream, "404 Not Found", None, "");
        return;
    };
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    if param("state").as_deref() != Some(state) {
        respond(stream, "400 Bad Request", Some("text/plain"), MISMATCH_TEXT);
        return;
    }
    let (status, page, callback) = if let Some(error) = param("error") {
        let description = param("error_description").filter(|d| !d.trim().is_empty());
        let callback = Callback::Error { error, description };
        ("400 Bad Request", FAILED_PAGE, callback)
    } else {
        match param("code").filter(|code| !code.is_empty()) {
            Some(code) => ("200 OK", RECEIVED_PAGE, Callback::Code(code)),
            None => ("400 Bad Request", INCOMPLETE_PAGE, Callback::NoCode),
        }
    };
    if end(callback) {
        respond(stream, status, Some("text/html"), page);
    }
}

/// The request target of the request line, as `/callback?code=…`, once the
/// whole request head came within [`HEAD_WAIT`].
fn read_target(mut stream: &TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    let deadline = Instant::now() + HEAD_WAIT;
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && !head.windows(2).any(|w| w == b"\n\n") {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 || head.len() + read > MAX_REQUEST_HEAD {
            return None;
        }
        head.extend_from_slice(&chunk[..read]);
    }
    let line = head.split(|&b| b == b'\n').next()?;
    let target = std::str::from_utf8(line).ok()?.split_whitespace().nth(1)?;
    target.starts_with('/').then(|| target.to_owned())
}

fn respond(mut stream: &TcpStream, status: &str, content_type: Option<&str>, body: &str) {
    let content_type = content_type
        .map(|value| format!("Content-Type: {value}\r\n"))
        .unwrap_or_default();
    let response = format!(
        "HTTP/1.1 {status}\r\n{content_type}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).ok();
    stream.flush().ok();
}

#[cfg(test)]
mod tests {
    use std::net::TcpStream;

    use super::*;

    fn get(redirect_uri: &str, target: &str) -> io::Result<String> {
        let authority = redirect_uri
            .trim_start_matches("http://")
            .trim_end_matches(CALLBACK_PATH);
        let mut stream = TcpStream::connect(authority)?;
        write!(stream, "GET {target} HTTP/1.1\r\nHost: {authority}\r\n\r\n")?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response)
    }

    fn body(response: &str) -> &str {
        response.split_once("\r\n\r\n").map_or("", |(_, body)| body)
    }

    #[test]
    fn listens_on_the_loopback_address_at_a_port_the_system_picked() {
        let listener = CallbackListener::bind("s".into()).expect("binds");
        let uri = listener.redirect_uri();
        let port: u16 = uri
            .strip_prefix("http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/callback"))
            .and_then(|port| port.parse().ok())
            .expect(uri);
        assert_ne!(port, 0);
    }

    #[test]
    fn the_matching_callback_gets_the_received_page_and_closes_the_port() {
        let listener = CallbackListener::bind("good-state".into()).expect("binds");
        let uri = listener.redirect_uri().to_owned();

        let response = get(&uri, "/callback?code=abc&state=good-state").expect("answered");

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(response.contains("Content-Type: text/html\r\n"));
        assert_eq!(body(&response), RECEIVED_PAGE);
        let callback = listener.received.recv_blocking().ok();
        assert_eq!(callback, Some(Callback::Code("abc".into())));
        assert!(get(&uri, "/callback?code=abc&state=good-state").is_err());
    }

    #[test]
    fn other_paths_and_states_are_answered_and_the_wait_goes_on() {
        let listener = CallbackListener::bind("good-state".into()).expect("binds");
        let uri = listener.redirect_uri().to_owned();

        let other = get(&uri, "/other?code=x&state=good-state").expect("answered");
        assert!(other.starts_with("HTTP/1.1 404 Not Found\r\n"), "{other}");
        assert_eq!(body(&other), "");
        for target in ["/callback?code=x&state=wrong", "/callback?code=x"] {
            let mismatch = get(&uri, target).expect("answered");
            assert!(mismatch.starts_with("HTTP/1.1 400 Bad Request\r\n"));
            assert!(mismatch.contains("Content-Type: text/plain\r\n"));
            assert_eq!(body(&mismatch), MISMATCH_TEXT);
        }

        let response = get(&uri, "/callback?code=good&state=good-state").expect("still open");
        assert_eq!(body(&response), RECEIVED_PAGE);
        let callback = listener.received.recv_blocking().ok();
        assert_eq!(callback, Some(Callback::Code("good".into())));
    }

    #[test]
    fn a_provider_error_and_a_missing_code_end_the_wait_with_their_pages() {
        let listener = CallbackListener::bind("st".into()).expect("binds");
        let response = get(
            listener.redirect_uri(),
            "/callback?error=access_denied&error_description=Sign-in+was+cancelled.&state=st",
        )
        .expect("answered");
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        assert_eq!(body(&response), FAILED_PAGE);
        assert_eq!(
            listener.received.recv_blocking().ok(),
            Some(Callback::Error {
                error: "access_denied".into(),
                description: Some("Sign-in was cancelled.".into()),
            })
        );

        let listener = CallbackListener::bind("st".into()).expect("binds");
        let response = get(listener.redirect_uri(), "/callback?state=st").expect("answered");
        assert_eq!(body(&response), INCOMPLETE_PAGE);
        assert_eq!(
            listener.received.recv_blocking().ok(),
            Some(Callback::NoCode)
        );
    }

    fn authority(redirect_uri: &str) -> &str {
        redirect_uri
            .trim_start_matches("http://")
            .trim_end_matches(CALLBACK_PATH)
    }

    #[test]
    fn an_idle_connection_does_not_hold_up_the_callback() {
        let listener = CallbackListener::bind("st".into()).expect("binds");
        let uri = listener.redirect_uri().to_owned();
        let _idle = TcpStream::connect(authority(&uri)).expect("connects");
        let mut trickling = TcpStream::connect(authority(&uri)).expect("connects");
        trickling.write_all(b"GET /call").expect("writes");
        std::thread::sleep(Duration::from_millis(100));

        let started = std::time::Instant::now();
        let response = get(&uri, "/callback?code=abc&state=st").expect("answered");

        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(body(&response), RECEIVED_PAGE);
        assert_eq!(listener.try_callback(), Some(Callback::Code("abc".into())));
    }

    #[test]
    fn a_second_callback_on_a_connection_opened_before_the_first_is_not_used() {
        let listener = CallbackListener::bind("st".into()).expect("binds");
        let uri = listener.redirect_uri().to_owned();
        let mut early = TcpStream::connect(authority(&uri)).expect("connects");
        std::thread::sleep(Duration::from_millis(100));

        let response = get(&uri, "/callback?code=first&state=st").expect("answered");
        assert_eq!(body(&response), RECEIVED_PAGE);
        let late =
            write!(early, "GET /callback?code=second&state=st HTTP/1.1\r\n\r\n").and_then(|()| {
                let mut answer = String::new();
                early.read_to_string(&mut answer).map(|_| answer)
            });

        assert!(
            late.as_ref().is_err() || late.as_ref().is_ok_and(String::is_empty),
            "{late:?}"
        );
        assert_eq!(
            listener.received.recv_blocking().ok(),
            Some(Callback::Code("first".into()))
        );
        assert_eq!(listener.received.recv_blocking().ok(), None);
    }

    #[test]
    fn closing_the_listener_drops_connections_still_sending_their_request() {
        let listener = CallbackListener::bind("st".into()).expect("binds");
        let uri = listener.redirect_uri().to_owned();
        let mut waiting = TcpStream::connect(authority(&uri)).expect("connects");
        std::thread::sleep(Duration::from_millis(100));

        listener.close();
        waiting
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("timeout");
        let mut answer = Vec::new();
        let read = waiting.read_to_end(&mut answer);

        assert!(
            matches!(read, Ok(0))
                || read
                    .as_ref()
                    .is_err_and(|e| e.kind() != io::ErrorKind::WouldBlock
                        && e.kind() != io::ErrorKind::TimedOut),
            "{read:?}"
        );
    }

    #[test]
    fn a_closed_listener_refuses_connections_and_reports_no_callback() {
        let listener = CallbackListener::bind("st".into()).expect("binds");
        let uri = listener.redirect_uri().to_owned();
        listener.close();
        assert!(get(&uri, "/callback?code=a&state=st").is_err());
        assert_eq!(listener.received.recv_blocking().ok(), None);
    }
}
