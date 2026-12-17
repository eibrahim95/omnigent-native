//! A server's sign-in while the app runs: the access token in memory, sent as
//! a bearer, renewed from the refresh grant. Independent of how the user
//! signed in, so browser sign-in can hand its tokens to the same lifecycle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::keychain::{KeychainError, SharedKeychain};
use crate::server::{Client, RefreshError, RequestError, ServerUrl};

/// Renew this long before the access token expires: a fifth of its
/// lifetime, at most a minute, as the official app schedules its refresh
/// (`main.js` OIDC timer).
const MAX_RENEW_LEAD: Duration = Duration::from_secs(60);

/// The shortest wait before a renewal, and how long to wait before asking
/// again when a renewal failed.
pub const RENEW_RETRY: Duration = Duration::from_secs(30);

/// Why the sign-in cannot continue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// The server rejected the grant (`invalid_grant`).
    Ended,
    /// The grant passed its absolute lifetime (`expired_token`), or there
    /// was no grant and the access token ran out.
    Expired,
}

/// A sign-in that ended. The grant is gone from memory; `removal` says
/// whether the keychain copy was removed too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInEnded {
    pub server: ServerUrl,
    pub reason: EndReason,
    pub removal: Result<(), KeychainError>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenewError {
    Ended(Box<SignInEnded>),
    /// The server could not be asked. The grant and the sign-in stay.
    Transient(RequestError),
    /// The server answered without renewing or rejecting the grant, as with
    /// a 5xx. The grant stays; the sign-in lasts while its token does.
    Failed(RequestError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthorizedError {
    Request(RequestError),
    Ended(Box<SignInEnded>),
}

/// What a renewal did. `rotation` holds the keychain error when the server
/// sent a new grant that could not be stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renewed {
    pub lifetime: Duration,
    pub rotation: Result<(), KeychainError>,
}

/// What signing out did. `revocation` is `None` when there was no grant
/// for the server to revoke.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedOut {
    pub server: ServerUrl,
    pub removal: Result<(), KeychainError>,
    pub revocation: Option<Result<(), RequestError>>,
}

impl SignedOut {
    /// Whether nothing of the sign-in is left: not in memory, not in the
    /// keychain, and not on the server.
    pub fn complete(&self) -> bool {
        self.removal.is_ok() && !matches!(self.revocation, Some(Err(_)))
    }
}

struct State {
    access: Option<String>,
    lifetime: Duration,
    grant: Option<String>,
    /// Whether the keychain is where the grant lives: true once
    /// [`Credentials::keep`] or [`Credentials::keep_restored`] ran. Until
    /// then nothing is written to or removed from the keychain.
    stored: bool,
    /// `Err` with the keychain's error when it refused the grant in memory.
    kept: Result<(), KeychainError>,
}

type KeptWatcher = Box<dyn Fn(Result<(), KeychainError>) + Send + Sync>;

/// Cheap to clone; every clone shares one state, so only one renewal runs
/// at a time per server.
#[derive(Clone)]
pub struct Credentials {
    client: Client,
    keychain: SharedKeychain,
    state: Arc<Mutex<State>>,
    watcher: Arc<Mutex<Option<KeptWatcher>>>,
    signed_out: Arc<AtomicBool>,
}

impl Credentials {
    /// A new sign-in. The keychain is not touched until
    /// [`keep`](Self::keep) stores its grant.
    pub fn new(
        server: ServerUrl,
        access: String,
        lifetime: Duration,
        grant: Option<String>,
        keychain: SharedKeychain,
    ) -> Self {
        Self::with_state(
            server,
            keychain,
            State {
                access: Some(access),
                lifetime,
                grant,
                stored: false,
                kept: Ok(()),
            },
        )
    }

    /// The sign-in kept in the keychain as `grant`, with no access token
    /// until it is renewed. Until [`keep_restored`](Self::keep_restored) the
    /// keychain is not touched: a grant the server rotates stays in memory,
    /// and one it rejects stays in the keychain.
    pub fn restored(server: ServerUrl, grant: String, keychain: SharedKeychain) -> Self {
        Self::with_state(
            server,
            keychain,
            State {
                access: None,
                lifetime: Duration::ZERO,
                grant: Some(grant),
                stored: false,
                kept: Ok(()),
            },
        )
    }

    fn with_state(server: ServerUrl, keychain: SharedKeychain, state: State) -> Self {
        Self {
            client: Client::new(server),
            keychain,
            state: Arc::new(Mutex::new(state)),
            watcher: Arc::new(Mutex::new(None)),
            signed_out: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Stores the current grant in the keychain, in place of any earlier
    /// one for the server. With no grant, or when the keychain refuses it,
    /// the earlier one is removed, so it is never taken for this sign-in.
    /// Blocks on the keychain.
    pub fn keep(&self) -> Result<(), KeychainError> {
        let mut state = self.state.lock().unwrap();
        state.stored = true;
        let server = self.server();
        state.kept = match state.grant.clone() {
            Some(grant) => self.keychain.save(server, &grant).inspect_err(|_| {
                self.keychain.delete(server).ok();
            }),
            None => {
                self.keychain.delete(server).ok();
                Ok(())
            }
        };
        state.kept.clone()
    }

    /// Makes the keychain, which held `loaded` when the sign-in was
    /// restored, the place its grant lives again: a grant the server
    /// rotated meanwhile is stored in its place. Blocks on the keychain.
    pub fn keep_restored(&self, loaded: &str) -> Result<(), KeychainError> {
        let mut state = self.state.lock().unwrap();
        state.stored = true;
        state.kept = match state.grant.clone() {
            Some(grant) if grant != loaded => self.keychain.save(self.server(), &grant),
            _ => Ok(()),
        };
        state.kept.clone()
    }

    /// Calls `watcher` each time a renewal stores a rotated grant in the
    /// keychain or the keychain refuses it, from the thread that renewed.
    /// Replaces any earlier watcher.
    pub fn watch_kept(&self, watcher: impl Fn(Result<(), KeychainError>) + Send + Sync + 'static) {
        *self.watcher.lock().unwrap() = Some(Box::new(watcher));
    }

    /// Whether the keychain holds the current grant, so the sign-in outlasts
    /// the app. Waits for a running renewal.
    pub fn kept(&self) -> Result<(), KeychainError> {
        self.state.lock().unwrap().kept.clone()
    }

    pub fn server(&self) -> &ServerUrl {
        self.client.base()
    }

    pub fn has_grant(&self) -> bool {
        self.state.lock().unwrap().grant.is_some()
    }

    /// When to renew a token that lives for `lifetime`: never sooner than
    /// [`RENEW_RETRY`], so a short-lived token cannot renew in a loop.
    pub fn renew_after(lifetime: Duration) -> Duration {
        lifetime
            .saturating_sub((lifetime / 5).min(MAX_RENEW_LEAD))
            .max(RENEW_RETRY)
    }

    /// The current token's lifetime, from when it was issued.
    pub fn lifetime(&self) -> Duration {
        self.state.lock().unwrap().lifetime
    }

    /// Whether [`sign_out`](Self::sign_out) ran on this sign-in.
    pub fn is_signed_out(&self) -> bool {
        self.signed_out.load(Ordering::SeqCst)
    }

    /// Signs out: from now on no request carries the sign-in and no renewal
    /// keeps what it gets, a renewal under way is waited for, the grant
    /// leaves memory and the keychain, and the server is asked to revoke it.
    /// The keychain is cleared before the server is asked, so an unreachable
    /// server never holds up the local sign-out. A keychain that never took
    /// the grant is not reported as keeping it. Blocks on the keychain and
    /// the network.
    pub fn sign_out(&self) -> SignedOut {
        self.signed_out.store(true, Ordering::SeqCst);
        let server = self.server().clone();
        let early = self.keychain.delete(&server);
        let (grant, held) = {
            let mut state = self.state.lock().unwrap();
            state.access = None;
            state.lifetime = Duration::ZERO;
            (state.grant.take(), state.stored && state.kept.is_ok())
        };
        let late = self.keychain.delete(&server);
        let removal = if held { early.and(late) } else { Ok(()) };
        let revocation = grant.map(|grant| self.client.revoke(&grant));
        SignedOut {
            server,
            removal,
            revocation,
        }
    }

    /// A client that sends the current access token.
    pub fn client(&self) -> Option<Client> {
        if self.is_signed_out() {
            return None;
        }
        let state = self.state.lock().unwrap();
        state
            .access
            .as_ref()
            .map(|token| self.client.with_bearer(token))
    }

    /// Trades the grant for a new access token. A grant the server rejects is
    /// dropped and removed from the keychain; any other failure changes
    /// nothing. With no grant, the sign-in has expired.
    pub fn renew(&self) -> Result<Renewed, RenewError> {
        let mut state = self.state.lock().unwrap();
        self.renew_locked(&mut state)
    }

    fn renew_locked(&self, state: &mut State) -> Result<Renewed, RenewError> {
        let Some(grant) = state.grant.clone() else {
            return Err(RenewError::Ended(self.end(state, EndReason::Expired)));
        };
        match self.client.refresh(&grant) {
            Ok(tokens) if self.is_signed_out() => {
                state.access = None;
                if let Some(rotated) = tokens.refresh_token {
                    state.grant = Some(rotated);
                }
                Err(RenewError::Ended(Box::new(SignInEnded {
                    server: self.server().clone(),
                    reason: EndReason::Ended,
                    removal: Ok(()),
                })))
            }
            Ok(tokens) => {
                let lifetime = Duration::from_secs(tokens.expires_in);
                state.access = Some(tokens.access_token);
                state.lifetime = lifetime;
                let rotation = match tokens.refresh_token {
                    Some(new) if new != grant && state.stored => {
                        state.grant = Some(new.clone());
                        state.kept = self.keychain.save(self.server(), &new);
                        if let Some(watcher) = self.watcher.lock().unwrap().as_ref() {
                            watcher(state.kept.clone());
                        }
                        state.kept.clone()
                    }
                    Some(new) if new != grant => {
                        state.grant = Some(new);
                        Ok(())
                    }
                    _ => Ok(()),
                };
                Ok(Renewed { lifetime, rotation })
            }
            Err(RefreshError::Ended) => Err(RenewError::Ended(self.end(state, EndReason::Ended))),
            Err(RefreshError::Expired) => {
                Err(RenewError::Ended(self.end(state, EndReason::Expired)))
            }
            Err(RefreshError::Transient(error)) => Err(RenewError::Transient(error)),
            Err(RefreshError::Failed(error)) => Err(RenewError::Failed(error)),
        }
    }

    fn end(&self, state: &mut State, reason: EndReason) -> Box<SignInEnded> {
        state.access = None;
        state.grant = None;
        Box::new(SignInEnded {
            server: self.server().clone(),
            reason,
            removal: if state.stored {
                self.keychain.delete(self.server())
            } else {
                Ok(())
            },
        })
    }

    /// Runs `request` with the bearer. When the server does not accept the
    /// token, renews once and retries once.
    pub fn authorized<T>(
        &self,
        request: impl Fn(&Client) -> Result<T, RequestError>,
    ) -> Result<T, AuthorizedError> {
        let sent = self.state.lock().unwrap().access.clone();
        if let Some(token) = &sent {
            match request(&self.client.with_bearer(token)) {
                Err(RequestError::Unauthorized) => {}
                other => return other.map_err(AuthorizedError::Request),
            }
        }
        let token = {
            let mut state = self.state.lock().unwrap();
            if state.access.is_none() || state.access == sent {
                self.renew_locked(&mut state).map_err(|error| match error {
                    RenewError::Ended(ended) => AuthorizedError::Ended(ended),
                    RenewError::Transient(error) | RenewError::Failed(error) => {
                        AuthorizedError::Request(error)
                    }
                })?;
            }
            state.access.clone().unwrap_or_default()
        };
        match request(&self.client.with_bearer(&token)) {
            Err(RequestError::Unauthorized) => {
                let mut state = self.state.lock().unwrap();
                Err(AuthorizedError::Ended(
                    self.end(&mut state, EndReason::Ended),
                ))
            }
            other => other.map_err(AuthorizedError::Request),
        }
    }
}
