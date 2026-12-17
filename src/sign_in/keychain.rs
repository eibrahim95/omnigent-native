//! Where a server's refresh grant is kept between launches: the OS keychain,
//! and nothing else. There is no file fallback.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::server::ServerUrl;

/// The keychain service every grant is stored under; the account is the
/// server's origin.
const SERVICE: &str = crate::APP_ID;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeychainError {
    /// No keychain, or one that failed, with the system's text.
    Unavailable(String),
    /// The keychain is locked or refused this app, with the system's text.
    Denied(String),
}

impl KeychainError {
    /// The system's own text.
    pub fn detail(&self) -> &str {
        match self {
            Self::Unavailable(detail) | Self::Denied(detail) => detail,
        }
    }
}

/// One refresh grant per server. Calls block; run them in the background.
pub trait Keychain: Send + Sync {
    fn save(&self, server: &ServerUrl, grant: &str) -> Result<(), KeychainError>;
    /// `Ok(None)` when no grant is stored for `server`.
    fn load(&self, server: &ServerUrl) -> Result<Option<String>, KeychainError>;
    /// Succeeds when no grant is stored for `server`.
    fn delete(&self, server: &ServerUrl) -> Result<(), KeychainError>;
}

pub type SharedKeychain = Arc<dyn Keychain>;

/// The platform keychain: the Secret Service on Linux, the login keychain on
/// macOS, the Credential Manager on Windows.
pub struct OsKeychain;

impl OsKeychain {
    pub fn shared() -> SharedKeychain {
        Arc::new(Self)
    }

    fn entry(server: &ServerUrl) -> Result<keyring::Entry, KeychainError> {
        keyring::Entry::new(SERVICE, server.as_str()).map_err(|error| {
            match (&error, keyring::Entry::store_status()) {
                (keyring::Error::NoDefaultStore, Err(cause)) => {
                    KeychainError::Unavailable(cause.to_string())
                }
                _ => os_error(error),
            }
        })
    }
}

impl Keychain for OsKeychain {
    fn save(&self, server: &ServerUrl, grant: &str) -> Result<(), KeychainError> {
        Self::entry(server)?.set_password(grant).map_err(os_error)
    }

    fn load(&self, server: &ServerUrl) -> Result<Option<String>, KeychainError> {
        match Self::entry(server)?.get_password() {
            Ok(grant) => Ok(Some(grant)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(os_error(error)),
        }
    }

    fn delete(&self, server: &ServerUrl) -> Result<(), KeychainError> {
        match Self::entry(server)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(os_error(error)),
        }
    }
}

fn os_error(error: keyring::Error) -> KeychainError {
    match error {
        keyring::Error::NoStorageAccess(_) => KeychainError::Denied(error.to_string()),
        _ => KeychainError::Unavailable(error.to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeychainOperation {
    Save,
    Load,
    Delete,
}

/// A keychain in memory for tests, which can be made to fail.
#[derive(Default)]
pub struct MemoryKeychain {
    grants: Mutex<HashMap<String, String>>,
    failures: Mutex<HashMap<KeychainOperation, KeychainError>>,
}

impl MemoryKeychain {
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Every later call fails with `failure`, or works again with `None`.
    pub fn fail_with(&self, failure: Option<KeychainError>) {
        for operation in [
            KeychainOperation::Save,
            KeychainOperation::Load,
            KeychainOperation::Delete,
        ] {
            self.fail_on(operation, failure.clone());
        }
    }

    /// Later calls of `operation` fail with `failure`, or work again with `None`.
    pub fn fail_on(&self, operation: KeychainOperation, failure: Option<KeychainError>) {
        let mut failures = self.failures.lock().unwrap();
        match failure {
            Some(failure) => failures.insert(operation, failure),
            None => failures.remove(&operation),
        };
    }

    /// The grant stored for `server`, read without failing.
    pub fn stored(&self, server: &ServerUrl) -> Option<String> {
        self.grants.lock().unwrap().get(server.as_str()).cloned()
    }

    pub fn put(&self, server: &ServerUrl, grant: &str) {
        self.grants
            .lock()
            .unwrap()
            .insert(server.as_str().to_owned(), grant.to_owned());
    }

    fn check(&self, operation: KeychainOperation) -> Result<(), KeychainError> {
        match self.failures.lock().unwrap().get(&operation) {
            Some(failure) => Err(failure.clone()),
            None => Ok(()),
        }
    }
}

impl Keychain for MemoryKeychain {
    fn save(&self, server: &ServerUrl, grant: &str) -> Result<(), KeychainError> {
        self.check(KeychainOperation::Save)?;
        self.put(server, grant);
        Ok(())
    }

    fn load(&self, server: &ServerUrl) -> Result<Option<String>, KeychainError> {
        self.check(KeychainOperation::Load)?;
        Ok(self.stored(server))
    }

    fn delete(&self, server: &ServerUrl) -> Result<(), KeychainError> {
        self.check(KeychainOperation::Delete)?;
        self.grants.lock().unwrap().remove(server.as_str());
        Ok(())
    }
}
