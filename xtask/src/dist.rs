//! `cargo xtask dist --version X.Y.Z[-rc.N]`: the release artefacts in
//! `target/dist/` (RELEASING.md, Build artefacts):
//!
//! - `ProBS-<v>-macos-arm64.dmg`: first install, with an Applications link.
//! - `ProBS-<v>-macos-arm64.zip`: the updater payload (`ditto -c -k --keepParent`).
//! - `ProBS-<v>-macos-arm64.zip.minisig`: its minisign signature.
//! - `SHA256SUMS.txt`
//!
//! Secrets come from the environment, never from arguments:
//! - `PROBS_SIGN_IDENTITY` (and `PROBS_SIGN_KEYCHAIN` in CI): the code-signing identity.
//! - `UPDATE_SIGNING_KEY`: the minisign secret key file's contents.
//! - `UPDATE_SIGNING_KEY_PASSWORD`: its password.
//!
//! `--unsigned` makes a local test build: ad-hoc code signature and no
//! `.minisig` unless an update key is set.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use crate::bundle::{self, Profile, Signer};
use crate::util::{self, Args};

/// The committed public key the app checks updates against.
pub const UPDATE_PUBLIC_KEY: &str = "packaging/update-signing.pub";

pub fn run(mut args: Args) -> Result<()> {
    let version = args
        .value("--version")?
        .context("give --version X.Y.Z or X.Y.Z-rc.N")?;
    let unsigned = args.flag("--unsigned");
    let signer = Signer::from_args(&mut args)?;
    args.finish()?;

    if signer.identity.is_none() && !unsigned {
        bail!(
            "no code-signing identity: set PROBS_SIGN_IDENTITY, or pass --unsigned for a local test build"
        );
    }
    let update_key = UpdateKey::from_env()?;
    if update_key.is_none() && !unsigned {
        bail!(
            "no update-signing key: set UPDATE_SIGNING_KEY and UPDATE_SIGNING_KEY_PASSWORD, or pass --unsigned"
        );
    }

    let app = bundle::build(Some(&version), Profile::Release, &signer)?;
    let dist = util::dist_dir();
    let stem = format!("ProBS-{version}-macos-arm64");

    let zip = dist.join(format!("{stem}.zip"));
    util::remove(&zip)?;
    util::run(
        Command::new("ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(&app)
            .arg(&zip),
    )?;

    let mut files = vec![zip.clone()];
    if let Some(key) = &update_key {
        let public = std::fs::read_to_string(util::root().join(UPDATE_PUBLIC_KEY))
            .with_context(|| format!("could not read {UPDATE_PUBLIC_KEY}"))?;
        let sig = key.sign(&zip, &version, &public)?;
        files.push(sig);
    } else {
        eprintln!("warning: no UPDATE_SIGNING_KEY, so no .minisig: the updater rejects this build");
    }

    let dmg = dist.join(format!("{stem}.dmg"));
    make_dmg(&app, &dmg)?;
    files.push(dmg);

    let sums = dist.join("SHA256SUMS.txt");
    let names: Vec<String> = files
        .iter()
        .filter_map(|f| f.file_name()?.to_str().map(str::to_owned))
        .collect();
    let out = util::output(
        Command::new("shasum")
            .args(["-a", "256"])
            .args(&names)
            .current_dir(&dist),
    )?;
    std::fs::write(&sums, out)?;
    files.push(sums);

    eprintln!("\nrelease artefacts:");
    for file in &files {
        eprintln!("  {}", file.display());
    }
    Ok(())
}

/// The minisign secret key used to sign update zips.
struct UpdateKey {
    secret: minisign::SecretKey,
}

impl UpdateKey {
    /// Reads `UPDATE_SIGNING_KEY` and `UPDATE_SIGNING_KEY_PASSWORD`, if set.
    fn from_env() -> Result<Option<Self>> {
        let Some(text) = std::env::var("UPDATE_SIGNING_KEY")
            .ok()
            .filter(|t| !t.trim().is_empty())
        else {
            return Ok(None);
        };
        let password = std::env::var("UPDATE_SIGNING_KEY_PASSWORD").ok();
        Self::from_text(&text, password).map(Some)
    }

    fn from_text(text: &str, password: Option<String>) -> Result<Self> {
        let secret = minisign::SecretKeyBox::from_string(text)
            .and_then(|b| b.into_secret_key(password))
            .context("UPDATE_SIGNING_KEY could not be read or decrypted (check the password)")?;
        Ok(Self { secret })
    }

    /// Signs `file` into `<file>.minisig` and checks the signature against
    /// `public_key` (the committed one), so a key mismatch fails the release
    /// instead of every update.
    fn sign(&self, file: &Path, version: &str, public_key: &str) -> Result<PathBuf> {
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .context("the zip has no file name")?;
        let data = std::fs::read(file)?;
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        // The updater checks `file:` so a signature cannot be reused for another zip.
        let trusted = format!("timestamp:{timestamp}\tfile:{name}\tversion:{version}");
        let signature = minisign::sign(
            None,
            &self.secret,
            Cursor::new(&data),
            Some(&trusted),
            Some(&format!("signature of {name} from the ProBS update key")),
        )
        .context("could not sign the update zip")?;

        let public = minisign::PublicKeyBox::from_string(public_key)
            .and_then(minisign::PublicKeyBox::into_public_key)
            .with_context(|| format!("{UPDATE_PUBLIC_KEY} is not a minisign public key"))?;
        minisign::verify(&public, &signature, Cursor::new(&data), true, false, false)
            .with_context(|| {
                format!(
                    "the update key does not match {UPDATE_PUBLIC_KEY}: updates would be rejected"
                )
            })?;

        let path = file.with_file_name(format!("{name}.minisig"));
        std::fs::write(&path, signature.into_string())?;
        Ok(path)
    }
}

/// Makes a compressed DMG with the app, a link to /Applications and the app
/// icon as the volume icon.
fn make_dmg(app: &Path, dmg: &Path) -> Result<()> {
    let work = util::target_dir().join("dmg");
    util::remove(&work)?;
    let staging = work.join("staging");
    std::fs::create_dir_all(&staging)?;
    // ditto keeps the code signature and extended attributes intact.
    util::run(
        Command::new("ditto")
            .arg(app)
            .arg(staging.join(bundle::APP_NAME)),
    )?;
    std::os::unix::fs::symlink("/Applications", staging.join("Applications"))?;
    std::fs::copy(
        util::root().join("packaging/AppIcon.icns"),
        staging.join(".VolumeIcon.icns"),
    )?;

    // A writable image first, so the volume can get its custom-icon flag.
    let rw = work.join("rw.dmg");
    util::run(
        Command::new("hdiutil")
            .args(["create", "-quiet", "-volname", "ProBS", "-fs", "HFS+"])
            .args(["-format", "UDRW", "-ov", "-srcfolder"])
            .arg(&staging)
            .arg(&rw),
    )?;
    let mount = work.join("mount");
    std::fs::create_dir_all(&mount)?;
    util::run(
        Command::new("hdiutil")
            .args([
                "attach",
                "-quiet",
                "-nobrowse",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&mount)
            .arg(&rw),
    )?;
    let flagged = util::run(Command::new("SetFile").args(["-a", "C"]).arg(&mount));
    // The Spotlight journal macOS adds on mount has no place in the image.
    let _ = util::remove(&mount.join(".fseventsd"));
    detach(&mount)?;
    flagged.context("could not set the DMG volume icon")?;

    util::remove(dmg)?;
    util::run(
        Command::new("hdiutil")
            .args(["convert", "-quiet", "-format", "ULFO", "-o"])
            .arg(dmg)
            .arg(&rw),
    )?;
    util::remove(&work)
}

/// Detaches a mounted image, retrying while Spotlight or Finder still hold it.
/// `hdiutil detach` can fail even though the volume went away (seen on CI),
/// so what counts is whether it is still mounted.
fn detach(mount: &Path) -> Result<()> {
    let mut last = None;
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        match util::run(
            Command::new("hdiutil")
                .args(["detach", "-quiet"])
                .arg(mount),
        ) {
            Ok(()) => return Ok(()),
            Err(_) if !is_mounted(mount) => return Ok(()),
            Err(err) => last = Some(err),
        }
    }
    match util::run(
        Command::new("hdiutil")
            .args(["detach", "-force"])
            .arg(mount),
    ) {
        Ok(()) => Ok(()),
        Err(_) if !is_mounted(mount) => Ok(()),
        Err(_) => Err(last.unwrap_or_else(|| anyhow::anyhow!("hdiutil detach failed"))),
    }
}

/// Whether a volume is mounted at `path`, as `mount` lists it. When that
/// cannot be told, it counts as mounted, so a failed detach stays an error.
fn is_mounted(path: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    let Ok(out) = Command::new("mount").output() else {
        return true;
    };
    // macOS: "/dev/disk4s1 on /path (hfs, …)"; Linux: "… on /path type …".
    let listed = String::from_utf8_lossy(&out.stdout);
    let at = format!(" on {}", path.display());
    !out.status.success()
        || listed.lines().any(|line| {
            line.split_once(&at)
                .is_some_and(|(_, rest)| rest.starts_with(" (") || rest.starts_with(" type "))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keypair(password: &str) -> (String, String) {
        let pair = minisign::KeyPair::generate_encrypted_keypair(
            minisign::KeyAlgorithm::Ed25519,
            Some(password.to_owned()),
        )
        .unwrap();
        (
            pair.sk.to_box(None).unwrap().into_string(),
            pair.pk.to_box().unwrap().into_string(),
        )
    }

    #[test]
    fn update_zips_are_signed_and_checked_against_the_public_key() {
        let (secret, public) = keypair("hunter2");
        let dir = std::env::temp_dir().join(format!("probs-sign-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("ProBS-1.2.3-macos-arm64.zip");
        std::fs::write(&zip, b"not really a zip").unwrap();

        let key = UpdateKey::from_text(&secret, Some("hunter2".into())).unwrap();
        let sig = key.sign(&zip, "1.2.3", &public).unwrap();
        let text = std::fs::read_to_string(&sig).unwrap();
        assert!(text.contains("file:ProBS-1.2.3-macos-arm64.zip\tversion:1.2.3"));

        // Another key pair's public key must fail the release.
        let (_, other_public) = keypair("other");
        assert!(key.sign(&zip, "1.2.3", &other_public).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_plain_folder_is_not_a_mount_point() {
        let dir = std::env::temp_dir().join(format!("probs-mount-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_mounted(&dir));
        std::fs::remove_dir(&dir).unwrap();
        assert!(!is_mounted(&dir), "a missing folder is not mounted");
        assert!(is_mounted(Path::new("/dev")) || is_mounted(Path::new("/proc")));
    }

    #[test]
    fn a_wrong_password_is_reported() {
        let (secret, _) = keypair("right");
        assert!(UpdateKey::from_text(&secret, Some("wrong".into())).is_err());
    }
}
