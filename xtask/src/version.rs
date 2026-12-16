//! `cargo xtask release-version --channel rc|stable` and `cargo xtask release-notes`:
//! the next release version and its notes, from conventional commits (ADR-015).
//!
//! The base is the newest stable tag `vX.Y.Z`. The commits since it decide the
//! bump:
//! - a breaking change (`feat!:` or a `BREAKING CHANGE:` footer) bumps the
//!   major version, or the minor version before 1.0;
//! - `feat:` bumps the minor version;
//! - anything else bumps the patch version, so every release gets a new number;
//! - a `Release-As: X.Y.Z` footer asks for that version when it is higher
//!   (how 1.0.0 is released: breaking changes before 1.0 only bump the minor
//!   version).
//!
//! An rc then takes the next free `-rc.N` for that version. The range is
//! `vLAST..HEAD`, which also works when the stable tag is not an ancestor of
//! HEAD (a release's merge commit on `main` that `test` does not have yet).

use std::fmt::Write as _;
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use semver::{Prerelease, Version};

use crate::util::{self, Args};

/// One commit: its short hash, subject line and body.
#[derive(Clone, Debug)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
    pub body: String,
}

/// The kind of a conventional commit, as far as releases care.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Feature,
    Fix,
    Performance,
    Refactor,
    /// docs, chore, ci, test, style, build, or not conventional.
    Other,
}

/// A parsed conventional commit subject: `type(scope)!: description`.
#[derive(Debug, PartialEq, Eq)]
struct Parsed<'a> {
    kind: Kind,
    scope: Option<&'a str>,
    breaking: bool,
    description: &'a str,
}

fn parse(commit: &Commit) -> Parsed<'_> {
    let other = Parsed {
        kind: Kind::Other,
        scope: None,
        breaking: false,
        description: commit.subject.trim(),
    };
    let Some((head, description)) = commit.subject.split_once(": ") else {
        return other;
    };
    let (head, bang) = match head.strip_suffix('!') {
        Some(head) => (head, true),
        None => (head, false),
    };
    let (ty, scope) = match head.split_once('(') {
        Some((ty, rest)) => match rest.strip_suffix(')') {
            Some(scope) => (ty, Some(scope)),
            None => return other,
        },
        None => (head, None),
    };
    if ty.is_empty() || !ty.bytes().all(|b| b.is_ascii_lowercase()) {
        return other;
    }
    let kind = match ty {
        "feat" => Kind::Feature,
        "fix" => Kind::Fix,
        "perf" => Kind::Performance,
        "refactor" => Kind::Refactor,
        _ => Kind::Other,
    };
    let breaking = bang
        || commit
            .body
            .lines()
            .any(|l| l.starts_with("BREAKING CHANGE:") || l.starts_with("BREAKING-CHANGE:"));
    Parsed {
        kind,
        scope,
        breaking,
        description: description.trim(),
    }
}

/// The version a commit asks for with a `Release-As: X.Y.Z` footer line.
fn release_as(commit: &Commit) -> Option<Version> {
    commit.body.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !key.trim().eq_ignore_ascii_case("release-as") {
            return None;
        }
        let version = Version::parse(value.trim().trim_start_matches('v')).ok()?;
        (version.pre.is_empty() && version.build.is_empty()).then_some(version)
    })
}

/// The release channel a version is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Rc,
    Stable,
}

/// The newest stable version among the tags, if any.
fn last_stable(tags: &[String]) -> Option<Version> {
    tags.iter()
        .filter_map(|t| Version::parse(t.strip_prefix('v')?).ok())
        .filter(|v| v.pre.is_empty() && v.build.is_empty())
        .max()
}

/// The next version, given every tag in the repository and the commits since
/// the last stable tag. Pure, so the rules are unit-tested.
pub fn next_version(tags: &[String], commits: &[Commit], channel: Channel) -> Result<Version> {
    let base = last_stable(tags).unwrap_or_else(|| Version::new(0, 0, 0));
    let parsed: Vec<Parsed<'_>> = commits.iter().map(parse).collect();
    let breaking = parsed.iter().any(|p| p.breaking);
    let feature = parsed.iter().any(|p| p.kind == Kind::Feature);

    let mut next = base.clone();
    if breaking && base.major > 0 {
        next = Version::new(base.major + 1, 0, 0);
    } else if breaking || feature {
        next = Version::new(base.major, base.minor + 1, 0);
    } else {
        next.patch += 1;
    }
    // A `Release-As:` footer only ever raises the version.
    if let Some(asked) = commits.iter().filter_map(release_as).max()
        && asked > next
    {
        next = asked;
    }

    let tag_exists = |v: &Version| tags.iter().any(|t| t == &format!("v{v}"));
    match channel {
        Channel::Stable => {
            if tag_exists(&next) {
                bail!("v{next} is already released");
            }
        }
        Channel::Rc => {
            let rc = tags
                .iter()
                .filter_map(|t| {
                    let n = t.strip_prefix(&format!("v{next}-rc."))?;
                    n.parse::<u64>().ok()
                })
                .max()
                .unwrap_or(0)
                + 1;
            next.pre = Prerelease::new(&format!("rc.{rc}"))?;
        }
    }
    Ok(next)
}

/// Markdown release notes: features, fixes, performance and other code
/// changes. The app renders this format in its update dialog, so keep it to
/// `### Section` headings and `- ` bullets.
pub fn release_notes(commits: &[Commit]) -> String {
    let sections = [
        (Kind::Feature, "New"),
        (Kind::Fix, "Fixes"),
        (Kind::Performance, "Performance"),
        (Kind::Refactor, "Under the hood"),
    ];
    let mut notes = String::new();
    for (kind, title) in sections {
        let lines: Vec<String> = commits
            .iter()
            .filter_map(|c| {
                let p = parse(c);
                (p.kind == kind).then(|| {
                    let mut text = match p.scope {
                        Some(scope) => format!("{}: {}", capitalize(scope), p.description),
                        None => capitalize(p.description),
                    };
                    if p.breaking {
                        text = format!("**Breaking:** {text}");
                    }
                    format!("- {text} ({})", c.hash)
                })
            })
            .collect();
        if !lines.is_empty() {
            let _ = writeln!(notes, "### {title}");
            for line in lines {
                let _ = writeln!(notes, "{line}");
            }
            notes.push('\n');
        }
    }
    if notes.is_empty() {
        notes.push_str("### Under the hood\n- Maintenance release without user-facing changes.\n");
    }
    notes.trim_end().to_owned() + "\n"
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Every tag in the repository.
fn git_tags() -> Result<Vec<String>> {
    let out = util::output(Command::new("git").args(["tag", "--list", "v*"]))?;
    Ok(out.lines().map(str::to_owned).collect())
}

/// The commits in `HEAD` since the last stable tag (all commits if none).
fn commits_since_last_stable(tags: &[String]) -> Result<Vec<Commit>> {
    let range = last_stable(tags).map_or_else(|| "HEAD".to_owned(), |v| format!("v{v}..HEAD"));
    // Fields end with \x1f and records with \x1e, which never occur in commit text.
    let out = util::output(Command::new("git").args([
        "log",
        "--no-merges",
        "--format=%h%x1f%s%x1f%b%x1e",
        &range,
    ]))
    .with_context(|| format!("could not read the commits in {range}"))?;
    Ok(out
        .split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').splitn(3, '\x1f');
            Some(Commit {
                hash: fields.next()?.to_owned(),
                subject: fields.next()?.to_owned(),
                body: fields.next().unwrap_or_default().to_owned(),
            })
        })
        .filter(|c| !c.hash.is_empty())
        .collect())
}

fn channel_arg(args: &mut Args) -> Result<Channel> {
    match args.value("--channel")?.as_deref() {
        Some("rc") => Ok(Channel::Rc),
        Some("stable") => Ok(Channel::Stable),
        _ => bail!("give --channel rc or --channel stable"),
    }
}

/// `release-version --channel rc|stable`: prints the next version (no `v`).
pub fn run_version(mut args: Args) -> Result<()> {
    let channel = channel_arg(&mut args)?;
    args.finish()?;
    let tags = git_tags()?;
    let commits = commits_since_last_stable(&tags)?;
    println!("{}", next_version(&tags, &commits, channel)?);
    Ok(())
}

/// `release-notes [--version V]`: prints the notes for the commits since the
/// last stable tag, after the hand-written highlights in
/// `docs/release-notes/vX.Y.Z.md` when V's file exists (M8-05; an rc of
/// X.Y.Z shows them too).
pub fn run_notes(mut args: Args) -> Result<()> {
    let version = args.value("--version")?;
    args.finish()?;
    let tags = git_tags()?;
    let highlights = match version {
        Some(version) => {
            let version = Version::parse(version.trim_start_matches('v'))
                .with_context(|| format!("{version} is not a version"))?;
            let file = format!(
                "docs/release-notes/v{}.{}.{}.md",
                version.major, version.minor, version.patch
            );
            std::fs::read_to_string(&file).ok()
        }
        None => None,
    };
    print!(
        "{}",
        with_highlights(
            highlights.as_deref(),
            &release_notes(&commits_since_last_stable(&tags)?)
        )
    );
    Ok(())
}

/// The notes after the highlights, if there are any.
fn with_highlights(highlights: Option<&str>, notes: &str) -> String {
    match highlights.map(str::trim).filter(|h| !h.is_empty()) {
        Some(highlights) => format!("{highlights}\n\n{notes}"),
        None => notes.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(subject: &str) -> Commit {
        Commit {
            hash: "abc1234".into(),
            subject: subject.into(),
            body: String::new(),
        }
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn next(t: &[&str], subjects: &[&str], channel: Channel) -> String {
        let commits: Vec<Commit> = subjects.iter().map(|s| commit(s)).collect();
        next_version(&tags(t), &commits, channel)
            .unwrap()
            .to_string()
    }

    #[test]
    fn subjects_parse_as_conventional_commits() {
        let c = commit("feat(ui)!: new dialog");
        let p = parse(&c);
        assert_eq!(p.kind, Kind::Feature);
        assert_eq!(p.scope, Some("ui"));
        assert!(p.breaking);
        assert_eq!(p.description, "new dialog");

        assert_eq!(parse(&commit("Merge branch dev")).kind, Kind::Other);
        assert_eq!(parse(&commit("Feat: shouting")).kind, Kind::Other);
        assert_eq!(parse(&commit("fix(: broken scope")).kind, Kind::Other);

        let mut c = commit("refactor: x");
        c.body = "Details.\n\nBREAKING CHANGE: the API moved".into();
        assert!(parse(&c).breaking);
    }

    #[test]
    fn the_first_release_is_0_1_0() {
        assert_eq!(next(&[], &["feat: app shell"], Channel::Rc), "0.1.0-rc.1");
        assert_eq!(next(&[], &["feat: app shell"], Channel::Stable), "0.1.0");
    }

    #[test]
    fn rc_numbers_count_up_per_version() {
        let t = ["v0.1.0-rc.1", "v0.1.0-rc.2", "v0.0.9-rc.7"];
        assert_eq!(next(&t, &["feat: x"], Channel::Rc), "0.1.0-rc.3");
        // rc.10 sorts after rc.9.
        let t = ["v0.1.0-rc.9", "v0.1.0-rc.10"];
        assert_eq!(next(&t, &["feat: x"], Channel::Rc), "0.1.0-rc.11");
    }

    #[test]
    fn bumps_follow_the_commit_types() {
        let t = ["v1.2.3", "v1.2.4-rc.1", "v0.9.0"];
        assert_eq!(next(&t, &["fix: a", "docs: b"], Channel::Stable), "1.2.4");
        assert_eq!(next(&t, &["fix: a", "feat: b"], Channel::Stable), "1.3.0");
        assert_eq!(next(&t, &["feat!: b"], Channel::Stable), "2.0.0");
        // Only docs: still a new patch, so every release has a new number.
        assert_eq!(next(&t, &["docs: a"], Channel::Rc), "1.2.4-rc.2");
    }

    #[test]
    fn breaking_changes_before_1_0_bump_the_minor_version() {
        assert_eq!(next(&["v0.3.1"], &["feat!: x"], Channel::Stable), "0.4.0");
    }

    #[test]
    fn highlights_come_first() {
        let notes = "### New\n- X (abc)\n";
        assert_eq!(with_highlights(None, notes), notes);
        assert_eq!(with_highlights(Some("  \n"), notes), notes);
        assert_eq!(
            with_highlights(Some("### Highlights\n- One\n"), notes),
            "### Highlights\n- One\n\n### New\n- X (abc)\n"
        );
    }

    /// M8-05: `Release-As: 1.0.0` is how 1.0.0 comes out; it never lowers a
    /// version, and once released the bumps go on from it.
    #[test]
    fn a_release_as_footer_raises_the_version() {
        let mut c = commit("chore: release 1.0.0");
        c.body = "Ready for the church.\n\nRelease-As: 1.0.0".into();
        let commits = vec![commit("feat: x"), c.clone()];
        let t = tags(&["v0.8.0", "v0.9.0-rc.6"]);
        let v = |channel| next_version(&t, &commits, channel).unwrap().to_string();
        assert_eq!(v(Channel::Rc), "1.0.0-rc.1");
        assert_eq!(v(Channel::Stable), "1.0.0");
        // Lower than the bump: ignored.
        c.body = "release-as: v0.5.0".into();
        let lower = next_version(&tags(&["v0.8.0"]), &[commit("feat: x"), c], Channel::Stable);
        assert_eq!(lower.unwrap().to_string(), "0.9.0");
        // A pre-release or nonsense value is ignored.
        let mut odd = commit("chore: x");
        odd.body = "Release-As: 2.0.0-beta.1\nRelease-As: soon".into();
        assert_eq!(release_as(&odd), None);
        // After v1.0.0 the commits since it bump as usual.
        assert_eq!(next(&["v1.0.0"], &["fix: a"], Channel::Stable), "1.0.1");
    }

    #[test]
    fn a_stable_version_is_never_released_twice() {
        let commits = vec![commit("fix: x")];
        assert!(next_version(&tags(&["v1.0.0", "v1.0.1"]), &commits, Channel::Stable).is_ok());
        // v1.0.1 exists, and the newest stable is v1.0.0 (e.g. tags out of order).
        let t = tags(&["v1.0.0", "v1.0.1-rc.1"]);
        assert_eq!(
            next_version(&t, &commits, Channel::Stable)
                .unwrap()
                .to_string(),
            "1.0.1"
        );
    }

    #[test]
    fn notes_group_by_kind_and_skip_chores() {
        let mut breaking = commit("feat(api)!: rename the scene routes");
        breaking.hash = "1111111".into();
        let notes = release_notes(&[
            commit("feat: bundle the UI fonts"),
            commit("fix: flush logs on quit"),
            commit("docs: update the plan"),
            commit("chore: bump deps"),
            breaking,
        ]);
        assert_eq!(
            notes,
            "### New\n\
             - Bundle the UI fonts (abc1234)\n\
             - **Breaking:** Api: rename the scene routes (1111111)\n\
             \n\
             ### Fixes\n\
             - Flush logs on quit (abc1234)\n"
        );
        assert!(release_notes(&[commit("docs: x")]).contains("Maintenance release"));
    }
}
