//! In-app updates from GitHub Releases (ADR-004, RELEASING.md "In-app updater").
//!
//! 1. [`Updater::check`] reads the repository's releases (no token needed: the
//!    repository is public), keeps those of the chosen [`Channel`] and picks
//!    the newest version above the running one ([`select`]).
//! 2. [`Updater::download`] fetches the zip and its `.minisig` into the cache,
//!    verifies the signature against the public key compiled into the app,
//!    unpacks the bundle and checks its bundle id, version and code signature
//!    ([`verify`]).
//! 3. [`install::install`] swaps the app bundle in place, asking for an
//!    administrator password when the folder is not writable, and
//!    [`install::relaunch_when_exited`] starts the new version after this one quits.
//!
//! The app decides *when*: never while outputs are engaged (the live guard
//! lives in the UI), and on "Install & Restart" or "Install on Quit".
//!
//! Downloads go through our own HTTP client, so macOS never marks the new
//! bundle as quarantined and it launches without a Gatekeeper prompt (ADR-003).

use std::cmp::Ordering;

use anyhow::{Context as _, Result};
use semver::Version;
use serde::{Deserialize, Serialize};

mod github;
pub mod install;
pub mod verify;

pub use github::{Progress, Updater};

/// The GitHub repository releases come from.
pub const REPOSITORY: &str = "Samuel-FC/Phos";
/// The app's bundle identifier; an update must carry the same one.
pub const BUNDLE_ID: &str = "io.github.samuel-fc.probs";

/// Which releases the user wants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Releases from `main` only.
    #[default]
    Stable,
    /// Every release, including `vX.Y.Z-rc.N` pre-releases from `test`.
    ReleaseCandidate,
}

impl Channel {
    /// The default for a build: release candidates stay on the RC channel.
    pub fn default_for(version: &Version) -> Self {
        if version.pre.is_empty() {
            Self::Stable
        } else {
            Self::ReleaseCandidate
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::ReleaseCandidate => "Release Candidate",
        }
    }
}

/// A downloadable file of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// A release that has everything an update needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub prerelease: bool,
    /// The release notes, in the Markdown `cargo xtask release-notes` writes.
    pub notes: String,
    /// When it was published, as GitHub gives it (RFC 3339, UTC).
    pub published_at: String,
    /// The release page on GitHub.
    pub page: String,
    /// `Phos-<version>-macos-arm64.zip`
    pub zip: Asset,
    /// `Phos-<version>-macos-arm64.zip.minisig`
    pub signature: Asset,
}

impl Release {
    /// The update zip's file name for a version.
    pub fn zip_name(version: &Version) -> String {
        format!("Phos-{version}-macos-arm64.zip")
    }
}

/// A release as the GitHub API returns it (only the fields we use).
#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    body: Option<String>,
    published_at: Option<String>,
    html_url: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// Parses the GitHub releases JSON. Drafts, tags that are not `vX.Y.Z[-pre]`
/// and releases without both update files are left out.
pub fn parse_releases(json: &str) -> Result<Vec<Release>> {
    let raw: Vec<GitHubRelease> =
        serde_json::from_str(json).context("GitHub sent an unexpected releases list")?;
    Ok(raw
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let version = Version::parse(r.tag_name.strip_prefix('v')?).ok()?;
            let zip_name = Release::zip_name(&version);
            let sig_name = format!("{zip_name}.minisig");
            let find = |name: &str| {
                r.assets.iter().find(|a| a.name == name).map(|a| Asset {
                    name: a.name.clone(),
                    url: a.browser_download_url.clone(),
                    size: a.size,
                })
            };
            Some(Release {
                zip: find(&zip_name)?,
                signature: find(&sig_name)?,
                prerelease: r.prerelease || !version.pre.is_empty(),
                version,
                notes: r.body.unwrap_or_default(),
                published_at: r.published_at.unwrap_or_default(),
                page: r.html_url,
            })
        })
        .collect())
}

/// The release to offer: the newest one on `channel` that is newer than
/// `current` and is not the version the user skipped.
pub fn select(
    releases: &[Release],
    channel: Channel,
    current: &Version,
    skipped: Option<&Version>,
) -> Option<Release> {
    releases
        .iter()
        .filter(|r| channel == Channel::ReleaseCandidate || !r.prerelease)
        .filter(|r| r.version.cmp_precedence(current) == Ordering::Greater)
        .filter(|r| skipped != Some(&r.version))
        .max_by(|a, b| a.version.cmp_precedence(&b.version))
        .cloned()
}

/// The notes up to the install footer (`---`), which the app does not need.
pub fn notes_body(notes: &str) -> &str {
    let mut end = 0;
    for line in notes.split_inclusive('\n') {
        if line.trim() == "---" {
            break;
        }
        end += line.len();
    }
    notes[..end].trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        let v = Version::parse(version).unwrap();
        let asset = |name: String| Asset {
            url: format!("https://example.invalid/{name}"),
            name,
            size: 1,
        };
        Release {
            prerelease: !v.pre.is_empty(),
            notes: String::new(),
            published_at: String::new(),
            page: String::new(),
            zip: asset(Release::zip_name(&v)),
            signature: asset(format!("{}.minisig", Release::zip_name(&v))),
            version: v,
        }
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn pick(
        list: &[&str],
        channel: Channel,
        current: &str,
        skipped: Option<&str>,
    ) -> Option<String> {
        let releases: Vec<Release> = list.iter().map(|s| release(s)).collect();
        let skipped = skipped.map(v);
        select(&releases, channel, &v(current), skipped.as_ref()).map(|r| r.version.to_string())
    }

    const ALL: [&str; 6] = [
        "0.1.0-rc.1",
        "0.1.0-rc.2",
        "0.1.0",
        "0.2.0-rc.1",
        "0.2.0-rc.10",
        "0.2.0-rc.9",
    ];

    #[test]
    fn stable_only_offers_releases() {
        assert_eq!(
            pick(&ALL, Channel::Stable, "0.0.0", None).as_deref(),
            Some("0.1.0")
        );
        assert_eq!(pick(&ALL, Channel::Stable, "0.1.0", None), None);
    }

    #[test]
    fn release_candidate_offers_the_newest_of_everything() {
        // rc.10 is newer than rc.9: numeric pre-release parts compare as numbers.
        assert_eq!(
            pick(&ALL, Channel::ReleaseCandidate, "0.1.0", None).as_deref(),
            Some("0.2.0-rc.10")
        );
        assert_eq!(
            pick(&ALL, Channel::ReleaseCandidate, "0.1.0-rc.1", None).as_deref(),
            Some("0.2.0-rc.10")
        );
    }

    #[test]
    fn a_final_release_is_newer_than_its_release_candidates() {
        assert_eq!(
            pick(
                &["0.1.0-rc.2", "0.1.0"],
                Channel::Stable,
                "0.1.0-rc.2",
                None
            )
            .as_deref(),
            Some("0.1.0")
        );
    }

    #[test]
    fn an_rc_build_on_stable_waits_for_a_newer_release() {
        assert_eq!(pick(&ALL, Channel::Stable, "0.2.0-rc.1", None), None);
    }

    #[test]
    fn the_skipped_version_is_not_offered_but_a_newer_one_is() {
        assert_eq!(pick(&ALL, Channel::Stable, "0.0.0", Some("0.1.0")), None);
        assert_eq!(
            pick(
                &ALL,
                Channel::ReleaseCandidate,
                "0.1.0",
                Some("0.2.0-rc.10")
            )
            .as_deref(),
            Some("0.2.0-rc.9")
        );
    }

    #[test]
    fn the_default_channel_follows_the_build() {
        assert_eq!(Channel::default_for(&v("1.0.0")), Channel::Stable);
        assert_eq!(
            Channel::default_for(&v("1.0.0-rc.3")),
            Channel::ReleaseCandidate
        );
    }

    #[test]
    fn github_json_is_filtered_to_installable_releases() {
        let json = r####"[
          {"tag_name":"v0.2.0-rc.1","draft":false,"prerelease":true,"body":"### New\n- X (abc1234)\n\n---\nFirst install: …",
           "published_at":"2026-12-12T10:00:00Z","html_url":"https://github.com/Samuel-FC/Phos/releases/tag/v0.2.0-rc.1",
           "assets":[
             {"name":"Phos-0.2.0-rc.1-macos-arm64.zip","browser_download_url":"https://example.invalid/z","size":5},
             {"name":"Phos-0.2.0-rc.1-macos-arm64.zip.minisig","browser_download_url":"https://example.invalid/s","size":3},
             {"name":"Phos-0.2.0-rc.1-macos-arm64.dmg","browser_download_url":"https://example.invalid/d","size":9}]},
          {"tag_name":"v0.1.9","draft":true,"prerelease":false,"body":null,"published_at":null,"html_url":"h","assets":[]},
          {"tag_name":"v0.1.0","draft":false,"prerelease":false,"body":"","published_at":"x","html_url":"h",
           "assets":[{"name":"Phos-0.1.0-macos-arm64.zip","browser_download_url":"u","size":1}]},
          {"tag_name":"nightly","draft":false,"prerelease":true,"body":"","published_at":"x","html_url":"h","assets":[]}
        ]"####;
        let releases = parse_releases(json).unwrap();
        assert_eq!(
            releases.len(),
            1,
            "draft, unsigned and non-version tags are dropped"
        );
        let r = &releases[0];
        assert_eq!(r.version, v("0.2.0-rc.1"));
        assert!(r.prerelease);
        assert_eq!(r.zip.url, "https://example.invalid/z");
        assert_eq!(r.signature.size, 3);
        assert_eq!(notes_body(&r.notes), "### New\n- X (abc1234)");
    }

    #[test]
    fn notes_without_a_footer_are_kept_whole() {
        assert_eq!(notes_body("### Fixes\n- Y\n"), "### Fixes\n- Y");
    }
}
