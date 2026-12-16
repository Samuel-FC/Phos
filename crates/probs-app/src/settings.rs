//! Per-Mac app preferences in `~/Library/Application Support/ProBS/settings.json`
//! (ARCHITECTURE §12): the update channel, a skipped version, whether to
//! check automatically, and the API's port and token (M6-02).
//!
//! These are preferences of this copy of the app, not project or live state.
//! When the engine arrives (M1) they move behind a `settings.set` command like
//! every other change, so the API can reach them too.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use probs_updater::Channel;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    /// `None` until the user picks one: then rc builds use the RC channel and
    /// releases the Stable one ([`Channel::default_for`]).
    pub(crate) update_channel: Option<Channel>,
    /// The version the user chose "Skip This Version" for.
    pub(crate) skipped_version: Option<String>,
    /// Check about 30 seconds after launch (never while outputs are engaged).
    pub(crate) check_automatically: bool,
    /// The control API (Companion, the web remote).
    pub(crate) api: ApiSettings,
    /// This Mac's media folder (FB-42), e.g. the church Dropbox: projects
    /// record it, and paths under another Mac's media folder move here.
    pub(crate) media_folder: Option<PathBuf>,
    /// Where Voordienst and Vertaling are (FB-49). Their keys are in the
    /// Keychain.
    pub(crate) integrations: crate::integrations::Addresses,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            update_channel: None,
            skipped_version: None,
            check_automatically: true,
            api: ApiSettings::default(),
            media_folder: None,
            integrations: crate::integrations::Addresses::default(),
        }
    }
}

/// The API's port and token. They are this Mac's, not the project's, and
/// not reachable over the API itself: a remote must not change its own
/// access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ApiSettings {
    pub(crate) port: u16,
    /// Every request needs the token. Off by default (Samuel, 2026-12-13).
    pub(crate) require_token: bool,
    /// Made when the switch first goes on, and kept when it goes off, so
    /// Companion keeps working after switching back.
    pub(crate) token: String,
}

impl Default for ApiSettings {
    fn default() -> Self {
        Self {
            port: probs_api::DEFAULT_PORT,
            require_token: false,
            token: String::new(),
        }
    }
}

impl ApiSettings {
    /// A new random token: 32 hex digits (122 random bits).
    pub(crate) fn new_token() -> String {
        uuid::Uuid::new_v4().simple().to_string()
    }

    /// A token typed by hand (M6-02): trimmed, 1 to 64 visible characters
    /// without spaces, so it fits in a header and a link. The error is a
    /// locale key.
    pub(crate) fn valid_token(typed: &str) -> Result<String, &'static str> {
        let token = typed.trim();
        if token.is_empty() {
            Err("api-token-empty")
        } else if token.chars().count() > 64 {
            Err("api-token-long")
        } else if !token.chars().all(|c| c.is_ascii_graphic()) {
            Err("api-token-characters")
        } else {
            Ok(token.to_owned())
        }
    }

    /// The token the server checks, if any.
    pub(crate) fn token(&self) -> Option<String> {
        (self.require_token && !self.token.is_empty()).then(|| self.token.clone())
    }
}

impl Settings {
    /// The settings file: `~/Library/Application Support/ProBS/settings.json`.
    pub(crate) fn path() -> PathBuf {
        let home = std::env::home_dir().unwrap_or_else(std::env::temp_dir);
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support/ProBS/settings.json")
        } else {
            home.join(".config/probs/settings.json")
        }
    }

    /// Loads the settings, or the defaults if there are none or they are
    /// unreadable (logged: a broken file must not stop the app).
    pub(crate) fn load() -> Self {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                tracing::warn!("ignoring unreadable {}: {err}", path.display());
                Self::default()
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                tracing::warn!("could not read {}: {err}", path.display());
                Self::default()
            }
        }
    }

    /// Saves atomically (write a temporary file, then rename), so a crash
    /// never leaves half a file.
    pub(crate) fn save(&self) -> Result<()> {
        let path = Self::path();
        let dir = path.parent().context("the settings path has no folder")?;
        std::fs::create_dir_all(dir)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, &path).with_context(|| format!("could not save {}", path.display()))
    }

    /// The update channel in effect for a build of `version`.
    pub(crate) fn channel(&self, version: &semver::Version) -> Channel {
        self.update_channel
            .unwrap_or_else(|| Channel::default_for(version))
    }

    pub(crate) fn skipped(&self) -> Option<semver::Version> {
        self.skipped_version
            .as_deref()
            .and_then(|v| semver::Version::parse(v).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_token_can_be_an_easy_password() {
        assert_eq!(
            ApiSettings::valid_token("  kerk2026 "),
            Ok("kerk2026".into())
        );
        assert_eq!(
            ApiSettings::valid_token("Kerk#1&2%"),
            Ok("Kerk#1&2%".into())
        );
        assert_eq!(ApiSettings::valid_token("   "), Err("api-token-empty"));
        assert_eq!(
            ApiSettings::valid_token("two words"),
            Err("api-token-characters")
        );
        assert_eq!(
            ApiSettings::valid_token("kérk"),
            Err("api-token-characters")
        );
        assert_eq!(
            ApiSettings::valid_token(&"x".repeat(65)),
            Err("api-token-long")
        );
    }

    #[test]
    fn missing_fields_take_their_defaults() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, Settings::default());
        let s: Settings =
            serde_json::from_str(r#"{"update_channel":"release_candidate"}"#).unwrap();
        assert_eq!(s.update_channel, Some(Channel::ReleaseCandidate));
        assert!(s.check_automatically);
    }

    #[test]
    fn the_channel_defaults_to_the_build_kind() {
        let s = Settings::default();
        let rc = semver::Version::parse("0.1.0-rc.1").unwrap();
        assert_eq!(s.channel(&rc), Channel::ReleaseCandidate);
        let picked = Settings {
            update_channel: Some(Channel::Stable),
            ..Settings::default()
        };
        assert_eq!(picked.channel(&rc), Channel::Stable);
    }
}
