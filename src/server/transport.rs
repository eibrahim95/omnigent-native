//! The connection a long-lived read runs on: TCP, an HTTP proxy's CONNECT
//! tunnel and TLS, for the session-updates socket and the session stream,
//! whose reads must time out between frames.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::sync::Arc;
use std::time::Duration;

use rustls_platform_verifier::ConfigVerifierExt as _;

use super::client::Unreachable;

/// A connection to `url`'s host, through `proxy`'s CONNECT tunnel when the
/// proxy is for this host, and with TLS for `https` and `wss`. `timeout`
/// bounds the connection and every read and write after it.
pub(super) fn open(
    url: &url::Url,
    timeout: Duration,
    proxy: Option<&ureq::Proxy>,
) -> Result<Stream, Unreachable> {
    let host = url.host_str().unwrap_or_default();
    let port = url.port_or_known_default().unwrap_or(80);
    let bare_host = host.trim_start_matches('[').trim_end_matches(']');
    let tcp = match proxy.filter(|proxy| tunnels(proxy, url)) {
        Some(proxy) => {
            let tcp = connect(proxy.host(), proxy.port(), timeout)?;
            tunnel(tcp, proxy, host, port)?
        }
        None => connect(bare_host, port, timeout)?,
    };
    if matches!(url.scheme(), "wss" | "https") {
        tls(bare_host, tcp)
    } else {
        Ok(Stream::Plain(tcp))
    }
}

/// A TCP connection to `host`, trying each of its addresses in turn, with
/// `timeout` for each connection and for every read and write after it.
fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, Unreachable> {
    let bare_host = host.trim_start_matches('[').trim_end_matches(']');
    let addresses: Vec<_> = (bare_host, port)
        .to_socket_addrs()
        .map_err(|_| Unreachable::HostNotFound)?
        .collect();
    let mut last = Unreachable::HostNotFound;
    for address in addresses {
        match TcpStream::connect_timeout(&address, timeout) {
            Ok(tcp) => {
                tcp.set_read_timeout(Some(timeout)).ok();
                tcp.set_write_timeout(Some(timeout)).ok();
                return Ok(tcp);
            }
            Err(error) => last = io_unreachable(&error),
        }
    }
    Err(last)
}

/// Whether the socket to `url` goes through `proxy`: an HTTP CONNECT proxy
/// from `ALL_PROXY`, `HTTPS_PROXY` or `HTTP_PROXY` whose `NO_PROXY` does
/// not name the host, as the HTTP client's own requests do
/// (`ureq::Proxy::try_from_env`). A SOCKS proxy, or one reached over TLS,
/// is not used for the socket, which then connects directly.
pub(super) fn tunnels(proxy: &ureq::Proxy, url: &url::Url) -> bool {
    let mut http_url = url.clone();
    match url.scheme() {
        "ws" => http_url.set_scheme("http").ok(),
        "wss" => http_url.set_scheme("https").ok(),
        _ => None,
    };
    let http_url = http_url.as_str();
    proxy.protocol() == ureq::ProxyProtocol::Http
        && http_url
            .parse::<ureq::http::Uri>()
            .is_ok_and(|uri| !proxy.is_no_proxy(&uri))
}

/// Asks `proxy`, connected on `tcp`, for a tunnel to `host` and `port`
/// (`CONNECT`, RFC 9110 section 9.3.6), with its credentials if it has
/// some, and returns the tunnel once the proxy answers 200.
fn tunnel(
    mut tcp: TcpStream,
    proxy: &ureq::Proxy,
    host: &str,
    port: u16,
) -> Result<TcpStream, Unreachable> {
    use base64::Engine as _;
    let mut request = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
    if proxy.username().is_some() || proxy.password().is_some() {
        let credentials = format!(
            "{}:{}",
            proxy.username().unwrap_or_default(),
            proxy.password().unwrap_or_default()
        );
        let encoded = base64::engine::general_purpose::STANDARD.encode(credentials);
        request.push_str(&format!("Proxy-Authorization: Basic {encoded}\r\n"));
    }
    request.push_str("\r\n");
    tcp.write_all(request.as_bytes())
        .map_err(|error| io_unreachable(&error))?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err(Unreachable::Other("proxy answer too long".into()));
        }
        match tcp.read(&mut byte) {
            Ok(0) => return Err(Unreachable::Other("proxy closed the connection".into())),
            Ok(_) => head.push(byte[0]),
            Err(error) => return Err(io_unreachable(&error)),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default();
    if status == "200" {
        Ok(tcp)
    } else {
        Err(Unreachable::Other(format!(
            "proxy refused the tunnel: {status}"
        )))
    }
}

/// TLS with the same trust as the HTTP client: the platform verifier.
fn tls(host: &str, tcp: TcpStream) -> Result<Stream, Unreachable> {
    let config = rustls::ClientConfig::with_platform_verifier()
        .map_err(|error| Unreachable::Tls(error.to_string()))?;
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|error| Unreachable::Tls(error.to_string()))?;
    let connection = rustls::ClientConnection::new(Arc::new(config), name)
        .map_err(|error| Unreachable::Tls(error.to_string()))?;
    Ok(Stream::Tls(Box::new(rustls::StreamOwned::new(
        connection, tcp,
    ))))
}

pub(super) fn io_unreachable(error: &io::Error) -> Unreachable {
    if let Some(tls) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
    {
        return Unreachable::Tls(tls.to_string());
    }
    match error.kind() {
        ErrorKind::ConnectionRefused => Unreachable::Refused,
        ErrorKind::TimedOut | ErrorKind::WouldBlock => Unreachable::TimedOut,
        _ => Unreachable::Other(error.to_string()),
    }
}

pub(super) enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Stream {
    pub(super) fn tcp(&self) -> &TcpStream {
        match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(stream) => &stream.sock,
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(buf),
            Self::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.write(buf),
            Self::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(stream) => stream.flush(),
            Self::Tls(stream) => stream.flush(),
        }
    }
}
