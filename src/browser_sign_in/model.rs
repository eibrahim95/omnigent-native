use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};

use super::callback::{Callback, CallbackListener};
use crate::connect::ConnectProblem;
use crate::server::{Client, NativeTokenError, ServerUrl};
use crate::sign_in::{self, Credentials, SharedKeychain, SignInProblem, SignedIn, Verified};

/// The `login_url` a v0.24.0 server in OIDC mode reports in `/v1/info`,
/// where the browser starts its sign-in.
pub const LOGIN_PATH: &str = "/auth/login";

/// How long an attempt waits for the browser to come back, from the moment
/// its listener is bound, as the official desktop's `LOOPBACK_TIMEOUT_MS`.
pub const CALLBACK_WAIT: Duration = Duration::from_secs(5 * 60);

/// Why a browser sign-in ended without signing in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The loopback port could not be opened, with the system's text.
    Listener(String),
    /// The browser could not be opened, with the system's text.
    BrowserUnavailable(String),
    /// The server or the identity provider ended the sign-in in the browser.
    Provider {
        error: String,
        description: Option<String>,
    },
    /// The browser came back without a code.
    NoCode,
    /// The browser did not come back within [`CALLBACK_WAIT`].
    TimedOut,
    /// `POST /auth/native-token` answered without tokens, with its status.
    Exchange(String),
    /// The new token was not accepted by `GET /v1/me`.
    NotAccepted,
    /// The server could not be reached during the exchange or verification.
    Request(ConnectProblem),
}

/// How a browser sign-in attempt ended.
pub enum Outcome {
    SignedIn(Box<SignedIn>),
    /// The user ended the attempt in the app.
    Cancelled,
    Failed {
        server: ServerUrl,
        failure: Failure,
    },
}

/// One browser sign-in to one server: a fresh state, a fresh PKCE verifier,
/// and a loopback listener that is already bound when the attempt exists,
/// so the browser can be sent to it. Dropping the attempt closes the listener.
pub struct Attempt {
    server: ServerUrl,
    state: String,
    verifier: String,
    listener: CallbackListener,
}

impl Attempt {
    pub fn start(server: ServerUrl) -> Result<Self, Failure> {
        let state = random_url_safe(24);
        let listener = CallbackListener::bind(state.clone())
            .map_err(|error| Failure::Listener(error.to_string()))?;
        Ok(Self {
            server,
            state,
            verifier: random_url_safe(64),
            listener,
        })
    }

    pub fn server(&self) -> &ServerUrl {
        &self.server
    }

    /// The server's sign-in page, told where to send the browser back, with
    /// the attempt's state and the S256 challenge of its verifier.
    pub fn login_url(&self) -> String {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("native_redirect_uri", self.listener.redirect_uri())
            .append_pair("native_state", &self.state)
            .append_pair("code_challenge", &challenge(&self.verifier))
            .append_pair("code_challenge_method", "S256")
            .finish();
        format!("{}?{query}", self.server.join(LOGIN_PATH))
    }

    /// What the browser came back with for this attempt's state, once it
    /// has: the code, or why there is none. The listener is closed by then.
    pub fn try_callback(&self) -> Option<Result<String, Failure>> {
        Some(match self.listener.try_callback()? {
            Callback::Code(code) => Ok(code),
            Callback::Error { error, description } => Err(Failure::Provider { error, description }),
            Callback::NoCode => Err(Failure::NoCode),
        })
    }

    /// Closes the listener: from now on the browser's callback is refused.
    pub fn close(&self) {
        self.listener.close();
    }

    /// What the exchange of `code` needs, owned, to run in the background.
    pub fn exchange(&self, code: String) -> Exchange {
        Exchange {
            server: self.server.clone(),
            code,
            verifier: self.verifier.clone(),
            redirect_uri: self.listener.redirect_uri().to_owned(),
        }
    }
}

/// A code from the browser with the verifier and redirect URI that prove it.
pub struct Exchange {
    server: ServerUrl,
    code: String,
    verifier: String,
    redirect_uri: String,
}

impl Exchange {
    /// Trades the code for tokens, once, and has the server accept the new
    /// access token at `/v1/me`. Nothing is kept yet. Blocks on the network.
    pub fn verify(self, keychain: SharedKeychain) -> Result<Verified, Failure> {
        let tokens = Client::new(self.server.clone())
            .native_token(&self.code, &self.verifier, &self.redirect_uri)
            .map_err(|error| match error {
                NativeTokenError::Rejected(status) => Failure::Exchange(status),
                NativeTokenError::Request(error) => Failure::Request(error.into()),
            })?;
        let credentials = Credentials::new(
            self.server,
            tokens.token,
            Duration::from_secs(tokens.expires_in),
            tokens.refresh_token,
            keychain,
        );
        sign_in::verify_sign_in(credentials).map_err(|problem| match problem {
            SignInProblem::Request(problem) => Failure::Request(problem),
            SignInProblem::Rejected(_) | SignInProblem::NotAccepted => Failure::NotAccepted,
        })
    }
}

fn random_url_safe(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).expect("the system random source works");
    URL_SAFE_NO_PAD.encode(buffer)
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::{Attempt, challenge};
    use crate::server::ServerUrl;

    #[test]
    fn the_challenge_is_the_rfc_7636_s256_of_the_verifier() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn each_attempt_has_its_own_state_verifier_and_port() {
        let server = ServerUrl::parse("http://127.0.0.1:47910").unwrap();
        let first = Attempt::start(server.clone()).unwrap();
        let second = Attempt::start(server).unwrap();
        assert_eq!(first.state.len(), 32);
        assert_eq!(first.verifier.len(), 86);
        assert_ne!(first.state, second.state);
        assert_ne!(first.verifier, second.verifier);
        assert_ne!(
            first.listener.redirect_uri(),
            second.listener.redirect_uri()
        );
    }
}
