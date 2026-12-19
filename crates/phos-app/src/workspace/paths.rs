//! File paths between Macs (FB-42): the "Missing files" window that opens
//! when a project's files aren't on this Mac, and File → Replace File
//! Paths…. Both change paths with `project.replace_paths`, one undo step.
//! A file that is often missing on purpose can be ignored on this Mac
//! (FB-60).

use std::path::{Path, PathBuf};

use egui::{Align2, Margin, RichText};
use phos_core::Snapshot;
use phos_core::command::Command;
use phos_core::paths::{MissingPath, closest_existing_folder, missing_paths, replacements};

use super::Workspace;
use crate::i18n::{t, tf};
use crate::theme::palette;

/// File → Replace File Paths…: the two folders being typed or chosen.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReplacePaths {
    from: String,
    to: String,
}

/// A missing path's name and the folder it was in, each cut off to its
/// width, with the whole path once as the tooltip (FB-60). Used by the
/// Missing files window and Settings → Media.
pub(crate) fn path_labels(ui: &mut egui::Ui, path: &Path, name_width: f32, folder_width: f32) {
    let whole = path.display().to_string();
    let name = path
        .file_name()
        .map_or_else(|| whole.clone(), |n| n.to_string_lossy().into_owned());
    let folder = path
        .parent()
        .and_then(Path::file_name)
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    for (text, width) in [
        (RichText::new(name), name_width),
        (RichText::new(folder).color(palette::TEXT_DIM), folder_width),
    ] {
        ui.allocate_ui_with_layout(
            egui::vec2(width, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(width);
                // The label's own tooltip when cut off would show the path
                // a second time.
                ui.add(
                    egui::Label::new(text)
                        .truncate()
                        .show_tooltip_when_elided(false),
                )
                .on_hover_text(&whole);
            },
        );
    }
}

/// What a click in the Missing files window asks for.
enum Fix {
    /// The missing path was found here.
    Found(MissingPath, PathBuf),
    /// Don't warn about it again on this Mac.
    Ignore(PathBuf),
}

impl Workspace {
    /// Looks for the project's missing files; when there are any that
    /// aren't ignored on this Mac, the Missing files window opens. Called
    /// after a project opens.
    pub(crate) fn check_missing_files(&mut self) {
        let snap = self.engine().snapshot();
        let ignored = &self.prefs.ignored_missing;
        let missing: Vec<MissingPath> = missing_paths(&snap.project, Path::exists)
            .into_iter()
            .filter(|m| !ignored.contains(&m.path))
            .collect();
        self.missing_files = (!missing.is_empty()).then_some(missing);
    }

    pub(crate) fn open_replace_paths(&mut self) {
        let from = self
            .missing_files
            .as_ref()
            .and_then(|m| m.first())
            .and_then(|m| {
                if m.folder {
                    Some(m.path.as_path())
                } else {
                    m.path.parent()
                }
            })
            .map(|folder| folder.display().to_string())
            .unwrap_or_default();
        self.replace_paths = Some(ReplacePaths {
            from,
            to: String::new(),
        });
    }

    /// The Missing files window with these files, for the UI snapshots.
    #[cfg(test)]
    pub(crate) fn show_missing_for_test(&mut self, missing: Vec<MissingPath>) {
        self.missing_files = Some(missing);
    }

    /// Replace File Paths… filled in (the Missing files window closed), for
    /// the UI snapshots.
    #[cfg(test)]
    pub(crate) fn show_replace_paths_for_test(&mut self, from: &str, to: &str) {
        self.missing_files = None;
        self.replace_paths = Some(ReplacePaths {
            from: from.to_owned(),
            to: to.to_owned(),
        });
    }

    /// Replace File Paths… closed, for the UI snapshots.
    #[cfg(test)]
    pub(crate) fn close_replace_paths_for_test(&mut self) {
        self.replace_paths = None;
    }

    /// Both windows, while open.
    pub(super) fn paths_windows(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        self.missing_window(ctx);
        self.replace_window(ctx, snap);
    }

    /// The files that aren't on this Mac, a row each (FB-60): the name and
    /// the folder it was in, Replace… and Ignore. Replace… opens Finder
    /// where the file was (or as near as this Mac has); the file picked
    /// fixes it and, when the old and new places end alike
    /// (".../Dropbox/Media/Logos"), every other missing file found under
    /// the new place too.
    fn missing_window(&mut self, ctx: &egui::Context) {
        let Some(missing) = self.missing_files.clone() else {
            return;
        };
        let mut open = true;
        let mut fix: Option<Fix> = None;
        let mut replace_all = false;
        egui::Window::new(t("missing-title"))
            .id(egui::Id::unique("missing-files"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(palette::BG_APP)
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.set_width(600.0);
                ui.label(if missing.len() == 1 {
                    t("missing-intro-one").to_owned()
                } else {
                    tf("missing-intro", &[("count", &missing.len())])
                });
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for each in &missing {
                            ui.horizontal(|ui| {
                                path_labels(ui, &each.path, 250.0, 150.0);
                                if ui.button(t("missing-replace")).clicked() {
                                    let name = each.path.file_name().map_or_else(
                                        || each.path.display().to_string(),
                                        |n| n.to_string_lossy().into_owned(),
                                    );
                                    let mut dialog = rfd::FileDialog::new()
                                        .set_title(tf("missing-replace-title", &[("file", &name)]));
                                    if let Some(start) =
                                        closest_existing_folder(&each.path, Path::exists)
                                    {
                                        dialog = dialog.set_directory(start);
                                    }
                                    let picked = if each.folder {
                                        dialog.pick_folder()
                                    } else {
                                        dialog.pick_file()
                                    };
                                    if let Some(found) = picked {
                                        fix = Some(Fix::Found(each.clone(), found));
                                    }
                                }
                                if ui
                                    .button(t("missing-ignore"))
                                    .on_hover_text(t("missing-ignore-hint"))
                                    .clicked()
                                {
                                    fix = Some(Fix::Ignore(each.path.clone()));
                                }
                            });
                        }
                    });
                ui.add_space(10.0);
                ui.label(RichText::new(t("missing-hint")).color(palette::TEXT_DIM));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(t("replace-paths-menu")).clicked() {
                        replace_all = true;
                    }
                    if ui.button(t("missing-later")).clicked() {
                        self.missing_files = None;
                    }
                });
            });
        match fix {
            Some(Fix::Found(missing, found)) => {
                // The file itself, its folder, then widened to its
                // neighbours: only paths that are missing and found at the
                // new place change. One undo step.
                let commands = replacements(&missing, &found)
                    .into_iter()
                    .map(|(from, to)| Command::ProjectReplacePaths {
                        from,
                        to,
                        only_found: true,
                    })
                    .collect();
                if let Some(reply) = self.run(Command::Batch { commands }) {
                    let found: usize = reply.replies.iter().filter_map(|r| r.changed).sum();
                    let text = if found == 1 {
                        t("missing-found-one").to_owned()
                    } else {
                        tf("missing-found", &[("count", &found)])
                    };
                    self.notice = Some((text, std::time::Instant::now()));
                }
                self.check_missing_files();
            }
            Some(Fix::Ignore(path)) => {
                self.ignore_missing(path);
            }
            None => {}
        }
        if replace_all {
            self.open_replace_paths();
        }
        if !open {
            self.missing_files = None;
        }
    }

    /// Doesn't warn about `path` again on this Mac, for any project
    /// (FB-60): remembered at once, and its row goes.
    fn ignore_missing(&mut self, path: PathBuf) {
        if let Some(missing) = &mut self.missing_files {
            missing.retain(|m| m.path != path);
            if missing.is_empty() {
                self.missing_files = None;
            }
        }
        self.prefs.ignored_missing.insert(path);
        self.prefs.save();
    }

    /// From and to (typed or chosen), how many paths would change, and
    /// Replace.
    fn replace_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(mut state) = self.replace_paths.clone() else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new(t("replace-paths-title"))
            .id(egui::Id::unique("replace-paths"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(palette::BG_APP)
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.label(RichText::new(t("replace-paths-hint")).color(palette::TEXT_DIM));
                ui.add_space(8.0);
                for (label, text) in [
                    (t("replace-paths-from"), &mut state.from),
                    (t("replace-paths-to"), &mut state.to),
                ] {
                    ui.horizontal(|ui| {
                        ui.add_sized([44.0, 20.0], egui::Label::new(label));
                        ui.add_sized(
                            [400.0, 22.0],
                            egui::TextEdit::singleline(text).font(egui::TextStyle::Monospace),
                        );
                        if ui.button(t("media-folder-choose")).clicked()
                            && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        {
                            *text = folder.display().to_string();
                        }
                    });
                }
                ui.add_space(8.0);
                let from = PathBuf::from(state.from.trim());
                let to = PathBuf::from(state.to.trim());
                let count = if from.is_absolute() {
                    snap.project.count_paths_under(&from)
                } else {
                    0
                };
                let ready = count > 0 && to.is_absolute() && from != to;
                ui.label(if from.is_absolute() {
                    tf("replace-paths-count", &[("count", &count.to_string())])
                } else {
                    t("replace-paths-whole").to_owned()
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(ready, egui::Button::new(t("replace-paths-apply")))
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button(t("cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        if apply {
            if let Some(reply) = self.run(Command::ProjectReplacePaths {
                from: PathBuf::from(state.from.trim()),
                to: PathBuf::from(state.to.trim()),
                only_found: false,
            }) {
                let changed = reply.changed.unwrap_or(0).to_string();
                self.notice = Some((
                    tf("replace-paths-done", &[("count", &changed)]),
                    std::time::Instant::now(),
                ));
            }
            if self.missing_files.is_some() {
                self.check_missing_files();
            }
            open = false;
        }
        self.replace_paths = (open && !cancel).then_some(state);
    }
}
