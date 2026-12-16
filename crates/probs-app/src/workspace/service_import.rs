//! Import from Voordienst and Vertaling (FB-49). The ⟳ next to the song
//! playlist lists Voordienst's setlists; next to the Bible playlist, the
//! services of Vertaling and their sermon files. Picking one shows what it
//! holds, and Import puts that in the playlist with one `playlist.import`:
//! in place of what the playlist holds (the default), or at the end.
//!
//! Songs this Mac's library lacks are listed and skipped. Of a sermon's
//! references, the readings are ticked; quotes and mentions can be ticked
//! too. Passages are read in the translation in use, like + Passage.

use std::sync::Arc;

use egui::{Align, Layout, RichText, vec2};
use probs_core::bible::BibleLibrary;
use probs_core::model::PlaylistKind;
use probs_core::{Command, Snapshot};
use probs_lyrics::SongSummary;

use super::Workspace;
use crate::i18n::{t, tf};
use crate::integrations::{self, App, BibleRef, Failure, Job, Service, Setlist, SharedAddresses};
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
}

/// A setlist's songs as found in this Mac's library, and what that was
/// worked out for: the setlist and the library revision.
type Matched = ((i64, u64), Vec<Option<SongSummary>>);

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

    /// Both import windows; Esc closes them.
    pub(super) fn import_windows(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        if (self.setlist_import.is_some() || self.sermon_import.is_some())
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.setlist_import = None;
            self.sermon_import = None;
            return;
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
                let matched = view
                    .matched
                    .as_ref()
                    .map(|(_, m)| m.as_slice())
                    .unwrap_or_default();
                egui::ScrollArea::vertical()
                    .id_salt("voordienst-songs")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if list.songs.is_empty() {
                            ui.label(RichText::new(t("import-no-songs")).color(palette::TEXT_DIM));
                        }
                        for (n, (song, found)) in list.songs.iter().zip(matched).enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{}", n + 1))
                                        .small()
                                        .color(palette::TEXT_DIM),
                                );
                                match found {
                                    Some(found) => {
                                        let label = ui.label(&found.title);
                                        if found.title != song.title {
                                            label.on_hover_text(tf(
                                                "import-song-as",
                                                &[("title", &song.title)],
                                            ));
                                        }
                                    }
                                    None => {
                                        ui.label(RichText::new(&song.title).color(palette::WARN));
                                        ui.label(
                                            RichText::new(t("import-song-missing"))
                                                .small()
                                                .color(palette::WARN),
                                        );
                                    }
                                }
                            });
                        }
                    });
            });
        });
        let Some(list) = view.chosen.and_then(|id| lists.iter().find(|l| l.id == id)) else {
            return Outcome::Stay;
        };
        let found: Vec<String> = view
            .matched
            .as_ref()
            .map(|(_, m)| m.iter().flatten().map(|s| s.id.to_string()).collect())
            .unwrap_or_default();
        let summary = tf(
            "import-songs-found",
            &[("count", &found.len()), ("total", &list.songs.len())],
        );
        import_buttons(ui, &summary, found)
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
                                ui.horizontal(|ui| {
                                    ui.add_space(12.0);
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
        super::section(ui, t("import-references"));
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
            .fill(palette::ACCENT_BORDER)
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
                 {"position":3,"title":"Evening Hymn"}]},
                {"id":2,"date":"2026-12-24T19:30:00","service_type":"Kerstavond","songs":[]}]"#,
        )
        .unwrap_or_default();
        self.sermon_import = None;
        self.setlist_import = Some(SetlistImport {
            lists: Loading::Ready(lists),
            chosen: Some(1),
            matched: None,
        });
    }

    /// Opens the Vertaling window on a made-up sermon, for the UI snapshot
    /// test.
    pub(crate) fn open_sermon_import_for_test(&mut self) {
        let services: Vec<Service> = serde_json::from_str(
            r#"[{"id":"id:a","name":"2026-12-20 Zondagochtend","files":[
                   {"id":"id:f1","name":"Preek De verloren zoon.docx"},
                   {"id":"id:f2","name":"Kindermoment.pdf"}]},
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
