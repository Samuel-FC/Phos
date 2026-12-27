//! The Lyrics dock (M4-06), the song editor (M4-02), and song import and
//! export (M4-03/04/05).
//!
//! The left column is the project's song playlist (FB-13); + Song opens
//! the Song Library window, which searches this Mac's library directly.
//! Everything that changes something (adding to the playlist, selecting a
//! song, showing a slide, saving a song) is a command, so Companion and the
//! API see the same state.

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::{Align, Align2, FontId, Layout, RichText, Sense, Stroke, StrokeKind, vec2};
use phos_core::command::{Presenting, Ref};
use phos_core::ids::{EntryId, SongId};
use phos_core::model::SongEntry;
use phos_core::songs::{Song, SongLibrary, resolve_song};
use phos_core::{Command, CommandError, EngineHandle, Origin, Snapshot};
use phos_lyrics::{Library, SongSummary, openlyrics, text};

use super::multi::List;
use super::screen_header::{Icon, icon_button};
use super::{Workspace, to_color32};
use crate::i18n::{t, tf};
use crate::theme::palette;

/// The most songs the list shows at once.
const RESULTS: usize = 500;
/// While an import adds songs, the list is searched again at most this often.
const RESEARCH_EVERY: Duration = Duration::from_millis(300);
const TILE: egui::Vec2 = vec2(156.0, 86.0);

/// The Lyrics tab's view state.
#[derive(Default)]
pub(super) struct LyricsView {
    query: String,
    results: Vec<SongSummary>,
    /// What `results` were searched for: the query, the library revision,
    /// and when.
    searched: Option<(String, u64, Instant)>,
    editor: Option<SongEditor>,
    import: Option<Import>,
    delete: Option<(SongId, String)>,
    /// The Song Library window is open (FB-13).
    library_open: bool,
    /// Its search field takes the keyboard when it opens, and after a song
    /// is added, with its text selected so the next title replaces it.
    focus_search: bool,
    select_search: bool,
    /// The result the arrow keys point at; Enter adds it.
    highlight: usize,
    /// Playlist entries whose song this Mac lacks, and what that was
    /// worked out for (library revision, entries).
    missing: (Option<MissingKey>, HashSet<EntryId>),
}

type MissingKey = (u64, Vec<(EntryId, SongId)>);

/// A song playlist entry being dragged (FB-13).
#[derive(Clone, Copy)]
struct EntryDrag(EntryId);

/// The song editor's fields.
pub(super) struct SongEditor {
    /// `None`: a new song.
    id: Option<SongId>,
    title: String,
    authors: String,
    copyright: String,
    ccli: String,
    lyrics: String,
    arrangements: String,
    /// The arrangement the song starts in; "" = each section once.
    arrangement: String,
    error: Option<String>,
}

impl SongEditor {
    fn new_song() -> Self {
        Self {
            id: None,
            title: String::new(),
            authors: String::new(),
            copyright: String::new(),
            ccli: String::new(),
            lyrics: String::new(),
            arrangements: String::new(),
            arrangement: String::new(),
            error: None,
        }
    }

    fn of(song: &Song) -> Self {
        Self {
            id: Some(song.id),
            title: song.title.clone(),
            authors: song.authors.clone(),
            copyright: song.copyright.clone(),
            ccli: song.ccli.clone(),
            lyrics: text::write(song),
            arrangements: text::write_arrangements(song),
            arrangement: song.arrangement.clone().unwrap_or_default(),
            error: None,
        }
    }

    /// The song the fields describe. Pasted lyrics with repeated headings
    /// give an arrangement when none is written out.
    fn song(&self) -> Result<Song, String> {
        let mut song = text::song(&self.title, &self.lyrics);
        if let Some(id) = self.id {
            song.id = id;
        }
        song.authors = self.authors.trim().to_owned();
        song.copyright = self.copyright.trim().to_owned();
        song.ccli = self.ccli.trim().to_owned();
        if !self.arrangements.trim().is_empty() {
            song.arrangements = text::parse_arrangements(&self.arrangements)?;
            song.arrangement = None;
        }
        let chosen = self.arrangement.trim();
        if !chosen.is_empty() {
            song.arrangement = song.arrangement_named(chosen).map(|a| a.name.clone());
        }
        song.check()?;
        Ok(song)
    }
}

/// A running import: songs are read and added on their own thread.
struct Import {
    rx: Receiver<ImportEvent>,
    total: usize,
    done: usize,
    added: usize,
    skipped: usize,
    failed: Vec<(PathBuf, String)>,
}

enum ImportEvent {
    Added,
    Skipped,
    Failed(PathBuf, String),
}

impl Workspace {
    pub(super) fn lyrics_tab(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        self.poll_import(ui.ctx());
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(230.0, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(230.0);
                self.song_playlist(ui, snap);
            });
            ui.separator();
            let middle = (ui.available_width() - 250.0).max(220.0);
            ui.allocate_ui_with_layout(vec2(middle, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(middle);
                self.slide_grid(ui, snap);
            });
            ui.separator();
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), height),
                Layout::top_down(Align::Min),
                |ui| self.on_air_panel(ui, snap),
            );
        });
    }

    /// Searches the library again when the query or the library changed.
    fn search_songs(&mut self, snap: &Snapshot) {
        let Some(library) = &self.library else { return };
        let view = &mut self.lyrics;
        let stale = match &view.searched {
            None => true,
            Some((query, revision, at)) => {
                *query != view.query
                    || (*revision != snap.library_revision && at.elapsed() >= RESEARCH_EVERY)
            }
        };
        if !stale {
            return;
        }
        if view
            .searched
            .as_ref()
            .is_none_or(|(q, _, _)| *q != view.query)
        {
            view.highlight = 0;
        }
        match library.search(&view.query, RESULTS) {
            Ok(results) => view.results = results,
            Err(e) => self.notice = Some((e, Instant::now())),
        }
        view.highlight = view.highlight.min(view.results.len().saturating_sub(1));
        view.searched = Some((view.query.clone(), snap.library_revision, Instant::now()));
    }

    /// The project's song playlist (FB-13): click selects, drag reorders,
    /// right-click removes; + Song opens the Song Library window.
    fn song_playlist(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        if self.library.is_none() {
            ui.label(RichText::new(t("songs-unavailable")).color(palette::WARN));
            return;
        }
        self.find_missing_songs(snap);
        let mut import = false;
        ui.horizontal(|ui| {
            super::section(ui, t("playlist"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                import = icon_button(ui, Icon::Refresh, self.setlist_import.is_some())
                    .on_hover_text(t("import-voordienst-hint"))
                    .clicked();
            });
        });
        if import {
            if self.setlist_import.is_some() {
                self.setlist_import = None;
            } else {
                self.open_setlist_import(ui.ctx());
            }
        }
        let entries = &snap.project.playlists.songs;
        let current = snap.live.lyrics.entry;
        let list_height = (ui.available_height() - 30.0).max(40.0);
        egui::ScrollArea::vertical()
            .id_salt("song-playlist")
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if entries.is_empty() {
                    ui.label(
                        RichText::new(t("playlist-songs-empty"))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                }
                let order: Vec<EntryId> = entries.iter().map(|e| e.id).collect();
                for (index, entry) in entries.iter().enumerate() {
                    let missing = self.lyrics.missing.1.contains(&entry.id);
                    let picked = self.picks.songs.many() && self.picks.songs.contains(entry.id);
                    let mut text = RichText::new(&entry.title);
                    if missing {
                        text = text.color(palette::WARN);
                    }
                    let response = ui
                        .add(
                            egui::Button::selectable(current == Some(entry.id) || picked, text)
                                .truncate()
                                // The whole row, not only the title (FB-68).
                                .right_text("")
                                .min_size(vec2(ui.available_width(), 0.0)),
                        )
                        .interact(Sense::drag())
                        .on_hover_text(if missing {
                            t("playlist-song-missing")
                        } else {
                            entry.title.as_str()
                        });
                    // Shift and ⌘ pick entries (FB-18); a plain click selects.
                    if response.clicked() {
                        let modifiers = ui.input(|i| i.modifiers);
                        self.picks.only(List::Songs);
                        if self.picks.songs.click(entry.id, &order, modifiers) {
                            self.run(Command::PlaylistSelect { entry: entry.id });
                        }
                    }
                    if response.double_clicked() && !missing {
                        self.edit_entry(entry);
                    }
                    response.dnd_set_drag_payload(EntryDrag(entry.id));
                    if let Some(below) = super::drop_target::<EntryDrag>(ui, &response)
                        && let Some(dragged) = response.dnd_release_payload::<EntryDrag>()
                        && let Some(from) = entries.iter().position(|e| e.id == dragged.0)
                    {
                        if self.picks.songs.many() && self.picks.songs.contains(dragged.0) {
                            self.drop_entries(List::Songs, &order, entry.id, below);
                        } else {
                            self.run(Command::PlaylistMove {
                                entry: dragged.0,
                                index: super::drop_index(from, index, below),
                            });
                        }
                    }
                    if picked {
                        response.context_menu(|ui| self.playlist_menu(ui, List::Songs, &order));
                        continue;
                    }
                    response.context_menu(|ui| {
                        if ui
                            .add_enabled(!missing, egui::Button::new(t("song-edit")))
                            .clicked()
                        {
                            ui.close();
                            self.edit_entry(entry);
                        }
                        // FB-55: the arrangement it is sung in, here instead
                        // of above the slides.
                        self.arrangement_menu(ui, entry, current == Some(entry.id));
                        ui.separator();
                        if ui.button(t("playlist-remove")).clicked() {
                            ui.close();
                            self.run(Command::PlaylistRemove { entry: entry.id });
                        }
                    });
                }
            });
        ui.add_space(4.0);
        if ui.button(t("playlist-add-song")).clicked() {
            self.lyrics.library_open = true;
            self.lyrics.focus_search = true;
        }
    }

    /// Opens the Song Library window, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn open_song_library_for_test(&mut self) {
        self.lyrics.library_open = true;
        self.lyrics.query = "e".into();
        self.close_bible_windows_for_test();
    }

    #[cfg(test)]
    pub(crate) fn close_song_library_for_test(&mut self) {
        self.lyrics.library_open = false;
    }

    /// Opens the song editor on the first song titled `title`, or closes it.
    #[cfg(test)]
    pub(crate) fn edit_song_for_test(&mut self, title: Option<&str>) {
        let id = title.and_then(|title| {
            let library = self.library.as_ref()?;
            library.titled(title).ok()?.into_iter().next()
        });
        match id {
            Some(id) => self.edit_song(id),
            None => self.lyrics.editor = None,
        }
    }

    /// Which playlist entries name a song this Mac's library lacks (by id
    /// and by title), worked out again when the library or playlist changes.
    fn find_missing_songs(&mut self, snap: &Snapshot) {
        let Some(library) = &self.library else { return };
        let entries = &snap.project.playlists.songs;
        let key = (
            snap.library_revision,
            entries.iter().map(|e| (e.id, e.song)).collect::<Vec<_>>(),
        );
        if self.lyrics.missing.0.as_ref() == Some(&key) {
            return;
        }
        let missing = entries
            .iter()
            .filter(|e| {
                // A library that can't be read right now says nothing about
                // the song (FB-68).
                matches!(library.get(e.song), Ok(None))
                    && library.titled(&e.title).is_ok_and(|ids| ids.is_empty())
            })
            .map(|e| e.id)
            .collect();
        self.lyrics.missing = (Some(key), missing);
    }

    /// The Song Library window (FB-13): search, + adds to the playlist, and
    /// New, Import, Edit, Export and Delete.
    fn song_library(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if !self.lyrics.library_open || self.library.is_none() {
            return;
        }
        self.poll_import(ctx);
        self.search_songs(snap);
        let mut open = true;
        egui::Window::new(t("song-library"))
            .id(egui::Id::unique("song-library"))
            .open(&mut open)
            .collapsible(false)
            .default_size([440.0, 520.0])
            .show(ctx, |ui| self.library_ui(ui, snap));
        // Esc closes it, unless the song editor or a confirmation is open
        // on top.
        let on_top = self.lyrics.editor.is_some() || self.lyrics.delete.is_some();
        if !open || (!on_top && ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
            self.lyrics.library_open = false;
        }
    }

    /// Adds a song to the playlist and readies the search for the next
    /// title: focused, its text selected.
    fn add_from_library(&mut self, song: SongId) {
        self.run(Command::PlaylistAddSong {
            song: Ref::from(song),
            index: None,
        });
        self.lyrics.focus_search = true;
        self.lyrics.select_search = true;
    }

    fn library_ui(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let search_id = egui::Id::unique("song-library-search");
        // The arrow keys move through the results while typing.
        let mut moved = false;
        if ui.memory(|m| m.has_focus(search_id)) {
            let count = self.lyrics.results.len();
            let (down, up) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                )
            });
            let view = &mut self.lyrics;
            if down && view.highlight + 1 < count {
                view.highlight += 1;
                moved = true;
            }
            if up && view.highlight > 0 {
                view.highlight -= 1;
                moved = true;
            }
        }
        let output = egui::TextEdit::singleline(&mut self.lyrics.query)
            .id(search_id)
            .hint_text(t("songs-search"))
            .desired_width(f32::INFINITY)
            .show(ui);
        let search = output.response;
        if std::mem::take(&mut self.lyrics.focus_search) {
            search.request_focus();
        }
        if std::mem::take(&mut self.lyrics.select_search) {
            let mut state = output.state;
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::select_all_str(
                    &self.lyrics.query,
                )));
            state.store(ui.ctx(), search_id);
        }
        // Enter adds the result the arrows point at (the best match).
        if search.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter))
            && let Some(song) = self.lyrics.results.get(self.lyrics.highlight)
        {
            let id = song.id;
            self.add_from_library(id);
        }
        let selected = snap.live.lyrics.selected.as_ref().map(|s| s.song.id);
        let list_height = (ui.available_height() - 56.0).max(40.0);
        egui::ScrollArea::vertical()
            .id_salt("song-results")
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.lyrics.results.is_empty() {
                    let key = if self.lyrics.query.trim().is_empty() {
                        "songs-empty"
                    } else {
                        "songs-no-results"
                    };
                    ui.label(RichText::new(t(key)).small().color(palette::TEXT_DIM));
                }
                let results = self.lyrics.results.clone();
                let highlight = self.lyrics.highlight;
                for (index, song) in results.iter().enumerate() {
                    let row = ui.horizontal(|ui| {
                        if ui
                            .small_button("+")
                            .on_hover_text(t("song-add-hint"))
                            .clicked()
                        {
                            self.add_from_library(song.id);
                        }
                        let label = if song.authors.is_empty() {
                            RichText::new(&song.title)
                        } else {
                            RichText::new(format!("{}  ·  {}", song.title, song.authors))
                        };
                        let response = ui.add(
                            egui::Button::selectable(selected == Some(song.id), label)
                                .truncate()
                                // The whole row takes a right-click or
                                // double-click, not only the title (FB-68).
                                .right_text("")
                                .min_size(vec2(ui.available_width(), 0.0)),
                        );
                        if response.clicked() {
                            self.run(Command::LyricsSelectSong {
                                song: Ref::from(song.id),
                            });
                        }
                        if response.double_clicked() {
                            self.edit_song(song.id);
                        }
                        response.context_menu(|ui| {
                            if ui.button(t("song-add-to-playlist")).clicked() {
                                ui.close();
                                self.add_from_library(song.id);
                            }
                            if ui.button(t("song-edit")).clicked() {
                                ui.close();
                                self.edit_song(song.id);
                            }
                            if ui.button(t("song-export")).clicked() {
                                ui.close();
                                self.export_song(song.id);
                            }
                            ui.separator();
                            if ui.button(t("delete")).clicked() {
                                ui.close();
                                self.lyrics.delete = Some((song.id, song.title.clone()));
                            }
                        });
                    });
                    // The result Enter adds is outlined.
                    if index == highlight {
                        let rect = row.response.rect.expand(2.0);
                        ui.painter().rect_stroke(
                            rect,
                            4.0,
                            Stroke::new(1.0, palette::accent()),
                            StrokeKind::Inside,
                        );
                        if moved {
                            row.response.scroll_to_me(None);
                        }
                    }
                }
            });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button(t("song-new")).clicked() {
                self.lyrics.editor = Some(SongEditor::new_song());
            }
            let importing = self.lyrics.import.is_some();
            ui.add_enabled_ui(!importing, |ui| {
                ui.menu_button(t("song-import"), |ui| {
                    if ui.button(t("song-import-files")).clicked() {
                        ui.close();
                        if let Some(files) = pick_song_files() {
                            self.start_import(files);
                        }
                    }
                    if ui.button(t("song-import-folder")).clicked() {
                        ui.close();
                        if let Some(dir) = pick_song_folder() {
                            self.start_import(phos_lyrics::song_files(&dir));
                        }
                    }
                    ui.label(
                        RichText::new(t("song-import-formats"))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                });
            });
        });
        if let Some(import) = &self.lyrics.import {
            let done = import.done as f32 / import.total.max(1) as f32;
            ui.add(
                egui::ProgressBar::new(done)
                    .desired_width(ui.available_width())
                    .text(tf(
                        "song-importing",
                        &[
                            ("done", &import.done.to_string()),
                            ("total", &import.total.to_string()),
                        ],
                    )),
            );
        }
    }

    fn slide_grid(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let lyrics = &snap.live.lyrics;
        let Some(selected) = &lyrics.selected else {
            ui.add_space(16.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(t("lyrics-pick-song")).color(palette::TEXT_DIM));
            });
            return;
        };
        // FB-55: no title or Edit… above the slides: the playlist shows
        // the song, its right-click edits it and picks the arrangement.
        let song = Arc::clone(&selected.song);
        let order = selected.order();
        // The slide of this song (in this arrangement) that is shown.
        let shown = lyrics
            .shown
            .as_ref()
            .filter(|s| s.song.id == song.id && s.arrangement == selected.arrangement)
            .map(|s| (s.position, lyrics.on_air));
        if order.is_empty() {
            ui.label(RichText::new(t("song-no-slides")).color(palette::TEXT_DIM));
            return;
        }
        // The section on the left, the slide number on the right (Samuel,
        // FB-13 follow-up).
        let cards: Vec<(usize, Card<'_>)> = order
            .iter()
            .enumerate()
            .filter_map(|(position, at)| {
                let section = song.sections.get(at.section)?;
                let card = Card {
                    number: position + 1,
                    label: section.label.as_str().into(),
                    colour: to_color32(section.grid_color()),
                    text: song.slide(*at).into(),
                    state: TileState::of(position, shown),
                };
                Some((position, card))
            })
            .collect();
        let of = egui::Id::unique((song.id, &selected.arrangement));
        if let Some(position) = card_grid(ui, "slide-grid", of, &cards) {
            self.run(Command::LyricsShowSlide {
                song: Some(Ref::from(song.id)),
                position,
            });
        }
    }

    /// A playlist song's Arrangement ▸ menu (FB-55): the song's
    /// arrangements, or each section once. On the selected song it also
    /// switches the slides at once.
    fn arrangement_menu(&mut self, ui: &mut egui::Ui, entry: &SongEntry, selected: bool) {
        let Some(library) = &self.library else { return };
        let Ok(song) = entry_song(&**library, entry) else {
            return;
        };
        if song.arrangements.is_empty() {
            return;
        }
        ui.menu_button(t("arrangement"), |ui| {
            let mut chosen = entry.arrangement.clone();
            ui.selectable_value(&mut chosen, None, t("arrangement-none"));
            for arrangement in &song.arrangements {
                ui.selectable_value(
                    &mut chosen,
                    Some(arrangement.name.clone()),
                    &arrangement.name,
                );
            }
            if chosen != entry.arrangement {
                ui.close();
                if selected {
                    self.run(Command::LyricsSetArrangement {
                        arrangement: chosen.clone(),
                    });
                }
                self.run(Command::PlaylistSetArrangement {
                    entry: entry.id,
                    arrangement: chosen,
                });
            }
        });
    }

    fn on_air_panel(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let lyrics = &snap.live.lyrics;
        let text = lyrics.text();
        for (key, slide, live) in [
            ("lyrics-current", &text.current, true),
            ("lyrics-next", &text.next, false),
        ] {
            let colour = if live && lyrics.on_air {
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
                    match slide {
                        Some(slide) => ui.label(slide),
                        None => ui.label(RichText::new("—").color(palette::TEXT_DIM)),
                    };
                });
            ui.add_space(4.0);
        }
        let can_step = lyrics.selected.is_some() || lyrics.shown.is_some();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(can_step, egui::Button::new(t("lyrics-previous")))
                .on_hover_text(t("lyrics-hint"))
                .clicked()
            {
                self.run(Command::LyricsPrevious);
            }
            if ui
                .add_enabled(can_step, egui::Button::new(t("lyrics-next-button")))
                .on_hover_text(t("lyrics-hint"))
                .clicked()
            {
                self.run(Command::LyricsNext);
            }
            if ui
                .add_enabled(lyrics.on_air, egui::Button::new(t("lyrics-clear")))
                .clicked()
            {
                self.run(Command::LyricsClear);
            }
        });
    }

    /// → ← (and the page keys) step through the lyrics or the Bible
    /// passage, whichever was picked or shown last (Samuel, 2026-12-13;
    /// Space is Transition All since FB-51);
    /// ↓ ↑ go to the next or previous song or passage of its playlist with
    /// its first slide on air (FB-46). Anywhere in the workspace: not while
    /// typing, in the canvas editor, or while a widget has keyboard focus
    /// (from Tab), where they press it or move focus. Esc clears the focus.
    pub(super) fn slide_keys(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        use egui::Key;
        use phos_core::model::PlaylistKind;
        let (lyrics, bible) = (&snap.live.lyrics, &snap.live.bible);
        let (ready, forward, back, list) = match snap.live.presenting {
            Presenting::Lyrics => (
                lyrics.selected.is_some() || lyrics.shown.is_some(),
                Command::LyricsNext,
                Command::LyricsPrevious,
                PlaylistKind::Songs,
            ),
            Presenting::Bible => (
                bible.selected.is_some() || bible.shown.is_some(),
                Command::BibleNext,
                Command::BiblePrevious,
                PlaylistKind::Passages,
            ),
        };
        let focused = ctx.memory(|m| m.focused().is_some());
        if focused || self.canvas_editor.is_some() {
            return;
        }
        let pressed = |keys: &[Key]| ctx.input(|i| keys.iter().any(|k| i.key_pressed(*k)));
        let playlist = match list {
            PlaylistKind::Songs => snap.project.playlists.songs.len(),
            PlaylistKind::Passages => snap.project.playlists.passages.len(),
        };
        let command = if playlist > 0 && pressed(&[Key::ArrowDown]) {
            Command::PlaylistNext { list, show: true }
        } else if playlist > 0 && pressed(&[Key::ArrowUp]) {
            Command::PlaylistPrevious { list, show: true }
        } else if ready && pressed(&[Key::ArrowRight, Key::PageDown]) {
            forward
        } else if ready && pressed(&[Key::ArrowLeft, Key::PageUp]) {
            back
        } else {
            return;
        };
        self.run(command);
    }

    /// Opens the editor on a playlist entry's song.
    fn edit_entry(&mut self, entry: &SongEntry) {
        let Some(library) = &self.library else { return };
        match entry_song(&**library, entry) {
            Ok(song) => self.lyrics.editor = Some(SongEditor::of(&song)),
            Err(e) => self.notice = Some((e.to_string(), Instant::now())),
        }
    }

    fn edit_song(&mut self, id: SongId) {
        let Some(library) = &self.library else { return };
        match library.get(id) {
            Ok(Some(song)) => self.lyrics.editor = Some(SongEditor::of(&song)),
            Ok(None) => {}
            Err(e) => self.notice = Some((e, Instant::now())),
        }
    }

    fn export_song(&mut self, id: SongId) {
        let Some(library) = &self.library else { return };
        let song = match library.get(id) {
            Ok(Some(song)) => song,
            Ok(None) => return,
            Err(e) => {
                self.notice = Some((e, Instant::now()));
                return;
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("OpenLyrics", &["xml"])
            .set_file_name(format!("{}.xml", file_safe(&song.title)))
            .save_file()
        else {
            return;
        };
        if let Err(e) = std::fs::write(&path, openlyrics::write(&song)) {
            self.notice = Some((
                tf("song-export-failed", &[("error", &e.to_string())]),
                Instant::now(),
            ));
        }
    }

    fn start_import(&mut self, files: Vec<PathBuf>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        if files.is_empty() {
            self.notice = Some((t("song-import-none").to_owned(), Instant::now()));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let total = files.len();
        let engine = self.engine.clone();
        let spawned = std::thread::Builder::new()
            .name("phos-song-import".into())
            .spawn(move || {
                for path in files {
                    let event = import_one(&engine, &library, &path);
                    if tx.send(event).is_err() {
                        return;
                    }
                }
            });
        if spawned.is_ok() {
            self.lyrics.import = Some(Import {
                rx,
                total,
                done: 0,
                added: 0,
                skipped: 0,
                failed: Vec::new(),
            });
        }
    }

    fn poll_import(&mut self, ctx: &egui::Context) {
        let Some(import) = &mut self.lyrics.import else {
            return;
        };
        loop {
            match import.rx.try_recv() {
                Ok(event) => {
                    import.done += 1;
                    match event {
                        ImportEvent::Added => import.added += 1,
                        ImportEvent::Skipped => import.skipped += 1,
                        ImportEvent::Failed(path, e) => import.failed.push((path, e)),
                    }
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
                Err(TryRecvError::Disconnected) => break,
            }
        }
        let Some(import) = self.lyrics.import.take() else {
            return;
        };
        let summary = tf(
            "song-import-done",
            &[
                ("added", &import.added.to_string()),
                ("skipped", &import.skipped.to_string()),
                ("failed", &import.failed.len().to_string()),
            ],
        );
        if import.failed.is_empty() {
            self.notice = Some((summary, Instant::now()));
        } else {
            let mut message = summary;
            for (path, error) in import.failed.iter().take(12) {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                message.push_str(&format!("\n• {name}: {error}"));
            }
            if import.failed.len() > 12 {
                message.push_str("\n• …");
            }
            self.dialog = Some(message);
        }
    }

    /// The song editor window and the delete confirmation.
    pub(super) fn song_dialogs(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        self.song_library(ctx, snap);
        if let Some((id, title)) = self.lyrics.delete.clone() {
            let modal = egui::Modal::new(egui::Id::unique("delete-song")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(tf("song-delete-confirm", &[("title", &title)]));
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
                self.run(Command::SongDelete {
                    song: Ref::from(id),
                });
            }
            if cancel || delete || modal.should_close() {
                self.lyrics.delete = None;
            }
        }

        let Some(mut editor) = self.lyrics.editor.take() else {
            return;
        };
        let mut open = true;
        let mut action = None;
        let title = if editor.id.is_some() {
            t("song-edit-title")
        } else {
            t("song-new-title")
        };
        egui::Window::new(title)
            .id(egui::Id::unique("song-editor"))
            .open(&mut open)
            .collapsible(false)
            .default_size(vec2(860.0, 560.0))
            .show(ctx, |ui| action = song_editor_ui(ui, &mut editor));
        match action {
            Some(true) => match editor.song() {
                Ok(song) => {
                    let id = song.id;
                    let command = if editor.id.is_some() {
                        Command::SongUpdate {
                            song: Box::new(song),
                        }
                    } else {
                        Command::SongCreate {
                            song: Box::new(song),
                        }
                    };
                    match self.engine.execute(command, Origin::Ui) {
                        Ok(_) => {
                            if editor.id.is_none() {
                                self.run(Command::LyricsSelectSong {
                                    song: Ref::from(id),
                                });
                            }
                            return;
                        }
                        Err(e) => editor.error = Some(e.to_string()),
                    }
                }
                Err(e) => editor.error = Some(e),
            },
            Some(false) => return,
            None => {}
        }
        if open {
            self.lyrics.editor = Some(editor);
        }
    }
}

/// A playlist entry's song in this Mac's library: by its id, else by its
/// title, as selecting it does. A project made on another Mac names songs by
/// that Mac's ids (FB-68).
fn entry_song(library: &dyn SongLibrary, entry: &SongEntry) -> Result<Song, CommandError> {
    resolve_song(library, &Ref::from(entry.song))
        .or_else(|_| resolve_song(library, &Ref::from(entry.title.as_str())))
}

/// Reads one file and adds it, unless the library has the same song.
fn import_one(engine: &EngineHandle, library: &Library, path: &Path) -> ImportEvent {
    let song = match phos_lyrics::import_file(path) {
        Ok(song) => song,
        Err(e) => return ImportEvent::Failed(path.to_path_buf(), e),
    };
    let same = library
        .titled(&song.title)
        .unwrap_or_default()
        .into_iter()
        .any(|id| {
            library
                .get(id)
                .ok()
                .flatten()
                .is_some_and(|s| s.sections == song.sections)
        });
    if same {
        return ImportEvent::Skipped;
    }
    match engine.execute(
        Command::SongCreate {
            song: Box::new(song),
        },
        Origin::Ui,
    ) {
        Ok(_) => ImportEvent::Added,
        Err(e) => ImportEvent::Failed(path.to_path_buf(), e.to_string()),
    }
}

/// Draws the editor; `Some(true)`: save, `Some(false)`: cancel.
fn song_editor_ui(ui: &mut egui::Ui, editor: &mut SongEditor) -> Option<bool> {
    let mut action = None;
    egui::Grid::new("song-fields")
        .num_columns(2)
        .spacing(vec2(8.0, 4.0))
        .show(ui, |ui| {
            for (key, value) in [
                ("song-title", &mut editor.title),
                ("song-authors", &mut editor.authors),
                ("song-copyright", &mut editor.copyright),
                ("song-ccli", &mut editor.ccli),
            ] {
                ui.label(t(key));
                ui.add(egui::TextEdit::singleline(value).desired_width(360.0));
                ui.end_row();
            }
        });
    ui.add_space(6.0);
    // The song as it would be saved, for the preview and the arrangement
    // choices.
    let preview = text::song(&editor.title, &editor.lyrics);
    let arrangements = if editor.arrangements.trim().is_empty() {
        Ok(preview.arrangements.clone())
    } else {
        text::parse_arrangements(&editor.arrangements)
    };
    // The lyrics and the preview take the window's height, less the rows
    // below them (FB-19): a taller window shows more without scrolling.
    let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    let messages = usize::from(arrangements.is_err()) + usize::from(editor.error.is_some());
    let footer = 6.0 + row * (1.0 + messages as f32);
    let body = (ui.available_height() - footer).max(240.0);
    ui.columns(2, |columns| {
        let ui = &mut columns[0];
        let mono = ui.text_style_height(&egui::TextStyle::Monospace);
        let gap = ui.spacing().item_spacing.y;
        // The label, the arrangements (three lines), and "Starts in".
        let below = 6.0 + row + (mono * 3.0 + 8.0 + gap) + row;
        let text_height = (body - row - below).max(120.0);
        ui.label(RichText::new(t("song-lyrics")).strong())
            .on_hover_text(t("song-lyrics-hint"));
        egui::ScrollArea::vertical()
            .id_salt("song-text")
            .max_height(text_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut editor.lyrics)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(16)
                        .desired_width(f32::INFINITY)
                        .min_size(vec2(0.0, text_height))
                        .hint_text(t("song-lyrics-placeholder")),
                );
            });
        ui.add_space(6.0);
        ui.label(RichText::new(t("song-arrangements")).strong())
            .on_hover_text(t("song-arrangements-hint"));
        ui.add(
            egui::TextEdit::multiline(&mut editor.arrangements)
                .font(egui::TextStyle::Monospace)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            ui.label(t("song-starts-in"));
            let once = t("arrangement-none");
            let shown = if editor.arrangement.is_empty() {
                preview
                    .arrangement
                    .clone()
                    .unwrap_or_else(|| once.to_owned())
            } else {
                editor.arrangement.clone()
            };
            egui::ComboBox::from_id_salt("song-default-arrangement")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut editor.arrangement, String::new(), once);
                    for a in arrangements.as_deref().unwrap_or_default() {
                        ui.selectable_value(&mut editor.arrangement, a.name.clone(), &a.name);
                    }
                });
        });

        let ui = &mut columns[1];
        ui.label(RichText::new(t("song-preview")).strong());
        egui::ScrollArea::vertical()
            .id_salt("song-preview")
            .max_height((body - row).max(120.0))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if preview.sections.is_empty() {
                    ui.label(RichText::new(t("song-no-slides")).color(palette::TEXT_DIM));
                }
                for section in &preview.sections {
                    ui.label(
                        RichText::new(&section.label)
                            .small()
                            .strong()
                            .color(to_color32(section.grid_color())),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        for (i, slide) in section.slides.iter().enumerate() {
                            let card = Card {
                                number: i + 1,
                                label: section.label.as_str().into(),
                                colour: to_color32(section.grid_color()),
                                text: slide.as_str().into(),
                                state: TileState::Idle,
                            };
                            slide_tile(ui, &card);
                        }
                    });
                }
            });
    });
    if let Err(e) = &arrangements {
        ui.label(RichText::new(e).color(palette::WARN));
    }
    if let Some(error) = &editor.error {
        ui.label(RichText::new(error).color(palette::LIVE_TEXT));
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button(t("cancel")).clicked() {
            action = Some(false);
        }
        if ui.button(t("save")).clicked() {
            action = Some(true);
        }
    });
    action
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TileState {
    Idle,
    OnAir,
    /// Shown last, then cleared.
    Cleared,
}

impl TileState {
    /// The state of the card at `position`, given the slide shown last and
    /// whether it is on air.
    pub(super) fn of(position: usize, shown: Option<(usize, bool)>) -> Self {
        match shown {
            Some((p, true)) if p == position => Self::OnAir,
            Some((p, false)) if p == position => Self::Cleared,
            _ => Self::Idle,
        }
    }
}

/// A slide in the grid: its section colour and label on top, its text below.
pub(super) struct Card<'a> {
    pub(super) number: usize,
    pub(super) label: Cow<'a, str>,
    pub(super) colour: egui::Color32,
    pub(super) text: Cow<'a, str>,
    pub(super) state: TileState,
}

/// The height of a card's coloured bar.
const CARD_BAR: f32 = 16.0;
/// The space around a card's text.
const CARD_PAD: egui::Vec2 = vec2(5.0, 3.0);
/// How much of a cut-off text fades out, above the room for the arrow.
const CARD_FADE: f32 = 18.0;
const CARD_ARROW: f32 = 8.0;

/// The cards of a song or passage, wrapped into rows (FB-69). The one shown
/// last lies over the rows below it, as tall as its text, so no other card
/// moves; when another becomes it, the grid scrolls until all of it is in
/// view. Returns the position of a clicked card. `of` says what the cards
/// belong to.
pub(super) fn card_grid(
    ui: &mut egui::Ui,
    salt: &str,
    of: egui::Id,
    cards: &[(usize, Card<'_>)],
) -> Option<usize> {
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut grown = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (position, card) in cards {
                    let response = slide_tile(ui, card);
                    if response.clicked() {
                        clicked = Some(*position);
                    }
                    if card.state != TileState::Idle {
                        grown = Some((*position, card, response.rect));
                    }
                }
            });
            // After the others, so it is drawn on top and takes the clicks.
            let seen = egui::Id::unique((salt, "seen"));
            let Some((position, card, rect)) = grown else {
                ui.data_mut(|d| d.remove::<(egui::Id, usize)>(seen));
                return;
            };
            let height = card_height(ui, card);
            let full = egui::Rect::from_min_size(rect.min, vec2(rect.width(), height));
            if height > rect.height() {
                let response = ui
                    .interact(full, egui::Id::unique((salt, "grown")), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    clicked = Some(position);
                }
                paint_card(ui, card, full, response.hovered());
                // A little room below it, also when it is in the last row.
                ui.expand_to_include_rect(full.expand2(vec2(0.0, 4.0)));
            }
            let now = (of, position);
            if ui.data(|d| d.get_temp::<(egui::Id, usize)>(seen)) != Some(now) {
                ui.data_mut(|d| d.insert_temp(seen, now));
                ui.scroll_to_rect(full.expand(3.0), None);
            }
        });
    clicked
}

fn card_text(ui: &egui::Ui, card: &Card<'_>) -> Arc<egui::Galley> {
    ui.painter().layout(
        card.text.as_ref().to_owned(),
        FontId::proportional(11.0),
        palette::TEXT,
        TILE.x - 2.0 * CARD_PAD.x,
    )
}

/// How tall a card is with all of its text, never less than the others.
fn card_height(ui: &egui::Ui, card: &Card<'_>) -> f32 {
    let text = card_text(ui, card).size().y;
    (CARD_BAR + text + 2.0 * CARD_PAD.y).ceil().max(TILE.y)
}

/// A card at its usual size; a text that doesn't fit fades out above a small
/// arrow (FB-69).
pub(super) fn slide_tile(ui: &mut egui::Ui, card: &Card<'_>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(TILE, Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    paint_card(ui, card, rect, response.hovered());
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_card(ui: &egui::Ui, card: &Card<'_>, rect: egui::Rect, hovered: bool) {
    let grown = rect.height() > TILE.y;
    let painter = ui.painter_at(rect.expand(if grown { 10.0 } else { 2.0 }));
    if grown {
        let shadow = egui::Shadow {
            offset: [0, 3],
            blur: 8,
            spread: 0,
            color: egui::Color32::from_black_alpha(140),
        };
        painter.add(shadow.as_shape(rect, 4.0));
    }
    let bg = if hovered {
        palette::BG_HOVER
    } else {
        palette::BG_RAISED
    };
    painter.rect_filled(rect, 4.0, bg);
    let bar = egui::Rect::from_min_size(rect.min, vec2(rect.width(), CARD_BAR));
    painter.rect_filled(
        bar,
        egui::CornerRadius {
            nw: 4,
            ne: 4,
            sw: 0,
            se: 0,
        },
        card.colour,
    );
    let small = FontId::proportional(10.5);
    painter.text(
        bar.left_center() + vec2(5.0, 0.0),
        Align2::LEFT_CENTER,
        card.label.as_ref(),
        small.clone(),
        egui::Color32::WHITE,
    );
    painter.text(
        bar.right_center() - vec2(5.0, 0.0),
        Align2::RIGHT_CENTER,
        card.number.to_string(),
        small,
        egui::Color32::WHITE,
    );
    let body = egui::Rect::from_min_max(bar.left_bottom() + CARD_PAD, rect.max - CARD_PAD);
    painter
        .with_clip_rect(body.intersect(ui.clip_rect()))
        .galley(body.min, card_text(ui, card), palette::TEXT);
    if card_height(ui, card) > rect.height() {
        let fade = egui::Rect::from_min_max(
            egui::pos2(body.left(), body.bottom() - CARD_ARROW - CARD_FADE),
            egui::pos2(body.right(), body.bottom() - CARD_ARROW),
        );
        let mut mesh = egui::Mesh::default();
        let clear = bg.gamma_multiply(0.0);
        mesh.colored_vertex(fade.left_top(), clear);
        mesh.colored_vertex(fade.right_top(), clear);
        mesh.colored_vertex(fade.left_bottom(), bg);
        mesh.colored_vertex(fade.right_bottom(), bg);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 2, 3);
        painter.add(mesh);
        painter.rect_filled(
            egui::Rect::from_min_max(fade.left_bottom(), body.max),
            0.0,
            bg,
        );
        let arrow = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.bottom() - 7.0),
            vec2(12.0, 12.0),
        );
        crate::symbols::paint(
            ui.ctx(),
            &painter,
            arrow,
            crate::symbols::Sym::ChevronDown,
            9.0,
            palette::TEXT,
        );
    }
    let (width, colour) = match card.state {
        TileState::OnAir => (2.0, palette::LIVE),
        TileState::Cleared => (1.0, palette::TEXT_DIM),
        TileState::Idle => return,
    };
    painter.rect_stroke(rect, 4.0, Stroke::new(width, colour), StrokeKind::Outside);
}

fn pick_song_files() -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new()
        .add_filter(t("song-files"), phos_lyrics::EXTENSIONS)
        .pick_files()
}

/// A folder of songs, starting in ProPresenter's libraries when there are.
fn pick_song_folder() -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new();
    if let Some(home) = std::env::var_os("HOME") {
        let libraries = PathBuf::from(home).join("Documents/ProPresenter/Libraries");
        if libraries.is_dir() {
            dialog = dialog.set_directory(libraries);
        }
    }
    dialog.pick_folder()
}

/// A title usable as a file name.
fn file_safe(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    if name.trim().is_empty() {
        "Song".into()
    } else {
        name.trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_round_trips_a_song_and_keeps_pasted_order() {
        let mut editor = SongEditor::new_song();
        editor.title = "Pasted".into();
        editor.lyrics = "[Verse 1]\na\n\n[Chorus]\nc\n\n[Verse 2]\nb\n\n[Chorus]".into();
        let song = editor.song().unwrap();
        assert_eq!(song.arrangement.as_deref(), Some("Default"));
        let again = SongEditor::of(&song);
        assert_eq!(
            again.arrangements,
            "Default: Verse 1, Chorus, Verse 2, Chorus"
        );
        assert_eq!(again.song().unwrap(), song);

        let mut edited = SongEditor::of(&song);
        edited.arrangements = "Short: Verse 1, Chorus".into();
        edited.arrangement = "Short".into();
        let short = edited.song().unwrap();
        assert_eq!(short.arrangement.as_deref(), Some("Short"));
        assert_eq!(short.arrangements.len(), 1);
        edited.arrangements = "Broken: Verse 9".into();
        assert!(edited.song().is_err());
        edited.title = " ".into();
        assert!(edited.song().is_err());
        assert_eq!(file_safe("A/B: C"), "A-B- C");
    }

    /// FB-68: a project from another Mac names its songs by that Mac's ids.
    #[test]
    fn a_playlist_song_is_found_by_its_title_too() {
        let library = Library::in_memory().unwrap();
        let mut editor = SongEditor::new_song();
        editor.title = "Morning".into();
        editor.lyrics = "Verse 1\nLight".into();
        let song = editor.song().unwrap();
        library.put(&song).unwrap();
        let mut entry = SongEntry {
            id: EntryId::new(),
            song: song.id,
            title: "Another title".into(),
            arrangement: None,
        };
        assert_eq!(entry_song(&library, &entry).unwrap().id, song.id);
        entry.song = SongId::new();
        assert!(entry_song(&library, &entry).is_err());
        entry.title = "morning".into();
        assert_eq!(entry_song(&library, &entry).unwrap().id, song.id);
    }

    #[test]
    fn importing_a_song_twice_adds_it_once() {
        let library = Arc::new(Library::in_memory().unwrap());
        let engine = phos_core::Engine::start(
            phos_core::model::Project::default(),
            None,
            phos_core::EngineConfig {
                library: Some(library.clone()),
                ..phos_core::EngineConfig::default()
            },
        );
        let dir = std::env::temp_dir().join(format!("phos-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Song.txt");
        std::fs::write(&file, "[Verse 1]\nOne line\n\n[Chorus]\nAnother line").unwrap();
        let broken = dir.join("Empty.txt");
        std::fs::write(&broken, "").unwrap();
        let h = engine.handle();
        assert!(matches!(
            import_one(&h, &library, &file),
            ImportEvent::Added
        ));
        assert!(matches!(
            import_one(&h, &library, &file),
            ImportEvent::Skipped
        ));
        assert!(matches!(
            import_one(&h, &library, &broken),
            ImportEvent::Failed(..)
        ));
        assert_eq!(library.count().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
