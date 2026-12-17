use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::SharedString;
use rust_i18n::t;

use super::credentials::{AuthorizedError, Credentials, RenewError, SignInEnded};
use super::keychain::{KeychainError, SharedKeychain};
use super::store;
use crate::connect::{self, ConnectProblem, EnteredServer};
use crate::db::Db;
use crate::server::{Client, LoginError, RequestError, ServerUrl};
use crate::shared;

/// An accounts-mode server the user is signed in to.
#[derive(Clone)]
pub struct SignedIn {
    pub server: EnteredServer,
    pub credentials: Credentials,
    /// Whether the refresh grant is in the keychain: `Err` when the keychain
    /// refused it, so the sign-in lasts only until the app quits.
    pub kept: Result<(), KeychainError>,
    /// Why the server or account was not recorded in the database, if it was not.
    pub not_saved: Option<String>,
    /// Signed in through the system browser, where a sign-in that lapses is
    /// made again, rather than with a password.
    pub browser: bool,
}

impl SignedIn {
    pub fn through_browser(mut self) -> Self {
        self.browser = true;
        self
    }
}

/// The accounts sign-in form for a server, as Connect hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInRequest {
    pub url: ServerUrl,
    /// The account last signed in to here, to prefill the form.
    pub username: Option<String>,
    /// Why the form is asked for again, shown above it.
    pub notice: Option<SignInNotice>,
    /// The name the server's manifest gives it, recorded once signed in.
    pub server_name: Option<String>,
}

/// Why a sign-in that was kept has to be made again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInNotice {
    /// The stored sign-in could not be read from the keychain.
    Unread(KeychainError),
    /// The server answered a renewal without renewing, as with a 5xx, until
    /// the access token ran out; `detail` is its answer, when there was one.
    NotRenewed(Option<String>),
    /// The sign-in had no refresh grant, and its access token ran out.
    Expired,
}

impl SignInNotice {
    pub fn message(&self, server: &ServerUrl) -> SharedString {
        shared(match self {
            Self::Unread(_) => t!("sign_in.keychain_unread"),
            Self::NotRenewed(_) => t!("sign_in.not_renewed", server = server.authority()),
            Self::Expired => t!("sign_in.expired", server = server.authority()),
        })
    }

    pub fn detail(&self) -> Option<SharedString> {
        match self {
            Self::Unread(error) => Some(SharedString::from(error.detail().to_owned())),
            Self::NotRenewed(detail) => detail.clone().map(SharedString::from),
            Self::Expired => None,
        }
    }
}

/// Why the form stayed open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInProblem {
    /// The server's own message, shown as sent: v0.24.0 says "invalid
    /// username or password" for a wrong password and an unknown user alike.
    Rejected(String),
    /// The login worked, but the server then did not accept its token or
    /// did not name the user.
    NotAccepted,
    Request(ConnectProblem),
}

impl SignInProblem {
    pub fn message(&self) -> SharedString {
        match self {
            Self::Rejected(message) => SharedString::from(message.clone()),
            Self::NotAccepted => shared(t!("sign_in.not_accepted")),
            Self::Request(problem) => problem.message(),
        }
    }

    pub fn detail(&self) -> Option<SharedString> {
        match self {
            Self::Rejected(_) | Self::NotAccepted => None,
            Self::Request(problem) => problem.detail(),
        }
    }
}

/// What a stored grant led to when Connect tried it.
pub enum Resumed {
    SignedIn(Box<SignedIn>),
    /// No usable stored sign-in: show the form.
    NeedsSignIn(SignInRequest),
    Ended(Box<SignInEnded>),
}

/// What trying a stored grant found, with nothing written yet: not the
/// server, not a grant the server rotated, not the removal of one it
/// rejected. [`keep`](Self::keep) writes it.
pub struct Resumption {
    url: ServerUrl,
    keychain: SharedKeychain,
    found: Found,
}

enum Found {
    SignedIn(Box<Restored>),
    NeedsSignIn {
        request: SignInRequest,
        /// The database says a grant is stored, but the keychain has none.
        forget_grant: bool,
    },
    Ended(Box<SignInEnded>),
}

struct Restored {
    server: EnteredServer,
    credentials: Credentials,
    /// The grant as the keychain held it.
    loaded: String,
    username: String,
}

impl Resumption {
    pub fn url(&self) -> &ServerUrl {
        &self.url
    }

    /// Writes what the stored grant led to: a restored sign-in keeps its
    /// grant, with any rotation, and records the server; a grant the server
    /// rejected, or one the keychain no longer holds, is forgotten. Call
    /// it only for an attempt that is still current. Blocks on the keychain.
    pub fn keep(self, db: &Db) -> Resumed {
        let Self {
            url,
            keychain,
            found,
        } = self;
        match found {
            Found::SignedIn(restored) => {
                let Restored {
                    server,
                    credentials,
                    loaded,
                    username,
                } = *restored;
                let kept = credentials.keep_restored(&loaded);
                let not_saved = record(db, &server, &username, kept.is_ok());
                Resumed::SignedIn(Box::new(SignedIn {
                    server,
                    credentials,
                    kept,
                    not_saved,
                    browser: false,
                }))
            }
            Found::NeedsSignIn {
                request,
                forget_grant,
            } => {
                if forget_grant {
                    store::forget_grant(db, &url).ok();
                }
                Resumed::NeedsSignIn(request)
            }
            Found::Ended(mut ended) => {
                ended.removal = keychain.delete(&url);
                store::forget_grant(db, &url).ok();
                Resumed::Ended(ended)
            }
        }
    }
}

/// Signs in with a username and password, then keeps the refresh grant in
/// the keychain. Once `cancelled` is set nothing more is written, to the
/// keychain or the database, and the result is `None`. Blocks on the
/// network and the keychain.
pub fn sign_in(
    db: &Db,
    keychain: SharedKeychain,
    url: ServerUrl,
    username: &str,
    password: &str,
    cancelled: &AtomicBool,
) -> Result<Option<SignedIn>, SignInProblem> {
    let login =
        Client::new(url.clone())
            .login(username, password)
            .map_err(|error| match error {
                LoginError::Rejected(message) => SignInProblem::Rejected(message),
                LoginError::Request(error) => SignInProblem::Request(error.into()),
            })?;
    finish_sign_in(
        db,
        Credentials::new(
            url,
            login.token,
            Duration::from_secs(login.expires_in),
            login.refresh_token,
            keychain,
        ),
        Some(username),
        cancelled,
    )
}

/// The step every sign-in ends with, however the tokens were obtained:
/// `GET /v1/me` with the new access token must name the user, and only then
/// is the refresh grant kept in the keychain and the server recorded under
/// `username`, or under the user the server named. Once `cancelled` is set
/// nothing more is written and the result is `None`. Blocks on the network
/// and the keychain.
pub fn finish_sign_in(
    db: &Db,
    credentials: Credentials,
    username: Option<&str>,
    cancelled: &AtomicBool,
) -> Result<Option<SignedIn>, SignInProblem> {
    Ok(verify_sign_in(credentials)?.keep(db, username, cancelled))
}

/// New tokens the server accepted at `GET /v1/me`, not yet kept anywhere.
pub struct Verified {
    server: EnteredServer,
    credentials: Credentials,
}

/// The first half of [`finish_sign_in`]: asks `GET /v1/me` with the new
/// access token, and writes nothing. Blocks on the network.
pub fn verify_sign_in(credentials: Credentials) -> Result<Verified, SignInProblem> {
    let server = identify(&credentials).map_err(|error| match error {
        Unidentified::Ended(_) | Unidentified::NoUser => SignInProblem::NotAccepted,
        Unidentified::Request(RequestError::Unauthorized) => SignInProblem::NotAccepted,
        Unidentified::Request(error) => SignInProblem::Request(error.into()),
    })?;
    Ok(Verified {
        server,
        credentials,
    })
}

impl Verified {
    /// The second half of [`finish_sign_in`]: keeps the refresh grant in the
    /// keychain and records the server. Once `cancelled` is set nothing more
    /// is written and the result is `None`. Blocks on the keychain.
    pub fn keep(self, db: &Db, username: Option<&str>, cancelled: &AtomicBool) -> Option<SignedIn> {
        let Self {
            server,
            credentials,
        } = self;
        if cancelled.load(Ordering::SeqCst) {
            return None;
        }
        let kept = credentials.keep();
        if cancelled.load(Ordering::SeqCst) {
            return None;
        }
        let username = username.unwrap_or(server.user_id()).to_owned();
        let not_saved = record(
            db,
            &server,
            &username,
            credentials.has_grant() && kept.is_ok(),
        );
        Some(SignedIn {
            server,
            credentials,
            kept,
            not_saved,
            browser: false,
        })
    }
}

/// Tries the grant stored for `url`, without asking for the password, and
/// writes nothing: [`Resumption::keep`] does. A rejected grant is to be
/// removed; an unreachable server keeps it. A server that answers without
/// renewing it, as with a 5xx, gets the form, and the grant stays for the
/// next launch. Blocks on the network and the keychain.
pub fn resume(
    keychain: SharedKeychain,
    url: ServerUrl,
    username: Option<String>,
) -> Result<Resumption, ConnectProblem> {
    let found = try_grant(&keychain, &url, username)?;
    Ok(Resumption {
        url,
        keychain,
        found,
    })
}

fn try_grant(
    keychain: &SharedKeychain,
    url: &ServerUrl,
    username: Option<String>,
) -> Result<Found, ConnectProblem> {
    let needs_sign_in = |notice, forget_grant| Found::NeedsSignIn {
        request: SignInRequest {
            url: url.clone(),
            username: username.clone(),
            notice,
            server_name: None,
        },
        forget_grant,
    };
    let loaded = match keychain.load(url) {
        Ok(Some(grant)) => grant,
        Ok(None) => return Ok(needs_sign_in(None, true)),
        Err(error) => return Ok(needs_sign_in(Some(SignInNotice::Unread(error)), false)),
    };
    let credentials = Credentials::restored(url.clone(), loaded.clone(), keychain.clone());
    match credentials.renew() {
        Ok(_) => {}
        Err(RenewError::Ended(ended)) => return Ok(Found::Ended(ended)),
        Err(RenewError::Transient(error)) => return Err(error.into()),
        Err(RenewError::Failed(error)) => {
            let detail = ConnectProblem::from(error).message().to_string();
            let notice = SignInNotice::NotRenewed(Some(detail));
            return Ok(needs_sign_in(Some(notice), false));
        }
    }
    let server = match identify(&credentials) {
        Ok(server) => server,
        Err(Unidentified::Ended(ended)) => return Ok(Found::Ended(ended)),
        Err(Unidentified::NoUser | Unidentified::Request(RequestError::Unauthorized)) => {
            return Ok(needs_sign_in(Some(SignInNotice::NotRenewed(None)), false));
        }
        Err(Unidentified::Request(error)) => return Err(error.into()),
    };
    let username = username.unwrap_or_else(|| server.user_id().to_owned());
    Ok(Found::SignedIn(Box::new(Restored {
        server,
        credentials,
        loaded,
        username,
    })))
}

/// Why `GET /v1/me` did not name the signed-in user.
enum Unidentified {
    Ended(Box<SignInEnded>),
    /// The server answered without a user.
    NoUser,
    Request(RequestError),
}

/// `GET /v1/me` with the bearer: the server must name the user.
fn identify(credentials: &Credentials) -> Result<EnteredServer, Unidentified> {
    let me = credentials
        .authorized(|client| client.me())
        .map_err(|error| match error {
            AuthorizedError::Request(error) => Unidentified::Request(error),
            AuthorizedError::Ended(ended) => Unidentified::Ended(ended),
        })?;
    let user_id = me.user_id.ok_or(Unidentified::NoUser)?;
    Ok(EnteredServer::new(credentials.server().clone(), user_id))
}

fn record(
    db: &Db,
    server: &EnteredServer,
    username: &str,
    grant_in_keychain: bool,
) -> Option<String> {
    connect::store::save_entered(db, server.url())
        .and_then(|_| store::remember(db, server.url(), username, grant_in_keychain))
        .err()
        .map(|error| format!("{error:#}"))
}
