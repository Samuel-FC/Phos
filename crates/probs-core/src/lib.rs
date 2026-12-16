//! The heart of ProBS: the domain model, the command bus and the engine actor.
//!
//! Every state change is a `Command` sent to the engine actor, which applies it,
//! records undo, emits `Event`s and publishes an immutable `Arc<Snapshot>`. The UI,
//! the API and every other client only ever send commands, which is what makes
//! everything reachable through the API.
//!
//! This crate depends on no other ProBS crate and on nothing GPU- or
//! OS-specific, so it builds and tests on Linux CI.
//!
//! Design: `docs/ARCHITECTURE.md` §4, §5 and §12.

pub mod apply;
pub mod bible;
pub mod clock;
pub mod command;
pub mod engine;
pub mod feed;
pub mod ids;
pub mod live;
pub mod model;
pub mod outputs;
pub mod paths;
pub mod persist;
pub mod playlist;
pub mod props;
pub mod slideshow;
pub mod songs;
pub mod status;
pub mod timers;

pub use apply::{CommandError, Reply};
pub use command::{Command, Origin, Ref};
pub use engine::{Engine, EngineConfig, EngineHandle, Event, FileOp, Snapshot};

/// The version of this ProBS build.
///
/// Release builds get `X.Y.Z` or `X.Y.Z-rc.N` from the `PROBS_VERSION`
/// environment variable that `cargo xtask dist --version …` sets at compile
/// time. Local builds fall back to the Cargo package version, `0.0.0`.
pub const VERSION: &str = match option_env!("PROBS_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

#[cfg(test)]
mod tests {
    use super::VERSION;

    /// `VERSION` must be `X.Y.Z` with an optional `-pre.release` suffix, because
    /// the updater compares it as a semantic version.
    #[test]
    fn version_is_semver_shaped() {
        let (core, pre) = match VERSION.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (VERSION, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        assert_eq!(parts.len(), 3, "expected X.Y.Z, got {VERSION:?}");
        for part in parts {
            assert!(
                !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()),
                "non-numeric version part in {VERSION:?}"
            );
        }
        if let Some(pre) = pre {
            assert!(!pre.is_empty(), "empty pre-release in {VERSION:?}");
        }
    }
}
