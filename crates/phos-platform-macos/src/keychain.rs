//! Secrets in the Mac's Keychain (L-03, FB-49): a livestream's key and the
//! integrations' tokens live here, so they are never in a file, a backup of
//! the settings or the API.

use security_framework::passwords;

/// The Keychain service Phos's livestream keys are saved under.
const STREAM_KEYS: &str = "Phos stream key";
/// The same while the app was called ProBS (FB-59).
const LEGACY_STREAM_KEYS: &str = "ProBS stream key";

/// A saved secret; one saved by ProBS moves to Phos's service the first time
/// it is read (FB-59, ADR-031), so keys and tokens survive the rename.
fn read(service: &str, legacy: &str, account: &str) -> Option<String> {
    let get = |service: &str| {
        passwords::get_generic_password(service, account)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .filter(|secret| !secret.is_empty())
    };
    get(service).or_else(|| {
        let secret = get(legacy)?;
        if passwords::set_generic_password(service, account, secret.as_bytes()).is_ok() {
            let _ = passwords::delete_generic_password(legacy, account);
        }
        Some(secret)
    })
}

/// The key saved for a livestream output (`account`: its id).
pub fn stream_key(account: &str) -> Option<String> {
    read(STREAM_KEYS, LEGACY_STREAM_KEYS, account)
}

/// Saves a livestream's key; an empty key removes it.
pub fn set_stream_key(account: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        forget_stream_key(account);
        return Ok(());
    }
    passwords::set_generic_password(STREAM_KEYS, account, key.as_bytes())
        .map_err(|e| format!("the Keychain refused the stream key: {e}"))
}

/// Removes a livestream's key (when its output goes).
pub fn forget_stream_key(account: &str) {
    let _ = passwords::delete_generic_password(STREAM_KEYS, account);
    let _ = passwords::delete_generic_password(LEGACY_STREAM_KEYS, account);
}

/// The Keychain service the integrations' tokens are saved under (FB-49).
const INTEGRATION_TOKENS: &str = "Phos integration token";
/// The same while the app was called ProBS (FB-59).
const LEGACY_INTEGRATION_TOKENS: &str = "ProBS integration token";

/// The token saved for an integration (`account`: "voordienst",
/// "vertaling").
pub fn integration_token(account: &str) -> Option<String> {
    read(INTEGRATION_TOKENS, LEGACY_INTEGRATION_TOKENS, account)
}

/// Saves an integration's token; an empty token removes it.
pub fn set_integration_token(account: &str, token: &str) -> Result<(), String> {
    let token = token.trim();
    if token.is_empty() {
        forget_integration_token(account);
        return Ok(());
    }
    passwords::set_generic_password(INTEGRATION_TOKENS, account, token.as_bytes())
        .map_err(|e| format!("the Keychain refused the token: {e}"))
}

/// Removes an integration's token.
pub fn forget_integration_token(account: &str) {
    let _ = passwords::delete_generic_password(INTEGRATION_TOKENS, account);
    let _ = passwords::delete_generic_password(LEGACY_INTEGRATION_TOKENS, account);
}
