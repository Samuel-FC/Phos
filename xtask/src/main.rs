//! Build automation for ProBS, run as `cargo xtask <task>` (alias in
//! `.cargo/config.toml`). Packaging steps live here instead of in shell scripts
//! so they run the same on the dev Mac and in CI. See `docs/RELEASING.md`.

mod bundle;
mod dist;
mod icon;
mod notices;
mod remote;
mod signing;
mod util;
mod version;

use std::process::ExitCode;

use util::Args;

const HELP: &str = "\
Usage: cargo xtask <task> [options]

Tasks:
  bundle [--version V] [--debug]   Build the web remote, then build and sign target/dist/ProBS.app
  dist --version V [--unsigned]    Release artefacts: dmg, updater zip, .minisig, SHA256SUMS
  icon                             Render packaging/icon/AppIcon.svg into AppIcon.icns
  notices [--check]                Regenerate the third-party licences (needs cargo-about)
  release-version --channel C      Print the next version for channel rc or stable
  remote                           Build the web remote into web-remote/dist (needs trunk)
  release-notes                    Print the release notes since the last stable tag
  setup-signing [--dry-run]        One-time: make the signing secrets, upload them to GitHub
                                   and leave a backup folder (default ~/Desktop/ProBS-signing-backup)
  help                             Show this message

Signing (bundle, dist):
  --sign-identity NAME             Code-signing identity (else $PROBS_SIGN_IDENTITY; ad hoc if unset)
  --keychain PATH                  Keychain holding it (else $PROBS_SIGN_KEYCHAIN)
  dist reads the update-signing key from $UPDATE_SIGNING_KEY and $UPDATE_SIGNING_KEY_PASSWORD.

Details: docs/RELEASING.md";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let task = args.next();
    let args = Args::new(args.collect());
    let result = match task.as_deref() {
        None | Some("help" | "--help" | "-h") => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("bundle") => bundle::run(args),
        Some("dist") => dist::run(args),
        Some("icon") => icon::run(args),
        Some("notices") => notices::run(args),
        Some("remote") => remote::run(args),
        Some("release-version") => version::run_version(args),
        Some("release-notes") => version::run_notes(args),
        Some("setup-signing") => signing::run(args),
        Some(other) => {
            eprintln!("error: unknown task `{other}`\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
