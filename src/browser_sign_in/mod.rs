//! Sign in through the system browser: the OIDC sign-in of a v0.24.0
//! server. The browser goes to the server's `/auth/login` and comes back to
//! a loopback listener with a one-time code, which the app trades for tokens
//! and hands to the same keychain lifecycle as an account sign-in.

pub mod browser;
pub mod callback;
mod model;

pub use browser::{Browser, BrowserError, SharedBrowser, SystemBrowser};
pub use callback::{CALLBACK_PATH, CALLBACK_POLL, RECEIVED_PAGE};
pub use model::{Attempt, CALLBACK_WAIT, Exchange, Failure, LOGIN_PATH, Outcome};
