//! File paths between Macs (FB-42): the "Missing files" window that opens
//! when a project's files aren't on this Mac, and File → Replace File
//! Paths…. Both change paths with `project.replace_paths`, one undo step.

use std::path::{Path, PathBuf};

use egui::{Align2, Margin, RichText};
use probs_core::Snapshot;
use probs_core::command::Command;
use probs_core::paths::{MissingFolder, missing_folders, widen};

use super::Workspace;
use crate::i18n::{t, tf};
use crate::theme::palette;

/// File → Replace File Paths…: the two folders being typed or chosen.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReplacePaths {
    from: String,
    to: String,
}

impl Workspace {
    /// Looks for the project's missing files; when there are any, the
    /// Missing files window opens. Called after a project opens.
    pub(crate) fn check_missing_files(&mut self) {
        let snap = self.engine().snapshot();
        let missing = missing_folders(&snap.project, Path::exists);
        self.missing_files = (!missing.is_empty()).then_some(missing);
    }

    pub(crate) fn open_replace_paths(&mut self) {
        let from = self
            .missing_files
            .as_ref()
            .and_then(|m| m.first())
            .map(|m| m.folder.display().to_string())
            .unwrap_or_default();
        self.replace_paths = Some(ReplacePaths {
            from,
            to: String::new(),
        });
    }

    /// The Missing files window with these folders, for the UI snapshots.
    #[cfg(test)]
    pub(crate) fn show_missing_for_test(&mut self, folders: Vec<MissingFolder>) {
        self.missing_files = Some(folders);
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

    /// Both windows, while open.
    pub(super) fn paths_windows(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        self.missing_window(ctx);
        self.replace_window(ctx, snap);
    }

    /// The folders of the files that aren't on this Mac, each with how many
    /// are missing and Locate…: the folder's new place fixes it and, when
    /// the old and new places end alike (".../Dropbox/Media/Logos"), every
    /// other missing file found under the new place too.
    fn missing_window(&mut self, ctx: &egui::Context) {
        let Some(folders) = self.missing_files.clone() else {
            return;
        };
        let mut open = true;
        let mut located: Option<(PathBuf, PathBuf)> = None;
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
                ui.set_width(620.0);
                let total: usize = folders.iter().map(|f| f.missing).sum();
                ui.label(tf("missing-intro", &[("count", &total.to_string())]));
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for MissingFolder { folder, missing } in &folders {
                            ui.horizontal(|ui| {
                                let shown = folder.display().to_string();
                                ui.allocate_ui_with_layout(
                                    egui::vec2(430.0, 20.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.set_width(430.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&shown).monospace().size(12.0),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&shown);
                                    },
                                );
                                ui.label(
                                    RichText::new(tf(
                                        "missing-count",
                                        &[("count", &missing.to_string())],
                                    ))
                                    .color(palette::WARN),
                                );
                                if ui.button(t("missing-locate")).clicked()
                                    && let Some(found) = rfd::FileDialog::new()
                                        .set_title(tf(
                                            "missing-locate-title",
                                            &[("folder", &shown)],
                                        ))
                                        .pick_folder()
                                {
                                    located = Some((folder.clone(), found));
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
        if let Some((from, to)) = located {
            // The folder itself, then widened to its neighbours: only files
            // that are missing and found at the new place change. One undo
            // step.
            let (wide_from, wide_to) = widen(&from, &to);
            let commands = [(from, to), (wide_from, wide_to)]
                .into_iter()
                .map(|(from, to)| Command::ProjectReplacePaths {
                    from,
                    to,
                    only_found: true,
                })
                .collect();
            if let Some(reply) = self.run(Command::Batch { commands }) {
                let found: usize = reply.replies.iter().filter_map(|r| r.changed).sum();
                self.notice = Some((
                    tf("missing-found", &[("count", &found.to_string())]),
                    std::time::Instant::now(),
                ));
            }
            self.check_missing_files();
        }
        if replace_all {
            self.open_replace_paths();
        }
        if !open {
            self.missing_files = None;
        }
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
