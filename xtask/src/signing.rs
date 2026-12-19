//! `cargo xtask setup-signing`: the one-time creation of the release secrets
//! (M0-07, ADR-003, RELEASING.md "Signing").
//!
//! It makes:
//! 1. the self-signed code-signing certificate "ProBS Self-Signed Code Signing"
//!    (RSA 4096, 10 years) as a password-protected `.p12`;
//! 2. the minisign (Ed25519) key pair that signs update zips.
//!
//! The private parts go to GitHub Secrets (through `gh secret set`'s standard
//! input, never on a command line) and into a backup folder for the password
//! manager. Only public facts are printed: the certificate fingerprint and the
//! minisign public key, which is written to `packaging/update-signing.pub`.
//!
//! Rotating either secret later has a cost: a new certificate resets every
//! user's macOS permissions, and a new update key makes installed copies
//! reject updates. So existing secrets are never replaced without `--force`.

use std::io::{Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};

use crate::dist::UPDATE_PUBLIC_KEY;
use crate::util::{self, Args};

pub const IDENTITY: &str = "ProBS Self-Signed Code Signing";
const REPO: &str = "Samuel-FC/Phos";
const SECRETS: [&str; 4] = [
    "MACOS_SIGN_P12",
    "MACOS_SIGN_P12_PASSWORD",
    "UPDATE_SIGNING_KEY",
    "UPDATE_SIGNING_KEY_PASSWORD",
];

pub fn run(mut args: Args) -> Result<()> {
    let force = args.flag("--force");
    // Makes everything in the backup folder but uploads nothing and leaves the repo alone.
    let dry_run = args.flag("--dry-run");
    let backup = match args.value("--backup-dir")? {
        Some(dir) => PathBuf::from(dir),
        None => std::env::home_dir()
            .context("no home folder")?
            .join("Desktop/Phos-signing-backup"),
    };
    args.finish()?;

    // Refuse to replace anything that exists, unless forced.
    let existing = util::output(Command::new("gh").args(["secret", "list", "--repo", REPO]))
        .context("`gh secret list` failed: is gh signed in?")?;
    let present: Vec<&str> = SECRETS
        .iter()
        .copied()
        .filter(|name| {
            existing
                .lines()
                .any(|l| l.split_whitespace().next() == Some(*name))
        })
        .collect();
    let public_key_path = util::root().join(UPDATE_PUBLIC_KEY);
    if !force && !dry_run && (!present.is_empty() || public_key_path.exists()) {
        bail!(
            "signing secrets already exist ({}{}). Replacing them resets users' macOS permissions \
             and breaks updates for installed copies; pass --force only if that is intended",
            present.join(", "),
            if public_key_path.exists() {
                ", update-signing.pub"
            } else {
                ""
            }
        );
    }
    if backup.exists() {
        bail!("{} already exists: move it away first", backup.display());
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&backup)
        .with_context(|| format!("could not create {}", backup.display()))?;

    // 1. Code-signing certificate. macOS's own LibreSSL writes a .p12 that
    //    `security import` reads (OpenSSL 3+ needs -legacy for that).
    let p12_password = random_password()?;
    let key = backup.join("phos-sign.key");
    let crt = backup.join("phos-sign.crt");
    let p12 = backup.join("phos-sign.p12");
    util::run(
        Command::new("/usr/bin/openssl")
            .args([
                "req", "-x509", "-newkey", "rsa:4096", "-sha256", "-days", "3650",
            ])
            .args(["-nodes", "-keyout"])
            .arg(&key)
            .arg("-out")
            .arg(&crt)
            .args(["-subj", &format!("/CN={IDENTITY}")])
            .args(["-addext", "keyUsage=critical,digitalSignature"])
            .args(["-addext", "extendedKeyUsage=critical,codeSigning"])
            .args(["-addext", "basicConstraints=critical,CA:false"])
            .stdout(Stdio::null()),
    )?;
    util::run(
        Command::new("/usr/bin/openssl")
            .args(["pkcs12", "-export", "-inkey"])
            .arg(&key)
            .arg("-in")
            .arg(&crt)
            .args(["-name", IDENTITY, "-out"])
            .arg(&p12)
            .args(["-passout", "env:PHOS_P12_PASSWORD"])
            .env("PHOS_P12_PASSWORD", &p12_password),
    )?;
    // The .p12 holds the private key; no loose copy stays behind.
    std::fs::remove_file(&key)?;
    let fingerprint = util::output(
        Command::new("/usr/bin/openssl")
            .args(["x509", "-noout", "-fingerprint", "-sha1", "-in"])
            .arg(&crt),
    )?;

    // 2. Update-signing key pair.
    let update_password = random_password()?;
    let pair = minisign::KeyPair::generate_encrypted_keypair(
        minisign::KeyAlgorithm::Ed25519,
        Some(update_password.clone()),
    )
    .context("could not generate the update key")?;
    let secret_text = pair
        .sk
        .to_box(Some("Phos update-signing key"))?
        .into_string();
    let public_text = pair.pk.to_box()?.into_string();
    write_private(&backup.join("phos-update.key"), secret_text.as_bytes())?;
    if !dry_run {
        std::fs::write(&public_key_path, &public_text)?;
    }
    std::fs::write(backup.join("update-signing.pub"), &public_text)?;

    // 3. Passwords and instructions, for the password manager.
    write_private(
        &backup.join("passwords.txt"),
        format!(
            "MACOS_SIGN_P12_PASSWORD (for phos-sign.p12): {p12_password}\n\
             UPDATE_SIGNING_KEY_PASSWORD (for phos-update.key): {update_password}\n"
        )
        .as_bytes(),
    )?;
    std::fs::write(backup.join("README.txt"), readme(fingerprint.trim()))?;

    if dry_run {
        eprintln!("dry run: made {}, uploaded nothing", backup.display());
        return Ok(());
    }

    // 4. GitHub Secrets, through standard input.
    let mut p12_bytes = Vec::new();
    std::fs::File::open(&p12)?.read_to_end(&mut p12_bytes)?;
    set_secret("MACOS_SIGN_P12", &base64(&p12_bytes))?;
    set_secret("MACOS_SIGN_P12_PASSWORD", &p12_password)?;
    set_secret("UPDATE_SIGNING_KEY", &secret_text)?;
    set_secret("UPDATE_SIGNING_KEY_PASSWORD", &update_password)?;

    eprintln!(
        "\nDone. Public facts (safe to share):\n  certificate: {IDENTITY}\n  {}\n  update public key: {}\n\
         \nNext: store the files in {} in the password manager, then delete that folder.",
        fingerprint.trim(),
        UPDATE_PUBLIC_KEY,
        backup.display()
    );
    Ok(())
}

/// Sets a repository secret, passing the value on standard input.
fn set_secret(name: &str, value: &str) -> Result<()> {
    eprintln!("$ gh secret set {name} --repo {REPO}  (value on stdin)");
    let mut child = Command::new("gh")
        .args(["secret", "set", name, "--repo", REPO])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .context("could not start gh")?;
    child
        .stdin
        .take()
        .context("no stdin for gh")?
        .write_all(value.as_bytes())?;
    let status = child.wait()?;
    if !status.success() {
        bail!("`gh secret set {name}` failed with {status}");
    }
    Ok(())
}

/// Writes a file only the owner can read.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(bytes))
        .with_context(|| format!("could not write {}", path.display()))
}

/// 32 random bytes from the OS, as 64 hex characters.
fn random_password() -> Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .context("could not read /dev/urandom")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Standard base64 with padding, as `base64 -d` and GitHub Actions expect.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn readme(fingerprint: &str) -> String {
    format!(
        "Phos release signing secrets: backup made by `cargo xtask setup-signing`.\n\
         \n\
         Store everything in this folder in the password manager, then delete the folder.\n\
         The same values are in the GitHub Secrets of {REPO}; GitHub never shows them again.\n\
         \n\
         phos-sign.p12      Code-signing certificate and private key ({IDENTITY}).\n\
         \x20                   GitHub secret MACOS_SIGN_P12 holds it base64-encoded.\n\
         phos-sign.crt      The certificate alone (public). {fingerprint}\n\
         phos-update.key    minisign secret key for update zips (secret UPDATE_SIGNING_KEY).\n\
         update-signing.pub  Its public key, also committed as packaging/update-signing.pub.\n\
         passwords.txt       The passwords of the .p12 and the .key.\n\
         \n\
         Losing the .p12 means a new certificate, which resets everyone's macOS permissions\n\
         (camera, screen recording, network). Losing the update key means installed copies\n\
         reject all further updates. See docs/RELEASING.md and ADR-003.\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn passwords_are_long_and_random() {
        let (a, b) = (random_password().unwrap(), random_password().unwrap());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }
}
