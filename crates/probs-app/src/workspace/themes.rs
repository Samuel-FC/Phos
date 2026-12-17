//! Themes and scene actions (FB-20): the theme menu in the toolbar, the
//! Themes tab, the Themes window, an element's file per theme in the
//! Inspector, and a scene's ACTIONS under its layers.

use egui::{Align, Layout, RichText, vec2};
use probs_core::Snapshot;
use probs_core::command::{Command, Ref};
use probs_core::ids::{SceneId, ThemeId};
use probs_core::model::{Project, SceneAction, Source, SourceKind, TimerOp};

use super::{FileKind, Workspace, pick_media, status_warning};
use crate::i18n::{t, tf};
use crate::kit::{self, IconLook};
use crate::symbols::Sym;
use crate::theme::palette;

/// The Themes window's state.
#[derive(Default)]
pub(super) struct ThemesView {
    pub(super) open: bool,
    new_name: String,
    /// A theme being renamed, and its name as typed.
    renaming: Option<(ThemeId, String)>,
}

/// Every theme in menu order, the default one first.
fn all_themes(project: &Project) -> Vec<(ThemeId, String)> {
    std::iter::once((ThemeId::DEFAULT, t("theme-default").to_owned()))
        .chain(project.themes.iter().map(|th| (th.id, th.name.clone())))
        .collect()
}

fn theme_name(project: &Project, id: ThemeId) -> String {
    if id.is_default() {
        return t("theme-default").to_owned();
    }
    project
        .theme(id)
        .map_or_else(|| t("theme-default").to_owned(), |th| th.name.clone())
}

impl Workspace {
    /// "Theme: Sermon ▾" in the toolbar: the theme on air, switched here.
    pub(super) fn theme_picker(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        look: crate::kit::IconLook,
    ) {
        let on_air = theme_name(&snap.project, snap.live.theme);
        let hint = format!(
            "{}\n{}",
            tf("theme-picker", &[("theme", &on_air)]),
            t("theme-picker-hint")
        );
        crate::kit::icon_menu(ui, crate::symbols::Sym::Theme, &hint, look, |ui| {
            for (id, name) in all_themes(&snap.project) {
                if ui.radio(snap.live.theme == id, name).clicked() {
                    ui.close();
                    self.run(Command::ThemeSet {
                        theme: Ref::from(id),
                    });
                }
            }
            ui.separator();
            if ui.button(t("themes-manage")).clicked() {
                ui.close();
                self.themes.open = true;
            }
        });
    }

    /// The Themes tab: a button per theme, the one on air lit.
    pub(super) fn themes_tab(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("tab-themes")).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("themes-manage")).clicked() {
                    self.themes.open = true;
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (id, name) in all_themes(&snap.project) {
                let on_air = snap.live.theme == id;
                let text = RichText::new(name).size(15.0);
                let button = if on_air {
                    egui::Button::new(text.color(palette::accent()).strong())
                        .fill(palette::accent_bg())
                        .stroke(egui::Stroke::new(1.5, palette::accent()))
                } else {
                    egui::Button::new(text).fill(palette::BG_RAISED)
                }
                .min_size(vec2(140.0, 48.0));
                if ui.add(button).clicked() && !on_air {
                    self.run(Command::ThemeSet {
                        theme: Ref::from(id),
                    });
                }
            }
        });
        if snap.project.themes.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(t("themes-empty")).color(palette::TEXT_DIM));
        }
    }

    /// The Themes window: add, rename, order and delete themes.
    pub(super) fn themes_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if !self.themes.open {
            return;
        }
        let mut open = true;
        egui::Window::new(t("themes-title"))
            .id(egui::Id::unique("themes-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .show(ctx, |ui| self.themes_window_ui(ui, snap));
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.themes.open = false;
            self.themes.renaming = None;
        }
    }

    fn themes_window_ui(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let project = &snap.project;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("theme-default")).color(palette::TEXT_DIM))
                .on_hover_text(t("theme-default-hint"));
        });
        let count = project.themes.len();
        for (index, theme) in project.themes.iter().enumerate() {
            ui.horizontal(|ui| {
                let renaming = self
                    .themes
                    .renaming
                    .as_mut()
                    .filter(|(id, _)| *id == theme.id);
                match renaming {
                    Some((_, name)) => {
                        let edit = ui.add(egui::TextEdit::singleline(name).desired_width(180.0));
                        // FB-39: Return saves (as does clicking elsewhere).
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if !enter && !edit.lost_focus() {
                            edit.request_focus();
                        }
                        if enter || edit.lost_focus() {
                            let name = name.clone();
                            self.themes.renaming = None;
                            if name.trim() != theme.name {
                                self.run(Command::ThemeRename {
                                    theme: Ref::from(theme.id),
                                    name,
                                });
                            }
                        }
                    }
                    None => {
                        let label = ui
                            .add(egui::Label::new(&theme.name).sense(egui::Sense::click()))
                            .on_hover_text(t("theme-rename-hint"));
                        if label.double_clicked() {
                            self.themes.renaming = Some((theme.id, theme.name.clone()));
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button("×")
                        .on_hover_text(t("theme-delete-hint"))
                        .clicked()
                    {
                        self.run(Command::ThemeDelete {
                            theme: Ref::from(theme.id),
                        });
                    }
                    let down = ui.add_enabled(index + 1 < count, egui::Button::new("↓").small());
                    if down.clicked() {
                        self.run(Command::ThemeMove {
                            theme: Ref::from(theme.id),
                            index: index + 1,
                        });
                    }
                    let up = ui.add_enabled(index > 0, egui::Button::new("↑").small());
                    if up.clicked() {
                        self.run(Command::ThemeMove {
                            theme: Ref::from(theme.id),
                            index: index - 1,
                        });
                    }
                });
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.themes.new_name)
                    .hint_text(t("theme-new"))
                    .desired_width(220.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let name = self.themes.new_name.trim().to_owned();
            let add = ui.add_enabled(!name.is_empty(), egui::Button::new(t("theme-add")));
            if (add.clicked() || enter) && !name.is_empty() {
                self.run(Command::ThemeCreate { name });
                self.themes.new_name.clear();
            }
        });
    }

    /// Inspector → PER THEME, a foldable section (FB-56): the themes the
    /// element shows on (FB-25), and behind "Own file per theme" an
    /// image's, video's or slideshow's file per theme (FB-20).
    pub(super) fn theme_files(&mut self, ui: &mut egui::Ui, project: &Project, source: &Source) {
        if project.themes.is_empty() {
            return;
        }
        kit::section(ui, "per-theme", t("theme-files"), false, |ui| {
            self.shown_on_themes(ui, project, source);
            if source.kind.themeable() {
                self.own_theme_files(ui, project, source);
            }
        });
    }

    /// The "Own file per theme" tick and, while ticked, a file per theme.
    /// Unticking takes the files away again, in one undo step.
    fn own_theme_files(&mut self, ui: &mut egui::Ui, project: &Project, source: &Source) {
        let ticked_id = egui::Id::unique(("own-theme-files", source.id));
        let ticked = ui.data(|d| d.get_temp::<bool>(ticked_id).unwrap_or(false));
        let mut on = ticked || !source.theme_files.is_empty();
        if ui
            .checkbox(&mut on, t("theme-own-files"))
            .on_hover_text(t("theme-files-hint"))
            .changed()
        {
            ui.data_mut(|d| d.insert_temp(ticked_id, on));
            if !on {
                let clear = source
                    .theme_files
                    .keys()
                    .map(|theme| Command::SourceSetThemeFile {
                        source: Ref::from(source.id),
                        theme: Ref::from(*theme),
                        path: None,
                    })
                    .collect();
                self.run_batch(clear);
            }
        }
        if !on {
            return;
        }
        for theme in &project.themes {
            let file = source.theme_files.get(&theme.id);
            kit::row(ui, None, &theme.name, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let picked = match file {
                    Some(path) => {
                        let name = path.file_name().map_or_else(
                            || path.display().to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        ui.add(egui::Label::new(name).truncate())
                            .on_hover_text(path.display().to_string());
                        if let Some(warning) = self.media_status.get(path).and_then(status_warning)
                        {
                            kit::icon(ui, Sym::Warning, 12.0, palette::WARN).on_hover_text(warning);
                        }
                        true
                    }
                    None => {
                        ui.label(RichText::new(t("theme-own-file")).color(palette::TEXT_DIM));
                        false
                    }
                };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let look = IconLook {
                        size: egui::vec2(22.0, 20.0),
                        ..IconLook::default()
                    };
                    if picked
                        && kit::icon_button_with(ui, Sym::Close, t("theme-remove-file-hint"), look)
                            .clicked()
                    {
                        self.run(Command::SourceSetThemeFile {
                            source: Ref::from(source.id),
                            theme: Ref::from(theme.id),
                            path: None,
                        });
                    }
                    let choose = if picked {
                        t("change-file")
                    } else {
                        t("theme-choose")
                    };
                    if kit::icon_button_with(ui, Sym::Folder, choose, look).clicked()
                        && let Some(path) = pick_theme_file(&source.kind)
                    {
                        self.run(Command::SourceSetThemeFile {
                            source: Ref::from(source.id),
                            theme: Ref::from(theme.id),
                            path: Some(path),
                        });
                    }
                });
            });
        }
    }

    /// "All themes" (on by default); off, a tick per theme (FB-25).
    fn shown_on_themes(&mut self, ui: &mut egui::Ui, project: &Project, source: &Source) {
        let every: Vec<(ThemeId, &str)> = std::iter::once((ThemeId::DEFAULT, t("theme-default")))
            .chain(project.themes.iter().map(|th| (th.id, th.name.as_str())))
            .collect();
        let set = |themes: Option<Vec<ThemeId>>| Command::SourceSetThemes {
            source: Ref::from(source.id),
            themes: themes.map(|ids| ids.into_iter().map(Ref::from).collect()),
        };
        let mut all = source.themes.is_none();
        if ui
            .checkbox(&mut all, t("theme-visible-all"))
            .on_hover_text(t("theme-visible-all-hint"))
            .changed()
        {
            // Off: start from every theme ticked, then untick.
            let themes = (!all).then(|| every.iter().map(|(id, _)| *id).collect());
            self.run(set(themes));
        }
        let Some(shown) = &source.themes else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            for (id, name) in &every {
                let mut on = shown.contains(id);
                if ui.checkbox(&mut on, *name).changed() {
                    let themes = every
                        .iter()
                        .map(|(i, _)| *i)
                        .filter(|i| if i == id { on } else { shown.contains(i) })
                        .collect();
                    self.run(set(Some(themes)));
                }
            }
        });
        if shown.is_empty() {
            ui.label(
                RichText::new(t("theme-visible-none"))
                    .small()
                    .color(palette::WARN),
            );
        }
        ui.add_space(4.0);
    }

    /// ACTIONS under a scene's layers: run when the scene goes on air.
    pub(super) fn scene_actions(&mut self, ui: &mut egui::Ui, snap: &Snapshot, scene: SceneId) {
        let project = &snap.project;
        let Some(def) = project.scene(scene) else {
            return;
        };
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("actions")).small().color(palette::TEXT_DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new("+").strong(), |ui| {
                    self.add_action_menu(ui, project, scene);
                })
                .response
                .on_hover_text(t("add-action-hint"));
            });
        });
        // Two lines each, as the column can be narrow: what it is, then
        // its pickers at full width.
        for (index, action) in def.actions.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui
                    .small_button("×")
                    .on_hover_text(t("action-remove-hint"))
                    .clicked()
                {
                    self.run(Command::SceneRemoveAction {
                        scene: Ref::from(scene),
                        index,
                    });
                }
                let kind = match action {
                    SceneAction::SetTheme { .. } => t("action-set-theme"),
                    SceneAction::Timer { .. } => t("action-timer"),
                };
                ui.label(RichText::new(kind).small().color(palette::TEXT_DIM));
            });
            let changed = ui
                .horizontal(|ui| action_row(ui, project, (scene, index), *action))
                .inner;
            if let Some(action) = changed {
                self.run(Command::SceneUpdateAction {
                    scene: Ref::from(scene),
                    index,
                    action,
                });
            }
        }
    }

    fn add_action_menu(&mut self, ui: &mut egui::Ui, project: &Project, scene: SceneId) {
        let mut added = None;
        ui.menu_button(t("action-set-theme"), |ui| {
            for (id, name) in all_themes(project) {
                if ui.button(name).clicked() {
                    added = Some(SceneAction::SetTheme { theme: id });
                }
            }
            ui.separator();
            if ui.button(t("themes-manage")).clicked() {
                ui.close();
                self.themes.open = true;
            }
        });
        ui.menu_button(t("action-timer"), |ui| {
            if project.timers.is_empty() {
                ui.label(RichText::new(t("actions-no-timers")).color(palette::TEXT_DIM));
            }
            for timer in super::timers_by_name(project) {
                ui.menu_button(&timer.name, |ui| {
                    for op in [TimerOp::Start, TimerOp::Stop, TimerOp::Reset, TimerOp::Set] {
                        if ui.button(op_label(op)).clicked() {
                            added = Some(SceneAction::Timer {
                                timer: timer.id,
                                op,
                                seconds: 300,
                            });
                        }
                    }
                });
            }
        });
        if let Some(action) = added {
            ui.close();
            self.run(Command::SceneAddAction {
                scene: Ref::from(scene),
                action,
                index: None,
            });
        }
    }
}

fn op_label(op: TimerOp) -> &'static str {
    match op {
        TimerOp::Start => t("timer-op-start"),
        TimerOp::Stop => t("timer-op-stop"),
        TimerOp::Reset => t("timer-op-reset"),
        TimerOp::Set => t("timer-op-set"),
    }
}

/// One action's row; returns the action as edited.
fn action_row(
    ui: &mut egui::Ui,
    project: &Project,
    key: (SceneId, usize),
    action: SceneAction,
) -> Option<SceneAction> {
    let mut edited = action;
    // A combo box is its width plus padding and the arrow.
    let spacing = ui.spacing();
    let chrome = spacing.button_padding.x * 2.0 + spacing.icon_width + spacing.icon_spacing;
    let room = (ui.available_width() - chrome).max(60.0);
    match &mut edited {
        SceneAction::SetTheme { theme } => {
            egui::ComboBox::from_id_salt(("action-theme", key))
                .selected_text(theme_name(project, *theme))
                .width(room)
                .truncate()
                .show_ui(ui, |ui| {
                    for (id, name) in all_themes(project) {
                        ui.selectable_value(theme, id, name);
                    }
                });
        }
        SceneAction::Timer { timer, op, seconds } => {
            let name = project
                .timers
                .get(timer)
                .map_or_else(|| "?".to_owned(), |d| d.name.clone());
            egui::ComboBox::from_id_salt(("action-timer", key))
                .selected_text(name)
                .width((room - chrome - spacing_x(ui)) * 0.55)
                .truncate()
                .show_ui(ui, |ui| {
                    for def in super::timers_by_name(project) {
                        ui.selectable_value(timer, def.id, &def.name);
                    }
                });
            egui::ComboBox::from_id_salt(("action-op", key))
                .selected_text(op_label(*op))
                .width((room - chrome - spacing_x(ui)) * 0.45)
                .truncate()
                .show_ui(ui, |ui| {
                    for choice in [TimerOp::Start, TimerOp::Stop, TimerOp::Reset, TimerOp::Set] {
                        ui.selectable_value(op, choice, op_label(choice));
                    }
                });
            if *op == TimerOp::Set {
                let mut minutes = *seconds as f64 / 60.0;
                let drag = egui::DragValue::new(&mut minutes)
                    .range(0.0..=600.0)
                    .speed(0.25)
                    .suffix(" min");
                if ui.add(drag).changed() {
                    *seconds = (minutes * 60.0).round() as i64;
                }
            }
        }
    }
    (edited != action).then_some(edited)
}

fn spacing_x(ui: &egui::Ui) -> f32 {
    ui.spacing().item_spacing.x
}

/// A file for a theme (images and videos only: themes change nothing on a
/// slideshow, FB-10).
fn pick_theme_file(kind: &SourceKind) -> Option<std::path::PathBuf> {
    FileKind::of(kind).and_then(|(_, kind)| pick_media(kind))
}
