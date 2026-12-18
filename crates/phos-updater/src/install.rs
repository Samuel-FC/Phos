//! Replacing the installed app with a verified update, and starting it again.
//!
//! The swap renames the running bundle to `.Phos.app.old`, moves the new one
//! into its place and puts the old one back if that fails. A running app keeps
//! working while its bundle is renamed; the new version removes the `.old`
//! copy when it starts ([`clean_up_previous`]).
//!
//! When the folder is not writable for the user (e.g. /Applications for a
//! standard account), the same steps run through an administrator prompt.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};

/// The `.app` bundle this process runs from, if it runs from one (a
/// `cargo run` build does not).
pub fn current_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    // …/Phos.app/Contents/MacOS/Phos
    let bundle = exe.parent()?.parent()?.parent()?;
    let is_bundle = bundle.extension().is_some_and(|e| e == "app")
        && exe.parent()?.file_name()? == "MacOS"
        && exe.parent()?.parent()?.file_name()? == "Contents";
    is_bundle.then(|| bundle.to_path_buf())
}

/// Why this copy cannot update itself, if it cannot.
pub fn why_not_installable(bundle: Option<&Path>) -> Option<String> {
    let Some(bundle) = bundle else {
        return Some("This build is not running from an app bundle.".to_owned());
    };
    let path = bundle.to_string_lossy();
    if path.contains("/AppTranslocation/") {
        return Some(
            "macOS is running Phos from a temporary copy. Move Phos to the Applications \
             folder, open it from there, and update again."
                .to_owned(),
        );
    }
    if path.starts_with("/Volumes/") && !is_writable(bundle.parent()?) {
        return Some(
            "Phos is running from the disk image. Drag it to the Applications folder, open it \
             from there, and update again."
                .to_owned(),
        );
    }
    None
}

/// Replaces the bundle at `target` with `new_app`.
pub fn install(new_app: &Path, target: &Path) -> Result<()> {
    if let Some(reason) = why_not_installable(Some(target)) {
        bail!(reason);
    }
    let parent = target.parent().context("the app has no parent folder")?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .context("the app has no name")?;
    let staged = parent.join(format!(".{name}.update"));
    let old = parent.join(format!(".{name}.old"));

    if is_writable(parent) {
        swap(new_app, target, &staged, &old)
    } else {
        tracing::info!(
            "{} is not writable: asking for an administrator",
            parent.display()
        );
        swap_as_admin(new_app, target, &staged, &old)
    }?;
    tracing::info!("installed the update into {}", target.display());
    Ok(())
}

fn swap(new_app: &Path, target: &Path, staged: &Path, old: &Path) -> Result<()> {
    remove_if_exists(staged)?;
    remove_if_exists(old)?;
    // Copy next to the target first, so the final step is a rename on one volume.
    let status = Command::new("/usr/bin/ditto")
        .arg(new_app)
        .arg(staged)
        .status()?;
    if !status.success() {
        bail!("could not copy the update next to the app");
    }
    // Downloads made by Phos carry no quarantine flag, but be sure: a flag
    // would make Gatekeeper block the relaunch.
    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(staged)
        .status();
    std::fs::rename(target, old).context("could not move the current app aside")?;
    if let Err(err) = std::fs::rename(staged, target) {
        // Put the running version back.
        let restored = std::fs::rename(old, target);
        return Err(err).context(match restored {
            Ok(()) => "could not move the update into place; the current version is unchanged",
            Err(_) => "could not move the update into place, nor restore the current version",
        });
    }
    Ok(())
}

/// The same steps as [`swap`], run by `/bin/sh` with administrator rights
/// (macOS shows its own password prompt). Paths are passed as arguments and
/// quoted by AppleScript, never pasted into the script.
fn swap_as_admin(new_app: &Path, target: &Path, staged: &Path, old: &Path) -> Result<()> {
    const SCRIPT: &str = r#"
on run argv
    set src to quoted form of item 1 of argv
    set dst to quoted form of item 2 of argv
    set staged to quoted form of item 3 of argv
    set old to quoted form of item 4 of argv
    do shell script "rm -rf " & staged & " " & old & " && /usr/bin/ditto " & src & " " & staged & " && /usr/bin/xattr -dr com.apple.quarantine " & staged & " ; mv " & dst & " " & old & " && { mv " & staged & " " & dst & " || { mv " & old & " " & dst & "; exit 1; }; }" with prompt "Phos needs your permission to install the update." with administrator privileges
end run
"#;
    let out = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .arg(new_app)
        .arg(target)
        .arg(staged)
        .arg(old)
        .output()
        .context("could not ask for administrator rights")?;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        if message.contains("-128") {
            bail!("the update was cancelled at the password prompt");
        }
        bail!("installing as administrator failed: {}", message.trim());
    }
    Ok(())
}

/// Starts `app` once this process has exited.
pub fn relaunch_when_exited(app: &Path) -> Result<()> {
    Command::new("/bin/sh")
        .arg("-c")
        .arg(r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open "$2""#)
        .arg("sh")
        .arg(std::process::id().to_string())
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("could not schedule the relaunch")?;
    Ok(())
}

/// Removes the previous version an update left next to this bundle. Call it
/// once at startup; failures are only logged.
pub fn clean_up_previous(bundle: &Path) {
    let (Some(parent), Some(name)) = (bundle.parent(), bundle.file_name()) else {
        return;
    };
    let old = parent.join(format!(".{}.old", name.to_string_lossy()));
    if old.exists() {
        match std::fs::remove_dir_all(&old) {
            Ok(()) => tracing::info!("removed the previous version {}", old.display()),
            Err(err) => tracing::warn!("could not remove {}: {err}", old.display()),
        }
    }
}

fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".phos-write-test-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => std::fs::remove_file(&probe).is_ok(),
        Err(_) => false,
    }
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(err).with_context(|| format!("could not remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
#[cfg(target_os = "macos")]
mod tests {
    use super::*;

    fn fake_app(dir: &Path, marker: &str) -> PathBuf {
        let app = dir.join("Phos.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/MacOS/Phos"), marker).unwrap();
        app
    }

    #[test]
    fn install_swaps_the_bundle_and_keeps_the_old_one_for_cleanup() {
        let root = std::env::temp_dir().join(format!("phos-install-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let installed = fake_app(&root.join("Applications"), "old");
        let update = fake_app(&root.join("cache"), "new");

        install(&update, &installed).unwrap();
        let binary = installed.join("Contents/MacOS/Phos");
        assert_eq!(std::fs::read_to_string(binary).unwrap(), "new");
        let old = root.join("Applications/.Phos.app.old");
        assert!(old.exists());
        assert!(!root.join("Applications/.Phos.app.update").exists());

        clean_up_previous(&installed);
        assert!(!old.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn translocated_and_unbundled_copies_cannot_update() {
        assert!(why_not_installable(None).is_some());
        let translocated = Path::new("/private/var/folders/x/AppTranslocation/ABC/d/Phos.app");
        assert!(why_not_installable(Some(translocated)).is_some());
        assert!(why_not_installable(Some(Path::new("/Applications/Phos.app"))).is_none());
    }
}
