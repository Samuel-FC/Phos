//! Secrets in the Mac's Keychain (L-03, FB-49): a livestream's key and the
//! integrations' tokens live here, so they are never in a file, a backup of
//! the settings or the API.

use security_framework::passwords;

/// The Keychain service ProBS's livestream keys are saved under.
const STREAM_KEYS: &str = "ProBS stream key";

/// The key saved for a livestream output (`account`: its id).
pub fn stream_key(account: &str) -> Option<String> {
    passwords::get_generic_password(STREAM_KEYS, account)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|key| !key.is_empty())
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
}

/// The Keychain service the integrations' tokens are saved under (FB-49).
const INTEGRATION_TOKENS: &str = "ProBS integration token";

/// The token saved for an integration (`account`: "voordienst",
/// "vertaling").
pub fn integration_token(account: &str) -> Option<String> {
    passwords::get_generic_password(INTEGRATION_TOKENS, account)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|token| !token.is_empty())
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
}
