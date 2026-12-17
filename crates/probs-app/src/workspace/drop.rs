//! Files dropped from Finder (FB-27). Each image, video or sound file becomes
//! an element and a folder becomes a slideshow, referenced by path (never
//! copied). Dropped on a scene (its row, its LAYERS or the canvas editor)
//! they are added on top as layers; dropped on a designed slide in the
//! canvas editor, on top of its layers (FB-10; folders are skipped there,
//! a slideshow cannot go on a slide); dropped on the Elements tab they
//! become library elements only. One drop is one `batch`, so one undo step.

use std::path::{Path, PathBuf};

use egui::{Rect, Stroke, StrokeKind};
use probs_core::Reply;
use probs_core::command::{Command, Ref};
use probs_core::ids::{ItemId, SceneId, ScreenId, SlideId, SourceId};
use probs_core::model::SourceKind;

use super::{FileKind, Workspace, new_slideshow};
use crate::i18n::{t, tf};
use crate::theme::palette;

/// Where dropped files go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropTarget {
    /// On top of a scene on a screen, as new layers (and elements).
    Scene(ScreenId, SceneId),
    /// On top of a designed slide, as new layers (and elements).
    Slide(SourceId, SlideId),
    /// The Elements library only.
    Library,
}

/// Files from Finder in this frame: hovering, or just dropped, and the zone
/// under the mouse.
#[derive(Debug, Default)]
pub(crate) struct FileDrop {
    hovering: bool,
    dropped: Vec<PathBuf>,
    target: Option<DropTarget>,
}

/// What a dropped path becomes: its element's name and kind. None for a
/// file that is not an image, video or sound.
pub(crate) fn dropped_element(path: &Path) -> Option<(String, SourceKind)> {
    let name = path.file_stem().or_else(|| path.file_name());
    let name = name.map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    if path.is_dir() {
        let name = path
            .file_name()
            .map_or(name, |n| n.to_string_lossy().into_owned());
        return Some((name, new_slideshow(Some(path.to_path_buf()), Vec::new())));
    }
    let kind = FileKind::of_path(path)?;
    // Looping, as the + menus make them.
    Some((name, kind.source(path.to_path_buf(), true)))
}

/// The commands for a drop on `target`, in the order dropped (the last one
/// on top), and how many files were skipped.
pub(crate) fn drop_commands(paths: &[PathBuf], target: DropTarget) -> (Vec<Command>, usize) {
    let mut skipped = 0;
    let mut commands = Vec::new();
    for path in paths {
        let Some((name, kind)) = dropped_element(path) else {
            skipped += 1;
            continue;
        };
        if matches!(
            (target, &kind),
            (DropTarget::Slide(..), SourceKind::Slideshow(_))
        ) {
            skipped += 1;
            continue;
        }
        commands.push(match target {
            DropTarget::Scene(screen, scene) => Command::ItemCreate {
                screen: Ref::from(screen),
                scene: Ref::from(scene),
                kind,
                name: Some(name),
                props: None,
                transform: None,
            },
            DropTarget::Slide(source, slide) => Command::SlideshowItemCreate {
                source: Ref::from(source),
                slide,
                kind,
                name: Some(name),
                props: None,
                transform: None,
            },
            DropTarget::Library => Command::SourceCreate {
                name,
                kind,
                props: None,
            },
        });
    }
    (commands, skipped)
}

/// The ids a command (or a batch of them) created, in order.
pub(super) fn created_ids<T: std::str::FromStr>(reply: Option<Reply>) -> Vec<T> {
    let Some(reply) = reply else {
        return Vec::new();
    };
    let replies = if reply.replies.is_empty() {
        vec![reply]
    } else {
        reply.replies
    };
    replies
        .into_iter()
        .filter_map(|r| r.created?.parse().ok())
        .collect()
}

impl Workspace {
    /// At the start of a frame: are files from Finder hovering or dropped?
    pub(super) fn files_begin(&mut self, ctx: &egui::Context) {
        let (hovering, dropped) = ctx.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .filter(|p| !p.as_os_str().is_empty())
                    .collect(),
            )
        });
        #[cfg(test)]
        let hovering = hovering || self.hover_files_for_test;
        self.files = FileDrop {
            hovering,
            dropped,
            target: None,
        };
    }

    /// Marks `rect` as a place for files: while files hover over it, it
    /// lights up; files dropped on it go to `target`.
    pub(super) fn file_drop_zone(&mut self, ui: &egui::Ui, rect: Rect, target: DropTarget) {
        let files = &mut self.files;
        if !(files.hovering || !files.dropped.is_empty()) || !ui.rect_contains_pointer(rect) {
            return;
        }
        files.target = Some(target);
        if files.hovering {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("file-drop"),
            ));
            painter.rect(
                rect,
                4.0,
                palette::accent_bg().gamma_multiply(0.5),
                Stroke::new(2.0, palette::accent()),
                StrokeKind::Inside,
            );
        }
    }

    /// At the end of a frame: files dropped go to the zone under the mouse,
    /// as one undo step.
    pub(super) fn files_end(&mut self) {
        let files = std::mem::take(&mut self.files);
        if files.dropped.is_empty() {
            return;
        }
        let Some(target) = files.target else {
            self.notice(t("drop-nowhere").to_owned());
            return;
        };
        let (commands, skipped) = drop_commands(&files.dropped, target);
        if skipped > 0 {
            self.notice(tf("drop-skipped", &[("count", &skipped)]));
        }
        let reply = self.run_batch(commands);
        match target {
            DropTarget::Scene(screen, scene) => {
                let created: Vec<ItemId> = created_ids(reply);
                self.select_layers(screen, scene, created);
            }
            DropTarget::Slide(..) => {
                let created: Vec<ItemId> = created_ids(reply);
                if let Some(last) = created.last() {
                    self.selected_item = Some(*last);
                    self.selected_source = None;
                }
            }
            DropTarget::Library => {
                let created: Vec<SourceId> = created_ids(reply);
                if let Some(last) = created.last() {
                    self.selected_source = Some(*last);
                    self.selected_item = None;
                }
                if created.len() > 1 {
                    self.picks.only(super::multi::List::Elements);
                    self.picks.elements.set(created);
                }
            }
        }
    }

    pub(super) fn notice(&mut self, text: String) {
        self.notice = Some((text, std::time::Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_become_elements_and_folders_slideshows() {
        let dir = std::env::temp_dir().join(format!("probs-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<PathBuf> = ["a.JPG", "b.mov", "c.mp3", "notes.txt"]
            .iter()
            .map(|n| dir.join(n))
            .chain([dir.clone()])
            .collect();
        let kinds: Vec<Option<(String, SourceKind)>> =
            paths.iter().map(|p| dropped_element(p)).collect();
        assert!(matches!(&kinds[0], Some((n, SourceKind::Image { .. })) if n == "a"));
        assert!(
            matches!(&kinds[1], Some((n, SourceKind::Video { looping: true, .. })) if n == "b")
        );
        assert!(matches!(&kinds[2], Some((_, SourceKind::Audio { .. }))));
        assert!(kinds[3].is_none(), "not media");
        let folder = dir.file_name().unwrap().to_string_lossy().into_owned();
        // The folder, which the engine turns into a followed folder.
        assert!(matches!(
            &kinds[4],
            Some((n, SourceKind::Slideshow(show))) if *n == folder && matches!(
                show.slides.as_slice(),
                [slide] if matches!(
                    &slide.content,
                    probs_core::slideshow::SlideContent::Folder { folder } if *folder == dir
                )
            )
        ));
        let screen = ScreenId::new();
        let scene = SceneId::new();
        let (commands, skipped) = drop_commands(&paths, DropTarget::Scene(screen, scene));
        assert_eq!((commands.len(), skipped), (4, 1));
        assert!(
            commands
                .iter()
                .all(|c| matches!(c, Command::ItemCreate { .. }))
        );
        // On a slide: no slideshow (the folder is skipped).
        let slide = DropTarget::Slide(SourceId::new(), SlideId::new());
        let (commands, skipped) = drop_commands(&paths, slide);
        assert_eq!((commands.len(), skipped), (3, 2));
        assert!(
            commands
                .iter()
                .all(|c| matches!(c, Command::SlideshowItemCreate { .. }))
        );
        let (commands, _) = drop_commands(&paths, DropTarget::Library);
        assert!(
            commands
                .iter()
                .all(|c| matches!(c, Command::SourceCreate { .. }))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
