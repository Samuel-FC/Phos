//! `cargo xtask bundle`: builds `target/dist/ProBS.app` (ARCHITECTURE §13).
//!
//! The bundle gets the binary, `Info.plist` from `packaging/Info.plist` with the
//! version filled in, and the icon. It is then code-signed: with the identity
//! in `PROBS_SIGN_IDENTITY` (the self-signed release certificate, ADR-003), or
//! ad hoc when that is not set, which is fine for local builds.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use crate::util::{self, Args};

pub const APP_NAME: &str = "ProBS.app";
pub const BUNDLE_ID: &str = "io.github.samuel-fc.probs";

/// The version used when none is given: the Cargo placeholder version.
const LOCAL_VERSION: &str = "0.0.0";

/// Which Cargo profile to build.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Debug,
    Release,
}

/// How the bundle is code-signed.
pub struct Signer {
    /// The certificate's common name or SHA-1. `None` signs ad hoc.
    pub identity: Option<String>,
    /// A keychain to look for the identity in, e.g. CI's temporary keychain.
    pub keychain: Option<PathBuf>,
}

impl Signer {
    /// From `--sign-identity`/`--keychain`, else `PROBS_SIGN_IDENTITY`/`PROBS_SIGN_KEYCHAIN`.
    pub fn from_args(args: &mut Args) -> Result<Self> {
        let from_env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Ok(Self {
            identity: args
                .value("--sign-identity")?
                .or_else(|| from_env("PROBS_SIGN_IDENTITY")),
            keychain: args
                .value("--keychain")?
                .or_else(|| from_env("PROBS_SIGN_KEYCHAIN"))
                .map(PathBuf::from),
        })
    }

    fn sign(&self, app: &Path) -> Result<()> {
        let mut cmd = Command::new("codesign");
        cmd.args(["--force", "--timestamp=none", "--sign"]);
        cmd.arg(self.identity.as_deref().unwrap_or("-"));
        if let Some(keychain) = &self.keychain {
            cmd.arg("--keychain").arg(keychain);
        }
        util::run(cmd.arg(app))?;
        verify_signature(app)
    }
}

/// Checks the bundle's code signature the way Gatekeeper and TCC read it.
pub fn verify_signature(app: &Path) -> Result<()> {
    util::run(
        Command::new("codesign")
            .args(["--verify", "--deep", "--strict", "--verbose=2"])
            .arg(app),
    )
}

pub fn run(mut args: Args) -> Result<()> {
    let version = args.value("--version")?;
    let profile = if args.flag("--debug") {
        Profile::Debug
    } else {
        Profile::Release
    };
    let signer = Signer::from_args(&mut args)?;
    args.finish()?;
    let app = build(version.as_deref(), profile, &signer)?;
    eprintln!("built {}", app.display());
    Ok(())
}

/// Builds and signs `target/dist/ProBS.app` and returns its path.
pub fn build(version: Option<&str>, profile: Profile, signer: &Signer) -> Result<PathBuf> {
    let version_text = version.unwrap_or(LOCAL_VERSION);
    let parsed = semver::Version::parse(version_text)
        .with_context(|| format!("`{version_text}` is not a version like 1.2.3 or 1.2.3-rc.4"))?;
    if !parsed.build.is_empty() {
        bail!("build metadata (`+…`) is not allowed in a ProBS version");
    }

    // The web remote first: release builds of the API embed it.
    crate::remote::build()?;

    // Compile, with the version baked into probs_core::VERSION.
    let mut cargo = util::cargo();
    cargo.args(["build", "--package", "probs-app"]);
    if profile == Profile::Release {
        cargo.arg("--release");
    }
    if std::env::var_os("CI").is_some() {
        cargo.arg("--locked");
    }
    match version {
        Some(v) => cargo.env("PROBS_VERSION", v),
        None => cargo.env_remove("PROBS_VERSION"),
    };
    util::run(&mut cargo)?;

    let profile_dir = match profile {
        Profile::Debug => "debug",
        Profile::Release => "release",
    };
    let binary = util::target_dir().join(profile_dir).join("ProBS");

    let dist = util::dist_dir();
    std::fs::create_dir_all(&dist)?;
    let app = dist.join(APP_NAME);
    util::remove(&app)?;
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    std::fs::create_dir_all(&macos)?;
    std::fs::create_dir_all(&resources)?;

    std::fs::copy(&binary, macos.join("ProBS"))
        .with_context(|| format!("could not copy {}", binary.display()))?;
    std::fs::copy(
        util::root().join("packaging/AppIcon.icns"),
        resources.join("AppIcon.icns"),
    )
    .context("could not copy packaging/AppIcon.icns (run `cargo xtask icon`)")?;
    std::fs::write(contents.join("PkgInfo"), "APPL????")?;

    let build_number = std::env::var("GITHUB_RUN_NUMBER").unwrap_or_else(|_| "0".to_owned());
    let template = std::fs::read_to_string(util::root().join("packaging/Info.plist"))
        .context("could not read packaging/Info.plist")?;
    let short_version = format!("{}.{}.{}", parsed.major, parsed.minor, parsed.patch);
    let plist = info_plist(&template, version_text, &short_version, &build_number)?;
    let plist_path = contents.join("Info.plist");
    std::fs::write(&plist_path, plist)?;
    util::run(Command::new("plutil").arg("-lint").arg(&plist_path))?;

    signer.sign(&app)?;
    Ok(app)
}

/// Fills in the Info.plist template.
fn info_plist(template: &str, version: &str, short: &str, build: &str) -> Result<String> {
    let filled = template
        .replace("@VERSION@", version)
        .replace("@SHORT_VERSION@", short)
        .replace("@BUILD@", build);
    if filled.contains('@') {
        bail!("packaging/Info.plist has a placeholder that xtask does not fill in");
    }
    if !filled.contains(BUNDLE_ID) {
        bail!("packaging/Info.plist does not have the bundle id {BUNDLE_ID}");
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_fills_in_completely() {
        let template = std::fs::read_to_string(util::root().join("packaging/Info.plist")).unwrap();
        let plist = info_plist(&template, "1.2.3-rc.4", "1.2.3", "57").unwrap();
        assert!(plist.contains("<string>1.2.3-rc.4</string>"));
        assert!(plist.contains("<key>LSMinimumSystemVersion</key>\n\t<string>26.0</string>"));
        assert!(plist.contains("<key>CFBundleVersion</key>\n\t<string>57</string>"));
    }
}
