//! Secrets in the Mac's Keychain (L-03): a livestream's key lives here, so
//! it is never in a file, a backup of the settings or the API.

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
