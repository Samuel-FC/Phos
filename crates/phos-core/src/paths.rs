//! A project's file paths (FB-42): projects move between Macs whose media
//! sit in different places (the church Dropbox at home and at church).
//!
//! Two ways help:
//! - **A media folder per Mac.** A file records the media folder of the Mac
//!   that saved it ([`Project::media_folder`]); opening it on a Mac with
//!   another media folder moves every path under the old one to the new
//!   one ([`crate::persist::load_on_this_mac`]).
//! - **Replacing paths.** `project.replace_paths {from, to}` changes every
//!   path under `from` to the same place under `to`, in one undo step. The
//!   "Missing files" dialog lists the files that aren't there
//!   ([`missing_paths`], FB-60) and, once one is found, widens the change
//!   ([`widen`]) to fix its neighbours too, but only for files that are
//!   then found (`only_found`).
//!
//! Paths stay absolute in the model. Media is never copied.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Project, SourceKind};
use crate::slideshow::SlideContent;

impl Project {
    /// Every file and folder path the project uses: images, videos, sound
    /// files, slideshow folders and images, and theme files.
    pub fn media_paths(&self) -> Vec<&Path> {
        let mut paths: Vec<&Path> = Vec::new();
        for source in self.sources.values() {
            match &source.kind {
                SourceKind::Image { path }
                | SourceKind::Video { path, .. }
                | SourceKind::Audio { path, .. } => paths.push(path),
                SourceKind::Slideshow(show) => {
                    paths.extend(show.follows.iter().map(|f| f.folder.as_path()));
                    for slide in &show.slides {
                        match &slide.content {
                            SlideContent::Folder { folder } => paths.push(folder),
                            SlideContent::Images { files } => {
                                paths.extend(files.iter().map(PathBuf::as_path));
                            }
                            SlideContent::Designed { .. } => {}
                        }
                    }
                }
                _ => {}
            }
            paths.extend(source.theme_files.values().map(PathBuf::as_path));
        }
        paths
    }

    /// [`Self::media_paths`], to change them.
    fn media_paths_mut(&mut self) -> Vec<&mut PathBuf> {
        let mut paths: Vec<&mut PathBuf> = Vec::new();
        for source in self.sources.values_mut() {
            match &mut source.kind {
                SourceKind::Image { path }
                | SourceKind::Video { path, .. }
                | SourceKind::Audio { path, .. } => paths.push(path),
                SourceKind::Slideshow(show) => {
                    paths.extend(show.follows.iter_mut().map(|f| &mut f.folder));
                    for slide in &mut show.slides {
                        match &mut slide.content {
                            SlideContent::Folder { folder } => paths.push(folder),
                            SlideContent::Images { files } => paths.extend(files.iter_mut()),
                            SlideContent::Designed { .. } => {}
                        }
                    }
                }
                _ => {}
            }
            paths.extend(source.theme_files.values_mut());
        }
        paths
    }

    /// The folders among [`Self::media_paths`]: the folders slideshows
    /// follow and folder slides. The rest are files.
    fn folder_paths(&self) -> Vec<&Path> {
        let mut folders: Vec<&Path> = Vec::new();
        for source in self.sources.values() {
            if let SourceKind::Slideshow(show) = &source.kind {
                folders.extend(show.follows.iter().map(|f| f.folder.as_path()));
                for slide in &show.slides {
                    if let SlideContent::Folder { folder } = &slide.content {
                        folders.push(folder);
                    }
                }
            }
        }
        folders
    }

    /// How many paths lie under `from` (counting it).
    pub fn count_paths_under(&self, from: &Path) -> usize {
        self.media_paths()
            .into_iter()
            .filter(|p| replace_prefix(p, from, Path::new("/")).is_some())
            .count()
    }

    /// Moves every path under `from` to the same place under `to`, for
    /// which `keep` says yes (given the new path). Returns how many changed.
    pub fn replace_paths(
        &mut self,
        from: &Path,
        to: &Path,
        mut keep: impl FnMut(&Path, &Path) -> bool,
    ) -> usize {
        let mut changed = 0;
        for path in self.media_paths_mut() {
            if let Some(new) = replace_prefix(path, from, to)
                && new != *path
                && keep(path, &new)
            {
                *path = new;
                changed += 1;
            }
        }
        // The file each image slide was made from moves with its element
        // (not counted twice), so a followed folder still knows its slides.
        for source in self.sources.values_mut() {
            if let SourceKind::Slideshow(show) = &mut source.kind {
                for image in show.slides.iter_mut().filter_map(|s| s.image.as_mut()) {
                    if let Some(new) = replace_prefix(&image.file, from, to)
                        && keep(&image.file, &new)
                    {
                        image.file = new;
                    }
                }
            }
        }
        changed
    }
}

/// `path` with `from` (whole components) replaced by `to`; `None` when it
/// does not start with `from`.
pub fn replace_prefix(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

/// A file or folder of the project that is missing on this Mac (FB-60).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MissingPath {
    pub path: PathBuf,
    /// A folder (a slideshow's), not a file.
    pub folder: bool,
}

/// The project's missing files and folders (by `exists`), each once, in
/// path order.
pub fn missing_paths(project: &Project, exists: impl Fn(&Path) -> bool) -> Vec<MissingPath> {
    let folders: BTreeSet<&Path> = project.folder_paths().into_iter().collect();
    let missing: BTreeSet<&Path> = project
        .media_paths()
        .into_iter()
        .filter(|path| !path.as_os_str().is_empty() && !exists(path))
        .collect();
    missing
        .into_iter()
        .map(|path| MissingPath {
            path: path.to_path_buf(),
            folder: folders.contains(path),
        })
        .collect()
}

/// The closest folder above `path` that `exists`, for a file dialog to
/// start in (FB-60): where a missing file was last, or as near as this Mac
/// has. `None` when none does (not even `/`).
pub fn closest_existing_folder(path: &Path, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    path.ancestors()
        .skip(1)
        .find(|folder| !folder.as_os_str().is_empty() && exists(folder))
        .map(Path::to_path_buf)
}

/// The replacements that fix a missing file (or folder) found at `found`
/// (FB-60), in order: the path itself (the new file may have another
/// name), its folder, and the folder widened ([`widen`]) so the other
/// missing files in the same place relative to it are fixed too. Sent with
/// `only_found`, so only missing paths found at the new place change.
pub fn replacements(missing: &MissingPath, found: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut pairs = vec![(missing.path.clone(), found.to_path_buf())];
    let (from, to) = if missing.folder {
        (missing.path.clone(), found.to_path_buf())
    } else {
        match (missing.path.parent(), found.parent()) {
            (Some(from), Some(to)) => (from.to_path_buf(), to.to_path_buf()),
            _ => return pairs,
        }
    };
    // Never the whole disk: a file right under `/` fixes only itself.
    if from == to || from.parent().is_none() {
        return pairs;
    }
    let wide = widen(&from, &to);
    for pair in [(from, to), wide] {
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    pairs
}

/// Where a folder moved, widened to the part that differs: the folders the
/// old and new places end in alike are dropped from both, so
/// `/Users/a/Dropbox/Media/Songs` found at
/// `/Users/b/Library/CloudStorage/Dropbox/Media/Songs` gives `/Users/a` →
/// `/Users/b/Library/CloudStorage`, which fixes the other folders under the
/// old Dropbox too. At least one folder of the old place is kept.
pub fn widen(from: &Path, to: &Path) -> (PathBuf, PathBuf) {
    let mut from = from.to_path_buf();
    let mut to = to.to_path_buf();
    while let (Some(a), Some(b)) = (from.file_name(), to.file_name()) {
        let kept = from.parent().map_or(0, |p| {
            p.components()
                .filter(|c| matches!(c, Component::Normal(_)))
                .count()
        });
        if a != b || kept == 0 {
            break;
        }
        from.pop();
        to.pop();
    }
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Source;
    use crate::slideshow::{Slide, Slideshow};

    fn project() -> Project {
        let mut project = Project::default();
        let mut add = |name: &str, kind: SourceKind| {
            let source = Source::new(name, kind);
            project.sources.insert(source.id, source);
        };
        add(
            "Logo",
            SourceKind::Image {
                path: "/Users/a/Dropbox/Media/Logos/logo.png".into(),
            },
        );
        add(
            "Walk-in",
            SourceKind::Video {
                path: "/Users/a/Dropbox/Media/Videos/walk-in.mp4".into(),
                looping: true,
                playback: Default::default(),
            },
        );
        add(
            "Photos",
            SourceKind::Slideshow(Slideshow::new(vec![
                Slide::new(SlideContent::Folder {
                    folder: "/Users/a/Dropbox/Media/Photos".into(),
                }),
                Slide::new(SlideContent::Images {
                    files: vec!["/Users/a/Desktop/one.jpg".into()],
                }),
            ])),
        );
        project
    }

    #[test]
    fn every_path_is_found_and_replaced_by_whole_folders() {
        let mut project = project();
        assert_eq!(project.media_paths().len(), 4);
        assert_eq!(project.count_paths_under(Path::new("/Users/a/Dropbox")), 3);
        // "/Users/a/Drop" is not a folder of these paths.
        assert_eq!(project.count_paths_under(Path::new("/Users/a/Drop")), 0);
        let changed = project.replace_paths(
            Path::new("/Users/a/Dropbox"),
            Path::new("/Users/b/Library/CloudStorage/Dropbox"),
            |_, _| true,
        );
        assert_eq!(changed, 3);
        let paths: Vec<String> = project
            .media_paths()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        assert!(
            paths.contains(&"/Users/b/Library/CloudStorage/Dropbox/Media/Logos/logo.png".into())
        );
        assert!(paths.contains(&"/Users/b/Library/CloudStorage/Dropbox/Media/Photos".into()));
        assert!(
            paths.contains(&"/Users/a/Desktop/one.jpg".into()),
            "{paths:?}"
        );
    }

    #[test]
    fn missing_files_are_listed_once_each_and_a_found_folder_widens() {
        let mut project = project();
        // A second element on the same file: listed once.
        let again = Source::new(
            "Logo again",
            SourceKind::Image {
                path: "/Users/a/Dropbox/Media/Logos/logo.png".into(),
            },
        );
        project.sources.insert(again.id, again);
        let here = |p: &Path| p.starts_with("/Users/a/Desktop");
        let missing: Vec<(String, bool)> = missing_paths(&project, here)
            .into_iter()
            .map(|m| (m.path.display().to_string(), m.folder))
            .collect();
        assert_eq!(
            missing,
            [
                ("/Users/a/Dropbox/Media/Logos/logo.png".to_owned(), false),
                ("/Users/a/Dropbox/Media/Photos".to_owned(), true),
                (
                    "/Users/a/Dropbox/Media/Videos/walk-in.mp4".to_owned(),
                    false
                ),
            ]
        );
        let (from, to) = widen(
            Path::new("/Users/a/Dropbox/Media/Logos"),
            Path::new("/Users/b/Library/CloudStorage/Dropbox/Media/Logos"),
        );
        assert_eq!(from, Path::new("/Users/a"));
        assert_eq!(to, Path::new("/Users/b/Library/CloudStorage"));
        // Nothing alike: as it is. Never widened to the root.
        assert_eq!(
            widen(Path::new("/Volumes/Old/Media"), Path::new("/Users/b/Stuff")),
            (
                PathBuf::from("/Volumes/Old/Media"),
                PathBuf::from("/Users/b/Stuff")
            )
        );
        assert_eq!(
            widen(Path::new("/Media/Logos"), Path::new("/Users/b/Media/Logos")),
            (PathBuf::from("/Media"), PathBuf::from("/Users/b/Media"))
        );
    }

    /// FB-60: a file found elsewhere fixes itself, then its folder, then
    /// the folder widened; a renamed file in the same folder only itself.
    #[test]
    fn a_found_file_fixes_itself_its_folder_and_its_neighbours() {
        let file = |path: &str| MissingPath {
            path: path.into(),
            folder: false,
        };
        let pairs = |missing: MissingPath, found: &str| -> Vec<(String, String)> {
            replacements(&missing, Path::new(found))
                .into_iter()
                .map(|(a, b)| (a.display().to_string(), b.display().to_string()))
                .collect()
        };
        assert_eq!(
            pairs(
                file("/Users/a/Dropbox/Media/Logos/logo.png"),
                "/Users/b/CloudStorage/Dropbox/Media/Logos/logo.png"
            ),
            [
                (
                    "/Users/a/Dropbox/Media/Logos/logo.png".to_owned(),
                    "/Users/b/CloudStorage/Dropbox/Media/Logos/logo.png".to_owned()
                ),
                (
                    "/Users/a/Dropbox/Media/Logos".to_owned(),
                    "/Users/b/CloudStorage/Dropbox/Media/Logos".to_owned()
                ),
                ("/Users/a".to_owned(), "/Users/b/CloudStorage".to_owned()),
            ]
        );
        // A file that rotates: this week's file in the same folder.
        assert_eq!(
            pairs(
                file("/Users/a/Dropbox/Weekly/week-50.mp4"),
                "/Users/a/Dropbox/Weekly/week-51.mp4"
            ),
            [(
                "/Users/a/Dropbox/Weekly/week-50.mp4".to_owned(),
                "/Users/a/Dropbox/Weekly/week-51.mp4".to_owned()
            )]
        );
        // A slideshow's folder: the folder, then widened.
        let folder = MissingPath {
            path: "/Users/a/Dropbox/Photos".into(),
            folder: true,
        };
        assert_eq!(
            pairs(folder, "/Users/b/Dropbox/Photos"),
            [
                (
                    "/Users/a/Dropbox/Photos".to_owned(),
                    "/Users/b/Dropbox/Photos".to_owned()
                ),
                ("/Users/a".to_owned(), "/Users/b".to_owned()),
            ]
        );
        // Right under the root: only itself.
        assert_eq!(pairs(file("/logo.png"), "/Users/b/logo.png").len(), 1);
    }

    /// FB-60: Replace… opens Finder where the file was, or as near as this
    /// Mac has.
    #[test]
    fn the_closest_existing_folder_is_where_a_file_was_or_above() {
        let here = |p: &Path| p == Path::new("/") || p.starts_with("/Users/a/Dropbox");
        let file = Path::new("/Users/a/Dropbox/Media/Weekly/week-51.mp4");
        assert_eq!(
            closest_existing_folder(file, here),
            Some(PathBuf::from("/Users/a/Dropbox/Media/Weekly"))
        );
        let elsewhere = Path::new("/Users/b/Dropbox/Media/logo.png");
        assert_eq!(
            closest_existing_folder(elsewhere, here),
            Some(PathBuf::from("/"))
        );
        assert_eq!(closest_existing_folder(file, |_| false), None);
    }

    /// FB-42's acceptance: saved with media folder `/Users/a/Dropbox`,
    /// opened on a Mac whose media folder is elsewhere, every path under it
    /// moves there.
    #[test]
    fn a_project_moves_to_another_macs_media_folder() {
        let dir = std::env::temp_dir().join(format!("phos-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("Sunday.phos");
        let home = Path::new("/Users/a/Dropbox");
        let church = Path::new("/Users/b/Library/CloudStorage/Dropbox");
        crate::persist::save_on_this_mac(&file, &project(), Some(home)).expect("saved");
        let opened = crate::persist::load_on_this_mac(&file, Some(church)).expect("opened");
        let paths: Vec<String> = opened
            .media_paths()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        assert!(
            paths
                .contains(&"/Users/b/Library/CloudStorage/Dropbox/Media/Videos/walk-in.mp4".into())
        );
        assert!(
            paths.contains(&"/Users/a/Desktop/one.jpg".into()),
            "outside it: as it was"
        );
        assert_eq!(opened.media_folder.as_deref(), Some(church));
        // A Mac without a media folder opens it as saved.
        let as_saved = crate::persist::load_on_this_mac(&file, None).expect("opened");
        assert_eq!(as_saved.count_paths_under(home), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `project.replace_paths`: one undo step; with `only_found` only the
    /// missing files found at the new place move.
    #[test]
    fn replace_paths_is_one_undo_step_and_can_move_only_what_is_found() {
        use crate::engine::{Engine, EngineConfig};
        let dir = std::env::temp_dir().join(format!("phos-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new) = (dir.join("old"), dir.join("new"));
        std::fs::create_dir_all(new.join("Media/Logos")).expect("a folder");
        std::fs::write(new.join("Media/Logos/logo.png"), b"png").expect("a file");
        let mut project = Project::default();
        for (name, path) in [
            ("Logo", old.join("Media/Logos/logo.png")),
            ("Walk-in", old.join("Media/Videos/walk-in.png")),
        ] {
            let source = Source::new(name, SourceKind::Image { path });
            project.sources.insert(source.id, source);
        }
        let engine = Engine::start(project, None, EngineConfig::default());
        let h = engine.handle();
        let run = |json: serde_json::Value| {
            let command: crate::Command = serde_json::from_value(json).expect("a command");
            h.execute(command, crate::Origin::Api)
        };
        let found = run(serde_json::json!({
            "type": "project.replace_paths", "from": old, "to": new, "only_found": true
        }))
        .expect("replaced");
        assert_eq!(found.changed, Some(1), "only the logo is at the new place");
        assert_eq!(h.snapshot().project.count_paths_under(&new), 1);
        let all = run(serde_json::json!({"type": "project.replace_paths", "from": old, "to": new}))
            .expect("replaced");
        assert_eq!(all.changed, Some(1));
        assert_eq!(h.snapshot().project.count_paths_under(&new), 2);
        run(serde_json::json!({"type": "undo"})).expect("undo");
        assert_eq!(
            h.snapshot().project.count_paths_under(&new),
            1,
            "one step back"
        );
        assert!(
            run(serde_json::json!({"type": "project.replace_paths", "from": "Media", "to": new}))
                .is_err(),
            "a relative folder is refused"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
