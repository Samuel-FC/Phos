//! The Bible dock (M5-05): the project's Bible playlist (FB-13), + Passage
//! (a reference or a word search), a click on a verse; the gear's settings
//! (translation, slides) and the translations window with import
//! (M5-01/02).
//!
//! The tab reads this Mac's Bible library directly (previews, search, the
//! translation list); everything that changes something is a command.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::{Align, Layout, RichText, Sense, vec2};
use phos_bible::{Bibles, SearchHit};
use phos_core::bible::{BibleLibrary, BibleText, RefStyle, Split, Translation};
use phos_core::ids::EntryId;
use phos_core::{Command, Origin, Snapshot};

use super::Workspace;
use super::lyrics::{TileState, slide_tile};
use super::multi::List;
use super::screen_header::{Icon, icon_button};
use crate::i18n::{t, tf};
use crate::theme::palette;

/// The most search results shown.
const HITS: usize = 200;
const DEFAULT_COMBINE: u32 = 200;

/// What a reference preview was made for (reference, translation, library
/// revision), and what it found: the passage's title, or why not.
type Preview = ((String, String, u64), Result<String, String>);

/// The Bible tab's view state.
pub(super) struct BibleView {
    reference: String,
    /// The preview of `reference`: what it was made for (reference,
    /// translation, library revision) and its result (title or error).
    preview: Option<Preview>,
    search: String,
    searched: Option<(String, String, u64)>,
    hits: Vec<SearchHit>,
    combine: u32,
    translations: Vec<Translation>,
    listed: Option<u64>,
    manage: bool,
    import: Option<Import>,
    delete: Option<Translation>,
    /// The + Passage window is open (FB-13), and its reference field
    /// takes the keyboard next frame.
    adding: bool,
    focus_reference: bool,
    /// The gear's Bible Settings window is open.
    settings_open: bool,
}

/// A passage playlist entry being dragged (FB-13).
#[derive(Clone, Copy)]
struct PassageDrag(EntryId);

impl Default for BibleView {
    fn default() -> Self {
        Self {
            reference: String::new(),
            preview: None,
            search: String::new(),
            searched: None,
            hits: Vec::new(),
            combine: DEFAULT_COMBINE,
            translations: Vec::new(),
            listed: None,
            manage: false,
            import: None,
            delete: None,
            adding: false,
            focus_reference: false,
            settings_open: false,
        }
    }
}

/// Importing a translation: reading the files, then the form, then adding.
enum Import {
    Reading(Receiver<Result<BibleText, String>>),
    Form(Box<ImportForm>),
    Adding(Receiver<Result<String, String>>),
}

struct ImportForm {
    bible: BibleText,
    name: String,
    abbrev: String,
    language: String,
    error: Option<String>,
}

impl Workspace {
    pub(super) fn bible_tab(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        self.poll_bible_import(ui.ctx());
        self.list_translations(snap);
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(250.0, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(250.0);
                self.passage_playlist(ui, snap);
            });
            ui.separator();
            let middle = (ui.available_width() - 250.0).max(220.0);
            ui.allocate_ui_with_layout(vec2(middle, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(middle);
                self.verse_grid(ui, snap);
            });
            ui.separator();
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), height),
                Layout::top_down(Align::Min),
                |ui| self.bible_on_air(ui, snap),
            );
        });
    }

    fn list_translations(&mut self, snap: &Snapshot) {
        let Some(bibles) = &self.bibles else { return };
        if self.bible.listed == Some(snap.library_revision) {
            return;
        }
        match bibles.translations() {
            Ok(list) => self.bible.translations = list,
            Err(e) => self.notice = Some((e, Instant::now())),
        }
        self.bible.listed = Some(snap.library_revision);
    }

    /// The translation the tab works in: the one on air or used last.
    pub(super) fn translation(&self, snap: &Snapshot) -> Option<String> {
        let known = |a: &String| self.bible.translations.iter().any(|t| t.abbrev == *a);
        snap.live
            .bible
            .translation
            .clone()
            .filter(known)
            .or_else(|| self.prefs.bible_translation.clone().filter(known))
            .or_else(|| self.bible.translations.first().map(|t| t.abbrev.clone()))
    }

    /// The project's Bible playlist (FB-13): click selects, drag reorders,
    /// right-click removes; + Passage adds, the gear holds the settings.
    fn passage_playlist(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        if self.bibles.is_none() {
            ui.label(RichText::new(t("bibles-unavailable")).color(palette::WARN));
            return;
        }
        let translation = self.translation(snap).unwrap_or_default();
        let mut import = false;
        ui.horizontal(|ui| {
            super::section(ui, t("playlist"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Gear, self.bible.settings_open)
                    .on_hover_text(t("bible-settings-hint"))
                    .clicked()
                {
                    self.bible.settings_open = !self.bible.settings_open;
                }
                import = icon_button(ui, Icon::Refresh, self.sermon_import.is_some())
                    .on_hover_text(t("import-vertaling-hint"))
                    .clicked();
                ui.label(RichText::new(&translation).small().color(palette::TEXT_DIM))
                    .on_hover_text(t("bible-translation"));
            });
        });
        if import {
            if self.sermon_import.is_some() {
                self.sermon_import = None;
            } else {
                self.open_sermon_import(ui.ctx());
            }
        }
        let entries = &snap.project.playlists.passages;
        let current = snap.live.bible.entry;
        let translations: Vec<(String, String)> = self
            .bible
            .translations
            .iter()
            .map(|t| (t.abbrev.clone(), t.name.clone()))
            .collect();
        let list_height = (ui.available_height() - 30.0).max(40.0);
        egui::ScrollArea::vertical()
            .id_salt("passage-playlist")
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if entries.is_empty() {
                    ui.label(
                        RichText::new(t("playlist-passages-empty"))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                }
                let order: Vec<EntryId> = entries.iter().map(|e| e.id).collect();
                for (index, entry) in entries.iter().enumerate() {
                    let picked =
                        self.picks.passages.many() && self.picks.passages.contains(entry.id);
                    // A passage with its own translation shows it.
                    let mut button =
                        egui::Button::selectable(current == Some(entry.id) || picked, &entry.title)
                            .truncate()
                            // The whole row, as in the song playlist (FB-68).
                            .min_size(vec2(ui.available_width(), 0.0));
                    button = match &entry.translation {
                        Some(own) => {
                            button.right_text(RichText::new(own).small().color(palette::TEXT_DIM))
                        }
                        None => button.right_text(""),
                    };
                    let response = ui
                        .add(button)
                        .interact(Sense::drag())
                        .on_hover_text(&entry.title);
                    // Shift and ⌘ pick entries (FB-18); a plain click selects.
                    if response.clicked() {
                        let modifiers = ui.input(|i| i.modifiers);
                        self.picks.only(List::Passages);
                        if self.picks.passages.click(entry.id, &order, modifiers) {
                            self.run(Command::PlaylistSelect { entry: entry.id });
                        }
                    }
                    response.dnd_set_drag_payload(PassageDrag(entry.id));
                    if let Some(below) = super::drop_target::<PassageDrag>(ui, &response)
                        && let Some(dragged) = response.dnd_release_payload::<PassageDrag>()
                        && let Some(from) = entries.iter().position(|e| e.id == dragged.0)
                    {
                        if self.picks.passages.many() && self.picks.passages.contains(dragged.0) {
                            self.drop_entries(List::Passages, &order, entry.id, below);
                        } else {
                            self.run(Command::PlaylistMove {
                                entry: dragged.0,
                                index: super::drop_index(from, index, below),
                            });
                        }
                    }
                    if picked {
                        response.context_menu(|ui| self.playlist_menu(ui, List::Passages, &order));
                        continue;
                    }
                    response.context_menu(|ui| {
                        // Its own translation, or the one in Bible Settings.
                        ui.menu_button(t("passage-translation"), |ui| {
                            let mut chosen = entry.translation.clone();
                            ui.radio_value(
                                &mut chosen,
                                None,
                                tf(
                                    "passage-translation-settings",
                                    &[("translation", &translation)],
                                ),
                            );
                            ui.separator();
                            for (abbrev, name) in &translations {
                                ui.radio_value(
                                    &mut chosen,
                                    Some(abbrev.clone()),
                                    format!("{abbrev} · {name}"),
                                );
                            }
                            if chosen != entry.translation {
                                ui.close();
                                self.run(Command::PlaylistSetTranslation {
                                    entry: entry.id,
                                    translation: chosen,
                                });
                            }
                        });
                        ui.separator();
                        if ui.button(t("playlist-remove")).clicked() {
                            ui.close();
                            self.run(Command::PlaylistRemove { entry: entry.id });
                        }
                    });
                }
            });
        ui.add_space(4.0);
        if ui.button(t("playlist-add-passage")).clicked() {
            self.bible.adding = true;
            self.bible.focus_reference = true;
        }
    }

    /// Opens + Passage (with a reference typed) and the settings, for the
    /// UI snapshot test.
    #[cfg(test)]
    pub(crate) fn open_bible_windows_for_test(&mut self, reference: &str) {
        self.bible.adding = true;
        self.bible.reference = reference.into();
        self.bible.search = "liefde".into();
        self.bible.settings_open = true;
    }

    #[cfg(test)]
    pub(crate) fn close_bible_windows_for_test(&mut self) {
        self.bible.adding = false;
        self.bible.settings_open = false;
    }

    /// The + Passage window (FB-13): a reference, or words to search for;
    /// Add or + puts the passage at the end of the playlist.
    fn add_passage_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if !self.bible.adding {
            return;
        }
        let mut open = true;
        egui::Window::new(t("bible-add-title"))
            .id(egui::Id::unique("bible-add"))
            .open(&mut open)
            .collapsible(false)
            .default_size([420.0, 460.0])
            .show(ctx, |ui| self.add_passage_ui(ui, snap));
        if !open {
            self.bible.adding = false;
        }
    }

    fn add_passage_ui(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let Some(bibles) = self.bibles.clone() else {
            return;
        };
        let translation = self.translation(snap).unwrap_or_default();
        super::section(ui, t("bible-reference"));
        let key = (
            self.bible.reference.trim().to_owned(),
            translation.clone(),
            snap.library_revision,
        );
        // What the reference finds, as it is typed.
        if !key.0.is_empty() && self.bible.preview.as_ref().is_none_or(|(k, _)| *k != key) {
            let found = bibles.passage(&key.1, &key.0).map(|p| {
                tf(
                    "bible-preview",
                    &[
                        ("reference", &p.title()),
                        ("verses", &p.verses.len().to_string()),
                    ],
                )
            });
            self.bible.preview = Some((key.clone(), found));
        }
        let found = !key.0.is_empty()
            && self
                .bible
                .preview
                .as_ref()
                .is_some_and(|(k, found)| *k == key && found.is_ok());
        let mut add = None;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.bible.reference)
                    .hint_text(t("bible-reference-hint"))
                    .desired_width((ui.available_width() - 56.0).max(80.0)),
            );
            if std::mem::take(&mut self.bible.focus_reference) {
                field.request_focus();
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui
                .add_enabled(found, egui::Button::new(t("bible-add")))
                .clicked()
                || (entered && found)
            {
                add = Some(key.0.clone());
                self.bible.focus_reference = true;
            }
        });
        if !key.0.is_empty()
            && let Some((_, found)) = &self.bible.preview
        {
            let (text, colour) = match found {
                Ok(title) => (title.as_str(), palette::TEXT_DIM),
                Err(e) => (e.as_str(), palette::WARN),
            };
            ui.label(RichText::new(text).small().color(colour));
        }
        ui.add_space(6.0);

        super::section(ui, t("bible-search"));
        ui.add(
            egui::TextEdit::singleline(&mut self.bible.search)
                .hint_text(t("bible-search-hint"))
                .desired_width(f32::INFINITY),
        );
        let key = (
            self.bible.search.trim().to_owned(),
            translation,
            snap.library_revision,
        );
        if self.bible.searched.as_ref() != Some(&key) {
            self.bible.hits = if key.0.chars().count() < 2 {
                Vec::new()
            } else {
                bibles.search(&key.1, &key.0, HITS).unwrap_or_default()
            };
            self.bible.searched = Some(key);
        }
        egui::ScrollArea::vertical()
            .id_salt("bible-hits")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.bible.hits.is_empty() && self.bible.search.trim().chars().count() >= 2 {
                    ui.label(
                        RichText::new(t("bible-no-results"))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                }
                for hit in &self.bible.hits {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("+")
                            .on_hover_text(t("bible-add-hint"))
                            .clicked()
                        {
                            add = Some(hit.reference.clone());
                        }
                        let text: String = hit.text.chars().take(70).collect();
                        let label = RichText::new(format!("{}  {text}", hit.reference)).small();
                        // A click puts the verse in the reference field, to widen it.
                        if ui
                            .add(egui::Button::selectable(false, label).truncate())
                            .on_hover_text(&hit.text)
                            .clicked()
                        {
                            self.bible.reference.clone_from(&hit.reference);
                            self.bible.focus_reference = true;
                        }
                    });
                }
                if self.bible.hits.len() == HITS {
                    ui.label(
                        RichText::new(tf("bible-more", &[("count", &HITS.to_string())]))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                }
            });
        if let Some(reference) = add {
            self.run(Command::PlaylistAddPassage {
                reference,
                index: None,
            });
            self.bible.reference.clear();
        }
    }

    /// The gear's window: the translation, how slides are made, and the
    /// translations themselves.
    fn bible_settings_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if !self.bible.settings_open {
            return;
        }
        let mut open = true;
        egui::Window::new(t("bible-settings"))
            .id(egui::Id::unique("bible-settings"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(300.0)
            .show(ctx, |ui| self.bible_settings_ui(ui, snap));
        if !open {
            self.bible.settings_open = false;
        }
    }

    fn bible_settings_ui(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let translation = self.translation(snap).unwrap_or_default();
        super::section(ui, t("bible-translation"));
        let shown = self
            .bible
            .translations
            .iter()
            .find(|t| t.abbrev == translation)
            .map_or_else(|| t("bible-none").to_owned(), |t| t.name.clone());
        let mut picked = None;
        egui::ComboBox::from_id_salt("bible-translation")
            .selected_text(shown)
            .width(ui.available_width() - 8.0)
            .show_ui(ui, |ui| {
                for tr in &self.bible.translations {
                    let label = format!("{} · {}", tr.abbrev, tr.name);
                    if ui
                        .selectable_label(tr.abbrev == translation, label)
                        .clicked()
                    {
                        picked = Some(tr.abbrev.clone());
                    }
                }
            });
        if let Some(abbrev) = picked {
            self.prefs.bible_translation = Some(abbrev.clone());
            self.run(Command::BibleSetTranslation {
                translation: abbrev,
            });
        }
        ui.add_space(6.0);

        super::section(ui, t("bible-slides"));
        let split = snap.live.bible.split;
        let mut combine = matches!(split, Split::Combine { .. });
        if let Split::Combine { chars } = split {
            self.bible.combine = chars;
        }
        let mut changed = ui
            .radio_value(&mut combine, false, t("bible-one-verse"))
            .changed();
        ui.horizontal(|ui| {
            changed |= ui
                .radio_value(&mut combine, true, t("bible-combine"))
                .changed();
            changed |= ui
                .add_enabled(
                    combine,
                    egui::DragValue::new(&mut self.bible.combine)
                        .range(40..=1000)
                        .speed(5.0)
                        .suffix(format!(" {}", t("bible-chars"))),
                )
                .changed();
        });
        if changed {
            let split = if combine {
                Split::Combine {
                    chars: self.bible.combine,
                }
            } else {
                Split::Verse
            };
            self.run(Command::BibleSetSplit { split });
        }
        ui.add_space(8.0);
        if ui.button(t("bible-translations")).clicked() {
            self.bible.manage = true;
        }
    }

    fn verse_grid(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let bible = &snap.live.bible;
        let Some(passage) = bible.selected.clone() else {
            ui.add_space(16.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(t("bible-pick")).color(palette::TEXT_DIM));
            });
            return;
        };
        // FB-55: no title row above the verses; the playlist names it.
        let slides = passage.slides(bible.split);
        let shown = bible
            .shown
            .as_ref()
            .filter(|s| s.passage == passage && s.split == bible.split)
            .map(|s| (s.position, bible.on_air));
        let short = RefStyle {
            short: true,
            translation: false,
        };
        let colour = palette::accent_bg();
        egui::ScrollArea::vertical()
            .id_salt("verse-grid")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (position, verses) in slides.iter().enumerate() {
                        let state = match shown {
                            Some((p, true)) if p == position => TileState::OnAir,
                            Some((p, false)) if p == position => TileState::Cleared,
                            _ => TileState::Idle,
                        };
                        let response = slide_tile(
                            ui,
                            position + 1,
                            &passage.reference(*verses, short),
                            colour,
                            &passage.text(*verses),
                            state,
                        );
                        if response.clicked() {
                            self.run(Command::BibleShowSlide { position });
                        }
                    }
                });
            });
    }

    fn bible_on_air(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let bible = &snap.live.bible;
        let full = RefStyle {
            short: false,
            translation: true,
        };
        for (key, slide, live) in [
            ("lyrics-current", bible.on_screen(), true),
            ("lyrics-next", bible.next_up(), false),
        ] {
            let colour = if live && bible.on_air {
                palette::LIVE_TEXT
            } else {
                palette::TEXT_DIM
            };
            ui.label(RichText::new(t(key)).small().strong().color(colour));
            egui::Frame::NONE
                .fill(palette::BG_RAISED)
                .corner_radius(4.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(44.0);
                    match &slide {
                        Some(s) => {
                            ui.label(RichText::new(s.reference(full)).small().strong());
                            ui.label(s.text());
                        }
                        None => {
                            ui.label(RichText::new("—").color(palette::TEXT_DIM));
                        }
                    }
                });
            ui.add_space(4.0);
        }
        let can_step = bible.selected.is_some() || bible.shown.is_some();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(can_step, egui::Button::new(t("lyrics-previous")))
                .on_hover_text(t("bible-keys-hint"))
                .clicked()
            {
                self.run(Command::BiblePrevious);
            }
            if ui
                .add_enabled(can_step, egui::Button::new(t("lyrics-next-button")))
                .on_hover_text(t("bible-keys-hint"))
                .clicked()
            {
                self.run(Command::BibleNext);
            }
            if ui
                .add_enabled(bible.on_air, egui::Button::new(t("lyrics-clear")))
                .clicked()
            {
                self.run(Command::BibleClear);
            }
        });
    }

    // ── Translations ───────────────────────────────────────────────────

    fn start_bible_import(&mut self, paths: Vec<PathBuf>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("phos-bible-import".into())
            .spawn(move || {
                let _ = tx.send(phos_bible::import(&paths));
            });
        if spawned.is_ok() {
            self.bible.import = Some(Import::Reading(rx));
        }
    }

    fn poll_bible_import(&mut self, ctx: &egui::Context) {
        let next = match &self.bible.import {
            Some(Import::Reading(rx)) => match rx.try_recv() {
                Ok(Ok(bible)) => {
                    let t = &bible.translation;
                    let language = if t.language.is_empty() {
                        "nl".to_owned()
                    } else {
                        t.language.clone()
                    };
                    Some(Import::Form(Box::new(ImportForm {
                        name: t.name.clone(),
                        abbrev: t.abbrev.clone(),
                        language,
                        error: None,
                        bible,
                    })))
                }
                Ok(Err(e)) => {
                    self.dialog = Some(tf("bible-import-failed", &[("error", &e)]));
                    None
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
                Err(TryRecvError::Disconnected) => None,
            },
            Some(Import::Adding(rx)) => match rx.try_recv() {
                Ok(Ok(name)) => {
                    self.notice = Some((tf("bible-imported", &[("name", &name)]), Instant::now()));
                    None
                }
                Ok(Err(e)) => {
                    self.dialog = Some(tf("bible-import-failed", &[("error", &e)]));
                    None
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
                Err(TryRecvError::Disconnected) => None,
            },
            _ => return,
        };
        self.bible.import = next;
    }

    /// The translations window, the import form and the delete
    /// confirmation.
    pub(super) fn bible_dialogs(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        self.list_translations(snap);
        // Esc closes the Bible windows: Translations… first, as it opens
        // from Bible Settings; a confirmation or import form handles its own.
        let busy =
            self.bible.delete.is_some() || matches!(self.bible.import, Some(Import::Form(_)));
        if !busy && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.bible.manage {
                self.bible.manage = false;
            } else {
                self.bible.adding = false;
                self.bible.settings_open = false;
            }
        }
        self.add_passage_window(ctx, snap);
        self.bible_settings_window(ctx, snap);
        if self.bible.manage {
            let mut open = true;
            egui::Window::new(t("bible-translations-title"))
                .id(egui::Id::unique("bible-translations"))
                .open(&mut open)
                .collapsible(false)
                .default_width(560.0)
                .show(ctx, |ui| self.translations_ui(ui));
            if !open {
                self.bible.manage = false;
            }
        }
        if let Some(Import::Form(_)) = &self.bible.import {
            self.import_form(ctx);
        }
        if let Some(translation) = self.bible.delete.clone() {
            let modal = egui::Modal::new(egui::Id::unique("delete-bible")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(tf("bible-delete-confirm", &[("name", &translation.name)]));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let cancel = ui.button(t("cancel")).clicked();
                    let delete = ui.button(t("delete")).clicked();
                    (cancel, delete)
                })
                .inner
            });
            let (cancel, delete) = modal.inner;
            if delete {
                self.run(Command::BibleDeleteTranslation {
                    translation: translation.abbrev,
                });
            }
            if cancel || delete || modal.should_close() {
                self.bible.delete = None;
            }
        }
    }

    fn translations_ui(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("bible-translation-list")
            .num_columns(4)
            .spacing(vec2(12.0, 6.0))
            .striped(true)
            .show(ui, |ui| {
                for tr in self.bible.translations.clone() {
                    ui.label(RichText::new(&tr.abbrev).strong());
                    ui.label(&tr.name).on_hover_text(&tr.rights);
                    ui.label(language_name(&tr.language));
                    if tr.bundled {
                        ui.label(
                            RichText::new(t("bible-bundled"))
                                .small()
                                .color(palette::TEXT_DIM),
                        )
                        .on_hover_text(&tr.rights);
                    } else if ui.small_button(t("delete")).clicked() {
                        self.bible.delete = Some(tr.clone());
                    }
                    ui.end_row();
                }
            });
        ui.add_space(8.0);
        let busy = self.bible.import.is_some();
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if ui
                    .button(t("bible-import-file"))
                    .on_hover_text(t("bible-import-hint"))
                    .clicked()
                    && let Some(file) = rfd::FileDialog::new()
                        .add_filter(t("bible-files"), phos_bible::EXTENSIONS)
                        .pick_file()
                {
                    self.start_bible_import(vec![file]);
                }
                if ui.button(t("bible-import-folder")).clicked()
                    && let Some(dir) = rfd::FileDialog::new().pick_folder()
                {
                    self.start_bible_import(vec![dir]);
                }
            });
            if busy {
                ui.spinner();
            }
        });
    }

    fn import_form(&mut self, ctx: &egui::Context) {
        let Some(Import::Form(form)) = &mut self.bible.import else {
            return;
        };
        let mut action = None;
        let verses: usize = form.bible.books.iter().map(|b| b.verses.len()).sum();
        let modal = egui::Modal::new(egui::Id::unique("bible-import-form")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(t("bible-import-title"));
            ui.label(
                RichText::new(tf(
                    "bible-import-found",
                    &[
                        ("books", &form.bible.books.len().to_string()),
                        ("verses", &verses.to_string()),
                    ],
                ))
                .color(palette::TEXT_DIM),
            );
            ui.add_space(6.0);
            egui::Grid::new("bible-import-fields")
                .num_columns(2)
                .spacing(vec2(8.0, 4.0))
                .show(ui, |ui| {
                    ui.label(t("bible-name"));
                    ui.text_edit_singleline(&mut form.name);
                    ui.end_row();
                    ui.label(t("bible-abbrev"));
                    ui.text_edit_singleline(&mut form.abbrev);
                    ui.end_row();
                    ui.label(t("bible-language"));
                    egui::ComboBox::from_id_salt("bible-import-language")
                        .selected_text(language_name(&form.language))
                        .show_ui(ui, |ui| {
                            for code in ["nl", "en", "de", "fr"] {
                                ui.selectable_value(
                                    &mut form.language,
                                    code.to_owned(),
                                    language_name(code),
                                );
                            }
                        });
                    ui.end_row();
                });
            ui.label(
                RichText::new(t("bible-import-licence"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
            if let Some(e) = &form.error {
                ui.label(RichText::new(e).color(palette::LIVE_TEXT));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(t("cancel")).clicked() {
                    action = Some(false);
                }
                if ui.button(t("bible-import")).clicked() {
                    action = Some(true);
                }
            });
        });
        match action {
            Some(true) => {
                let name = form.name.trim().to_owned();
                let abbrev = form.abbrev.trim().to_owned();
                if name.is_empty() || abbrev.is_empty() {
                    form.error = Some(t("bible-import-needs").to_owned());
                    return;
                }
                if self
                    .bible
                    .translations
                    .iter()
                    .any(|t| t.abbrev.eq_ignore_ascii_case(&abbrev) && t.bundled)
                {
                    form.error = Some(tf("bible-import-bundled", &[("abbrev", &abbrev)]));
                    return;
                }
                let mut bible = std::mem::take(&mut form.bible);
                bible.translation.name.clone_from(&name);
                bible.translation.abbrev = abbrev;
                bible.translation.language.clone_from(&form.language);
                bible.translation.bundled = false;
                let engine = self.engine.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                // Adding ~31,000 verses takes a moment: not on the UI thread.
                let spawned = std::thread::Builder::new()
                    .name("phos-bible-add".into())
                    .spawn(move || {
                        let result = engine
                            .execute(
                                Command::BibleAddTranslation {
                                    bible: Box::new(bible),
                                },
                                Origin::Ui,
                            )
                            .map(|_| name)
                            .map_err(|e| e.to_string());
                        let _ = tx.send(result);
                    });
                self.bible.import = spawned.ok().map(|_| Import::Adding(rx));
            }
            Some(false) => self.bible.import = None,
            None if modal.should_close() => self.bible.import = None,
            None => {}
        }
    }
}

fn language_name(code: &str) -> String {
    match code {
        "nl" => "Nederlands".into(),
        "en" => "English".into(),
        "de" => "Deutsch".into(),
        "fr" => "Français".into(),
        other => other.to_owned(),
    }
}

/// Opens this Mac's Bible library and installs the bundled translations
/// that are missing (the first launch takes about half a second).
pub(crate) fn open_bibles(path: &std::path::Path) -> Option<Arc<Bibles>> {
    let bibles = match Bibles::open(path) {
        Ok(bibles) => bibles,
        Err(e) => {
            tracing::error!("could not open the Bible library: {e}");
            return None;
        }
    };
    let started = Instant::now();
    match phos_bible::bundled::install(&bibles) {
        Ok(installed) if !installed.is_empty() => {
            tracing::info!(?installed, elapsed = ?started.elapsed(), "installed bundled Bibles");
        }
        Ok(_) => {}
        Err(e) => tracing::error!("could not install the bundled Bibles: {e}"),
    }
    Some(Arc::new(bibles))
}
