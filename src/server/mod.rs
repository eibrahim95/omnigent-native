//! The Omnigent server API client, pinned to the v0.24.0 wire contract.
//! Calls block; run them inside `cx.background_spawn`. The two calls whose
//! answer the page takes while other news may still change what it shows,
//! the session stream and an approval verdict, run on a thread of their own
//! that the page's stream poll reads, since a background task in GPUI's test
//! scheduler runs on the test thread and holds it until the call returns.

pub mod client;
pub mod elicitation;
pub mod query;
pub mod stream;
pub mod terminal;
mod transport;
pub mod updates;
pub mod wire;

use std::fmt;

pub use client::{
    ApiError, CLIENT_CREATE_TOKEN_LABEL, Client, CreateFile, Directory, LoginError, MANIFEST_PATH,
    MUTED_LABEL, ManagedCreate, ManifestError, NativeTokenError, RefreshError, RequestError,
    Unreachable, WorkspaceRead,
};
pub use query::{SearchScope, SessionsQuery, SortBy, Visibility};
pub use updates::{UpdateFrame, UpdatesError, UpdatesSocket};

/// A server address reduced to its origin with a trailing slash, as the
/// official app stores it (`http://localhost:6767/`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerUrl(url::Url);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlError {
    Invalid,
    /// A scheme other than http or https, lowercased, as `"ftp"`.
    UnsupportedScheme(String),
}

impl ServerUrl {
    /// Normalizes what the user typed the way the official app does
    /// (`normalizeUrl`, web/electron/src/url.js:60-83 at v0.24.0), except
    /// that a `scheme:` prefix without `//`, such as `mailto:`, is rejected
    /// as unsupported instead of being read as a host.
    pub fn parse(raw: &str) -> Result<Self, UrlError> {
        let trimmed = raw.trim();
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_owned()
        } else if let Some(scheme) = scheme_without_slashes(trimmed) {
            return Err(UrlError::UnsupportedScheme(scheme));
        } else {
            format!("{}://{trimmed}", default_scheme_for(trimmed))
        };
        let url = url::Url::parse(&with_scheme).map_err(|_| UrlError::Invalid)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(UrlError::UnsupportedScheme(url.scheme().to_owned()));
        }
        if url.host().is_none() {
            return Err(UrlError::Invalid);
        }
        let origin = url.origin().ascii_serialization();
        url::Url::parse(&origin)
            .map(Self)
            .map_err(|_| UrlError::Invalid)
    }

    /// Plain HTTP to a host outside the official local set
    /// (`isPlainHttpRemote`, url.js:146-154).
    pub fn is_plain_http_remote(&self) -> bool {
        self.0.scheme() == "http"
            && !self
                .0
                .host_str()
                .is_some_and(|host| LOCAL_HOSTS.contains(&host))
    }

    /// Whether the official web UI would count this origin as this machine
    /// (`isLocalServerOrigin`, `web/src/lib/serverOrigin.ts:9-18`), where
    /// sessions shared with the viewer are not offered.
    pub fn is_loopback_origin(&self) -> bool {
        self.0
            .host_str()
            .is_some_and(|host| LOOPBACK_ORIGIN_HOSTS.contains(&host))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The host and, when it is not the scheme's default, the port.
    pub fn authority(&self) -> String {
        let host = self.0.host_str().unwrap_or_default();
        match self.0.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        }
    }

    pub fn join(&self, path: &str) -> String {
        format!("{}{}", self.as_str(), path.trim_start_matches('/'))
    }
}

/// The hosts the official app treats as this machine (`LOCAL_HOSTS`,
/// url.js:26). Other loopback addresses, such as `127.0.0.2`, are not in it.
const LOCAL_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

/// The hostnames `isLocalServerOrigin` matches (`LOOPBACK_HOSTS`,
/// `serverOrigin.ts:9`). `::1` is written `[::1]` in a URL's host.
const LOOPBACK_ORIGIN_HOSTS: [&str; 4] = ["localhost", "127.0.0.1", "0.0.0.0", "[::1]"];

/// The lowercased scheme of text such as `mailto:a@b.c`. Text whose colon is
/// followed by nothing or by a port-like word (`localhost:6767`, or the
/// malformed `localhost:abc`) is a host, which the URL parser then judges.
fn scheme_without_slashes(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once(':')?;
    let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    let is_port = rest.is_empty()
        || rest.starts_with(|c: char| c.is_ascii_digit())
        || rest.chars().all(|c| c.is_ascii_alphanumeric());
    (is_scheme && !is_port).then(|| scheme.to_ascii_lowercase())
}

/// `http` for a local host and `https` for any other, read from the host the
/// WHATWG parser finds in `https://<text>` (url.js:37-45).
fn default_scheme_for(scheme_less: &str) -> &'static str {
    let host = url::Url::parse(&format!("https://{scheme_less}"))
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    match host {
        Some(host) if LOCAL_HOSTS.contains(&host.as_str()) => "http",
        _ => "https",
    }
}

impl fmt::Display for ServerUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::ServerUrl;

    #[test]
    fn loopback_origins_are_the_official_hostnames_only() {
        for local in [
            "http://localhost:6767",
            "http://127.0.0.1:6941",
            "http://0.0.0.0:8000",
            "http://[::1]:6767",
        ] {
            assert!(
                ServerUrl::parse(local).unwrap().is_loopback_origin(),
                "{local}"
            );
        }
        for remote in [
            "http://127.0.0.2:6941",
            "https://omnigent.example.com",
            "http://192.168.1.20:6767",
        ] {
            assert!(
                !ServerUrl::parse(remote).unwrap().is_loopback_origin(),
                "{remote}"
            );
        }
    }
}
