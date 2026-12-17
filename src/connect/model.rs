use gpui_kit::SharedString;
use rust_i18n::t;

use super::store;
use crate::browser_sign_in::Failure;
use crate::compatibility::Compatibility;
use crate::db::Db;
use crate::server::wire::Info;
use crate::server::{Client, ManifestError, RequestError, ServerUrl, Unreachable, UrlError};
use crate::shared;
use crate::sign_in::{
    self, EndReason, Resumed, Resumption, SharedKeychain, SignInEnded, SignInRequest, SignedIn,
    SignedOut,
};

/// The server the app connects to at launch. It is written only after a
/// successful entry, so a failed attempt never replaces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedServer {
    url: ServerUrl,
    username: Option<String>,
    grant_in_keychain: bool,
    server_name: Option<String>,
}

impl SavedServer {
    pub fn new(url: ServerUrl) -> Self {
        Self {
            url,
            username: None,
            grant_in_keychain: false,
            server_name: None,
        }
    }

    /// The name the server's manifest gave it when it was last entered.
    pub fn with_server_name(mut self, server_name: Option<String>) -> Self {
        self.server_name = server_name;
        self
    }

    /// The account last signed in to on this server, and whether its refresh
    /// grant was stored in the keychain.
    pub fn with_account(mut self, username: Option<String>, grant_in_keychain: bool) -> Self {
        self.username = username;
        self.grant_in_keychain = grant_in_keychain;
        self
    }

    pub fn url(&self) -> &ServerUrl {
        &self.url
    }

    pub fn username(&self) -> Option<&str> {
        self.username.as_deref()
    }

    pub fn grant_in_keychain(&self) -> bool {
        self.grant_in_keychain
    }

    pub fn server_name(&self) -> Option<&str> {
        self.server_name.as_deref()
    }

    /// `name (host)` when the server named itself, else the host, as the
    /// official setup page labels a recent server: a name is display only,
    /// so the host always shows too.
    pub fn label(&self) -> SharedString {
        let host = self.url.authority();
        match &self.server_name {
            Some(name) => shared(t!("connect.named_server", name = name, host = host)),
            None => SharedString::from(host),
        }
    }
}

/// The longest server name kept, in characters (`MAX_SERVER_NAME_LENGTH`,
/// `url.js:388`).
const SERVER_NAME_LIMIT: usize = 64;

/// A manifest's `server_name` as the official app keeps it
/// (`sanitizeServerName`, `url.js:427-445`): control and format characters
/// dropped, white space collapsed, at most [`SERVER_NAME_LIMIT`] characters,
/// and `None` when nothing is left.
pub fn clean_server_name(raw: &str) -> Option<String> {
    let kept: String = raw
        .chars()
        .filter(|c| !c.is_control() && !is_format(*c))
        .collect();
    let collapsed = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = collapsed.chars().take(SERVER_NAME_LIMIT).collect();
    let name = name.trim_end().to_owned();
    (!name.is_empty()).then_some(name)
}

/// The Unicode `Cf` (format) characters a name can carry invisibly.
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
    )
}

/// A server the app has entered, with the identity it answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnteredServer {
    url: ServerUrl,
    user_id: String,
    server_version: Option<String>,
    server_name: Option<String>,
}

impl EnteredServer {
    pub fn new(url: ServerUrl, user_id: impl Into<String>) -> Self {
        Self {
            url,
            user_id: user_id.into(),
            server_version: None,
            server_name: None,
        }
    }

    /// The name the server's manifest gives it, as read on entry.
    pub fn with_server_name(mut self, name: Option<String>) -> Self {
        self.server_name = name.as_deref().and_then(clean_server_name);
        self
    }

    pub fn server_name(&self) -> Option<&str> {
        self.server_name.as_deref()
    }

    pub fn with_server_version(mut self, version: Option<String>) -> Self {
        self.server_version = version;
        self
    }

    pub fn url(&self) -> &ServerUrl {
        &self.url
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    pub fn server_version(&self) -> Option<&str> {
        self.server_version.as_deref()
    }
}

/// Why a Connect attempt stayed on the form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectProblem {
    InvalidUrl,
    /// A scheme other than http or https, lowercased, as `"ftp"`.
    UnsupportedScheme(String),
    /// Explicit plain HTTP to a non-local host, not yet confirmed by a second Connect.
    PlainHttpToRemoteHost,
    Unreachable(Unreachable),
    /// An HTTP error status, worded as the official app shows it: `502 Bad Gateway`.
    Status(String),
    NotOmnigent,
    /// A header-mode server that named no user: it is not single-user and no
    /// trusted proxy in front of it injected an identity.
    HeaderWithoutIdentity(ServerUrl),
    /// The server published no manifest naming its sign-in mode, so the
    /// sign-in path cannot be known.
    Undiscovered(ServerUrl),
    /// The server's manifest names a sign-in mode the app does not offer,
    /// as `custom` or `none`.
    UnsupportedAuthMode(ServerUrl),
    /// An OIDC server that has to be signed in to in the browser, which only
    /// Connect opens, never a launch.
    BrowserSignInNeeded(ServerUrl),
    /// A browser sign-in the user cancelled.
    BrowserSignInCancelled,
    /// A browser sign-in that ended without signing in.
    BrowserSignInFailed {
        server: ServerUrl,
        failure: Box<Failure>,
    },
    /// An accounts server with no admin account yet (`needs_setup`). The
    /// app has no Create-admin form; the server's web interface does.
    NeedsSetup,
    /// The stored sign-in for an accounts server can no longer be used.
    SignInEnded(Box<SignInEnded>),
    /// A sign-out that left something behind: the keychain kept the grant,
    /// or the server did not confirm it revoked it.
    SignOutUnfinished(Box<SignedOut>),
}

/// Where a successful Connect leads.
pub enum Entry {
    /// A header-mode server, entered with no sign-in as the user it named:
    /// a single-user server's own, or the one its trusted proxy injected.
    /// `not_saved` says why it was not recorded, if it was not.
    Entered {
        server: EnteredServer,
        not_saved: Option<String>,
    },
    /// An accounts server, signed in again from its stored grant.
    SignedIn(Box<SignedIn>),
    /// An accounts server that needs the sign-in form.
    SignIn(SignInRequest),
    /// An OIDC server, to sign in to through the system browser, with the
    /// name its manifest gives it.
    BrowserSignIn(ServerUrl, Option<String>),
}

impl ConnectProblem {
    pub fn message(&self) -> SharedString {
        shared(match self {
            Self::InvalidUrl => t!("connect.invalid_url"),
            Self::UnsupportedScheme(scheme) => t!("connect.unsupported_scheme", scheme = scheme),
            Self::PlainHttpToRemoteHost => t!("connect.plain_http_remote"),
            Self::Unreachable(Unreachable::Refused) => t!("connect.refused"),
            Self::Unreachable(Unreachable::HostNotFound) => t!("connect.host_not_found"),
            Self::Unreachable(Unreachable::TimedOut) => t!("connect.timed_out"),
            Self::Unreachable(Unreachable::Tls(_)) => t!("connect.tls"),
            Self::Unreachable(Unreachable::Other(_)) => t!("connect.unreachable"),
            Self::Status(status) => t!("connect.http_status", status = status),
            Self::NotOmnigent => t!("connect.not_omnigent"),
            Self::HeaderWithoutIdentity(server) => {
                t!(
                    "connect.header_without_identity",
                    server = server.authority()
                )
            }
            Self::Undiscovered(server) => {
                t!("connect.undiscovered", server = server.authority())
            }
            Self::UnsupportedAuthMode(server) => {
                t!("connect.unsupported_auth_mode", server = server.authority())
            }
            Self::NeedsSetup => t!("connect.needs_setup"),
            Self::BrowserSignInNeeded(server) => {
                t!(
                    "connect.browser_sign_in_needed",
                    server = server.authority()
                )
            }
            Self::BrowserSignInCancelled => t!("connect.browser_sign_in_cancelled"),
            Self::BrowserSignInFailed { server, failure } => {
                browser_sign_in_message(&server.authority(), failure)
            }
            Self::SignInEnded(ended) => match ended.reason {
                EndReason::Ended => {
                    t!("connect.sign_in_ended", server = ended.server.authority())
                }
                EndReason::Expired => {
                    t!("connect.sign_in_expired", server = ended.server.authority())
                }
            },
            Self::SignOutUnfinished(signed_out) if signed_out.removal.is_err() => {
                t!(
                    "connect.sign_out_unfinished",
                    server = signed_out.server.authority()
                )
            }
            Self::SignOutUnfinished(signed_out) => {
                t!(
                    "connect.sign_out_not_revoked",
                    server = signed_out.server.authority()
                )
            }
        })
    }

    /// The system's own error text, shown on a line of its own under
    /// [`message`](Self::message) so a translated line never wraps around it.
    pub fn detail(&self) -> Option<SharedString> {
        match self {
            Self::Unreachable(Unreachable::Tls(error) | Unreachable::Other(error)) => {
                Some(SharedString::from(error.clone()))
            }
            Self::SignInEnded(ended) if ended.removal.is_err() => Some(shared(t!(
                "connect.grant_not_removed",
                error = ended
                    .removal
                    .as_ref()
                    .err()
                    .map(|e| e.detail())
                    .unwrap_or_default()
            ))),
            Self::SignOutUnfinished(signed_out) => {
                match (&signed_out.removal, &signed_out.revocation) {
                    (Err(error), _) => Some(SharedString::from(error.detail().to_owned())),
                    (Ok(()), Some(Err(error))) => {
                        let problem = Self::from(error.clone());
                        Some(problem.detail().unwrap_or_else(|| problem.message()))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The longest reason from the server the message carries, in characters,
/// as the official desktop cuts it (`main.js:1384-1385`).
const REASON_LIMIT: usize = 200;

/// How the official desktop words a browser sign-in that ended
/// (`oidcSignInMessage`, `main.js:1361-1391`).
fn browser_sign_in_message(server: &str, failure: &Failure) -> std::borrow::Cow<'static, str> {
    match failure {
        Failure::BrowserUnavailable(_) => t!("connect.browser_unavailable", server = server),
        Failure::NotAccepted => t!("connect.browser_session_rejected", server = server),
        Failure::TimedOut => t!("connect.browser_sign_in_timed_out", server = server),
        Failure::Request(_) => t!("connect.browser_unreachable", server = server),
        Failure::Provider {
            description: Some(description),
            ..
        } if !description.trim().is_empty() => {
            let reason: String = description.trim().chars().take(REASON_LIMIT).collect();
            t!(
                "connect.browser_sign_in_refused",
                server = server,
                reason = reason
            )
        }
        Failure::Listener(_)
        | Failure::Provider { .. }
        | Failure::NoCode
        | Failure::Exchange(_) => {
            t!("connect.browser_sign_in_failed", server = server)
        }
    }
}

impl From<UrlError> for ConnectProblem {
    fn from(error: UrlError) -> Self {
        match error {
            UrlError::Invalid => Self::InvalidUrl,
            UrlError::UnsupportedScheme(scheme) => Self::UnsupportedScheme(scheme),
        }
    }
}

impl From<RequestError> for ConnectProblem {
    fn from(error: RequestError) -> Self {
        match error {
            RequestError::Unreachable(reason) => Self::Unreachable(reason),
            RequestError::Status(status) => Self::Status(status),
            RequestError::Api(error) => Self::Status(error.status),
            RequestError::UnexpectedBody => Self::NotOmnigent,
            RequestError::Unauthorized => Self::Status("401 Unauthorized".to_owned()),
        }
    }
}

/// The sign-in mode a server's manifest names (`auth.mode`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum AuthMode {
    Header,
    Accounts,
    Oidc,
    /// Any other mode, as `custom`, `none`, one this app does not know, or none named.
    Other,
}

impl AuthMode {
    fn parse(mode: &str) -> Self {
        match mode {
            "header" => Self::Header,
            "accounts" => Self::Accounts,
            "oidc" => Self::Oidc,
            _ => Self::Other,
        }
    }
}

/// The sign-in path a Connect attempt takes.
enum Route {
    /// A header-mode server that names its user: entered with no sign-in.
    Header(EnteredServer),
    /// The accounts sign-in form, or its stored grant.
    Accounts(Info),
    /// The browser sign-in of an OIDC server, or its stored grant.
    Browser,
}

/// Reads the server's manifest (`GET /.well-known/omnigent.json`) for its
/// sign-in mode. A server with no usable manifest cannot be routed: the
/// attempt fails rather than guessing.
/// The manifest's `server_name` comes with it.
fn discover(client: &Client) -> Result<(AuthMode, Option<String>), ConnectProblem> {
    let manifest = client.manifest().map_err(|error| match error {
        ManifestError::Missing => ConnectProblem::Undiscovered(client.base().clone()),
        ManifestError::Request(error) => error.into(),
    })?;
    let mode = manifest
        .auth
        .map_or(AuthMode::Other, |auth| AuthMode::parse(&auth.mode));
    Ok((mode, manifest.server_name))
}

/// The one place Connect decides the sign-in path from the discovered mode,
/// `GET /v1/info` and, for header mode, `GET /v1/me`. `/v1/info` must agree
/// with the mode, or the answer is not taken for Omnigent: on v0.24.0 both
/// come from one helper (`app.py:4094-4096`), so a disagreement is a
/// misconfigured gateway, and the browser never opens at a sign-in that is
/// not there. Header mode enters with no sign-in only as the user `/v1/me`
/// names: a single-user server's own, or the identity a trusted proxy in
/// front of the server injected. The app never sends an identity header
/// itself, so a server that names no one is explained, never entered or
/// routed to another sign-in. Anything else is never guessed as one of the
/// three paths.
fn route(mode: AuthMode, client: &Client) -> Result<(Route, Compatibility), ConnectProblem> {
    if mode == AuthMode::Other {
        return Err(ConnectProblem::UnsupportedAuthMode(client.base().clone()));
    }
    let info = client.info()?;
    if !agrees(&mode, &info) {
        return Err(ConnectProblem::NotOmnigent);
    }
    let compatibility = info.compatibility.clone();
    let route = match mode {
        AuthMode::Accounts => Ok(Route::Accounts(info)),
        AuthMode::Oidc => Ok(Route::Browser),
        AuthMode::Header | AuthMode::Other => match client.me()?.user_id {
            Some(user_id) => Ok(Route::Header(
                EnteredServer::new(client.base().clone(), user_id)
                    .with_server_version(info.server_version),
            )),
            None => Err(ConnectProblem::HeaderWithoutIdentity(client.base().clone())),
        },
    }?;
    Ok((route, compatibility))
}

/// Whether `/v1/info` says what a v0.24.0 server in `mode` says:
/// `accounts_enabled` only in accounts mode (`app.py:4095`), and an OIDC
/// server's sign-in at `/auth/login`.
fn agrees(mode: &AuthMode, info: &Info) -> bool {
    info.accounts_enabled == (*mode == AuthMode::Accounts)
        && (*mode != AuthMode::Oidc || info.login_url.as_deref() == Some("/auth/login"))
}

/// Where a Connect attempt leads, found with nothing written yet.
/// [`keep`](Self::keep) records it, with the name the server's manifest
/// gives it.
pub struct Found {
    plan: Plan,
    server_name: Option<String>,
    compatibility: Compatibility,
}

enum Plan {
    Entered(EnteredServer),
    SignIn(SignInRequest),
    BrowserSignIn(ServerUrl),
    /// A stored grant was tried; where it leads depends on what it found.
    Resumed {
        resumption: Box<Resumption>,
        browser: bool,
        interactive: bool,
    },
}

/// Finds where `url` leads by the sign-in mode it publishes, discovered
/// once per attempt, and writes nothing, so an attempt cancelled at any
/// point of it leaves no trace. An accounts server goes to its sign-in,
/// silently from the stored grant when there is one. An OIDC server is
/// signed in to again from its stored grant, and otherwise through the
/// browser, but only when `interactive`, as when the user pressed Connect.
/// A header-mode server is entered only when `/v1/me` names a user. Blocks
/// on the network and the keychain.
pub fn enter(
    db: &Db,
    keychain: SharedKeychain,
    url: ServerUrl,
    interactive: bool,
) -> Result<Found, ConnectProblem> {
    let client = Client::new(url.clone());
    let (mode, server_name) = discover(&client)?;
    let (route, compatibility) = route(mode, &client)?;
    let plan = match route {
        Route::Browser => find_with_browser(db, keychain, url, interactive)?,
        Route::Accounts(info) => find_accounts(db, keychain, url, &info)?,
        Route::Header(entered) => Plan::Entered(entered.with_server_name(server_name.clone())),
    };
    Ok(Found {
        plan,
        server_name,
        compatibility,
    })
}

/// Records the manifest name of a server just signed in to, and carries it
/// on the entered server. Blocks on the database.
pub fn name_signed_in(db: &Db, mut signed_in: SignedIn, server_name: Option<String>) -> SignedIn {
    signed_in.server = signed_in.server.with_server_name(server_name);
    if signed_in.not_saved.is_none() {
        signed_in.not_saved =
            store::remember_name(db, signed_in.server.url(), signed_in.server.server_name())
                .err()
                .map(|error| format!("{error:#}"));
    }
    signed_in
}

impl Found {
    /// How the server's discovery answer compares with the v0.24.0 baseline.
    pub fn compatibility(&self) -> &Compatibility {
        &self.compatibility
    }

    /// Records what the attempt found: the server entered, the stored
    /// sign-in restored, or the removal of one that ended. Run it only for
    /// an attempt that is still current. Blocks on the database and the
    /// keychain.
    pub fn keep(self, db: &Db) -> Result<Entry, ConnectProblem> {
        let Self {
            plan, server_name, ..
        } = self;
        let named = |signed_in: Box<SignedIn>| {
            Box::new(name_signed_in(db, *signed_in, server_name.clone()))
        };
        let with_name = |request: SignInRequest| SignInRequest {
            server_name: server_name.clone(),
            ..request
        };
        match plan {
            Plan::Entered(server) => {
                let not_saved = store::save_entered(db, server.url())
                    .and_then(|_| store::remember_name(db, server.url(), server.server_name()))
                    .err()
                    .map(|error| format!("{error:#}"));
                Ok(Entry::Entered { server, not_saved })
            }
            Plan::SignIn(request) => Ok(Entry::SignIn(with_name(request))),
            Plan::BrowserSignIn(url) => Ok(Entry::BrowserSignIn(url, server_name)),
            Plan::Resumed {
                resumption,
                browser: false,
                ..
            } => match resumption.keep(db) {
                Resumed::SignedIn(signed_in) => Ok(Entry::SignedIn(named(signed_in))),
                Resumed::NeedsSignIn(request) => Ok(Entry::SignIn(with_name(request))),
                Resumed::Ended(ended) => Err(ConnectProblem::SignInEnded(ended)),
            },
            Plan::Resumed {
                resumption,
                browser: true,
                interactive,
            } => {
                let url = resumption.url().clone();
                match resumption.keep(db) {
                    Resumed::SignedIn(signed_in) => Ok(Entry::SignedIn(named(Box::new(
                        (*signed_in).through_browser(),
                    )))),
                    Resumed::Ended(ended) if !interactive => {
                        Err(ConnectProblem::SignInEnded(ended))
                    }
                    Resumed::Ended(_) | Resumed::NeedsSignIn(_) => {
                        browser_or_problem(url, interactive, server_name)
                    }
                }
            }
        }
    }
}

fn find_accounts(
    db: &Db,
    keychain: SharedKeychain,
    url: ServerUrl,
    info: &Info,
) -> Result<Plan, ConnectProblem> {
    if info.needs_setup {
        return Err(ConnectProblem::NeedsSetup);
    }
    let saved = store::find(db, &url).ok().flatten();
    let username = saved
        .as_ref()
        .and_then(|saved| saved.username().map(str::to_owned));
    if !saved.as_ref().is_some_and(SavedServer::grant_in_keychain) {
        return Ok(Plan::SignIn(SignInRequest {
            url,
            username,
            notice: None,
            server_name: None,
        }));
    }
    Ok(Plan::Resumed {
        resumption: Box::new(sign_in::resume(keychain, url, username)?),
        browser: false,
        interactive: false,
    })
}

/// The official desktop's order for an OIDC server: the stored grant first,
/// then, only for a Connect the user asked for, the browser. A grant the
/// server ended is gone either way.
fn find_with_browser(
    db: &Db,
    keychain: SharedKeychain,
    url: ServerUrl,
    interactive: bool,
) -> Result<Plan, ConnectProblem> {
    let saved = store::find(db, &url).ok().flatten();
    if let Some(saved) = saved.filter(SavedServer::grant_in_keychain) {
        let username = saved.username().map(str::to_owned);
        return Ok(Plan::Resumed {
            resumption: Box::new(sign_in::resume(keychain, url, username)?),
            browser: true,
            interactive,
        });
    }
    if interactive {
        Ok(Plan::BrowserSignIn(url))
    } else {
        Err(ConnectProblem::BrowserSignInNeeded(url))
    }
}

fn browser_or_problem(
    url: ServerUrl,
    interactive: bool,
    server_name: Option<String>,
) -> Result<Entry, ConnectProblem> {
    if interactive {
        Ok(Entry::BrowserSignIn(url, server_name))
    } else {
        Err(ConnectProblem::BrowserSignInNeeded(url))
    }
}
