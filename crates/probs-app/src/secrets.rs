//! Where the app keeps its secrets: the Mac's Keychain, except in tests.
//!
//! Tests draw Settings → Integrations, the import windows and a screen's
//! livestream settings, which ask whether a key is saved. Against the real
//! Keychain, each test build (a new program to macOS) made macOS ask the
//! user for their password once per saved key, so tests use a key store in
//! memory instead.

#[cfg(not(test))]
pub(crate) use probs_platform_macos::keychain::{
    forget_integration_token, forget_stream_key, integration_token, set_integration_token,
    set_stream_key, stream_key,
};

#[cfg(test)]
pub(crate) use memory::{
    forget_integration_token, forget_stream_key, integration_token, set_integration_token,
    set_stream_key, stream_key,
};

/// The tests' key store: the same functions as the Keychain's, in memory.
#[cfg(test)]
mod memory {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};

    static KEYS: Mutex<Option<HashMap<(&'static str, String), String>>> = Mutex::new(None);

    fn get(service: &'static str, account: &str) -> Option<String> {
        let keys = KEYS.lock().unwrap_or_else(PoisonError::into_inner);
        keys.as_ref()?.get(&(service, account.to_owned())).cloned()
    }

    fn set(service: &'static str, account: &str, value: &str) {
        let mut keys = KEYS.lock().unwrap_or_else(PoisonError::into_inner);
        let keys = keys.get_or_insert_with(HashMap::new);
        let value = value.trim();
        if value.is_empty() {
            keys.remove(&(service, account.to_owned()));
        } else {
            keys.insert((service, account.to_owned()), value.to_owned());
        }
    }

    pub(crate) fn stream_key(account: &str) -> Option<String> {
        get("stream", account)
    }

    pub(crate) fn set_stream_key(account: &str, key: &str) -> Result<(), String> {
        set("stream", account, key);
        Ok(())
    }

    pub(crate) fn forget_stream_key(account: &str) {
        set("stream", account, "");
    }

    pub(crate) fn integration_token(account: &str) -> Option<String> {
        get("integration", account)
    }

    pub(crate) fn set_integration_token(account: &str, token: &str) -> Result<(), String> {
        set("integration", account, token);
        Ok(())
    }

    pub(crate) fn forget_integration_token(account: &str) {
        set("integration", account, "");
    }

    #[test]
    fn keys_are_kept_and_an_empty_one_removes_it() {
        assert_eq!(stream_key("a"), None);
        set_stream_key("a", " key ").unwrap();
        assert_eq!(stream_key("a").as_deref(), Some("key"));
        assert_eq!(integration_token("a"), None);
        set_stream_key("a", "").unwrap();
        assert_eq!(stream_key("a"), None);
    }
}
