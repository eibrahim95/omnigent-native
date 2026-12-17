//! Sign in with an account: the username and password form of an
//! accounts-mode server, and the server-scoped sign-in that keeps the access
//! token in memory and the refresh grant in the OS keychain.

pub mod credentials;
pub mod keychain;
mod model;
pub mod store;
mod view;

pub use credentials::{
    AuthorizedError, Credentials, EndReason, RENEW_RETRY, RenewError, Renewed, SignInEnded,
    SignedOut,
};
pub use keychain::{
    Keychain, KeychainError, KeychainOperation, MemoryKeychain, OsKeychain, SharedKeychain,
};
pub use model::{
    Resumed, Resumption, SignInNotice, SignInProblem, SignInRequest, SignedIn, Verified,
    finish_sign_in, resume, sign_in, verify_sign_in,
};
pub use view::{SignInEvent, SignInPage, keychain_warning};
