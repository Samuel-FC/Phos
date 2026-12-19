//! Checks an update before it is installed:
//!
//! 1. [`signature`]: the zip's minisign signature, made with the release key
//!    whose public half is compiled into the app, and made for this file name
//!    (so an old signed zip cannot be passed off as a new one).
//! 2. [`unpack`]: `ditto` unpacks the zip; it must hold exactly `Phos.app`.
//! 3. [`bundle`]: the bundle id and version in its `Info.plist`, its code
//!    signature, and that it is signed by the same certificate as the running
//!    app, which keeps the macOS permissions (ADR-003).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use semver::Version;

use crate::BUNDLE_ID;

/// The public half of the update-signing key (`cargo xtask setup-signing`).
const PUBLIC_KEY: &str = include_str!("../../../packaging/update-signing.pub");

/// The public key updates are checked against. Debug builds can point
/// `PHOS_UPDATE_PUBLIC_KEY` at another key file, to test the update flow with
/// a throwaway key; release builds always use the compiled-in key.
fn public_key() -> Result<String> {
    if cfg!(debug_assertions)
        && let Some(path) = std::env::var_os("PHOS_UPDATE_PUBLIC_KEY")
    {
        tracing::warn!("using the test update key {}", Path::new(&path).display());
        return std::fs::read_to_string(&path).context("could not read PHOS_UPDATE_PUBLIC_KEY");
    }
    Ok(PUBLIC_KEY.to_owned())
}

/// Checks `data` against its minisign `signature` and the expected file name.
pub fn signature(data: &[u8], signature: &str, file_name: &str) -> Result<()> {
    signature_with_key(data, signature, file_name, &public_key()?)
}

fn signature_with_key(data: &[u8], signature: &str, file_name: &str, key: &str) -> Result<()> {
    let key = minisign_verify::PublicKey::decode(key.trim())
        .map_err(|e| anyhow::anyhow!("the built-in update key is unreadable: {e}"))?;
    let signature = minisign_verify::Signature::decode(signature.trim())
        .map_err(|e| anyhow::anyhow!("the update signature is unreadable: {e}"))?;
    key.verify(data, &signature, false)
        .map_err(|e| anyhow::anyhow!("the update is not signed by the Phos release key: {e}"))?;
    let expected = format!("file:{file_name}");
    if !signature
        .trusted_comment()
        .split('\t')
        .any(|f| f == expected)
    {
        bail!("the update signature belongs to another file");
    }
    Ok(())
}

/// Unpacks the update zip into `dir` and returns the `Phos.app` inside.
pub fn unpack(zip: &Path, dir: &Path) -> Result<PathBuf> {
    let out = dir.join("unpacked");
    if out.exists() {
        std::fs::remove_dir_all(&out)?;
    }
    // ditto keeps the code signature, symlinks and extended attributes intact.
    run(Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(zip)
        .arg(&out))
    .context("could not unpack the update")?;
    let entries: Vec<PathBuf> = std::fs::read_dir(&out)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().is_some_and(|n| n != "__MACOSX"))
        .collect();
    match entries.as_slice() {
        [app] if app.file_name().is_some_and(|n| n == "Phos.app") && app.is_dir() => {
            Ok(app.clone())
        }
        _ => bail!("the update does not contain Phos.app"),
    }
}

/// Checks the unpacked bundle: id, version and code signature.
pub fn bundle(app: &Path, version: &Version) -> Result<()> {
    let plist = app.join("Contents/Info.plist");
    let id = plist_value(&plist, "CFBundleIdentifier")?;
    if id != BUNDLE_ID {
        bail!("the update is a different app ({id})");
    }
    let found = plist_value(&plist, "PhosVersion")?;
    if found != version.to_string() {
        bail!("the update says it is version {found}, not {version}");
    }
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(app))
    .context("the update's code signature is broken")?;

    // Same certificate as this app, or macOS would forget its permissions.
    if let Some(current) = crate::install::current_bundle()
        && let Some(requirement) = designated_requirement(&current)
        && requirement.contains("certificate leaf")
    {
        run(Command::new("/usr/bin/codesign")
            .arg("--verify")
            .arg(format!("-R={requirement}"))
            .arg(app))
        .context("the update is signed with a different certificate than this copy of Phos")?;
    }
    Ok(())
}

/// The designated requirement of a signed bundle, e.g.
/// `identifier "io.github.samuel-fc.probs" and certificate leaf = H"…"`.
pub fn designated_requirement(app: &Path) -> Option<String> {
    let out = Command::new("/usr/bin/codesign")
        .args(["-d", "-r-"])
        .arg(app)
        .output()
        .ok()?;
    // codesign prints the requirement on stdout, older versions on stderr.
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    text.lines()
        .find_map(|l| l.strip_prefix("designated => "))
        .map(str::to_owned)
}

fn plist_value(plist: &Path, key: &str) -> Result<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(plist)
        .output()
        .context("could not run plutil")?;
    if !out.status.success() {
        bail!("the update's Info.plist has no {key}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn run(cmd: &mut Command) -> Result<()> {
    let out = cmd.output().context("could not run a system tool")?;
    if !out.status.success() {
        bail!(
            "{} failed: {}",
            cmd.get_program().to_string_lossy(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// Signs like `cargo xtask dist`: Ed25519, with `file:` in the trusted comment.
    fn signed(data: &[u8], file: &str) -> (String, String) {
        let pair = minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
            .unwrap();
        let sig = minisign::sign(
            None,
            &pair.sk,
            Cursor::new(data),
            Some(&format!("timestamp:1\tfile:{file}\tversion:1.2.3")),
            None,
        )
        .unwrap();
        (pair.pk.to_box().unwrap().into_string(), sig.into_string())
    }

    #[test]
    fn a_good_signature_passes() {
        let (key, sig) = signed(b"zip bytes", "Phos-1.2.3-macos-arm64.zip");
        signature_with_key(b"zip bytes", &sig, "Phos-1.2.3-macos-arm64.zip", &key).unwrap();
    }

    #[test]
    fn tampered_data_fails() {
        let (key, sig) = signed(b"zip bytes", "a.zip");
        assert!(signature_with_key(b"zip bytez", &sig, "a.zip", &key).is_err());
    }

    #[test]
    fn another_key_fails() {
        let (_, sig) = signed(b"zip bytes", "a.zip");
        let (other_key, _) = signed(b"other", "a.zip");
        assert!(signature_with_key(b"zip bytes", &sig, "a.zip", &other_key).is_err());
    }

    #[test]
    fn a_signature_for_another_file_fails() {
        let (key, sig) = signed(b"zip bytes", "Phos-0.1.0-macos-arm64.zip");
        let err =
            signature_with_key(b"zip bytes", &sig, "Phos-0.2.0-macos-arm64.zip", &key).unwrap_err();
        assert!(err.to_string().contains("another file"));
    }

    #[test]
    fn the_built_in_key_is_a_minisign_public_key() {
        assert!(minisign_verify::PublicKey::decode(PUBLIC_KEY.trim()).is_ok());
    }
}
