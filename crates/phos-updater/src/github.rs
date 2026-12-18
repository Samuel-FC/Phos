//! Talking to GitHub: the releases list and the update downloads.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use semver::Version;
use ureq::tls::{RootCerts, TlsConfig};

use crate::{Channel, REPOSITORY, Release, parse_releases, select, verify};

/// How a download is going: bytes received out of the expected total.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub received: u64,
    pub total: u64,
}

/// Checks for and downloads updates.
pub struct Updater {
    agent: ureq::Agent,
    current: Version,
    /// Where downloads are unpacked: `~/Library/Caches/Phos/updates`.
    cache: PathBuf,
}

impl Updater {
    /// `current` is the running version; `cache` the folder for downloads.
    pub fn new(current: Version, cache: PathBuf) -> Self {
        let config = ureq::Agent::config_builder()
            .user_agent(format!("Phos/{current} (updater)"))
            .timeout_connect(Some(Duration::from_secs(15)))
            // Per read, so a slow but moving download is not cut off.
            .timeout_recv_body(Some(Duration::from_secs(60)))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build();
        Self {
            agent: config.into(),
            current,
            cache,
        }
    }

    /// The default cache folder: `~/Library/Caches/Phos/updates` on macOS.
    pub fn default_cache() -> PathBuf {
        let home = std::env::home_dir().unwrap_or_else(std::env::temp_dir);
        if cfg!(target_os = "macos") {
            home.join("Library/Caches/Phos/updates")
        } else {
            home.join(".cache/phos/updates")
        }
    }

    pub fn current(&self) -> &Version {
        &self.current
    }

    /// The newest release on `channel` above the running version, if any.
    pub fn check(&self, channel: Channel, skipped: Option<&Version>) -> Result<Option<Release>> {
        let url = format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=30");
        let json = self
            .agent
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .call()
            .context("could not reach GitHub")?
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_to_string()
            .context("could not read the releases list from GitHub")?;
        let releases = parse_releases(&json)?;
        let offer = select(&releases, channel, &self.current, skipped);
        tracing::info!(
            channel = channel.label(),
            current = %self.current,
            offer = offer.as_ref().map(|r| r.version.to_string()),
            "checked for updates"
        );
        Ok(offer)
    }

    /// Downloads, verifies and unpacks `release`. Returns the path of the new
    /// `Phos.app`, ready for [`crate::install::install`].
    pub fn download(
        &self,
        release: &Release,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let dir = self.cache.join(release.version.to_string());
        if dir.exists() {
            std::fs::remove_dir_all(&dir)
                .with_context(|| format!("could not clear {}", dir.display()))?;
        }
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("could not create {}", dir.display()))?;

        let signature = self
            .agent
            .get(&release.signature.url)
            .call()
            .context("could not download the update signature")?
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_string()
            .context("could not read the update signature")?;

        let zip = dir.join(&release.zip.name);
        self.fetch(&release.zip.url, release.zip.size, &zip, &mut on_progress)?;
        let bytes = std::fs::read(&zip)?;
        verify::signature(&bytes, &signature, &release.zip.name)?;

        let app = verify::unpack(&zip, &dir)?;
        verify::bundle(&app, &release.version)?;
        tracing::info!(version = %release.version, app = %app.display(), "update downloaded and verified");
        Ok(app)
    }

    /// Streams `url` into `path`, reporting progress.
    fn fetch(
        &self,
        url: &str,
        expected: u64,
        path: &Path,
        on_progress: &mut impl FnMut(Progress),
    ) -> Result<()> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .context("could not download the update")?;
        let mut reader = response.body_mut().as_reader();
        let mut file = std::fs::File::create(path)
            .with_context(|| format!("could not create {}", path.display()))?;
        let mut buffer = vec![0; 256 * 1024];
        let mut progress = Progress {
            received: 0,
            total: expected,
        };
        on_progress(progress);
        loop {
            let n = reader
                .read(&mut buffer)
                .context("the download was interrupted")?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n])?;
            progress.received += n as u64;
            on_progress(progress);
        }
        file.sync_all()?;
        if expected != 0 && progress.received != expected {
            bail!(
                "the download is incomplete ({} of {expected} bytes)",
                progress.received
            );
        }
        Ok(())
    }
}
