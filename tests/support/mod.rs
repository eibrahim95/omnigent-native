#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use omnigent_native::browser_sign_in::{Browser, BrowserError};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tungstenite::protocol::{CloseFrame, Role};
use tungstenite::{Message, WebSocket};

/// One request the fixture server received, as it arrived on the wire.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

type Routes = Arc<Mutex<HashMap<String, VecDeque<Vec<u8>>>>>;

/// A local HTTP/1.1 server that answers each path with a raw response
/// captured from a v0.24.0 server (`tests/fixtures/v0.24.0/*.http`) and
/// records every request.
pub struct FixtureServer {
    origin: String,
    routes: Routes,
    requests: Arc<Mutex<Vec<Request>>>,
    updates: UpdatesStub,
    terminals: UpdatesStub,
    streams: EventStreams,
    holds: Holds,
    down: Arc<std::sync::atomic::AtomicBool>,
}

impl FixtureServer {
    pub fn start(routes: &[(&str, &str)]) -> Self {
        Self::start_on("127.0.0.1:0", routes)
    }

    /// Listens on `address`, as `"[::1]:0"`.
    pub fn start_on(address: &str, routes: &[(&str, &str)]) -> Self {
        let routes: HashMap<String, VecDeque<Vec<u8>>> = routes
            .iter()
            .map(|(path, fixture)| ((*path).to_owned(), VecDeque::from([load_fixture(fixture)])))
            .collect();
        let routes: Routes = Arc::new(Mutex::new(routes));
        let served = routes.clone();
        let listener = TcpListener::bind(address).expect("bind a local port");
        let origin = format!("http://{}", listener.local_addr().expect("local address"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let updates = UpdatesStub::default();
        let sockets = updates.clone();
        let terminals = UpdatesStub::default();
        let attaches = terminals.clone();
        let streams = EventStreams::default();
        let streamed = streams.clone();
        let holds = Holds::default();
        let held = holds.clone();
        let down = holds.down.clone();
        let refusing = down.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if refusing.load(std::sync::atomic::Ordering::SeqCst) {
                    drop(stream);
                    continue;
                }
                let routes = served.clone();
                let recorded = recorded.clone();
                let sockets = sockets.clone();
                let attaches = attaches.clone();
                let streamed = streamed.clone();
                let held = held.clone();
                std::thread::spawn(move || {
                    serve(
                        stream, &routes, &recorded, &sockets, &attaches, &streamed, &held,
                    )
                });
            }
        });
        Self {
            origin,
            routes,
            requests,
            updates,
            terminals,
            streams,
            holds,
            down,
        }
    }

    /// From now on, every connection is closed before anything is read,
    /// as when the server has gone away, and the live updates socket open
    /// now breaks.
    pub fn go_down(&self) {
        self.down.store(true, std::sync::atomic::Ordering::SeqCst);
        if self.updates.open() > 0 {
            self.updates.close(1001);
        }
    }

    /// The server answers again.
    pub fn come_back(&self) {
        self.down.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// From now on, a request to `path` is recorded at once but answered
    /// only after the returned gate is released. The GPUI test scheduler
    /// runs `cx.background_spawn` inline, so only hold a route read off it
    /// (on a named thread, as the approval resolve POST is): driving the
    /// page while it reads a held path blocks the test thread until the
    /// client's request timeout.
    pub fn hold(&self, path: &str) -> Gate {
        let gate = Gate::default();
        self.holds
            .gates
            .lock()
            .unwrap()
            .insert(path.to_owned(), gate.clone());
        gate
    }

    /// The scripted event streams (`GET /v1/sessions/{id}/stream`) on the
    /// same port.
    pub fn streams(&self) -> &EventStreams {
        &self.streams
    }

    /// The scripted `WS /v1/sessions/updates` on the same port.
    pub fn updates(&self) -> &UpdatesStub {
        &self.updates
    }

    /// The scripted terminal attach sockets
    /// (`WS /v1/sessions/{id}/resources/terminals/{id}/attach`) on the same port.
    pub fn terminals(&self) -> &UpdatesStub {
        &self.terminals
    }

    /// From now on, `path` answers with each of `fixtures` in turn, then
    /// keeps answering with the last one.
    pub fn set_route(&self, path: &str, fixtures: &[&str]) {
        let responses = fixtures
            .iter()
            .map(|fixture| load_fixture(fixture))
            .collect();
        self.routes
            .lock()
            .unwrap()
            .insert(path.to_owned(), responses);
    }

    /// The requests sent to `path`.
    pub fn requests_to(&self, path: &str) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| request.path == path)
            .collect()
    }

    /// `http://127.0.0.1:<port>`, with no trailing slash.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// `127.0.0.1:<port>` or `[::1]:<port>`: the origin without its scheme.
    pub fn authority(&self) -> &str {
        self.origin.trim_start_matches("http://")
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

/// A listener that records the first bytes of each connection and closes it,
/// to tell a TLS handshake from plain HTTP without a certificate.
pub struct WireProbe {
    authority: String,
    openings: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl WireProbe {
    /// Listens on `address`, as `"127.0.0.2:0"`.
    pub fn start_on(address: &str) -> Self {
        let listener = TcpListener::bind(address).expect("bind a local port");
        let authority = listener.local_addr().expect("local address").to_string();
        let openings = Arc::new(Mutex::new(Vec::new()));
        let recorded = openings.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut opening = [0u8; 3];
                let read = stream.read(&mut opening).unwrap_or(0);
                recorded.lock().unwrap().push(opening[..read].to_vec());
            }
        });
        Self {
            authority,
            openings,
        }
    }

    /// `127.0.0.2:<port>`.
    pub fn authority(&self) -> &str {
        &self.authority
    }

    /// One entry per connection: true when it opened with a TLS handshake
    /// record (content type 22, version 3.x), false for anything else.
    pub fn tls_handshakes(&self) -> Vec<bool> {
        self.openings
            .lock()
            .unwrap()
            .iter()
            .map(|opening| opening.starts_with(&[0x16, 0x03]))
            .collect()
    }
}

/// A TLS listener on 127.0.0.1 whose certificate is self-signed, so no
/// trust store accepts it. It completes no request.
pub struct UntrustedTlsServer {
    authority: String,
}

impl UntrustedTlsServer {
    pub fn start() -> Self {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls");
        let cert = CertificateDer::from_pem_file(fixtures.join("self_signed.crt")).expect("cert");
        let key = PrivateKeyDer::from_pem_file(fixtures.join("self_signed.key")).expect("key");
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("protocol versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .expect("server config");
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let authority = listener.local_addr().expect("local address").to_string();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let config = config.clone();
                std::thread::spawn(move || {
                    let mut conn = rustls::ServerConnection::new(config).expect("connection");
                    while conn.is_handshaking() {
                        if conn.complete_io(&mut stream).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        Self { authority }
    }

    /// `127.0.0.1:<port>`.
    pub fn authority(&self) -> &str {
        &self.authority
    }
}

/// What the test browser does with a URL it is asked to open.
#[derive(Clone, Debug)]
pub enum BrowserAct {
    /// Takes the URL and does nothing more, as a browser whose user has not
    /// finished signing in.
    Wait,
    /// Refuses to open, as with no browser installed.
    Fail(String),
    /// Signs in at once: comes back to the login URL's redirect URI with
    /// `code` and the login URL's state.
    ReturnCode(String),
}

/// One URL the app asked the browser to open.
#[derive(Clone, Debug)]
pub struct Opened {
    pub url: String,
    /// Whether the URL's `native_redirect_uri` accepted a connection at the
    /// moment the browser was asked to open it.
    pub redirect_listening: bool,
}

impl Opened {
    /// The value of query parameter `name`.
    pub fn param(&self, name: &str) -> Option<String> {
        query_param(&self.url, name)
    }

    /// The query parameter names, in order.
    pub fn param_names(&self) -> Vec<String> {
        url::Url::parse(&self.url)
            .expect("an absolute URL")
            .query_pairs()
            .map(|(key, _)| key.into_owned())
            .collect()
    }

    pub fn redirect_uri(&self) -> String {
        self.param("native_redirect_uri")
            .expect("native_redirect_uri")
    }

    pub fn state(&self) -> String {
        self.param("native_state").expect("native_state")
    }
}

/// A browser for tests: it records every URL, never opens a real browser,
/// and can play the user's browser coming back to the app.
pub struct FakeBrowser {
    act: Mutex<BrowserAct>,
    opened: Mutex<Vec<Opened>>,
}

impl FakeBrowser {
    pub fn shared() -> Arc<Self> {
        Arc::new(Self {
            act: Mutex::new(BrowserAct::Wait),
            opened: Mutex::new(Vec::new()),
        })
    }

    pub fn act(&self, act: BrowserAct) {
        *self.act.lock().unwrap() = act;
    }

    pub fn opened(&self) -> Vec<Opened> {
        self.opened.lock().unwrap().clone()
    }

    pub fn last(&self) -> Opened {
        self.opened().pop().expect("the browser was opened")
    }

    /// Comes back to the last login URL's redirect URI with `query`, as the
    /// server sends the browser, and returns the raw HTTP answer.
    pub fn come_back(&self, query: &[(&str, &str)]) -> std::io::Result<String> {
        callback(&self.last().redirect_uri(), query)
    }

    /// Comes back with `code` and the attempt's own state.
    pub fn come_back_with_code(&self, code: &str) -> std::io::Result<String> {
        let state = self.last().state();
        self.come_back(&[("code", code), ("state", &state)])
    }
}

impl Browser for FakeBrowser {
    fn open(&self, url: &str) -> Result<(), BrowserError> {
        let redirect = query_param(url, "native_redirect_uri");
        let redirect_listening = redirect
            .as_deref()
            .and_then(|uri| url::Url::parse(uri).ok())
            .and_then(|uri| uri.socket_addrs(|| None).ok())
            .and_then(|addrs| addrs.first().copied())
            .is_some_and(|addr| TcpStream::connect(addr).is_ok());
        self.opened.lock().unwrap().push(Opened {
            url: url.to_owned(),
            redirect_listening,
        });
        match self.act.lock().unwrap().clone() {
            BrowserAct::Wait => Ok(()),
            BrowserAct::Fail(detail) => Err(BrowserError(detail)),
            BrowserAct::ReturnCode(code) => {
                let state = query_param(url, "native_state").unwrap_or_default();
                callback(
                    &redirect.unwrap_or_default(),
                    &[("code", &code), ("state", &state)],
                )
                .map(drop)
                .map_err(|error| BrowserError(error.to_string()))
            }
        }
    }
}

fn query_param(url: &str, name: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()?
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// `GET <redirect_uri>?<query>` over a fresh connection, as a browser
/// follows the server's redirect, returning the raw answer.
pub fn callback(redirect_uri: &str, query: &[(&str, &str)]) -> std::io::Result<String> {
    let mut url = url::Url::parse(redirect_uri).expect("redirect URI");
    url.query_pairs_mut().extend_pairs(query);
    let authority = format!(
        "{}:{}",
        url.host_str().unwrap_or_default(),
        url.port().unwrap_or(80)
    );
    let mut stream = TcpStream::connect(&authority)?;
    write!(
        stream,
        "GET {}?{} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n",
        url.path(),
        url.query().unwrap_or_default()
    )?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

/// `GET <target>` on the host and port of `redirect_uri`, returning the raw answer.
pub fn request(redirect_uri: &str, target: &str) -> std::io::Result<String> {
    send(
        redirect_uri,
        format!("GET {target} HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes(),
    )
}

/// Sends `bytes` to the host and port of `redirect_uri` and returns all it answers.
pub fn send(redirect_uri: &str, bytes: &[u8]) -> std::io::Result<String> {
    let url = url::Url::parse(redirect_uri).expect("redirect URI");
    let authority = format!(
        "{}:{}",
        url.host_str().unwrap_or_default(),
        url.port().unwrap_or(80)
    );
    let mut stream = TcpStream::connect(&authority)?;
    stream.write_all(bytes)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer)?;
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

/// An origin on which nothing listens: the port was bound, then released.
pub fn closed_origin() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
    let origin = format!("http://{}", listener.local_addr().expect("local address"));
    drop(listener);
    origin
}

/// The slim snapshot a transcript opens with (`GET /v1/sessions/{id}`
/// without its items).
pub fn slim_path(id: &str) -> String {
    format!("/v1/sessions/{id}?include_items=false&include_usage=false")
}

/// The newest page of the session's items, which a transcript opens with.
pub fn newest_page_path(id: &str) -> String {
    format!("/v1/sessions/{id}/items?limit=100&order=desc")
}

/// The routes that open the session `id` as the full snapshot fixture
/// `snapshot` holds it: its slim snapshot and its items as the newest
/// page (`synthetic_slim_*` and `synthetic_items_*`, derived from it). A
/// fixture with no such pair, such as a server error, answers both.
pub fn session_routes(id: &str, snapshot: &str) -> [(String, String); 2] {
    let (slim, items) = session_fixtures(snapshot);
    [(slim_path(id), slim), (newest_page_path(id), items)]
}

/// The slim snapshot and newest page fixtures derived from `snapshot`, or
/// `snapshot` itself twice when it has none.
pub fn session_fixtures(snapshot: &str) -> (String, String) {
    let stem = snapshot.trim_end_matches(".http");
    let stem = stem.strip_prefix("synthetic_").unwrap_or(stem);
    let (slim, items) = (
        format!("synthetic_slim_{stem}.http"),
        format!("synthetic_items_{stem}.http"),
    );
    if fixture_dir().join(&slim).exists() {
        (slim, items)
    } else {
        (snapshot.to_owned(), snapshot.to_owned())
    }
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v0.24.0")
}

impl FixtureServer {
    /// From now on, the session `id` opens as each of `snapshots` in turn
    /// (see [`session_routes`]), then keeps opening as the last one. A
    /// fixture with no derived pair (a refusal, a server error) answers
    /// the slim snapshot alone: a reading whose slim snapshot fails asks
    /// for no page, so the pages stay in step with the readings that do.
    pub fn set_session(&self, id: &str, snapshots: &[&str]) {
        let (slims, pages): (Vec<String>, Vec<String>) = snapshots
            .iter()
            .map(|snapshot| session_fixtures(snapshot))
            .unzip();
        let pages: Vec<&str> = pages
            .iter()
            .zip(&slims)
            .filter(|(page, slim)| page != slim)
            .map(|(page, _)| page.as_str())
            .collect();
        let slims: Vec<&str> = slims.iter().map(String::as_str).collect();
        self.set_route(&slim_path(id), &slims);
        if !pages.is_empty() {
            self.set_route(&newest_page_path(id), &pages);
        }
    }

    /// A route whose answer the test writes itself: `body` as a 200 JSON
    /// answer.
    pub fn set_json(&self, path: &str, body: &str) {
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        self.routes
            .lock()
            .unwrap()
            .insert(path.to_owned(), VecDeque::from([response.into_bytes()]));
    }

    /// A route whose answer the test writes itself: `body` as a 200
    /// answer of the type `kind`.
    pub fn set_bytes(&self, path: &str, kind: &str, body: &[u8]) {
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(body);
        self.routes
            .lock()
            .unwrap()
            .insert(path.to_owned(), VecDeque::from([response]));
    }
}

fn load_fixture(name: &str) -> Vec<u8> {
    let path = fixture_dir().join(name);
    let raw = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut rest = raw.as_slice();
    while rest.starts_with(b"#") {
        let end = rest
            .iter()
            .position(|&b| b == b'\n')
            .map_or(rest.len(), |i| i + 1);
        rest = &rest[end..];
    }
    with_crlf_head(rest)
}

/// A synthetic fixture written with `\n` line ends and no length, as
/// `stub_server.py` reads them, made a valid HTTP/1.1 answer; a captured
/// one comes back unchanged.
fn with_crlf_head(raw: &[u8]) -> Vec<u8> {
    if raw.windows(4).any(|window| window == b"\r\n\r\n") {
        return raw.to_vec();
    }
    let Some(end) = raw.windows(2).position(|window| window == b"\n\n") else {
        return raw.to_vec();
    };
    let (head, body) = (&raw[..end], &raw[end + 2..]);
    let mut answer: Vec<u8> = Vec::new();
    for line in head.split(|&byte| byte == b'\n') {
        if line.to_ascii_lowercase().starts_with(b"content-length:") {
            continue;
        }
        answer.extend_from_slice(line);
        answer.extend_from_slice(b"\r\n");
    }
    answer.extend_from_slice(format!("content-length: {}\r\n\r\n", body.len()).as_bytes());
    answer.extend_from_slice(body);
    answer
}

/// The path the session-updates socket opens on.
pub const UPDATES_PATH: &str = "/v1/sessions/updates";

/// How often a stub socket looks for frames to send between reads.
const STUB_TICK: Duration = Duration::from_millis(10);

/// A scripted `WS /v1/sessions/updates`: it accepts every handshake unless
/// told to refuse, records what each connection sends, and sends what the
/// test gives it on the latest connection. It sends nothing on its own.
#[derive(Clone, Default)]
pub struct UpdatesStub(Arc<Mutex<Sockets>>);

#[derive(Default)]
struct Sockets {
    refuse: Option<u16>,
    connections: Vec<Connection>,
    /// Frames each new connection sends as soon as it opens.
    greeting: Vec<Outgoing>,
}

struct Connection {
    handshake: Request,
    received: Vec<String>,
    received_binary: Vec<Vec<u8>>,
    outbox: VecDeque<Outgoing>,
    open: bool,
}

#[derive(Clone)]
enum Outgoing {
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String),
}

impl UpdatesStub {
    /// From now on, answers each handshake with `status` instead of
    /// opening, as a v0.24.0 server refuses a bearer it does not accept
    /// (HTTP 403, `ws_accounts_handshakes.jsonl` in the spec #9 notes).
    pub fn refuse(&self, status: u16) {
        self.lock().refuse = Some(status);
    }

    /// From now on, opens each handshake again.
    pub fn admit(&self) {
        self.lock().refuse = None;
    }

    /// The handshake of every connection, in order, refused ones too.
    pub fn handshakes(&self) -> Vec<Request> {
        self.lock()
            .connections
            .iter()
            .map(|connection| connection.handshake.clone())
            .collect()
    }

    /// The connections that are open now.
    pub fn open(&self) -> usize {
        self.lock()
            .connections
            .iter()
            .filter(|connection| connection.open)
            .count()
    }

    /// The `session_ids` of each `watch` received, with the index of the
    /// connection it came on.
    pub fn watches(&self) -> Vec<(usize, Vec<String>)> {
        let sockets = self.lock();
        let mut watches = Vec::new();
        for (index, connection) in sockets.connections.iter().enumerate() {
            for text in &connection.received {
                let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else {
                    continue;
                };
                if frame["type"] == "watch" {
                    let ids = frame["session_ids"]
                        .as_array()
                        .map(|ids| {
                            ids.iter()
                                .filter_map(|id| id.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    watches.push((index, ids));
                }
            }
        }
        watches
    }

    /// Every text frame received on every connection, in order.
    pub fn received(&self) -> Vec<String> {
        self.lock()
            .connections
            .iter()
            .flat_map(|connection| connection.received.clone())
            .collect()
    }

    /// Sends `frame` as a text frame on the latest open connection.
    pub fn send(&self, frame: &str) {
        self.latest(Outgoing::Text(frame.to_owned()));
    }

    /// Sends `frame` as a text frame on every open connection.
    pub fn send_all(&self, frame: &str) {
        let mut sockets = self.lock();
        for connection in sockets.connections.iter_mut().filter(|c| c.open) {
            connection
                .outbox
                .push_back(Outgoing::Text(frame.to_owned()));
        }
    }

    /// Sends `bytes` as a binary frame on the latest open connection.
    pub fn send_binary(&self, bytes: &[u8]) {
        self.latest(Outgoing::Binary(bytes.to_vec()));
    }

    /// Closes the latest open connection with `code`.
    pub fn close(&self, code: u16) {
        self.latest(Outgoing::Close(code, String::new()));
    }

    /// Closes the latest open connection with `code` and `reason`.
    pub fn close_with(&self, code: u16, reason: &str) {
        self.latest(Outgoing::Close(code, reason.to_owned()));
    }

    /// From now on, each new connection first sends the server frames of
    /// the capture `name` (`ws_terminal_*.jsonl`): its text and binary
    /// frames, and its close, if it has one.
    pub fn greet_with_capture(&self, name: &str) {
        self.lock().greeting = capture_frames(name);
    }

    /// From now on, each new connection first sends `frames`, each a text
    /// frame when it is valid UTF-8 JSON and a binary frame otherwise.
    pub fn greet_with_binary(&self, frames: &[&[u8]]) {
        self.lock().greeting = frames
            .iter()
            .map(|frame| Outgoing::Binary(frame.to_vec()))
            .collect();
    }

    /// Every binary frame received on every connection, in order.
    pub fn received_binary(&self) -> Vec<Vec<u8>> {
        self.lock()
            .connections
            .iter()
            .flat_map(|connection| connection.received_binary.clone())
            .collect()
    }

    /// Every binary frame received, joined.
    pub fn received_bytes(&self) -> Vec<u8> {
        self.received_binary().concat()
    }

    fn latest(&self, outgoing: Outgoing) {
        let mut sockets = self.lock();
        let connection = sockets
            .connections
            .iter_mut()
            .rev()
            .find(|connection| connection.open)
            .expect("an open session-updates connection");
        connection.outbox.push_back(outgoing);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Sockets> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn accept(&self, handshake: Request, reader: BufReader<TcpStream>, mut writer: TcpStream) {
        let index = {
            let mut sockets = self.lock();
            if let Some(status) = sockets.refuse {
                sockets.connections.push(Connection {
                    handshake,
                    received: Vec::new(),
                    received_binary: Vec::new(),
                    outbox: VecDeque::new(),
                    open: false,
                });
                drop(sockets);
                let reason = if status == 403 {
                    "Forbidden"
                } else {
                    "Refused"
                };
                write!(
                    writer,
                    "HTTP/1.1 {status} {reason}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                )
                .ok();
                return;
            }
            let key = handshake.header("sec-websocket-key").unwrap_or_default();
            let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
            if write!(
                writer,
                "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {accept}\r\n\r\n"
            )
            .is_err()
            {
                return;
            }
            let outbox = sockets.greeting.iter().cloned().collect();
            sockets.connections.push(Connection {
                handshake,
                received: Vec::new(),
                received_binary: Vec::new(),
                outbox,
                open: true,
            });
            sockets.connections.len() - 1
        };
        let early = reader.buffer().to_vec();
        let stream = reader.into_inner();
        stream.set_read_timeout(Some(STUB_TICK)).ok();
        let mut socket = WebSocket::from_partially_read(stream, early, Role::Server, None);
        loop {
            let outgoing = self.lock().connections[index].outbox.pop_front();
            match outgoing {
                Some(Outgoing::Text(text)) => {
                    if socket.send(Message::text(text)).is_err() {
                        break;
                    }
                    continue;
                }
                Some(Outgoing::Binary(bytes)) => {
                    if socket.send(Message::binary(bytes)).is_err() {
                        break;
                    }
                    continue;
                }
                Some(Outgoing::Close(code, reason)) => {
                    socket
                        .close(Some(CloseFrame {
                            code: code.into(),
                            reason: reason.into(),
                        }))
                        .ok();
                    socket.flush().ok();
                    let deadline = Instant::now() + Duration::from_secs(5);
                    loop {
                        match socket.read() {
                            Ok(Message::Close(_)) => break,
                            Ok(_) => {}
                            Err(tungstenite::Error::Io(error))
                                if matches!(
                                    error.kind(),
                                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                                ) =>
                            {
                                if Instant::now() >= deadline {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    socket.flush().ok();
                    break;
                }
                None => {}
            }
            match socket.read() {
                Ok(Message::Text(text)) => self.lock().connections[index]
                    .received
                    .push(text.as_str().to_owned()),
                Ok(Message::Binary(bytes)) => self.lock().connections[index]
                    .received_binary
                    .push(bytes.to_vec()),
                Ok(Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        self.lock().connections[index].open = false;
    }
}

/// The server frames of a terminal attach capture, in order, up to the
/// client's first keystroke or close: what arrived (`"dir": "in"`) as
/// text, binary or close.
fn capture_frames(name: &str) -> Vec<Outgoing> {
    use base64::Engine as _;
    ws_frames(name)
        .iter()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .take_while(|frame| !(frame["dir"] == "out" && frame["kind"] != "text"))
        .filter_map(|frame| {
            if frame["dir"] != "in" {
                return None;
            }
            match frame["kind"].as_str()? {
                "text" => Some(Outgoing::Text(frame["text"].as_str()?.to_owned())),
                "binary" => Some(Outgoing::Binary(
                    base64::engine::general_purpose::STANDARD
                        .decode(frame["b64"].as_str()?)
                        .ok()?,
                )),
                "close" => Some(Outgoing::Close(
                    frame["code"].as_u64()? as u16,
                    frame["reason"].as_str().unwrap_or_default().to_owned(),
                )),
                _ => None,
            }
        })
        .collect()
}

/// The server frames of a `ws_*.jsonl` capture, in order: every line that
/// is not a `#` note.
pub fn ws_frames(name: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v0.24.0")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

const NOT_FOUND: &[u8] =
    b"HTTP/1.1 404 Not Found\r\ncontent-type: application/json\r\ncontent-length: 22\r\n\r\n{\"detail\":\"Not Found\"}";

/// The paths whose answers wait for their gate, and whether the server has
/// gone away.
#[derive(Clone, Default)]
struct Holds {
    gates: Arc<Mutex<HashMap<String, Gate>>>,
    down: Arc<std::sync::atomic::AtomicBool>,
}

/// Holds the answers to one path until released. A request that arrives
/// after the release is answered at once.
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<GateState>, Condvar)>);

#[derive(Default)]
struct GateState {
    released: bool,
    waiting: usize,
}

impl Gate {
    /// Answers every held request, and every later one at once.
    pub fn release(&self) {
        let (state, changed) = &*self.0;
        state.lock().unwrap().released = true;
        changed.notify_all();
    }

    /// Whether a request is held now, unanswered.
    pub fn waiting(&self) -> bool {
        self.0.0.lock().unwrap().waiting > 0
    }

    fn arrive(&self) {
        self.0.0.lock().unwrap().waiting += 1;
    }

    /// Waits for the release, at most [`GATE_LIMIT`]: a test that never
    /// releases its gate fails on the late answer instead of hanging.
    fn pass(&self) {
        let (state, changed) = &*self.0;
        let state = state.lock().unwrap();
        let (mut state, _) = changed
            .wait_timeout_while(state, GATE_LIMIT, |state| !state.released)
            .unwrap();
        state.waiting -= 1;
    }
}

/// The longest a held request waits for its gate.
const GATE_LIMIT: Duration = Duration::from_secs(60);

impl Drop for FixtureServer {
    fn drop(&mut self) {
        for gate in self.holds.gates.lock().unwrap().values() {
            gate.release();
        }
    }
}

fn serve(
    stream: TcpStream,
    routes: &Mutex<HashMap<String, VecDeque<Vec<u8>>>>,
    recorded: &Mutex<Vec<Request>>,
    updates: &UpdatesStub,
    terminals: &UpdatesStub,
    streams: &EventStreams,
    holds: &Holds,
) {
    let mut writer = stream.try_clone().expect("clone stream");
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0
            || holds.down.load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_owned();
        let path = parts.next().unwrap_or_default().to_owned();
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 {
                return;
            }
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.push((name.trim().to_owned(), value.trim().to_owned()));
            }
        }
        let upgrade = headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("upgrade") && value.eq_ignore_ascii_case("websocket")
        });
        if upgrade && path == UPDATES_PATH {
            let handshake = Request {
                method,
                path,
                headers,
                body: String::new(),
            };
            updates.accept(handshake, reader, writer);
            return;
        }
        if upgrade
            && path.contains("/resources/terminals/")
            && path
                .split('?')
                .next()
                .is_some_and(|route| route.ends_with("/attach"))
        {
            let handshake = Request {
                method,
                path,
                headers,
                body: String::new(),
            };
            terminals.accept(handshake, reader, writer);
            return;
        }
        if streams.serves(&path) {
            let request = Request {
                method,
                path,
                headers,
                body: String::new(),
            };
            recorded.lock().unwrap().push(request.clone());
            streams.accept(request, reader, writer);
            return;
        }
        let length = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let response = {
            let mut routes = routes.lock().unwrap();
            match routes.get_mut(&path) {
                Some(queue) if queue.len() > 1 => queue.pop_front().unwrap_or_default(),
                Some(queue) => queue.front().cloned().unwrap_or_default(),
                None => NOT_FOUND.to_vec(),
            }
        };
        let gate = holds.gates.lock().unwrap().get(&path).cloned();
        if let Some(gate) = &gate {
            gate.arrive();
        }
        recorded.lock().unwrap().push(Request {
            method,
            path,
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        });
        if let Some(gate) = gate {
            gate.pass();
        }
        if writer.write_all(&response).is_err() {
            return;
        }
    }
}

/// Scripted server-sent event streams: each path given to
/// [`EventStreams::serve`] answers with the head of a v0.24.0 capture and
/// then stays open, sending only the events the test gives it, one HTTP
/// chunk per event as the server sends them.
#[derive(Clone, Default)]
pub struct EventStreams(Arc<Mutex<Streams>>);

#[derive(Default)]
struct Streams {
    heads: HashMap<String, Vec<u8>>,
    refusals: HashMap<String, VecDeque<Vec<u8>>>,
    connections: Vec<StreamConnection>,
}

struct StreamConnection {
    request: Request,
    outbox: VecDeque<Option<Vec<u8>>>,
    open: bool,
}

impl EventStreams {
    /// From now on, `path` answers with the head of the capture `fixture`
    /// (`sse_*.http`) and keeps the connection open.
    pub fn serve(&self, path: &str, fixture: &str) {
        let raw = load_fixture(fixture);
        let end = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map_or(raw.len(), |at| at + 4);
        self.lock()
            .heads
            .insert(path.to_owned(), raw[..end].to_vec());
    }

    /// From now on, a new connection to `path` is answered by the plain
    /// routes ([`FixtureServer::set_route`], else 404); open ones stay.
    pub fn stop_serving(&self, path: &str) {
        self.lock().heads.remove(path);
    }

    /// The next `times` openings of `path` are answered with the whole
    /// capture `fixture` (a refusal such as a 404, or a page that is no
    /// event stream) and closed; later ones are served again.
    pub fn refuse(&self, path: &str, fixture: &str, times: usize) {
        let raw = load_fixture(fixture);
        self.lock()
            .refusals
            .entry(path.to_owned())
            .or_default()
            .extend(std::iter::repeat_n(raw, times));
    }

    fn serves(&self, path: &str) -> bool {
        let streams = self.lock();
        streams.heads.contains_key(path)
            || streams
                .refusals
                .get(path)
                .is_some_and(|refusals| !refusals.is_empty())
    }

    /// The requests that opened `path`, in order.
    pub fn requests(&self, path: &str) -> Vec<Request> {
        self.lock()
            .connections
            .iter()
            .filter(|connection| connection.request.path == path)
            .map(|connection| connection.request.clone())
            .collect()
    }

    /// The connections to `path` that are open now.
    pub fn open(&self, path: &str) -> usize {
        self.lock()
            .connections
            .iter()
            .filter(|connection| connection.request.path == path && connection.open)
            .count()
    }

    /// Sends `event` (`event: …\ndata: …\n\n`) as one chunk on the latest
    /// open connection to `path`.
    pub fn send(&self, path: &str, event: &str) {
        self.latest(path, Some(event.as_bytes().to_vec()));
    }

    /// Ends the latest open connection to `path` with the last chunk.
    pub fn end(&self, path: &str) {
        self.latest(path, None);
    }

    fn latest(&self, path: &str, chunk: Option<Vec<u8>>) {
        let mut streams = self.lock();
        let connection = streams
            .connections
            .iter_mut()
            .rev()
            .find(|connection| connection.request.path == path && connection.open)
            .expect("an open event stream");
        connection.outbox.push_back(chunk);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Streams> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn accept(&self, request: Request, reader: BufReader<TcpStream>, mut writer: TcpStream) {
        let index = {
            let mut streams = self.lock();
            if let Some(refusal) = streams
                .refusals
                .get_mut(&request.path)
                .and_then(VecDeque::pop_front)
            {
                writer.write_all(&refusal).ok();
                return;
            }
            let head = streams
                .heads
                .get(&request.path)
                .cloned()
                .unwrap_or_default();
            if writer.write_all(&head).is_err() {
                return;
            }
            streams.connections.push(StreamConnection {
                request,
                outbox: VecDeque::new(),
                open: true,
            });
            streams.connections.len() - 1
        };
        let mut stream = reader.into_inner();
        stream.set_read_timeout(Some(STUB_TICK)).ok();
        loop {
            let outgoing = self.lock().connections[index].outbox.pop_front();
            match outgoing {
                Some(Some(event)) => {
                    let mut chunk = format!("{:x}\r\n", event.len()).into_bytes();
                    chunk.extend_from_slice(&event);
                    chunk.extend_from_slice(b"\r\n");
                    if writer.write_all(&chunk).is_err() {
                        break;
                    }
                    continue;
                }
                Some(None) => {
                    writer.write_all(b"0\r\n\r\n").ok();
                    break;
                }
                None => {}
            }
            let mut byte = [0u8; 1];
            match stream.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        self.lock().connections[index].open = false;
    }
}

/// The events of a raw `sse_*.http` capture, in order: one per HTTP chunk,
/// as the server sent them.
pub fn sse_events(name: &str) -> Vec<String> {
    let raw = load_fixture(name);
    let start = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map_or(raw.len(), |at| at + 4);
    let mut rest = &raw[start..];
    let mut events = Vec::new();
    while let Some(line_end) = rest.windows(2).position(|window| window == b"\r\n") {
        let size = std::str::from_utf8(&rest[..line_end])
            .ok()
            .and_then(|size| usize::from_str_radix(size.trim(), 16).ok())
            .unwrap_or(0);
        if size == 0 {
            break;
        }
        let body = &rest[line_end + 2..line_end + 2 + size];
        events.push(String::from_utf8_lossy(body).into_owned());
        rest = &rest[(line_end + 4 + size).min(rest.len())..];
    }
    events
}

/// Clicks the window's menu bar trigger named `menu`, which opens or
/// closes its menu.
pub fn click_menu(
    window: gpui_kit::AnyWindowHandle,
    menu: &str,
    cx: &mut gpui_kit::TestAppContext,
) {
    click_in(window, "menu-bar", menu, cx);
}

fn click_in(
    window: gpui_kit::AnyWindowHandle,
    scope: &'static str,
    label: &str,
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let center = window.within(scope).find_by_label(label).bounds().center();
        window.pointer_down(center, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(center, gpui_kit::MouseButton::Left, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// The open menu's items top to bottom, as `(label, enabled)`.
pub fn open_menu_items(
    window: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::TestAppContext,
) -> Vec<(String, bool)> {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let mut rows: Vec<_> = window
            .within("menu-bar-menu")
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .into_iter()
            .map(|row| {
                (
                    f32::from(row.bounds().origin.y),
                    row.label().unwrap_or_default().to_owned(),
                    row.disabled() != Some(true),
                )
            })
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter()
            .map(|(_, label, enabled)| (label, enabled))
            .collect()
    })
    .unwrap()
}

/// The menu bar's menus, start to end.
pub fn menu_bar_names(
    window: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::TestAppContext,
) -> Vec<String> {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let mut menus: Vec<_> = window
            .within("menu-bar")
            .find_all_by_role(gpui_kit::Role::MenuItem)
            .into_iter()
            .map(|menu| {
                (
                    f32::from(menu.bounds().origin.x),
                    menu.label().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        menus.sort_by(|a, b| a.0.total_cmp(&b.0));
        menus.into_iter().map(|(_, label)| label).collect()
    })
    .unwrap()
}

/// Opens `menu` in the menu bar and picks `item` in it.
pub fn choose_menu_item(
    window: gpui_kit::AnyWindowHandle,
    menu: &str,
    item: &str,
    cx: &mut gpui_kit::TestAppContext,
) {
    click_menu(window, menu, cx);
    click_in(window, "menu-bar-menu", item, cx);
}

/// Picks Help > About Omnigent in the window's menu bar.
pub fn choose_about(window: gpui_kit::AnyWindowHandle, cx: &mut gpui_kit::TestAppContext) {
    choose_menu_item(window, "Help", "About Omnigent", cx);
}

/// The JSON body of the captured response `name`.
pub fn fixture_json(name: &str) -> serde_json::Value {
    let raw = load_fixture(name);
    let text = String::from_utf8(raw).expect("a text fixture");
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .expect("a body");
    serde_json::from_str(body).expect("a JSON body")
}
