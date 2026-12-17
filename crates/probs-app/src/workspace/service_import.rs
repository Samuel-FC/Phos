//! Import from Voordienst and Vertaling (FB-49). The ⟳ next to the song
//! playlist lists Voordienst's setlists; next to the Bible playlist, the
//! services of Vertaling and their sermon files. Picking one shows what it
//! holds, and Import puts that in the playlist with one `playlist.import`:
//! in place of what the playlist holds (the default), or at the end.
//!
//! Songs this Mac's library lacks are listed and skipped. Of a sermon's
//! references, the readings are ticked; quotes and mentions can be ticked
//! too. Passages are read in the translation in use, like + Passage.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Align, Layout, RichText, vec2};
use probs_core::bible::BibleLibrary;
use probs_core::model::PlaylistKind;
use probs_core::{Command, Snapshot};
use probs_lyrics::SongSummary;

use super::Workspace;
use crate::i18n::{t, tf};
use crate::integrations::{
    self, App, BibleRef, Failure, Found, Job, Service, Setlist, SharedAddresses,
};
use crate::theme::palette;

/// A list being fetched, fetched, or not.
pub(super) enum Loading<T> {
    Busy(Job<T>),
    Ready(T),
    Failed(Failure),
}

impl<T: Send + 'static> Loading<T> {
    fn start(
        ctx: &egui::Context,
        work: impl FnOnce(&std::sync::atomic::AtomicBool) -> Result<T, Failure> + Send + 'static,
    ) -> Self {
        Self::Busy(Job::start(ctx, work))
    }

    /// Takes in a finished call's result.
    fn settle(&mut self) {
        if let Self::Busy(job) = self
            && let Some(result) = job.poll()
        {
            *self = match result {
                Ok(value) => Self::Ready(value),
                Err(failure) => Self::Failed(failure),
            };
        }
    }
}

fn fetch_setlists(ctx: &egui::Context, addresses: &SharedAddresses) -> Loading<Vec<Setlist>> {
    let addresses = Arc::clone(addresses);
    Loading::start(ctx, move |_| {
        integrations::setlists(&App::Voordienst.connection(&addresses)?)
    })
}

fn fetch_services(ctx: &egui::Context, addresses: &SharedAddresses) -> Loading<Vec<Service>> {
    let addresses = Arc::clone(addresses);
    Loading::start(ctx, move |_| {
        integrations::services(&App::Vertaling.connection(&addresses)?)
    })
}

fn fetch_refs(
    ctx: &egui::Context,
    addresses: &SharedAddresses,
    file: String,
) -> Loading<Vec<BibleRef>> {
    let addresses = Arc::clone(addresses);
    Loading::start(ctx, move |cancel| {
        integrations::sermon_refs(&App::Vertaling.connection(&addresses)?, &file, cancel)
    })
}

/// The Voordienst window.
pub(super) struct SetlistImport {
    lists: Loading<Vec<Setlist>>,
    /// The setlist picked (its id).
    chosen: Option<i64>,
    /// This Mac's song for each of the picked setlist's songs, and the
    /// setlist and library revision that was worked out for.
    matched: Option<Matched>,
    /// Songs picked by hand: (setlist, song number) → the song, or `None`:
    /// not imported.
    by_hand: HashMap<(i64, usize), Option<SongSummary>>,
    /// The song whose library search is open, and what is typed in it.
    search: Option<(usize, String)>,
    /// The search field takes the keyboard next frame.
    focus_search: bool,
}

/// A setlist's songs as found in this Mac's library, and what that was
/// worked out for: the setlist and the library revision.
type Matched = ((i64, u64), Vec<Found>);

/// What a setlist song becomes.
enum Pick<'a> {
    Exact(&'a SongSummary),
    /// The closest title: to be checked.
    Close(&'a SongSummary),
    ByHand(&'a SongSummary),
    /// Not imported, by hand.
    Skipped,
    Missing,
}

impl SetlistImport {
    fn pick<'a>(&'a self, list: i64, n: usize, found: &'a Found) -> Pick<'a> {
        match (self.by_hand.get(&(list, n)), found) {
            (Some(Some(song)), _) => Pick::ByHand(song),
            (Some(None), _) => Pick::Skipped,
            (None, Found::Exact(song)) => Pick::Exact(song),
            (None, Found::Close(song)) => Pick::Close(song),
            (None, Found::Missing) => Pick::Missing,
        }
    }
}

/// The Vertaling window.
pub(super) struct SermonImport {
    services: Loading<Vec<Service>>,
    /// The service picked (its id), whose files show under it.
    service: Option<String>,
    /// The sermon file picked (its id) and its references.
    file: Option<(String, Loading<Vec<BibleRef>>)>,
    /// One row per reference, made when they arrive.
    rows: Vec<RefRow>,
    /// What the rows' titles were read for: translation, library revision.
    titled: Option<(String, u64)>,
}

/// A reference of the sermon, as the window lists it.
struct RefRow {
    reference: BibleRef,
    /// The passage in the translation in use ("Johannes 3:16-18"), or why
    /// that translation cannot read it.
    title: Result<String, String>,
    ticked: bool,
}

/// The height of the lists in both windows; the buttons go under them.
const LIST_HEIGHT: f32 = 300.0;

/// How a window ends this frame.
enum Outcome {
    Stay,
    Close,
    /// Import these items, in place of the playlist (`true`) or at its end.
    Import(Vec<String>, bool),
}

impl Workspace {
    /// The ⟳ next to the song playlist: lists Voordienst's setlists.
    pub(super) fn open_setlist_import(&mut self, ctx: &egui::Context) {
        self.setlist_import = Some(SetlistImport {
            lists: fetch_setlists(ctx, &self.addresses),
            chosen: None,
            matched: None,
            by_hand: HashMap::new(),
            search: None,
            focus_search: false,
        });
    }

    /// The ⟳ next to the Bible playlist: lists Vertaling's services.
    pub(super) fn open_sermon_import(&mut self, ctx: &egui::Context) {
        self.sermon_import = Some(SermonImport {
            services: fetch_services(ctx, &self.addresses),
            service: None,
            file: None,
            rows: Vec::new(),
            titled: None,
        });
    }

    /// Both import windows; Esc closes a song's library search, or else
    /// the windows.
    pub(super) fn import_windows(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if (self.setlist_import.is_some() || self.sermon_import.is_some())
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            match &mut self.setlist_import {
                Some(view) if view.search.is_some() => view.search = None,
                _ => {
                    self.setlist_import = None;
                    self.sermon_import = None;
                    return;
                }
            }
        }
        self.setlist_window(ctx, snap);
        self.sermon_window(ctx, snap);
    }

    fn setlist_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(mut view) = self.setlist_import.take() else {
            return;
        };
        view.lists.settle();
        let mut open = true;
        let mut outcome = Outcome::Stay;
        egui::Window::new(t("import-voordienst-title"))
            .id(egui::Id::unique("import-voordienst"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| outcome = self.setlist_ui(ui, snap, &mut view));
        match outcome {
            Outcome::Stay if open => self.setlist_import = Some(view),
            Outcome::Stay | Outcome::Close => {}
            Outcome::Import(items, replace) => {
                self.run(Command::PlaylistImport {
                    list: PlaylistKind::Songs,
                    items,
                    replace,
                });
            }
        }
    }

    fn setlist_ui(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        view: &mut SetlistImport,
    ) -> Outcome {
        let lists = match &view.lists {
            Loading::Busy(_) => {
                busy(ui, t("import-loading-setlists"));
                return Outcome::Stay;
            }
            Loading::Failed(failure) => {
                if failed(ui, App::Voordienst, failure) {
                    view.lists = fetch_setlists(ui.ctx(), &self.addresses);
                }
                return Outcome::Stay;
            }
            Loading::Ready(lists) => lists.clone(),
        };
        if lists.is_empty() {
            ui.label(RichText::new(t("import-no-setlists")).color(palette::TEXT_DIM));
            return Outcome::Stay;
        }
        let height = LIST_HEIGHT;
        // A fixed row: the separator between the columns is as tall as it.
        let row = vec2(220.0 + 380.0 + 20.0, height);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Min), |ui| {
            ui.allocate_ui_with_layout(vec2(220.0, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(220.0);
                ui.set_height(height);
                super::section(ui, t("import-setlists"));
                egui::ScrollArea::vertical()
                    .id_salt("voordienst-lists")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for list in &lists {
                            let (when, about) = list.label();
                            let mut text = egui::text::LayoutJob::default();
                            text.append(
                                &when,
                                0.0,
                                egui::TextFormat::simple(
                                    crate::fonts::semibold(13.0),
                                    palette::TEXT,
                                ),
                            );
                            if !about.is_empty() {
                                text.append(
                                    &format!("\n{about}"),
                                    0.0,
                                    egui::TextFormat::simple(
                                        egui::FontId::proportional(11.0),
                                        palette::TEXT_DIM,
                                    ),
                                );
                            }
                            let picked = view.chosen == Some(list.id);
                            if ui.add(egui::Button::selectable(picked, text)).clicked() {
                                view.chosen = Some(list.id);
                            }
                        }
                    });
            });
            ui.separator();
            ui.allocate_ui_with_layout(vec2(380.0, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(380.0);
                ui.set_height(height);
                let Some(list) = view.chosen.and_then(|id| lists.iter().find(|l| l.id == id))
                else {
                    ui.label(RichText::new(t("import-pick-setlist")).color(palette::TEXT_DIM));
                    return;
                };
                super::section(ui, t("import-songs"));
                let key = (list.id, snap.library_revision);
                if view.matched.as_ref().is_none_or(|(k, _)| *k != key) {
                    let library = self
                        .library
                        .as_ref()
                        .and_then(|l| l.search("", usize::MAX).ok())
                        .unwrap_or_default();
                    view.matched = Some((key, integrations::match_songs(&list.songs, &library)));
                }
                self.setlist_songs_ui(ui, view, list);
            });
        });
        let Some(list) = view.chosen.and_then(|id| lists.iter().find(|l| l.id == id)) else {
            return Outcome::Stay;
        };
        let matched = view
            .matched
            .as_ref()
            .map(|(_, m)| m.as_slice())
            .unwrap_or_default();
        let mut items = Vec::new();
        let mut close = false;
        for (n, found) in matched.iter().enumerate() {
            match view.pick(list.id, n, found) {
                Pick::Exact(song) | Pick::ByHand(song) => items.push(song.id.to_string()),
                Pick::Close(song) => {
                    close = true;
                    items.push(song.id.to_string());
                }
                Pick::Skipped | Pick::Missing => {}
            }
        }
        let mut summary = tf(
            "import-songs-found",
            &[("count", &items.len()), ("total", &list.songs.len())],
        );
        if close {
            summary = format!("{summary} {}", t("import-songs-close"));
        }
        import_buttons(ui, &summary, items)
    }

    /// The picked setlist's songs: what each becomes, with Change… to pick
    /// another song from the library (or none).
    fn setlist_songs_ui(&mut self, ui: &mut egui::Ui, view: &mut SetlistImport, list: &Setlist) {
        let matched: Vec<Found> = view
            .matched
            .as_ref()
            .map(|(_, m)| m.clone())
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("voordienst-songs")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if list.songs.is_empty() {
                    ui.label(RichText::new(t("import-no-songs")).color(palette::TEXT_DIM));
                }
                for (n, (song, found)) in list.songs.iter().zip(&matched).enumerate() {
                    let pick = view.pick(list.id, n, found);
                    let mut change = false;
                    ui.horizontal_top(|ui| {
                        ui.label(
                            RichText::new(format!("{}", n + 1))
                                .small()
                                .color(palette::TEXT_DIM),
                        );
                        ui.vertical(|ui| {
                            ui.set_width(270.0);
                            let voordienst: &dyn std::fmt::Display = &song.title;
                            let (title, note) = match &pick {
                                Pick::Exact(found) => (RichText::new(&found.title), None),
                                Pick::Close(found) => (
                                    RichText::new(&found.title).color(palette::WARN),
                                    Some((
                                        tf("import-close-match", &[("title", voordienst)]),
                                        palette::WARN,
                                    )),
                                ),
                                Pick::ByHand(found) => (
                                    RichText::new(&found.title),
                                    Some((
                                        tf("import-by-hand", &[("title", voordienst)]),
                                        palette::TEXT_DIM,
                                    )),
                                ),
                                Pick::Skipped => (
                                    RichText::new(&song.title)
                                        .strikethrough()
                                        .color(palette::TEXT_DIM),
                                    Some((t("import-song-skipped").to_owned(), palette::TEXT_DIM)),
                                ),
                                Pick::Missing => (
                                    RichText::new(&song.title).color(palette::WARN),
                                    Some((t("import-song-missing").to_owned(), palette::WARN)),
                                ),
                            };
                            let label = ui.add(egui::Label::new(title).truncate());
                            if let Pick::Exact(found) = &pick
                                && found.title != song.title
                            {
                                label
                                    .on_hover_text(tf("import-song-as", &[("title", &song.title)]));
                            }
                            if let Some((note, colour)) = note {
                                ui.add(
                                    egui::Label::new(RichText::new(note).small().color(colour))
                                        .truncate(),
                                );
                            }
                        });
                        let open = view.search.as_ref().is_some_and(|(i, _)| *i == n);
                        let text = if matches!(pick, Pick::Missing | Pick::Skipped) {
                            t("import-choose")
                        } else {
                            t("import-change")
                        };
                        change = ui
                            .add(egui::Button::selectable(open, RichText::new(text).small()))
                            .on_hover_text(t("import-change-hint"))
                            .clicked();
                    });
                    if change {
                        view.search = if view.search.as_ref().is_some_and(|(i, _)| *i == n) {
                            None
                        } else {
                            view.focus_search = true;
                            Some((n, String::new()))
                        };
                    }
                    if view.search.as_ref().is_some_and(|(i, _)| *i == n) {
                        self.library_search_ui(ui, view, list.id, n);
                    }
                }
            });
    }

    /// A song's library search: type, then click a song (or press Enter for
    /// the first); or don't import the song at all.
    fn library_search_ui(&self, ui: &mut egui::Ui, view: &mut SetlistImport, list: i64, n: usize) {
        let Some((_, query)) = &mut view.search else {
            return;
        };
        let mut chosen: Option<Option<Option<SongSummary>>> = None;
        let mut cancel = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let field = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text(t("import-search-library"))
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut view.focus_search) {
                field.request_focus();
            }
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let results = self
                .library
                .as_ref()
                .and_then(|l| l.search(query, 8).ok())
                .unwrap_or_default();
            if results.is_empty() {
                ui.label(
                    RichText::new(t("import-search-none"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            for song in &results {
                let mut text = RichText::new(&song.title);
                if !song.authors.is_empty() {
                    text = RichText::new(format!("{}  ·  {}", song.title, song.authors));
                }
                if ui
                    .add(egui::Button::selectable(false, text).truncate())
                    .clicked()
                {
                    chosen = Some(Some(Some(song.clone())));
                }
            }
            if entered && let Some(first) = results.first() {
                chosen = Some(Some(Some(first.clone())));
            }
            ui.horizontal(|ui| {
                if ui.small_button(t("import-dont-import")).clicked() {
                    chosen = Some(Some(None));
                }
                if view.by_hand.contains_key(&(list, n))
                    && ui.small_button(t("import-back-to-match")).clicked()
                {
                    chosen = Some(None);
                }
                cancel = ui.small_button(t("cancel")).clicked();
            });
        });
        if cancel {
            view.search = None;
        }
        match chosen {
            Some(Some(song)) => {
                view.by_hand.insert((list, n), song);
                view.search = None;
            }
            Some(None) => {
                view.by_hand.remove(&(list, n));
                view.search = None;
            }
            None => {}
        }
    }

    fn sermon_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(mut view) = self.sermon_import.take() else {
            return;
        };
        view.services.settle();
        if let Some((_, refs)) = &mut view.file {
            let was_busy = matches!(refs, Loading::Busy(_));
            refs.settle();
            if was_busy && let Loading::Ready(found) = refs {
                view.rows = integrations::unique_refs(std::mem::take(found))
                    .into_iter()
                    .map(|reference| RefRow {
                        ticked: reference.is_reading(),
                        reference,
                        title: Err(String::new()),
                    })
                    .collect();
                view.titled = None;
            }
        }
        let mut open = true;
        let mut outcome = Outcome::Stay;
        egui::Window::new(t("import-vertaling-title"))
            .id(egui::Id::unique("import-vertaling"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| outcome = self.sermon_ui(ui, snap, &mut view));
        match outcome {
            Outcome::Stay if open => self.sermon_import = Some(view),
            Outcome::Stay | Outcome::Close => {}
            Outcome::Import(items, replace) => {
                self.run(Command::PlaylistImport {
                    list: PlaylistKind::Passages,
                    items,
                    replace,
                });
            }
        }
    }

    fn sermon_ui(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        view: &mut SermonImport,
    ) -> Outcome {
        let services = match &view.services {
            Loading::Busy(_) => {
                busy(ui, t("import-loading-services"));
                return Outcome::Stay;
            }
            Loading::Failed(failure) => {
                if failed(ui, App::Vertaling, failure) {
                    view.services = fetch_services(ui.ctx(), &self.addresses);
                }
                return Outcome::Stay;
            }
            Loading::Ready(services) => services.clone(),
        };
        if services.is_empty() {
            ui.label(RichText::new(t("import-no-services")).color(palette::TEXT_DIM));
            return Outcome::Stay;
        }
        let translation = self.translation(snap).unwrap_or_default();
        let zone = jiff::tz::TimeZone::system();
        let today = jiff::ZonedDateTime::now().date();
        let mut pick_file: Option<String> = None;
        let height = LIST_HEIGHT;
        // A fixed row: the separator between the columns is as tall as it.
        let row = vec2(250.0 + 380.0 + 20.0, height);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Min), |ui| {
            ui.allocate_ui_with_layout(vec2(250.0, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(250.0);
                ui.set_height(height);
                super::section(ui, t("import-services"));
                egui::ScrollArea::vertical()
                    .id_salt("vertaling-services")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for service in &services {
                            let open = view.service.as_deref() == Some(service.id.as_str());
                            if ui
                                .add(
                                    egui::Button::selectable(
                                        open,
                                        RichText::new(&service.name).strong(),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&service.name)
                                .clicked()
                            {
                                view.service = Some(service.id.clone());
                                // One sermon: it is the one.
                                if let [only] = service.files.as_slice() {
                                    pick_file = Some(only.id.clone());
                                }
                            }
                            if !open {
                                continue;
                            }
                            if service.files.is_empty() {
                                ui.label(
                                    RichText::new(t("import-no-files"))
                                        .small()
                                        .color(palette::TEXT_DIM),
                                );
                            }
                            for file in &service.files {
                                let picked =
                                    view.file.as_ref().is_some_and(|(id, _)| *id == file.id);
                                // When it was uploaded or last changed, so
                                // last week's sermon is told from the new one.
                                let changed = file
                                    .modified
                                    .as_deref()
                                    .and_then(|m| integrations::changed(m, &zone, today))
                                    .map(|(when, days)| {
                                        tf(
                                            "import-changed",
                                            &[("when", &when), ("ago", &ago(days))],
                                        )
                                    });
                                ui.horizontal_top(|ui| {
                                    ui.add_space(12.0);
                                    ui.vertical(|ui| {
                                        if ui
                                            .add(
                                                egui::Button::selectable(
                                                    picked,
                                                    RichText::new(&file.name).small(),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(&file.name)
                                            .clicked()
                                        {
                                            pick_file = Some(file.id.clone());
                                        }
                                        if let Some(changed) = &changed {
                                            ui.label(
                                                RichText::new(changed)
                                                    .size(10.5)
                                                    .color(palette::TEXT_DIM),
                                            );
                                        }
                                    });
                                });
                            }
                        }
                    });
            });
            ui.separator();
            ui.allocate_ui_with_layout(vec2(380.0, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(380.0);
                ui.set_height(height);
                self.sermon_refs_ui(ui, snap, view, &translation);
            });
        });
        if let Some(file) = pick_file
            && view.file.as_ref().is_none_or(|(id, _)| *id != file)
        {
            let refs = fetch_refs(ui.ctx(), &self.addresses, file.clone());
            view.file = Some((file, refs));
            view.rows.clear();
        }
        if !matches!(view.file, Some((_, Loading::Ready(_)))) || view.rows.is_empty() {
            return Outcome::Stay;
        }
        let items: Vec<String> = view
            .rows
            .iter()
            .filter(|r| r.ticked && r.title.is_ok())
            .map(|r| r.reference.spec())
            .collect();
        let summary = tf(
            "import-passages-ticked",
            &[("count", &items.len()), ("translation", &translation)],
        );
        import_buttons(ui, &summary, items)
    }

    /// The picked sermon's references, ticked or not.
    fn sermon_refs_ui(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        view: &mut SermonImport,
        translation: &str,
    ) {
        let Some((file, refs)) = &mut view.file else {
            ui.label(RichText::new(t("import-pick-sermon")).color(palette::TEXT_DIM));
            return;
        };
        match refs {
            Loading::Busy(_) => {
                busy(ui, t("import-reading-sermon"));
                ui.label(
                    RichText::new(t("import-reading-sermon-hint"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
                return;
            }
            Loading::Failed(failure) => {
                if failed(ui, App::Vertaling, failure) {
                    *refs = fetch_refs(ui.ctx(), &self.addresses, file.clone());
                }
                return;
            }
            Loading::Ready(_) => {}
        }
        // What each passage is called in the translation in use, or why it
        // cannot be read there.
        let key = (translation.to_owned(), snap.library_revision);
        if view.titled.as_ref() != Some(&key)
            && let Some(bibles) = &self.bibles
        {
            for row in &mut view.rows {
                row.title = bibles
                    .passage(translation, &row.reference.spec())
                    .map(|p| p.title());
            }
            view.titled = Some(key);
        }
        let mut tick: Option<bool> = None;
        ui.horizontal(|ui| {
            super::section(ui, t("import-references"));
            if view.rows.is_empty() {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .small_button(t("import-readings-only"))
                    .on_hover_text(t("import-readings-only-hint"))
                    .clicked()
                {
                    tick = Some(false);
                }
                if ui
                    .small_button(t("import-select-all"))
                    .on_hover_text(t("import-select-all-hint"))
                    .clicked()
                {
                    tick = Some(true);
                }
            });
        });
        if let Some(all) = tick {
            for row in &mut view.rows {
                row.ticked = row.title.is_ok() && (all || row.reference.is_reading());
            }
        }
        if view.rows.is_empty() {
            ui.label(RichText::new(t("import-no-references")).color(palette::TEXT_DIM));
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("vertaling-refs")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for row in &mut view.rows {
                    ui.horizontal(|ui| {
                        let kind = match row.reference.kind.as_str() {
                            "reading" => t("import-kind-reading"),
                            "quote" => t("import-kind-quote"),
                            "mention" => t("import-kind-mention"),
                            other => other,
                        };
                        match &row.title {
                            Ok(title) => {
                                ui.checkbox(&mut row.ticked, title.as_str());
                            }
                            Err(why) => {
                                ui.add_enabled(
                                    false,
                                    egui::Checkbox::new(
                                        &mut false,
                                        RichText::new(&row.reference.reference)
                                            .color(palette::WARN),
                                    ),
                                )
                                .on_disabled_hover_text(why.as_str());
                            }
                        }
                        ui.label(RichText::new(kind).small().color(palette::TEXT_DIM));
                    });
                }
            });
    }
}

/// "today", "yesterday", "5 days ago".
fn ago(days: i32) -> String {
    match days {
        ..=0 => t("import-today").to_owned(),
        1 => t("import-yesterday").to_owned(),
        _ => tf("import-days-ago", &[("count", &days)]),
    }
}

/// A spinner and what is being waited for.
fn busy(ui: &mut egui::Ui, what: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(RichText::new(what).color(palette::TEXT_DIM));
    });
}

/// Why a call failed, and Try Again; true when that is clicked.
fn failed(ui: &mut egui::Ui, app: App, failure: &Failure) -> bool {
    let name: &dyn std::fmt::Display = &app.name();
    let text = match failure {
        Failure::NoToken => tf("import-no-token", &[("app", name)]),
        Failure::Refused => tf("import-refused", &[("app", name)]),
        Failure::Other(why) => tf("import-failed", &[("app", name), ("why", why)]),
    };
    ui.label(RichText::new(text).color(palette::WARN));
    ui.add_space(6.0);
    ui.button(t("import-try-again")).clicked()
}

/// The summary and the two ways to import: in place of the playlist (the
/// default, prominent) or at its end.
fn import_buttons(ui: &mut egui::Ui, summary: &str, items: Vec<String>) -> Outcome {
    ui.separator();
    ui.label(RichText::new(summary).small().color(palette::TEXT_DIM));
    let mut outcome = Outcome::Stay;
    let any = !items.is_empty();
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 30.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            let replace = egui::Button::new(
                RichText::new(t("import-replace"))
                    .font(crate::fonts::semibold(13.0))
                    .color(egui::Color32::WHITE),
            )
            .fill(palette::accent_border())
            .min_size(vec2(0.0, 26.0));
            if ui
                .add_enabled(any, replace)
                .on_hover_text(t("import-replace-hint"))
                .clicked()
            {
                outcome = Outcome::Import(items.clone(), true);
            }
            if ui
                .add_enabled(
                    any,
                    egui::Button::new(RichText::new(t("import-append")).small()).frame(false),
                )
                .on_hover_text(t("import-append-hint"))
                .clicked()
            {
                outcome = Outcome::Import(items.clone(), false);
            }
            if ui.button(t("cancel")).clicked() {
                outcome = Outcome::Close;
            }
        },
    );
    outcome
}

#[cfg(test)]
impl Workspace {
    /// Opens the Voordienst window on a made-up setlist, for the UI
    /// snapshot test.
    pub(crate) fn open_setlist_import_for_test(&mut self) {
        let lists: Vec<Setlist> = serde_json::from_str(
            r#"[{"id":1,"date":"2026-12-20T10:00:00","service_type":"Zondagochtend","leader":"Anna",
                 "songs":[{"position":0,"title":"Morning light"},{"position":1,"title":"Nieuw lied",
                 "original_title":"Één lied"},{"position":2,"title":"Not Here Yet"},
                 {"position":3,"title":"Evening Hymns (live)"}]},
                {"id":2,"date":"2026-12-24T19:30:00","service_type":"Kerstavond","songs":[]}]"#,
        )
        .unwrap_or_default();
        self.sermon_import = None;
        self.setlist_import = Some(SetlistImport {
            lists: Loading::Ready(lists),
            chosen: Some(1),
            matched: None,
            by_hand: HashMap::new(),
            search: Some((2, "e".into())),
            focus_search: false,
        });
    }

    /// Opens the Vertaling window on a made-up sermon, for the UI snapshot
    /// test.
    pub(crate) fn open_sermon_import_for_test(&mut self) {
        let services: Vec<Service> = serde_json::from_str(
            r#"[{"id":"id:a","name":"2026-12-20 Zondagochtend","files":[
                   {"id":"id:f1","name":"Preek De verloren zoon.docx","modified":"2026-12-11T21:14:03Z"},
                   {"id":"id:f2","name":"Kindermoment.pdf","modified":"2026-12-04T09:02:00Z"}]},
                {"id":"id:b","name":"2026-12-13 Zondagochtend","files":[]}]"#,
        )
        .unwrap_or_default();
        let refs: Vec<BibleRef> = serde_json::from_str(
            r#"[{"reference":"Psalm 23:1-3","book":"PSA","chapter":23,"verse_start":1,"verse_end":3,"kind":"reading"},
                {"reference":"1 Korinthe 13:4","book":"1CO","chapter":13,"verse_start":4,"kind":"quote"},
                {"reference":"Johannes 3:16","book":"JHN","chapter":3,"verse_start":16,"kind":"mention"},
                {"reference":"Tobit 1:1","book":"TOB","chapter":1,"verse_start":1,"kind":"mention"}]"#,
        )
        .unwrap_or_default();
        self.setlist_import = None;
        self.sermon_import = Some(SermonImport {
            services: Loading::Ready(services),
            service: Some("id:a".into()),
            file: Some(("id:f1".into(), Loading::Ready(Vec::new()))),
            rows: refs
                .into_iter()
                .map(|reference| RefRow {
                    ticked: reference.is_reading(),
                    reference,
                    title: Err(String::new()),
                })
                .collect(),
            titled: None,
        });
    }

    pub(crate) fn close_imports_for_test(&mut self) {
        self.setlist_import = None;
        self.sermon_import = None;
    }
}
