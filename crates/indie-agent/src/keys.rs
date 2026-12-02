//! API key storage and lookup (BYOK). The key lives in the OS keychain (service
//! `dev.indiesilicon`, account `anthropic`) or in `ANTHROPIC_API_KEY`; it is never written to
//! a file, logged, or printed. Storage sits behind [`KeyStore`] so tests use an in-memory
//! store and never touch the real keychain.

use std::sync::Mutex;

pub const KEYCHAIN_SERVICE: &str = "dev.indiesilicon";
pub const KEYCHAIN_ACCOUNT: &str = "anthropic";
pub const API_KEY_ENV: &str = "ANTHROPIC_API_KEY";

/// A secret that prints as `<redacted>` in `Debug` and has no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// The raw key. Only the HTTP layer should call this.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("API key is empty")]
    Empty,
    /// The platform keychain failed. Carries the OS message, which never contains the key.
    #[error("OS keychain: {0}")]
    Keychain(String),
}

/// Where a stored key lives. `get` returns `Ok(None)` when no key is stored.
pub trait KeyStore: Send + Sync {
    fn get(&self) -> Result<Option<ApiKey>, KeyError>;
    fn set(&self, key: &ApiKey) -> Result<(), KeyError>;
    /// Removing a key that isn't there is not an error.
    fn clear(&self) -> Result<(), KeyError>;
}

/// The OS keychain (Windows Credential Manager, macOS Keychain, Secret Service on Linux).
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

impl KeyringStore {
    fn entry() -> Result<keyring::Entry, KeyError> {
        keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
            .map_err(|e| KeyError::Keychain(e.to_string()))
    }
}

impl KeyStore for KeyringStore {
    fn get(&self) -> Result<Option<ApiKey>, KeyError> {
        match Self::entry()?.get_password() {
            Ok(k) if k.trim().is_empty() => Ok(None),
            Ok(k) => Ok(Some(ApiKey::new(k))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(KeyError::Keychain(e.to_string())),
        }
    }

    fn set(&self, key: &ApiKey) -> Result<(), KeyError> {
        if key.expose().trim().is_empty() {
            return Err(KeyError::Empty);
        }
        Self::entry()?
            .set_password(key.expose())
            .map_err(|e| KeyError::Keychain(e.to_string()))
    }

    fn clear(&self) -> Result<(), KeyError> {
        match Self::entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(KeyError::Keychain(e.to_string())),
        }
    }
}

/// An in-memory store for tests.
#[derive(Debug, Default)]
pub struct MemoryKeyStore(Mutex<Option<String>>);

impl MemoryKeyStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl KeyStore for MemoryKeyStore {
    fn get(&self) -> Result<Option<ApiKey>, KeyError> {
        Ok(self.0.lock().unwrap().clone().map(ApiKey::new))
    }

    fn set(&self, key: &ApiKey) -> Result<(), KeyError> {
        if key.expose().trim().is_empty() {
            return Err(KeyError::Empty);
        }
        *self.0.lock().unwrap() = Some(key.expose().to_string());
        Ok(())
    }

    fn clear(&self) -> Result<(), KeyError> {
        *self.0.lock().unwrap() = None;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    Environment,
    Keychain,
}

/// Lookup order: the environment value, then the store. `env_value` is passed in so tests
/// don't depend on the process environment; see [`resolve_api_key`].
pub fn resolve_api_key_with(
    env_value: Option<String>,
    store: &dyn KeyStore,
) -> Result<Option<(ApiKey, KeySource)>, KeyError> {
    if let Some(v) = env_value.filter(|v| !v.trim().is_empty()) {
        return Ok(Some((ApiKey::new(v.trim()), KeySource::Environment)));
    }
    Ok(store.get()?.map(|k| (k, KeySource::Keychain)))
}

/// `ANTHROPIC_API_KEY`, then the store.
pub fn resolve_api_key(store: &dyn KeyStore) -> Result<Option<(ApiKey, KeySource)>, KeyError> {
    resolve_api_key_with(std::env::var(API_KEY_ENV).ok(), store)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_key() {
        let k = ApiKey::new("sk-ant-SECRET");
        assert!(!format!("{k:?}").contains("SECRET"));
    }

    #[test]
    fn environment_wins_over_the_store() {
        let store = MemoryKeyStore::new();
        store.set(&ApiKey::new("from-store")).unwrap();
        let (k, src) = resolve_api_key_with(Some(" from-env ".into()), &store)
            .unwrap()
            .unwrap();
        assert_eq!((k.expose(), src), ("from-env", KeySource::Environment));
        let (k, src) = resolve_api_key_with(None, &store).unwrap().unwrap();
        assert_eq!((k.expose(), src), ("from-store", KeySource::Keychain));
        // An empty variable falls through to the store.
        let (_, src) = resolve_api_key_with(Some("  ".into()), &store)
            .unwrap()
            .unwrap();
        assert_eq!(src, KeySource::Keychain);
    }

    #[test]
    fn nothing_configured_resolves_to_none() {
        assert!(
            resolve_api_key_with(None, &MemoryKeyStore::new())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn memory_store_set_clear_and_empty_refused() {
        let s = MemoryKeyStore::new();
        assert!(matches!(s.set(&ApiKey::new("  ")), Err(KeyError::Empty)));
        s.set(&ApiKey::new("k")).unwrap();
        assert!(s.get().unwrap().is_some());
        s.clear().unwrap();
        s.clear().unwrap();
        assert!(s.get().unwrap().is_none());
    }
}
