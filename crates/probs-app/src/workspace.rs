//! The operator workspace (M1-06 to M1-11): toolbar, screen columns with Live
//! and Preview monitors, scene list and layer stack, the inspector, and the
//! bottom dock with the element library and Timers & Messages (M3-06,
//! [`timers`]). Text-based elements get a Text style section in the
//! inspector ([`text_style`]).
//!
//! Everything shown comes from the engine's [`Snapshot`]; every change is a
//! [`Command`] sent to the engine (the golden rule), so the API can do it too.
//! The state here is view state only: selection, column width, dialogs.
//!
//! Monitors draw a wireframe of each scene (colour fills, text and media
//! outlines). Real rendering replaces it in M2.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align, Color32, CornerRadius, Layout, RichText, Sense, Stroke, StrokeKind, vec2};
use egui_dock::{DockArea, DockState, TabViewer};
use probs_core::command::Ref;
use probs_core::ids::{ItemId, OutputId, SceneId, ScreenId, SectionId, SourceId};
use probs_core::live::{LiveState, Panic, slide_index};
use probs_core::model::{
    FrameRate, Mode, ModeOverride, Project, SceneDef, SceneItem, SceneSection, Screen, Source,
    SourceKind, Transform, TransitionKind, TransitionSpec,
};
use probs_core::outputs::{OutputBinding, OutputTarget};
use probs_core::props::{PropValue, Rgba, effective};
use probs_core::{Command, EngineHandle, Origin, Reply, Snapshot};
use probs_media::MediaStatus;
use probs_render::thread::ScreenStats;
use serde::{Deserialize, Serialize};

use crate::canvas_editor::{CanvasEditor, EditorAction};
use crate::decklink::{self, DeckLinkOutStatus, Driver};
use crate::fonts;
use crate::i18n::{t, tf};
use crate::inputs::{Devices, InputStatus};
use crate::media::PlayStatus;
use crate::ndi_out::NdiOutStatus;
use crate::theme::palette;
use probs_platform_macos::audio::AudioDevice;

mod audio;
mod bible;
mod inputs;
mod lyrics;
mod multi;
mod screen_header;
mod screens;

pub(crate) use bible::open_bibles;
mod text_style;
mod themes;
mod timers;

const MIN_COLUMN: f32 = 240.0;
/// The width of an element tile in the Elements tab, inside its margin.
const ELEMENT_TILE_WIDTH: f32 = 150.0;
const MAX_COLUMN: f32 = 640.0;

/// Tabs of the bottom dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Tab {
    Elements,
    Lyrics,
    Bible,
    Media,
    Timers,
    Audio,
    /// FB-20; added after the others, so saved layouts get it at the end.
    Themes,
}

impl Tab {
    fn title(self) -> &'static str {
        match self {
            Self::Elements => t("tab-elements"),
            Self::Lyrics => t("tab-lyrics"),
            Self::Bible => t("tab-bible"),
            Self::Media => t("tab-media"),
            Self::Timers => t("tab-timers"),
            Self::Audio => t("tab-audio"),
            Self::Themes => t("tab-themes"),
        }
    }
}

/// View preferences kept between launches (per Mac), next to settings.json.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WorkspacePrefs {
    pub(crate) last_project: Option<PathBuf>,
    /// The width of new screen columns.
    pub(crate) column_width: f32,
    /// Each screen column's own width (FB-03).
    pub(crate) column_widths: HashMap<ScreenId, f32>,
    pub(crate) dock: DockState<Tab>,
    /// The Bible translation used last (its abbreviation).
    pub(crate) bible_translation: Option<String>,
}

impl Default for WorkspacePrefs {
    fn default() -> Self {
        Self {
            last_project: None,
            column_width: 320.0,
            column_widths: HashMap::new(),
            bible_translation: None,
            dock: DockState::new(vec![
                Tab::Elements,
                Tab::Lyrics,
                Tab::Bible,
                Tab::Media,
                Tab::Timers,
                Tab::Themes,
                Tab::Audio,
            ]),
        }
    }
}

impl WorkspacePrefs {
    fn path() -> PathBuf {
        crate::settings::Settings::path().with_file_name("workspace.json")
    }

    pub(crate) fn load() -> Self {
        let mut prefs: Self = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // A layout saved before a tab existed gets it (FB-20: Themes).
        if prefs.dock.find_tab(&Tab::Themes).is_none() {
            prefs.dock.push_to_first_leaf(Tab::Themes);
        }
        prefs
    }

    pub(crate) fn save(&self) {
        let path = Self::path();
        let result = serde_json::to_vec_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|json| {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, json)
            });
        if let Err(e) = result {
            tracing::warn!("could not save {}: {e}", path.display());
        }
    }
}

/// The inspector's title while it is edited: renames the element (FB-15).
struct TitleEdit {
    source: SourceId,
    /// The name before editing.
    name: String,
    text: String,
    focused: bool,
}

/// The Duplicate dialog of a scene (FB-14): which elements the copy gets
/// copies of instead of sharing them.
struct DuplicateScene {
    scene: SceneId,
    /// The column it was opened from: it shows the copy afterwards.
    screen: ScreenId,
    name: String,
    copies: Vec<SourceId>,
}

/// A rename in progress.
struct Rename {
    target: RenameTarget,
    text: String,
}

#[derive(Clone)]
enum RenameTarget {
    Scene(SceneId),
    Section(SectionId),
    Source(SourceId),
    Message(probs_core::ids::MessageId),
}

/// File actions the shell carries out (they need native dialogs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileAction {
    New,
    Open,
    Save,
    SaveAs,
}

/// A connected display, as the output pickers list it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DisplayChoice {
    pub(crate) uuid: String,
    pub(crate) name: String,
    pub(crate) size: [u32; 2],
    /// This window is on it: an output there covers the controls.
    pub(crate) hosts_control: bool,
    /// Where macOS arranges it, in points: x, y, width, height.
    pub(crate) frame: [f32; 4],
    pub(crate) hz: Option<u32>,
}

pub(crate) struct Workspace {
    engine: EngineHandle,
    pub(crate) prefs: WorkspacePrefs,
    selected_item: Option<ItemId>,
    selected_source: Option<SourceId>,
    /// The inspector's title being renamed (FB-15).
    title_edit: Option<TitleEdit>,
    /// The inspector was asked for with nothing selected (toolbar, ⌥⌘I).
    inspector_open: bool,
    /// The scene whose layers each column shows.
    editing: HashMap<ScreenId, SceneId>,
    /// The column worked in last: ⌘V pastes into its scene (FB-09).
    active_screen: Option<ScreenId>,
    /// The layer ⌘C copied, and the text it put on the clipboard: ⌘V
    /// pastes the layer while the clipboard still holds that text.
    copied: Option<(ItemId, String)>,
    /// The Elements tab's kind filter and search text (FB-09).
    element_filter: ElementFilter,
    element_search: String,
    rename: Option<Rename>,
    /// The Duplicate dialog of a scene (FB-14).
    duplicate: Option<DuplicateScene>,
    screen_settings: Option<ScreenId>,
    /// A message for the status bar, e.g. a refused command.
    pub(crate) notice: Option<(String, Instant)>,
    /// A one-off message shown as a dialog (e.g. restored changes).
    pub(crate) dialog: Option<String>,
    /// A file action the toolbar asked for, picked up by the shell.
    pub(crate) file_request: Option<FileAction>,
    /// Each screen's program and preview canvases, drawn by the render thread.
    pub(crate) canvases: HashMap<ScreenId, [egui::TextureId; 2]>,
    pub(crate) render_stats: HashMap<ScreenId, ScreenStats>,
    /// Image files that are missing, online-only, unreadable or loading.
    pub(crate) media_status: HashMap<PathBuf, MediaStatus>,
    /// Connected displays, for the output pickers.
    pub(crate) displays: Vec<DisplayChoice>,
    /// The canvas editor, when open (it replaces the columns).
    canvas_editor: Option<CanvasEditor>,
    /// The editor's canvas as the render thread draws it: screen, scene,
    /// texture.
    pub(crate) editor_canvas: Option<(ScreenId, SceneId, egui::TextureId)>,
    /// The images of each slideshow folder, in show order.
    pub(crate) slide_folders: HashMap<PathBuf, Arc<Vec<PathBuf>>>,
    /// The length of each played video, or why it does not play.
    pub(crate) video_status: HashMap<SourceId, PlayStatus>,
    /// The sound output devices connected now.
    pub(crate) audio_devices: Vec<AudioDevice>,
    /// How each live input element is doing (M7).
    pub(crate) input_status: HashMap<SourceId, InputStatus>,
    /// How each engaged NDI output is doing.
    pub(crate) ndi_status: HashMap<OutputId, NdiOutStatus>,
    /// How each engaged DeckLink output is doing.
    pub(crate) decklink_status: HashMap<OutputId, DeckLinkOutStatus>,
    /// The cameras, windows, NDI sources and DeckLink connectors the
    /// pickers offer.
    pub(crate) devices: Arc<Devices>,
    /// Whether the NDI Runtime is installed.
    pub(crate) ndi_installed: bool,
    /// A picker showed windows this frame: the shell keeps them listed.
    pub(crate) wants_windows: bool,
    /// The timer whose form is open in Timers & Messages.
    timer_edit: Option<timers::TimerEdit>,
    /// The quick message being typed.
    quick_message: String,
    /// The Themes window (FB-20).
    themes: themes::ThemesView,
    /// The sound meters (M7-08), fed by the shell every frame.
    pub(crate) meters: audio::Meters,
    /// How each camera's sound is doing (M7-08).
    pub(crate) input_sound: HashMap<SourceId, crate::inputs::SoundIn>,
    /// Rows picked with Shift or ⌘ (FB-18).
    picks: multi::Picks,
    /// This Mac's song library (`None` if it could not be opened).
    library: Option<Arc<probs_lyrics::Library>>,
    lyrics: lyrics::LyricsView,
    /// This Mac's Bible library (`None` if it could not be opened).
    bibles: Option<Arc<probs_bible::Bibles>>,
    bible: bible::BibleView,
}

impl Workspace {
    pub(crate) fn new(
        engine: EngineHandle,
        prefs: WorkspacePrefs,
        library: Option<Arc<probs_lyrics::Library>>,
        bibles: Option<Arc<probs_bible::Bibles>>,
    ) -> Self {
        Self {
            engine,
            prefs,
            selected_item: None,
            selected_source: None,
            title_edit: None,
            inspector_open: false,
            editing: HashMap::new(),
            active_screen: None,
            copied: None,
            element_filter: ElementFilter::All,
            element_search: String::new(),
            rename: None,
            duplicate: None,
            screen_settings: None,
            notice: None,
            dialog: None,
            file_request: None,
            canvases: HashMap::new(),
            render_stats: HashMap::new(),
            media_status: HashMap::new(),
            displays: Vec::new(),
            canvas_editor: None,
            editor_canvas: None,
            slide_folders: HashMap::new(),
            video_status: HashMap::new(),
            audio_devices: Vec::new(),
            input_status: HashMap::new(),
            ndi_status: HashMap::new(),
            decklink_status: HashMap::new(),
            devices: Arc::default(),
            ndi_installed: false,
            wants_windows: false,
            timer_edit: None,
            quick_message: String::new(),
            themes: themes::ThemesView::default(),
            meters: audio::Meters::default(),
            input_sound: HashMap::new(),
            picks: multi::Picks::default(),
            library,
            lyrics: lyrics::LyricsView::default(),
            bibles,
            bible: bible::BibleView::default(),
        }
    }

    /// Picks scenes in a column and elements (FB-18), for the UI snapshot
    /// test.
    #[cfg(test)]
    pub(crate) fn pick_for_test(
        &mut self,
        screen: ScreenId,
        scenes: Vec<SceneId>,
        elements: Vec<SourceId>,
    ) {
        self.picks.scenes.ids = scenes;
        self.picks.scenes_on = Some(screen);
        self.picks.elements.ids = elements;
        self.selected_item = None;
        self.element_filter = ElementFilter::All;
    }

    /// Shows only live video in the Elements tab, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn filter_live_video_for_test(&mut self) {
        self.element_filter = ElementFilter::Inputs;
    }

    /// Opens a dock tab, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn show_tab_for_test(&mut self, tab: Tab) {
        if let Some(found) = self.prefs.dock.find_tab(&tab) {
            let _ = self.prefs.dock.set_active_tab(found);
        }
    }

    fn rename_message(&mut self, id: probs_core::ids::MessageId, name: &str) {
        self.rename = Some(Rename {
            target: RenameTarget::Message(id),
            text: name.to_owned(),
        });
    }

    /// The scene the canvas editor shows, for the render thread.
    pub(crate) fn editor_target(&self) -> Option<(ScreenId, SceneId)> {
        self.canvas_editor.as_ref().map(|e| (e.screen, e.scene))
    }

    fn open_editor(&mut self, screen: ScreenId, scene: SceneId) {
        self.editing.insert(screen, scene);
        self.canvas_editor = Some(CanvasEditor::new(screen, scene));
    }

    /// Closes the Duplicate… dialog, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn close_duplicate_for_test(&mut self) {
        self.duplicate = None;
    }

    #[cfg(test)]
    pub(crate) fn selected_source_for_test(&self) -> Option<SourceId> {
        self.selected_source
    }

    /// Selects an element and closes the canvas editor, for the UI snapshot
    /// test.
    #[cfg(test)]
    pub(crate) fn select_source_for_test(&mut self, source: SourceId) {
        self.canvas_editor = None;
        self.selected_item = None;
        self.selected_source = Some(source);
    }

    /// Opens a screen's settings window, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn open_screen_settings_for_test(&mut self, screen: ScreenId) {
        self.screen_settings = Some(screen);
    }

    /// Opens the Duplicate dialog of the scene with the most elements, with
    /// its first own element set to Copy, for the UI snapshot test (FB-14).
    #[cfg(test)]
    pub(crate) fn open_duplicate_for_test(&mut self, project: &Project) {
        self.screen_settings = None;
        let count = |scene: SceneId| {
            project
                .screens
                .iter()
                .filter_map(|s| s.instances.get(&scene))
                .map(|i| i.items.len())
                .sum::<usize>()
        };
        let Some(scene) = project.scenes.iter().max_by_key(|s| count(s.id)) else {
            return;
        };
        let copy = project
            .screens
            .iter()
            .filter_map(|s| s.instances.get(&scene.id))
            .flat_map(|i| i.items.iter().rev())
            .filter_map(|item| project.sources.get(&item.source))
            .find(|source| !source.kind.is_builtin())
            .map(|source| source.id);
        self.duplicate = Some(DuplicateScene {
            scene: scene.id,
            screen: project.screens[0].id,
            name: String::new(),
            copies: copy.into_iter().collect(),
        });
    }

    /// Clears the selection (hiding the inspector), for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn clear_selection_for_test(&mut self) {
        self.close_inspector();
    }

    /// Opens the canvas editor with safe areas and a selected layer, for the
    /// UI snapshot test.
    #[cfg(test)]
    pub(crate) fn edit_for_test(&mut self, screen: ScreenId, scene: SceneId, item: ItemId) {
        self.open_editor(screen, scene);
        if let Some(editor) = &mut self.canvas_editor {
            editor.safe_areas = true;
        }
        self.selected_item = Some(item);
    }

    pub(crate) fn engine(&self) -> &EngineHandle {
        &self.engine
    }

    /// Runs a command and shows its error, if any, in the status bar.
    pub(crate) fn run(&mut self, command: Command) -> Option<Reply> {
        match self.engine.execute(command, Origin::Ui) {
            Ok(reply) => Some(reply),
            Err(error) => {
                self.notice = Some((error.to_string(), Instant::now()));
                None
            }
        }
    }

    /// The window title: project name and edited state.
    pub(crate) fn title(snap: &Snapshot) -> String {
        let name = snap.path.as_ref().and_then(|p| p.file_stem()).map_or_else(
            || t("untitled").to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        if snap.edited {
            format!("{name} — {}", t("edited"))
        } else {
            name
        }
    }

    /// Draws the workspace inside the window (below the status bar).
    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        let snap = self.engine.snapshot();
        self.shortcuts(ui.ctx(), &snap);
        self.toolbar(ui, &snap);
        if self.inspector_visible(&snap) {
            egui::Panel::right("inspector")
                .resizable(true)
                .default_size(300.0)
                .min_size(240.0)
                .frame(
                    egui::Frame::NONE
                        .fill(palette::BG_PANEL)
                        .inner_margin(egui::Margin::same(10)),
                )
                .show(ui, |ui| self.inspector(ui, &snap));
        }
        egui::Panel::bottom("dock")
            .resizable(true)
            .default_size(230.0)
            .min_size(120.0)
            .frame(egui::Frame::NONE.fill(palette::BG_PANEL))
            .show(ui, |ui| self.dock(ui, &snap));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(palette::BG_APP)
                    .inner_margin(egui::Margin::same(8)),
            )
            .show(ui, |ui| {
                // FB-05: a click on an empty spot clears the selection, which
                // hides the inspector. Registered first, so every widget
                // drawn on top of it gets its own clicks.
                let id = egui::Id::unique("workspace-empty");
                let empty = ui.interact(ui.max_rect(), id, Sense::click());
                if self.canvas_editor.is_some() {
                    self.editor_panel(ui, &snap);
                } else {
                    self.columns(ui, &snap);
                }
                if empty.clicked() {
                    self.close_inspector();
                }
            });
        self.dialogs(ui.ctx(), &snap);
        if let Some(after) = self.meters.next_look() {
            ui.ctx().request_repaint_after(after);
        }
    }

    /// The inspector shows while something is selected, or when asked for
    /// (FB-05: hidden otherwise, so the columns get the room).
    fn inspector_visible(&self, snap: &Snapshot) -> bool {
        let project = &snap.project;
        self.inspector_open
            || self
                .selected_item
                .is_some_and(|id| project.item(id).is_some())
            || self
                .selected_source
                .is_some_and(|id| project.sources.contains_key(&id))
    }

    /// Shows or hides the inspector; hiding it also clears the selection.
    fn toggle_inspector(&mut self, snap: &Snapshot) {
        if self.inspector_visible(snap) {
            self.close_inspector();
        } else {
            self.inspector_open = true;
        }
    }

    /// Whether the inspector shows now, for the status bar's toggle.
    pub(crate) fn inspector_shown(&self) -> bool {
        self.inspector_visible(&self.engine.snapshot())
    }

    /// The status bar's Inspector toggle.
    pub(crate) fn toggle_inspector_now(&mut self) {
        let snap = self.engine.snapshot();
        self.toggle_inspector(&snap);
    }

    fn close_inspector(&mut self) {
        self.inspector_open = false;
        self.selected_item = None;
        self.selected_source = None;
    }

    fn shortcuts(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let inspector = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::ALT, Key::I);
        if ctx.input_mut(|i| i.consume_shortcut(&inspector)) {
            self.toggle_inspector(snap);
        }
        let redo = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        let undo = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
        // Check the longer shortcut first: ⌘Z also matches ⇧⌘Z.
        if ctx.input_mut(|i| i.consume_shortcut(&redo)) && snap.can_redo {
            self.run(Command::Redo);
        } else if ctx.input_mut(|i| i.consume_shortcut(&undo)) && snap.can_undo {
            self.run(Command::Undo);
        }
        let delete = ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace));
        if delete && let Some(item) = self.selected_item.take() {
            self.run(Command::ItemRemove { item });
        }
        self.clipboard_keys(ctx, snap);
        self.slide_keys(ctx, snap);
    }

    /// ⌘C copies the selected layer; ⌘V pastes it as the same element and
    /// ⇧⌘V as an independent copy, into the scene worked in (FB-09).
    /// egui-winit turns ⌘C and ⌘V into Copy and Paste events (⌘V only with
    /// text on the clipboard, hence the layer's name goes there).
    fn clipboard_keys(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        use egui::{Event, Key, KeyboardShortcut, Modifiers};
        let (copy, pasted) = ctx.input(|i| {
            let copy = i.events.iter().any(|e| matches!(e, Event::Copy));
            let pasted = i.events.iter().find_map(|e| match e {
                Event::Paste(text) => Some(text.clone()),
                _ => None,
            });
            (copy, pasted)
        });
        if copy && let Some(item) = self.selected_item {
            self.copy_layer(ctx, &snap.project, item);
        }
        let as_copy = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
        let independent = ctx.input_mut(|i| i.consume_shortcut(&as_copy));
        let ours = pasted.is_some_and(|text| {
            self.copied
                .as_ref()
                .is_some_and(|(_, copied)| copied.trim() == text.trim())
        });
        if (independent || ours)
            && self.copied.is_some()
            && let Some((screen, scene)) = self.paste_target(snap)
        {
            self.paste_into(screen, scene, independent);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        egui::Panel::top("toolbar")
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(palette::BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(Self::title(snap)).font(fonts::semibold(14.0)));
                    ui.add_space(12.0);
                    let all = egui::Button::new(
                        RichText::new(t("transition-all"))
                            .color(Color32::WHITE)
                            .strong(),
                    )
                    .fill(palette::LIVE);
                    if ui.add(all).clicked() {
                        self.run(Command::TransitionAll);
                    }
                    if ui.button(t("clear-all")).clicked() {
                        self.run(Command::ScreenClear { screen: None });
                    }
                    ui.add_space(8.0);
                    let spec = snap.project.settings.default_transition;
                    let picker = tf(
                        "transition-picker",
                        &[("summary", &transition_summary(&spec))],
                    );
                    ui.menu_button(picker, |ui| {
                        ui.label(RichText::new(t("transition-default")).strong());
                        let mut edited = spec;
                        if transition_editor(ui, &mut edited) {
                            self.run(Command::ProjectUpdate {
                                mode: None,
                                transition: Some(edited),
                            });
                        }
                    })
                    .response
                    .on_hover_text(t("transition-default-hint"));
                    ui.add_space(8.0);
                    self.theme_picker(ui, snap);
                    // To Black and To Logo are API-only now (FB-12); a panic
                    // started there can still be undone here.
                    let panicked = snap.live.screens.values().any(|s| s.panic.is_some());
                    if panicked {
                        ui.add_space(8.0);
                        let restore = egui::Button::new(
                            RichText::new(t("panic-restore"))
                                .color(Color32::BLACK)
                                .strong(),
                        )
                        .fill(palette::WARN);
                        if ui
                            .add(restore)
                            .on_hover_text(t("panic-restore-hint"))
                            .clicked()
                        {
                            self.run(Command::ScreenRestore { screen: None });
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(snap.can_redo, egui::Button::new(t("redo")))
                            .on_hover_text("⇧⌘Z")
                            .clicked()
                        {
                            self.run(Command::Redo);
                        }
                        if ui
                            .add_enabled(snap.can_undo, egui::Button::new(t("undo")))
                            .on_hover_text("⌘Z")
                            .clicked()
                        {
                            self.run(Command::Undo);
                        }
                        ui.add_space(8.0);
                        if ui.button(t("save")).on_hover_text("⌘S").clicked() {
                            self.file_request = Some(FileAction::Save);
                        }
                        if ui.button(t("open")).on_hover_text("⌘O").clicked() {
                            self.file_request = Some(FileAction::Open);
                        }
                    });
                });
            });
    }

    // ── Screen columns ─────────────────────────────────────────────────

    fn columns(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let height = ui.available_height();
                    for screen in &snap.project.screens {
                        let width = self.column_width(screen.id);
                        ui.push_id(screen.id, |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(width, height),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(width);
                                    self.column(ui, snap, screen);
                                },
                            );
                        });
                        self.resize_handle(ui, screen.id, height);
                    }
                    if ui
                        .add_sized(vec2(120.0, 32.0), egui::Button::new(t("add-screen")))
                        .clicked()
                    {
                        let n = snap.project.screens.len() + 1;
                        self.run(Command::ScreenCreate {
                            name: tf("screen-default-name", &[("n", &n)]),
                            width: None,
                            height: None,
                            fps: None,
                        });
                    }
                });
            });
    }

    /// The scene whose layers a column shows: the one picked there, else
    /// its preview, its program, or the first scene.
    fn shown_scene(&self, snap: &Snapshot, screen: ScreenId) -> Option<SceneId> {
        let project = &snap.project;
        let live = snap.live.screen(screen);
        self.editing
            .get(&screen)
            .copied()
            .filter(|s| project.scene(*s).is_some())
            .or(live.preview)
            .or(live.program)
            .or_else(|| project.scenes.first().map(|s| s.id))
    }

    /// A column's own width (FB-03); new columns start at the last width set.
    fn column_width(&self, screen: ScreenId) -> f32 {
        self.prefs
            .column_widths
            .get(&screen)
            .copied()
            .unwrap_or(self.prefs.column_width)
            .clamp(MIN_COLUMN, MAX_COLUMN)
    }

    /// The handle right of a column: dragging it resizes that column only.
    fn resize_handle(&mut self, ui: &mut egui::Ui, screen: ScreenId, height: f32) {
        let (rect, response) = ui.allocate_exact_size(vec2(8.0, height), Sense::drag());
        let color = if response.hovered() || response.dragged() {
            palette::ACCENT
        } else {
            palette::BORDER_SUBTLE
        };
        ui.painter()
            .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, color));
        if response.dragged() {
            let width =
                (self.column_width(screen) + response.drag_delta().x).clamp(MIN_COLUMN, MAX_COLUMN);
            self.prefs.column_widths.insert(screen, width);
            self.prefs.column_width = width;
        }
        response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    }

    fn column(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        let project = &snap.project;
        let live = snap.live.screen(screen.id);
        let mode = project.mode_of(screen);

        egui::Frame::NONE
            .fill(palette::BG_PANEL)
            .stroke(Stroke::new(1.0, palette::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                egui::ScrollArea::vertical()
                    .id_salt("column")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Header (FB-12): dot, name, link and settings icons.
                        // The output, canvas and render details are in Settings.
                        self.screen_header(ui, snap, screen);
                        ui.add_space(4.0);

                        let canvas = self.canvases.get(&screen.id).copied();
                        let status = live.panic.map(|p| match p {
                            Panic::Black => t("panic-status-black"),
                            Panic::Logo => t("panic-status-logo"),
                        });
                        let program = monitor(
                            ui,
                            project,
                            screen,
                            live.program,
                            canvas.map(|c| c[0]),
                            palette::LIVE,
                            t("live"),
                            status,
                        );
                        self.mini_meter(ui, screen.id, program.rect);
                        if program.double_clicked()
                            && let Some(scene) = live.program
                        {
                            self.open_editor(screen.id, scene);
                        }
                        if live.panic.is_some() || screen.transition.is_some() {
                            ui.horizontal(|ui| {
                                if live.panic.is_some()
                                    && ui.small_button(t("panic-restore")).clicked()
                                {
                                    self.run(Command::ScreenRestore {
                                        screen: Some(Ref::from(screen.id)),
                                    });
                                }
                                if let Some(spec) = screen.transition {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(transition_summary(&spec))
                                                .small()
                                                .color(palette::TEXT_DIM),
                                        )
                                        .on_hover_text(t("transition-own-hint"));
                                    });
                                }
                            });
                        }
                        if mode == Mode::Studio {
                            ui.add_space(4.0);
                            let take = egui::Button::new(t("transition"))
                                .min_size(vec2(ui.available_width(), 26.0));
                            if ui.add(take).clicked() {
                                self.run(Command::SceneTake {
                                    scene: None,
                                    screen: Some(Ref::from(screen.id)),
                                });
                            }
                            ui.add_space(4.0);
                            let preview = monitor(
                                ui,
                                project,
                                screen,
                                live.preview,
                                canvas.map(|c| c[1]),
                                palette::PREVIEW,
                                t("preview"),
                                None,
                            );
                            if preview.double_clicked()
                                && let Some(scene) = live.preview
                            {
                                self.open_editor(screen.id, scene);
                            }
                        }
                        ui.add_space(8.0);

                        let editing = self.shown_scene(snap, screen.id);
                        ui.columns(2, |cols| {
                            self.scene_list(&mut cols[0], snap, screen, editing);
                            if let Some(scene) = editing {
                                self.layer_stack(&mut cols[1], snap, screen, scene);
                            }
                        });
                    });
            });
    }

    fn scene_list(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        screen: &Screen,
        editing: Option<SceneId>,
    ) {
        ui.label(RichText::new(t("scenes")).small().color(palette::TEXT_DIM));
        egui::ScrollArea::vertical()
            .id_salt("scenes")
            .show(ui, |ui| {
                for row in scene_rows(&snap.project) {
                    match row {
                        SceneRow::Header(section) => self.section_row(ui, snap, screen, section),
                        SceneRow::Scene(scene, index) => {
                            self.scene_row(ui, snap, screen, editing, scene, index);
                        }
                    }
                }
            });
        ui.horizontal_wrapped(|ui| {
            if ui.small_button(t("add-scene")).clicked() {
                self.add_scene(snap, screen.id, editing, None);
            }
            if ui
                .small_button(t("add-section"))
                .on_hover_text(t("add-section-hint"))
                .clicked()
            {
                self.add_section(snap, None);
            }
        });
    }

    /// One scene in a column's list: click cues, double-click takes, drag
    /// reorders (also into another section), right-click for the rest.
    fn scene_row(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        screen: &Screen,
        editing: Option<SceneId>,
        scene: &SceneDef,
        index: usize,
    ) {
        let project = &snap.project;
        let live = snap.live.screen(screen.id);
        let count = project.scenes_in(scene.section).count();
        let excluded = screen.excludes(scene.id);
        let mut text = RichText::new(&scene.name);
        if excluded {
            text = text.strikethrough().color(palette::TEXT_DIM);
        } else if live.program == Some(scene.id) {
            text = text.color(palette::LIVE_TEXT).strong();
        } else if live.preview == Some(scene.id) {
            text = text.color(palette::PREVIEW);
        }
        let response = ui
            .horizontal(|ui| {
                if scene.section.is_some() {
                    ui.add_space(6.0);
                }
                let (dot, _) = ui.allocate_exact_size(vec2(6.0, 14.0), Sense::hover());
                if let Some(color) = scene.color {
                    ui.painter().rect_filled(dot, 2.0, to_color32(color));
                }
                // Long names are cut off, so the column keeps its width.
                let picked = self.picks.scene_picked(screen.id, scene.id);
                ui.add(
                    egui::Button::selectable(editing == Some(scene.id) || picked, text).truncate(),
                )
            })
            .inner
            .interact(Sense::drag())
            .on_hover_text(&scene.name);
        // Drag a scene to reorder; every screen shares the order.
        response.dnd_set_drag_payload(SceneDrag(scene.id));
        if let Some(below) = drop_target::<SceneDrag>(ui, &response)
            && let Some(dragged) = response.dnd_release_payload::<SceneDrag>()
        {
            self.drop_scene(project, dragged.0, scene.section, index, below);
        }
        // A section header dropped between scenes (FB-08): the scenes below
        // the line join it. Not between its own scenes.
        let own = response
            .dnd_hover_payload::<SectionDrag>()
            .is_some_and(|d| scene.section == Some(d.0));
        if !own
            && let Some(below) = drop_target::<SectionDrag>(ui, &response)
            && let Some(dragged) = response.dnd_release_payload::<SectionDrag>()
        {
            self.drop_section_at(project, dragged.0, scene, index, below);
        }
        // Shift and ⌘ pick scenes (FB-18); a plain click cues.
        let plain = response.clicked() && {
            let order: Vec<SceneId> = scene_rows(project)
                .into_iter()
                .filter_map(|row| match row {
                    SceneRow::Scene(s, _) => Some(s.id),
                    SceneRow::Header(_) => None,
                })
                .collect();
            let modifiers = ui.input(|i| i.modifiers);
            self.picks
                .click_scene(screen.id, scene.id, &order, modifiers)
        };
        if plain {
            self.editing.insert(screen.id, scene.id);
            self.active_screen = Some(screen.id);
            if !excluded {
                self.run(Command::SceneCue {
                    scene: Ref::from(scene.id),
                    screen: Some(Ref::from(screen.id)),
                });
            }
        }
        if response.double_clicked() && !excluded {
            self.run(Command::SceneTake {
                scene: Some(Ref::from(scene.id)),
                screen: Some(Ref::from(screen.id)),
            });
        }
        if self.picks.scene_picked(screen.id, scene.id) {
            response.context_menu(|ui| self.scenes_menu(ui, snap, screen.id));
            return;
        }
        response.context_menu(|ui| {
            if ui.button(t("edit-canvas")).clicked() {
                self.open_editor(screen.id, scene.id);
            }
            if ui.button(t("rename")).clicked() {
                self.rename = Some(Rename {
                    target: RenameTarget::Scene(scene.id),
                    text: scene.name.clone(),
                });
            }
            if ui.button(t("duplicate-scene")).clicked() {
                self.duplicate = Some(DuplicateScene {
                    scene: scene.id,
                    screen: screen.id,
                    name: String::new(),
                    copies: Vec::new(),
                });
                ui.close();
            }
            ui.menu_button(t("colour"), |ui| {
                if let Some(color) = colour_menu(ui, scene.color) {
                    self.run(Command::SceneUpdate {
                        scene: Ref::from(scene.id),
                        name: None,
                        color,
                        clear_color: color.is_none(),
                        hotkey: None,
                    });
                }
            });
            if ui
                .add_enabled(index > 0, egui::Button::new(t("move-up")))
                .clicked()
            {
                self.move_scene(scene.id, index - 1, None);
            }
            if ui
                .add_enabled(index + 1 < count, egui::Button::new(t("move-down")))
                .clicked()
            {
                self.move_scene(scene.id, index + 1, None);
            }
            ui.menu_button(t("move-to-section"), |ui| {
                let targets = std::iter::once((None, t("no-section").to_owned())).chain(
                    project
                        .sections
                        .iter()
                        .map(|s| (Some(s.id), s.name.clone())),
                );
                for (section, name) in targets {
                    let here = section == scene.section;
                    if ui.add_enabled(!here, egui::Button::new(name)).clicked() {
                        let end = project.scenes_in(section).count();
                        self.move_scene(scene.id, end, Some(section));
                        ui.close();
                    }
                }
            });
            if ui
                .button(t("new-section-here"))
                .on_hover_text(t("new-section-here-hint"))
                .clicked()
            {
                self.add_section(snap, Some(scene.id));
            }
            let toggle = if excluded {
                t("include-here")
            } else {
                t("exclude-here")
            };
            if ui.button(toggle).clicked() {
                self.run(Command::SceneSetExcluded {
                    screen: Ref::from(screen.id),
                    scene: Ref::from(scene.id),
                    excluded: !excluded,
                });
            }
            ui.separator();
            if ui.button(t("delete-scene")).clicked() {
                self.run(Command::SceneDelete {
                    scene: Ref::from(scene.id),
                });
            }
        });
    }

    /// A section header (FB-08): colour, ▸/▾, title and scene count. While
    /// it is collapsed, a red or green dot says one of its scenes is live
    /// or in preview on this screen. Click folds it in every column; drag
    /// moves it with its scenes; scenes dropped on it join it.
    fn section_row(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        screen: &Screen,
        section: &SceneSection,
    ) {
        let project = &snap.project;
        let live = snap.live.screen(screen.id);
        let count = project.scenes_in(Some(section.id)).count();
        let height = 22.0;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(rect, 4.0, palette::BG_HOVER);
        }
        if let Some(color) = section.color {
            let bar = egui::Rect::from_min_size(rect.left_top() + vec2(0.0, 3.0), vec2(4.0, 16.0));
            painter.rect_filled(bar, 2.0, to_color32(color));
        }
        let c = egui::pos2(rect.left() + 13.0, rect.center().y);
        let triangle = if section.collapsed {
            vec![
                c + vec2(-2.5, -4.5),
                c + vec2(3.5, 0.0),
                c + vec2(-2.5, 4.5),
            ]
        } else {
            vec![
                c + vec2(-4.5, -2.5),
                c + vec2(4.5, -2.5),
                c + vec2(0.0, 3.5),
            ]
        };
        painter.add(egui::Shape::convex_polygon(
            triangle,
            palette::TEXT_DIM,
            Stroke::NONE,
        ));
        let small = egui::FontId::proportional(11.0);
        let number = painter.layout_no_wrap(count.to_string(), small, palette::TEXT_DIM);
        let mut right = rect.right() - 4.0 - number.size().x;
        painter.galley(
            egui::pos2(right, rect.center().y - number.size().y / 2.0),
            number,
            palette::TEXT_DIM,
        );
        if section.collapsed {
            let inside = |scene: Option<SceneId>| {
                scene
                    .and_then(|id| project.scene(id))
                    .is_some_and(|s| s.section == Some(section.id))
            };
            for (on, color) in [
                (inside(live.preview), palette::PREVIEW),
                (inside(live.program), palette::LIVE),
            ] {
                if on {
                    right -= 12.0;
                    painter.circle_filled(egui::pos2(right + 4.0, rect.center().y), 4.0, color);
                }
            }
        }
        let left = rect.left() + 22.0;
        let mut title = egui::text::LayoutJob::simple_singleline(
            section.name.clone(),
            fonts::semibold(12.5),
            palette::TEXT,
        );
        title.wrap = egui::text::TextWrapping::truncate_at_width((right - 6.0 - left).max(8.0));
        let title = painter.layout_job(title);
        painter.galley(
            egui::pos2(left, rect.center().y - title.size().y / 2.0),
            title,
            palette::TEXT,
        );
        let response = response.on_hover_text(&section.name);
        if response.clicked() {
            self.run(Command::SectionSetCollapsed {
                section: Ref::from(section.id),
                collapsed: !section.collapsed,
            });
        }
        response.dnd_set_drag_payload(SectionDrag(section.id));
        let position = project
            .sections
            .iter()
            .position(|s| s.id == section.id)
            .unwrap_or_default();
        if let Some(below) = drop_target::<SectionDrag>(ui, &response)
            && let Some(dragged) = response.dnd_release_payload::<SectionDrag>()
            && let Some(from) = project.sections.iter().position(|s| s.id == dragged.0)
        {
            let index = drop_index(from, position, below);
            if index != from {
                self.run(Command::SectionMove {
                    section: Ref::from(dragged.0),
                    index,
                    scene: None,
                });
            }
        }
        // A scene dropped below a header goes first in its section; above
        // it, last in the section before.
        if let Some(below) = drop_target::<SceneDrag>(ui, &response)
            && let Some(dragged) = response.dnd_release_payload::<SceneDrag>()
        {
            if below {
                self.drop_scene(project, dragged.0, Some(section.id), 0, false);
            } else {
                let before = position.checked_sub(1).map(|i| project.sections[i].id);
                let end = project.scenes_in(before).count();
                self.drop_scene(project, dragged.0, before, end, false);
            }
        }
        response.context_menu(|ui| {
            if ui.button(t("rename")).clicked() {
                self.rename = Some(Rename {
                    target: RenameTarget::Section(section.id),
                    text: section.name.clone(),
                });
            }
            ui.menu_button(t("colour"), |ui| {
                if let Some(color) = colour_menu(ui, section.color) {
                    self.run(Command::SectionUpdate {
                        section: Ref::from(section.id),
                        name: None,
                        color,
                        clear_color: color.is_none(),
                    });
                }
            });
            if ui.button(t("new-scene-here")).clicked() {
                self.add_scene(snap, screen.id, None, Some(section.id));
            }
            ui.separator();
            if ui
                .button(t("delete-section"))
                .on_hover_text(t("delete-section-hint"))
                .clicked()
            {
                self.run(Command::SectionDelete {
                    section: Ref::from(section.id),
                });
            }
        });
    }

    /// Adds a scene below `after` (or at the end of `section`, or of the
    /// list) and shows it in the column, opening its section if folded.
    fn add_scene(
        &mut self,
        snap: &Snapshot,
        screen: ScreenId,
        after: Option<SceneId>,
        section: Option<SectionId>,
    ) {
        let n = snap.project.scenes.len() + 1;
        if let Some(reply) = self.run(Command::SceneCreate {
            name: tf("scene-default-name", &[("n", &n)]),
            color: None,
            after: after.map(Ref::from),
            section: section.map(Ref::from),
        }) && let Some(id) = reply.created.and_then(|id| id.parse().ok())
        {
            self.editing.insert(screen, id);
            let snap = self.engine.snapshot();
            if let Some(section) = snap
                .project
                .scene(id)
                .and_then(|s| s.section)
                .and_then(|id| snap.project.section(id))
                .filter(|s| s.collapsed)
            {
                self.run(Command::SectionSetCollapsed {
                    section: Ref::from(section.id),
                    collapsed: false,
                });
            }
        }
    }

    /// Adds a section (with `scene`, its header goes right above that scene)
    /// and asks for its name.
    fn add_section(&mut self, snap: &Snapshot, scene: Option<SceneId>) {
        let n = snap.project.sections.len() + 1;
        let name = tf("section-default-name", &[("n", &n)]);
        if let Some(reply) = self.run(Command::SectionCreate {
            name: name.clone(),
            color: None,
            scene: scene.map(Ref::from),
        }) && let Some(id) = reply.created.and_then(|id| id.parse().ok())
        {
            self.rename = Some(Rename {
                target: RenameTarget::Section(id),
                text: name,
            });
        }
    }

    /// Moves a scene to `index` in its section, or in `to` when given
    /// (`Some(None)`: out of every section).
    fn move_scene(&mut self, scene: SceneId, index: usize, to: Option<Option<SectionId>>) {
        self.run(Command::SceneMove {
            scene: Ref::from(scene),
            index,
            section: to.flatten().map(Ref::from),
            no_section: to == Some(None),
        });
    }

    /// A scene dropped on row `target` of `section` (before it, or `after`).
    /// A section header dropped above or below `scene`, the `index`th of its
    /// group: the header goes on that line, and the scenes below it up to the
    /// next header join it. Below a group's last scene it is a plain move
    /// between sections.
    fn drop_section_at(
        &mut self,
        project: &Project,
        dragged: SectionId,
        scene: &SceneDef,
        index: usize,
        below: bool,
    ) {
        let next = if below {
            project.scenes_in(scene.section).nth(index + 1)
        } else {
            Some(scene)
        };
        if let Some(next) = next {
            self.run(Command::SectionMove {
                section: Ref::from(dragged),
                index: 0,
                scene: Some(Ref::from(next.id)),
            });
            return;
        }
        let Some(from) = project.sections.iter().position(|s| s.id == dragged) else {
            return;
        };
        let after = scene
            .section
            .and_then(|id| project.sections.iter().position(|s| s.id == id));
        let to = after.map_or(0, |i| i + 1);
        let index = if from < to { to - 1 } else { to };
        if index != from {
            self.run(Command::SectionMove {
                section: Ref::from(dragged),
                index,
                scene: None,
            });
        }
    }

    fn drop_scene(
        &mut self,
        project: &Project,
        dragged: SceneId,
        section: Option<SectionId>,
        target: usize,
        after: bool,
    ) {
        let Some(moving) = project.scene(dragged) else {
            return;
        };
        // Picked scenes move together (FB-18).
        if self.picks.scenes.many() && self.picks.scenes.contains(dragged) {
            let order: Vec<SceneId> = project.scenes.iter().map(|s| s.id).collect();
            let group = self.picks.scenes.in_order(&order);
            let row = project.scenes_in(section).nth(target).map(|s| s.id);
            let spot = match (row, after) {
                (Some(row), false) => multi::SceneSpot::Before(row),
                (Some(row), true) => multi::SceneSpot::After(row),
                (None, _) => multi::SceneSpot::End,
            };
            let moves = multi::scene_group_moves(project, &group, section, spot);
            self.run_batch(moves);
            return;
        }
        if moving.section == section {
            let Some(from) = project.scenes_in(section).position(|s| s.id == dragged) else {
                return;
            };
            let index = drop_index(from, target, after);
            if index != from {
                self.move_scene(dragged, index, None);
            }
        } else {
            self.move_scene(dragged, target + usize::from(after), Some(section));
        }
    }

    fn layer_stack(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen, scene: SceneId) {
        let project = &snap.project;
        let items = screen
            .instances
            .get(&scene)
            .map(|i| i.items.as_slice())
            .unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("layers")).small().color(palette::TEXT_DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new("+").strong(), |ui| {
                    self.add_layer_menu(ui, snap, screen.id, scene);
                })
                .response
                .on_hover_text(t("add-layer-hint"));
            });
        });
        let frame = egui::Frame::NONE.inner_margin(egui::Margin::same(2));
        let (_, dropped) = ui.dnd_drop_zone::<SourceId, ()>(frame, |ui| {
            ui.set_min_size(vec2(ui.available_width(), 120.0));
            if items.is_empty() {
                ui.label(
                    RichText::new(t("drop-elements-here"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            // Top of the stack first.
            for (index, item) in items.iter().enumerate().rev() {
                self.layer_row(ui, project, screen, scene, item, index, items);
            }
        });
        if let Some(source) = dropped {
            self.place(screen.id, scene, *source);
        }
        self.scene_actions(ui, snap, scene);
    }

    /// The + of a scene's layers (FB-09): make any kind of element and place
    /// it here at once, place a built-in one, or one from the library.
    fn add_layer_menu(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        screen: ScreenId,
        scene: SceneId,
    ) {
        for (label, kind) in simple_kinds() {
            if ui.button(label).clicked() {
                self.create_item(screen, scene, None, kind);
            }
        }
        for kind in [FileKind::Image, FileKind::Video, FileKind::Audio] {
            let label = kind.label();
            if ui.button(format!("{label}…")).clicked() {
                ui.close();
                if let Some(path) = pick_media(kind) {
                    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned());
                    self.create_item(screen, scene, name, kind.source(path, true));
                }
            }
        }
        if ui.button(t("kind-slideshow-folder")).clicked() {
            ui.close();
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
                self.create_item(screen, scene, name, new_slideshow(Some(folder), Vec::new()));
            }
        }
        if ui.button(t("kind-slideshow-images")).clicked() {
            ui.close();
            if let Some(files) = pick_images() {
                let name = Some(t("kind-slideshow").to_owned());
                self.create_item(screen, scene, name, new_slideshow(None, files));
            }
        }
        ui.menu_button(t("kind-timer"), |ui| {
            if snap.project.timers.is_empty() {
                ui.label(
                    RichText::new(t("kind-timer-none"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            for timer in snap.project.timers.values() {
                if ui.button(&timer.name).clicked() {
                    let kind = SourceKind::Timer { timer: timer.id };
                    self.create_item(screen, scene, Some(timer.name.clone()), kind);
                }
            }
        });
        ui.separator();
        if let Some((name, kind)) = self.input_menus(ui) {
            self.create_item(screen, scene, Some(name), kind);
        }
        ui.separator();
        for (label, kind) in builtin_kinds() {
            if ui.button(label).clicked() {
                self.create_item(screen, scene, None, kind);
            }
        }
        ui.separator();
        ui.menu_button(t("from-library"), |ui| {
            let elements: Vec<&Source> = snap
                .project
                .sources
                .values()
                .filter(|s| !s.kind.is_builtin())
                .collect();
            if elements.is_empty() {
                ui.label(
                    RichText::new(t("no-elements"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for source in elements {
                        let label = format!("{} · {}", source.name, source.kind.label());
                        if ui.button(label).clicked() {
                            self.place(screen, scene, source.id);
                            ui.close();
                        }
                    }
                });
        });
        if self.copied.is_some() {
            ui.separator();
            self.paste_buttons(ui, snap, screen, scene);
        }
    }

    /// Paste and Paste as Copy into a scene on a screen.
    fn paste_buttons(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        screen: ScreenId,
        scene: SceneId,
    ) {
        let ready = self
            .copied
            .as_ref()
            .is_some_and(|(item, _)| snap.project.item(*item).is_some());
        for (key, shortcut, independent) in [
            ("paste-layer", "⌘V", false),
            ("paste-layer-copy", "⇧⌘V", true),
        ] {
            let button = egui::Button::new(t(key)).shortcut_text(shortcut);
            if ui.add_enabled(ready, button).clicked() {
                self.paste_into(screen, scene, independent);
                ui.close();
            }
        }
    }

    /// Makes an element and places it on top of a scene, selected.
    fn create_item(
        &mut self,
        screen: ScreenId,
        scene: SceneId,
        name: Option<String>,
        kind: SourceKind,
    ) {
        let reply = self.run(Command::ItemCreate {
            screen: Ref::from(screen),
            scene: Ref::from(scene),
            kind,
            name,
            props: None,
            transform: None,
        });
        self.select_created(screen, reply);
    }

    /// Places a library element on top of a scene, selected.
    fn place(&mut self, screen: ScreenId, scene: SceneId, source: SourceId) {
        let reply = self.run(Command::ItemAdd {
            screen: Ref::from(screen),
            scene: Ref::from(scene),
            source: Ref::from(source),
            transform: None,
        });
        self.select_created(screen, reply);
    }

    fn select_created(&mut self, screen: ScreenId, reply: Option<Reply>) {
        if let Some(item) = reply.and_then(|r| r.created).and_then(|id| id.parse().ok()) {
            self.selected_item = Some(item);
            self.selected_source = None;
            self.active_screen = Some(screen);
        }
    }

    /// ⌘C on a layer (FB-09): remembers it and puts its name on the
    /// clipboard, so ⌘V knows nothing else was copied since.
    fn copy_layer(&mut self, ctx: &egui::Context, project: &Project, item: ItemId) {
        let Some((_, _, layer)) = project.item(item) else {
            return;
        };
        let text = item_name(project, layer);
        ctx.copy_text(text.clone());
        self.copied = Some((item, text));
    }

    /// Pastes the copied layer into a scene on a screen.
    fn paste_into(&mut self, screen: ScreenId, scene: SceneId, independent: bool) {
        let Some((item, _)) = self.copied.clone() else {
            return;
        };
        let reply = self.run(Command::ItemCopy {
            item,
            screen: Ref::from(screen),
            scene: Ref::from(scene),
            independent,
        });
        self.select_created(screen, reply);
    }

    /// Where ⌘V pastes: the canvas editor's scene, else the scene shown in
    /// the column worked in last (or the copied layer's column).
    fn paste_target(&self, snap: &Snapshot) -> Option<(ScreenId, SceneId)> {
        if let Some(editor) = &self.canvas_editor {
            return Some((editor.screen, editor.scene));
        }
        let project = &snap.project;
        let copied_from = self
            .copied
            .as_ref()
            .and_then(|(item, _)| project.item(*item))
            .map(|(screen, _, _)| screen);
        let screen = self
            .active_screen
            .filter(|s| project.screen(*s).is_some())
            .or(copied_from)
            .or_else(|| project.screens.first().map(|s| s.id))?;
        Some((screen, self.shown_scene(snap, screen)?))
    }

    #[allow(clippy::too_many_arguments)]
    fn layer_row(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        screen: &Screen,
        scene: SceneId,
        item: &SceneItem,
        index: usize,
        items: &[SceneItem],
    ) {
        let count = items.len();
        let name = item_name(project, item);
        let of = (screen.id, scene);
        let picked = self.picks.layers_in(of).contains(&item.id);
        ui.horizontal(|ui| {
            let mut visible = item.visible;
            if ui
                .checkbox(&mut visible, "")
                .on_hover_text(t("visible"))
                .changed()
            {
                // On a picked layer, every picked layer follows (FB-18).
                let targets: Vec<ItemId> = if picked {
                    self.picks.layers_in(of).to_vec()
                } else {
                    vec![item.id]
                };
                let commands = targets
                    .into_iter()
                    .map(|id| {
                        item_update(id, |u| {
                            if let Command::ItemUpdate { visible: v, .. } = u {
                                *v = Some(visible);
                            }
                        })
                    })
                    .collect();
                self.run_batch(commands);
            }
            if item.locked {
                ui.label(RichText::new(t("locked")).small().color(palette::WARN));
            }
            let mut text = RichText::new(&name);
            if !item.visible {
                text = text.color(palette::TEXT_DIM);
            }
            let response = ui
                .add(
                    egui::Button::selectable(self.selected_item == Some(item.id) || picked, text)
                        .truncate(),
                )
                .interact(Sense::drag())
                .on_hover_text(&name);
            // Drag a layer to restack it on this screen; the list shows the
            // top of the stack first, so "above a row" means "in front of it".
            response.dnd_set_drag_payload(LayerDrag(item.id));
            if let Some(below) = drop_target::<LayerDrag>(ui, &response)
                && let Some(dragged) = response.dnd_release_payload::<LayerDrag>()
                && let Some(from) = items.iter().position(|i| i.id == dragged.0)
            {
                let index = drop_index(from, index, !below);
                if index != from {
                    self.run(Command::ItemMove {
                        item: dragged.0,
                        index,
                    });
                }
            }
            if response.clicked() {
                // Shift and ⌘ pick layers (FB-18); the clicked one shows
                // in the Inspector.
                let order: Vec<ItemId> = items.iter().map(|i| i.id).collect();
                let modifiers = ui.input(|i| i.modifiers);
                self.picks.click_layer(of, item.id, &order, modifiers);
                self.selected_item = if self.picks.layers.contains(item.id) {
                    Some(item.id)
                } else {
                    self.picks.layers.ids.last().copied()
                };
                self.selected_source = None;
                self.active_screen = Some(screen.id);
            }
            if picked {
                response.context_menu(|ui| self.layers_menu(ui, items));
                return;
            }
            response.context_menu(|ui| {
                if let Some(source) = project.sources.get(&item.source)
                    && ui.button(t("rename")).clicked()
                {
                    self.rename = Some(Rename {
                        target: RenameTarget::Source(source.id),
                        text: source.name.clone(),
                    });
                    ui.close();
                }
                if ui
                    .add(egui::Button::new(t("copy-layer")).shortcut_text("⌘C"))
                    .clicked()
                {
                    self.copy_layer(ui.ctx(), project, item.id);
                    ui.close();
                }
                if self.copied.is_some() {
                    let snap = self.engine.snapshot();
                    self.paste_buttons(ui, &snap, screen.id, scene);
                }
                ui.separator();
                if ui
                    .add_enabled(index + 1 < count, egui::Button::new(t("bring-forward")))
                    .clicked()
                {
                    self.run(Command::ItemMove {
                        item: item.id,
                        index: index + 1,
                    });
                }
                if ui
                    .add_enabled(index > 0, egui::Button::new(t("send-backward")))
                    .clicked()
                {
                    self.run(Command::ItemMove {
                        item: item.id,
                        index: index - 1,
                    });
                }
                let lock = if item.locked { t("unlock") } else { t("lock") };
                if ui.button(lock).clicked() {
                    self.run(item_update(item.id, |u| {
                        if let Command::ItemUpdate { locked, .. } = u {
                            *locked = Some(!item.locked);
                        }
                    }));
                }
                ui.menu_button(t("copy-layers-to"), |ui| {
                    for other in project.screens.iter().filter(|s| s.id != screen.id) {
                        if ui.button(&other.name).clicked() {
                            self.run(Command::ItemsCopyToScreen {
                                scene: Ref::from(scene),
                                from: Ref::from(screen.id),
                                to: Ref::from(other.id),
                            });
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.button(t("remove-layer")).clicked() {
                    self.run(Command::ItemRemove { item: item.id });
                    self.selected_item = None;
                }
            });
        });
    }

    // ── Inspector ──────────────────────────────────────────────────────

    fn inspector(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("inspector")).font(fonts::semibold(15.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(egui::Button::new("×").frame(false))
                    .on_hover_text(t("inspector-close"))
                    .clicked()
                {
                    self.close_inspector();
                }
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            let project = &snap.project;
            if let Some((_, _, item)) = self.selected_item.and_then(|id| project.item(id)) {
                self.item_inspector(ui, project, &snap.live, item);
            } else if self.picks.elements.many() {
                self.elements_inspector(ui, snap);
            } else if let Some(source) =
                self.selected_source.and_then(|id| project.sources.get(&id))
            {
                self.element_title(ui, source, &source.name);
                kind_label(ui, &source.kind, source.kind.label().to_owned());
                ui.add_space(8.0);
                self.media_file(ui, source);
                self.theme_files(ui, project, source);
                self.live_input(ui, source);
                self.video_controls(ui, &snap.live, source);
                self.slideshow(ui, &snap.live, source);
                self.component_info(ui, project, source);
                if text_style::is_text(&source.kind) {
                    let commands = text_style::editor(
                        ui,
                        &source.kind,
                        &source.props,
                        None,
                        text_style::Target::Source(source.id),
                    );
                    for command in commands {
                        self.run(command);
                    }
                    ui.add_space(10.0);
                }
                self.source_defaults(ui, source);
            } else {
                ui.label(RichText::new(t("inspector-empty")).color(palette::TEXT_DIM));
            }
        });
    }

    /// The inspector's title: click it to rename the element (FB-15).
    /// `shown` is the layer's name, which is the element's unless the
    /// layer has its own.
    fn element_title(&mut self, ui: &mut egui::Ui, source: &Source, shown: &str) {
        // An edit of another element (the selection changed) is kept.
        if self
            .title_edit
            .as_ref()
            .is_some_and(|e| e.source != source.id)
        {
            self.finish_title_edit();
        }
        let Some(edit) = self.title_edit.as_mut() else {
            let response = ui
                .add(egui::Label::new(RichText::new(shown).strong()).sense(egui::Sense::click()))
                .on_hover_cursor(egui::CursorIcon::Text)
                .on_hover_text(t("rename-hint"));
            if response.clicked() {
                self.title_edit = Some(TitleEdit {
                    source: source.id,
                    name: source.name.clone(),
                    text: source.name.clone(),
                    focused: false,
                });
            }
            return;
        };
        let response = ui.add(
            egui::TextEdit::singleline(&mut edit.text)
                .font(egui::TextStyle::Body)
                .desired_width(f32::INFINITY),
        );
        if !edit.focused {
            response.request_focus();
            edit.focused = true;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.title_edit = None;
        } else if response.lost_focus() {
            self.finish_title_edit();
        }
    }

    /// Renames the element to the edited title, if it changed.
    fn finish_title_edit(&mut self) {
        let Some(edit) = self.title_edit.take() else {
            return;
        };
        let name = edit.text.trim();
        if !name.is_empty() && name != edit.name {
            self.run(Command::SourceUpdate {
                source: Ref::from(edit.source),
                name: Some(name.to_owned()),
                kind: None,
            });
        }
    }

    fn item_inspector(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        live: &LiveState,
        item: &SceneItem,
    ) {
        let Some(source) = project.sources.get(&item.source) else {
            return;
        };
        self.element_title(ui, source, &item_name(project, item));
        kind_label(
            ui,
            &source.kind,
            format!("{} · {}", source.kind.label(), source.name),
        );
        ui.add_space(8.0);

        section(ui, t("transform"));
        let mut transform = item.transform;
        let mut changed = false;
        egui::Grid::new("transform").num_columns(4).show(ui, |ui| {
            for (label, value) in [
                ("X", &mut transform.x),
                ("Y", &mut transform.y),
                ("W", &mut transform.width),
                ("H", &mut transform.height),
            ] {
                ui.label(RichText::new(label).color(palette::TEXT_DIM));
                changed |= ui.add(egui::DragValue::new(value).speed(1.0)).changed();
                if label == "Y" || label == "H" {
                    ui.end_row();
                }
            }
            ui.label(RichText::new(t("rotation")).color(palette::TEXT_DIM));
            changed |= ui
                .add(
                    egui::DragValue::new(&mut transform.rotation)
                        .speed(0.5)
                        .suffix("°"),
                )
                .changed();
            ui.end_row();
        });
        if changed {
            self.run(item_update(item.id, |u| {
                if let Command::ItemUpdate { transform: t, .. } = u {
                    *t = Some(transform);
                }
            }));
        }
        let mut opacity = item.opacity * 100.0;
        if ui
            .add(
                egui::Slider::new(&mut opacity, 0.0..=100.0)
                    .text(t("opacity"))
                    .suffix("%"),
            )
            .changed()
        {
            self.run(item_update(item.id, |u| {
                if let Command::ItemUpdate { opacity: o, .. } = u {
                    *o = Some(opacity / 100.0);
                }
            }));
        }
        ui.add_space(10.0);

        let styled = text_style::is_text(&source.kind);
        if styled {
            let commands = text_style::editor(
                ui,
                &source.kind,
                &source.props,
                Some(&item.overrides),
                text_style::Target::Item {
                    item: item.id,
                    source: source.id,
                },
            );
            for command in commands {
                self.run(command);
            }
            ui.add_space(10.0);
        }
        section(ui, t("properties"));
        let keys: Vec<String> = source
            .props
            .0
            .keys()
            .chain(item.overrides.0.keys())
            .filter(|k| !styled || !text_style::STYLE_KEYS.contains(&k.as_str()))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        if keys.is_empty() {
            ui.label(
                RichText::new(t("no-properties"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
        }
        for key in keys {
            let Some((value, origin)) = effective(&source.props, &item.overrides, &key) else {
                continue;
            };
            let overridden = origin == probs_core::props::Origin::Overridden;
            ui.horizontal(|ui| {
                override_dot(ui, overridden);
                ui.label(RichText::new(&key).color(palette::TEXT_DIM));
                if let Some(new) = prop_editor(ui, ("item", item.id, &key), value) {
                    self.run(Command::ItemSetOverride {
                        item: item.id,
                        key: key.clone(),
                        value: new,
                    });
                }
                if overridden
                    && ui
                        .small_button(t("reset"))
                        .on_hover_text(t("reset-hint"))
                        .clicked()
                {
                    self.run(Command::ItemResetOverride {
                        item: item.id,
                        key: key.clone(),
                    });
                }
            });
        }
        ui.add_space(10.0);
        section(ui, t("global-defaults")).on_hover_text(t("global-defaults-hint"));
        self.media_file(ui, source);
        self.theme_files(ui, project, source);
        self.live_input(ui, source);
        self.video_controls(ui, live, source);
        self.slideshow(ui, live, source);
        self.component_info(ui, project, source);
        self.source_defaults(ui, source);
    }

    /// For a timer element, which timer it shows.
    fn component_info(&mut self, ui: &mut egui::Ui, project: &Project, source: &Source) {
        let SourceKind::Timer { timer } = &source.kind else {
            return;
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("timer-shows")).color(palette::TEXT_DIM));
            let current = project
                .timers
                .get(timer)
                .map_or(t("timer-missing"), |t| t.name.as_str());
            egui::ComboBox::from_id_salt(("timer-of", source.id))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for other in project.timers.values() {
                        if ui
                            .selectable_label(other.id == *timer, &other.name)
                            .clicked()
                        {
                            self.run(Command::SourceUpdate {
                                source: Ref::from(source.id),
                                name: None,
                                kind: Some(SourceKind::Timer { timer: other.id }),
                            });
                        }
                    }
                });
        });
        ui.add_space(6.0);
    }

    /// A video's position and length, Loop, and Play/Pause and Restart.
    fn video_controls(&mut self, ui: &mut egui::Ui, live: &LiveState, source: &Source) {
        let (path, looping, audio) = match &source.kind {
            SourceKind::Video { path, looping } => (path, looping, false),
            SourceKind::Audio { path, looping } => (path, looping, true),
            _ => return,
        };
        let id = Ref::from(source.id);
        let state = live.media(source.id);
        let status = self.video_status.get(&source.id);
        if let Some(PlayStatus::Failed(why)) = status {
            ui.label(
                RichText::new(tf("video-failed", &[("reason", why)]))
                    .small()
                    .color(palette::WARN),
            );
        }
        let now = probs_core::clock::now_ms();
        if let Some(PlayStatus::Ready { duration_ms }) = status {
            let at = probs_media::video::file_time(
                probs_media::Playhead {
                    media_ms: state.media_ms(now),
                    looping: *looping,
                    playing: state.playing,
                },
                *duration_ms,
            );
            ui.label(format!("{} / {}", clock_time(at), clock_time(*duration_ms)));
            if state.playing {
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            }
        }
        ui.horizontal(|ui| {
            let (label, command) = if state.playing {
                (t("video-pause"), Command::MediaPause { source: id.clone() })
            } else {
                (t("video-play"), Command::MediaPlay { source: id.clone() })
            };
            if ui.button(label).clicked() {
                self.run(command);
            }
            if ui.button(t("video-restart")).clicked() {
                self.run(Command::MediaRestart { source: id.clone() });
            }
            let mut looped = *looping;
            if ui.checkbox(&mut looped, t("video-loop")).changed() {
                self.run(Command::SourceUpdate {
                    source: id.clone(),
                    name: None,
                    kind: Some(if audio {
                        SourceKind::Audio {
                            path: path.clone(),
                            looping: looped,
                        }
                    } else {
                        SourceKind::Video {
                            path: path.clone(),
                            looping: looped,
                        }
                    }),
                });
            }
        });

        ui.add_space(6.0);
    }

    /// A slideshow's slides, where it is, and its controls: previous, play or
    /// pause, next, the time per slide and the dissolve; a click on a slide
    /// shows it.
    fn slideshow(&mut self, ui: &mut egui::Ui, live: &LiveState, source: &Source) {
        let SourceKind::Slideshow {
            folder,
            files,
            interval_ms,
            fade_ms,
        } = &source.kind
        else {
            return;
        };
        let slides =
            probs_render::slide_files(folder.as_deref(), files, &self.slide_folders).to_vec();
        let id = Ref::from(source.id);
        ui.horizontal(|ui| {
            let (label, shown) = match folder {
                Some(folder) => (
                    t("slideshow-folder"),
                    folder.file_name().map_or_else(
                        || folder.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    ),
                ),
                None => (
                    t("slideshow-images"),
                    tf("slideshow-count", &[("count", &files.len())]),
                ),
            };
            ui.label(RichText::new(label).color(palette::TEXT_DIM));
            let response = ui.label(shown);
            if let Some(folder) = folder {
                response.on_hover_text(folder.display().to_string());
            }
            if ui.small_button(t("change-file")).clicked() {
                let picked = if folder.is_some() {
                    rfd::FileDialog::new()
                        .pick_folder()
                        .map(|f| (Some(f), Vec::new()))
                } else {
                    pick_images().map(|files| (None, files))
                };
                if let Some((folder, files)) = picked {
                    self.run(Command::SourceUpdate {
                        source: id.clone(),
                        name: None,
                        kind: Some(SourceKind::Slideshow {
                            folder,
                            files,
                            interval_ms: *interval_ms,
                            fade_ms: *fade_ms,
                        }),
                    });
                }
            }
        });
        if let Some(warning) = slideshow_warning(folder.as_deref(), &slides) {
            ui.label(RichText::new(warning).small().color(palette::WARN));
        }

        let now = probs_core::clock::now_ms();
        let state = live.slideshow(source.id);
        let pos = state.at(now, *interval_ms, *fade_ms);
        let current = slide_index(pos.current, slides.len());
        if pos.next_change_ms != u64::MAX {
            let wait = pos.next_change_ms.saturating_sub(now).clamp(16, 60_000);
            ui.ctx().request_repaint_after(Duration::from_millis(wait));
        }
        if let Some(i) = current {
            let name = slides[i]
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            ui.label(tf(
                "slideshow-slide",
                &[("n", &(i + 1)), ("count", &slides.len()), ("name", &name)],
            ));
            if let Some(warning) = self.media_status.get(&slides[i]).and_then(status_warning) {
                ui.label(RichText::new(warning).small().color(palette::WARN));
            }
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!slides.is_empty(), |ui| {
                if ui.button(t("slideshow-previous")).clicked() {
                    self.run(Command::SlideshowPrevious { source: id.clone() });
                }
                let (label, command) = if state.playing {
                    (
                        t("slideshow-pause"),
                        Command::SlideshowPause { source: id.clone() },
                    )
                } else {
                    (
                        t("slideshow-play"),
                        Command::SlideshowPlay { source: id.clone() },
                    )
                };
                if ui.button(label).clicked() {
                    self.run(command);
                }
                if ui.button(t("slideshow-next")).clicked() {
                    self.run(Command::SlideshowNext { source: id.clone() });
                }
            });
        });
        let mut interval = f64::from(*interval_ms) / 1000.0;
        let mut fade = f64::from(*fade_ms) / 1000.0;
        let mut changed = false;
        egui::Grid::new(("slideshow-timing", source.id))
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(RichText::new(t("slideshow-interval")).color(palette::TEXT_DIM));
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut interval)
                            .range(0.5..=3600.0)
                            .speed(0.1)
                            .suffix(format!(" {}", t("seconds-unit"))),
                    )
                    .changed();
                ui.end_row();
                ui.label(RichText::new(t("slideshow-fade")).color(palette::TEXT_DIM));
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut fade)
                            .range(0.0..=10.0)
                            .speed(0.05)
                            .suffix(format!(" {}", t("seconds-unit"))),
                    )
                    .on_hover_text(t("slideshow-fade-hint"))
                    .changed();
                ui.end_row();
            });
        if changed {
            self.run(Command::SourceUpdate {
                source: id.clone(),
                name: None,
                kind: Some(SourceKind::Slideshow {
                    folder: folder.clone(),
                    files: files.clone(),
                    interval_ms: (interval * 1000.0).round() as u32,
                    fade_ms: (fade * 1000.0).round() as u32,
                }),
            });
        }
        if !slides.is_empty() {
            egui::CollapsingHeader::new(tf("slideshow-slides", &[("count", &slides.len())]))
                .id_salt(("slides", source.id))
                .show(ui, |ui| {
                    for (i, path) in slides.iter().enumerate() {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        if ui
                            .selectable_label(current == Some(i), format!("{}. {name}", i + 1))
                            .clicked()
                        {
                            self.run(Command::SlideshowGoTo {
                                source: id.clone(),
                                slide: i,
                            });
                        }
                    }
                });
        }
        ui.add_space(6.0);
    }

    /// The canvas editor in place of the columns: a header, the scene's
    /// layers on the left, and the canvas with handles.
    fn editor_panel(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let project = &snap.project;
        let Some(editor) = &self.canvas_editor else {
            return;
        };
        let (screen_id, scene_id) = (editor.screen, editor.scene);
        let (Some(screen), Some(scene)) = (project.screen(screen_id), project.scene(scene_id))
        else {
            self.canvas_editor = None;
            return;
        };
        let live = snap.live.screen(screen_id);
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("edit-canvas-title")).font(fonts::semibold(15.0)));
            ui.label(
                RichText::new(format!(
                    "{} · {} · {}×{}",
                    screen.name, scene.name, screen.canvas.width, screen.canvas.height
                ))
                .color(palette::TEXT_DIM),
            );
            if live.program == Some(scene_id) {
                ui.label(
                    RichText::new(t("edit-canvas-on-air"))
                        .small()
                        .color(Color32::WHITE)
                        .background_color(palette::LIVE),
                )
                .on_hover_text(t("edit-canvas-on-air-hint"));
            } else if live.preview == Some(scene_id) {
                ui.label(
                    RichText::new(t("edit-canvas-in-preview"))
                        .small()
                        .color(Color32::BLACK)
                        .background_color(palette::PREVIEW),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("done")).clicked() {
                    close = true;
                }
                if let Some(editor) = &mut self.canvas_editor {
                    ui.checkbox(&mut editor.snapping, t("edit-canvas-snap"))
                        .on_hover_text(t("edit-canvas-snap-hint"));
                    ui.checkbox(&mut editor.safe_areas, t("edit-canvas-safe-areas"))
                        .on_hover_text(t("edit-canvas-safe-areas-hint"));
                }
            });
        });
        ui.add_space(6.0);

        let items = screen
            .instances
            .get(&scene_id)
            .map(|i| i.items.as_slice())
            .unwrap_or_default();
        let selected = self
            .selected_item
            .filter(|id| items.iter().any(|i| i.id == *id));
        let mut area = ui.available_rect_before_wrap();
        let footer = egui::Rect::from_min_max(egui::pos2(area.min.x, area.max.y - 18.0), area.max);
        area.max.y = footer.min.y - 4.0;
        let layers = egui::Rect::from_min_size(area.min, vec2(200.0, area.height()));
        area.min.x = layers.max.x + 8.0;
        ui.scope_builder(egui::UiBuilder::new().max_rect(layers), |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| self.layer_stack(ui, snap, screen, scene_id));
        });
        let texture = self
            .editor_canvas
            .filter(|(s, sc, _)| *s == screen_id && *sc == scene_id)
            .map(|(_, _, texture)| texture);
        let canvas = [screen.canvas.width, screen.canvas.height];
        // The other picked layers move with the selected one (FB-18).
        let others: Vec<ItemId> = self
            .picks
            .layers_in((screen_id, scene_id))
            .iter()
            .copied()
            .filter(|id| Some(*id) != selected)
            .collect();
        let actions = match &mut self.canvas_editor {
            Some(editor) => editor.show(ui, area, canvas, items, texture, selected, &others),
            None => Vec::new(),
        };
        let mut updates = Vec::new();
        for action in actions {
            match action {
                EditorAction::Select(item) => {
                    self.selected_item = item;
                    self.selected_source = None;
                    self.picks.layers.clear();
                }
                EditorAction::Update(item, transform) => {
                    updates.push(Command::ItemUpdate {
                        item,
                        name: None,
                        transform: Some(transform),
                        opacity: None,
                        visible: None,
                        locked: None,
                        blend: None,
                    });
                }
            }
        }
        self.run_batch(updates);
        let hint = match selected.and_then(|id| items.iter().find(|i| i.id == id)) {
            Some(item) => {
                let t = item.transform;
                format!(
                    "X {:.0} · Y {:.0} · {:.0} × {:.0} · {:.1}°",
                    t.x, t.y, t.width, t.height, t.rotation,
                )
            }
            None => t("edit-canvas-help").to_owned(),
        };
        ui.painter().text(
            footer.left_center(),
            egui::Align2::LEFT_CENTER,
            hint,
            egui::FontId::proportional(11.0),
            palette::TEXT_DIM,
        );
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let dragging = self
            .canvas_editor
            .as_ref()
            .is_some_and(CanvasEditor::dragging);
        if close || (escape && !dragging && !ui.ctx().egui_wants_keyboard_input()) {
            self.canvas_editor = None;
        }
    }

    /// "Placeholder", or the names of the screen's outputs.
    fn output_summary(&self, snap: &Snapshot, screen: ScreenId) -> String {
        let names: Vec<&str> = snap.outputs.of(screen).map(|b| b.target.name()).collect();
        if names.is_empty() {
            t("placeholder").to_owned()
        } else {
            names.join(", ")
        }
    }

    fn display_connected(&self, target: &OutputTarget) -> bool {
        match target {
            OutputTarget::Display { uuid, .. } => self.displays.iter().any(|d| d.uuid == *uuid),
            OutputTarget::AudioDevice { uid, .. } => {
                self.audio_devices.iter().any(|d| d.uid == *uid)
            }
            OutputTarget::Ndi { .. } => self.ndi_installed,
            OutputTarget::DeckLink { device, .. } => self.devices.decklink.device(device).is_some(),
        }
    }

    /// The file of an image or video element: its name, its status, and a
    /// button to pick another file.
    fn media_file(&mut self, ui: &mut egui::Ui, source: &Source) {
        let Some((path, kind)) = FileKind::of(&source.kind) else {
            return;
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("file")).color(palette::TEXT_DIM));
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            ui.label(name).on_hover_text(path.display().to_string());
            if ui.small_button(t("change-file")).clicked()
                && let Some(new) = pick_media(kind)
            {
                let looping = matches!(
                    source.kind,
                    SourceKind::Video { looping: true, .. }
                        | SourceKind::Audio { looping: true, .. }
                );
                self.run(Command::SourceUpdate {
                    source: Ref::from(source.id),
                    name: None,
                    kind: Some(kind.source(new, looping)),
                });
            }
        });
        if let Some(warning) = self.media_status.get(path).and_then(status_warning) {
            ui.label(RichText::new(warning).small().color(palette::WARN));
        }
        ui.add_space(6.0);
    }

    fn source_defaults(&mut self, ui: &mut egui::Ui, source: &Source) {
        let styled = text_style::is_text(&source.kind);
        let props: Vec<_> = source
            .props
            .0
            .iter()
            .filter(|(k, _)| !styled || !text_style::STYLE_KEYS.contains(&k.as_str()))
            .collect();
        if props.is_empty() {
            return;
        }
        let source = source.id;
        for (key, value) in props {
            ui.horizontal(|ui| {
                ui.label(RichText::new(key).color(palette::TEXT_DIM));
                if let Some(new) = prop_editor(ui, ("source", source, key), value) {
                    self.run(Command::SourceSetProp {
                        source: Ref::from(source),
                        key: key.clone(),
                        value: new,
                    });
                }
            });
        }
    }

    // ── Dock ───────────────────────────────────────────────────────────

    fn dock(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let mut dock = std::mem::replace(&mut self.prefs.dock, DockState::new(Vec::new()));
        let mut viewer = DockViewer {
            workspace: self,
            snap,
        };
        DockArea::new(&mut dock)
            .id(egui::Id::unique("bottom-dock"))
            .style(egui_dock::Style::from_egui(ui.style().as_ref()))
            .show_close_buttons(false)
            .show_leaf_close_all_buttons(false)
            .show_leaf_collapse_buttons(false)
            .show_inside(ui, &mut viewer);
        self.prefs.dock = dock;
    }

    fn elements(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        // FB-05: a click on an empty spot of the tab clears the selection.
        let empty = ui.interact(
            ui.max_rect(),
            egui::Id::unique("elements-empty"),
            Sense::click(),
        );
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(t("new-element"), |ui| {
                    for (label, kind) in simple_kinds() {
                        if ui.button(label).clicked() {
                            self.create_source(label, kind);
                            ui.close();
                        }
                    }
                    ui.menu_button(t("kind-timer"), |ui| {
                        if snap.project.timers.is_empty() {
                            ui.label(
                                RichText::new(t("kind-timer-none"))
                                    .small()
                                    .color(palette::TEXT_DIM),
                            );
                        }
                        for timer in snap.project.timers.values() {
                            if ui.button(&timer.name).clicked() {
                                self.create_source(
                                    &timer.name,
                                    SourceKind::Timer { timer: timer.id },
                                );
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    if ui.button(t("kind-slideshow-folder")).clicked() {
                        ui.close();
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            let name = folder.file_name().map_or_else(
                                || t("kind-slideshow").to_owned(),
                                |n| n.to_string_lossy().into_owned(),
                            );
                            self.create_source(&name, new_slideshow(Some(folder), Vec::new()));
                        }
                    }
                    if ui.button(t("kind-slideshow-images")).clicked() {
                        ui.close();
                        if let Some(files) = pick_images() {
                            self.create_source(t("kind-slideshow"), new_slideshow(None, files));
                        }
                    }
                    for kind in [FileKind::Image, FileKind::Video, FileKind::Audio] {
                        let label = kind.label();
                        if ui.button(format!("{label}…")).clicked() {
                            ui.close();
                            if let Some(path) = pick_media(kind) {
                                let name = path.file_stem().map_or_else(
                                    || label.to_owned(),
                                    |n| n.to_string_lossy().into_owned(),
                                );
                                self.create_source(&name, kind.source(path, true));
                            }
                        }
                    }
                    ui.separator();
                    if let Some((name, kind)) = self.input_menus(ui) {
                        self.create_source(&name, kind);
                    }
                });
            });
        });
        // Kind chips and a search field (FB-09).
        ui.horizontal(|ui| {
            for filter in ElementFilter::ALL {
                if ui
                    .selectable_label(self.element_filter == filter, filter.label())
                    .clicked()
                {
                    self.element_filter = filter;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.element_search)
                        .hint_text(t("search-elements"))
                        .desired_width(160.0),
                );
            });
        });
        ui.separator();
        let search = self.element_search.trim().to_lowercase();
        let shown: Vec<&Source> = snap
            .project
            .sources
            .values()
            .filter(|s| !s.kind.is_builtin() && self.element_filter.matches(&s.kind))
            .filter(|s| search.is_empty() || s.name.to_lowercase().contains(&search))
            .collect();
        let none_yet = !snap.project.sources.values().any(|s| !s.kind.is_builtin());
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for source in shown.iter().copied() {
                    // A tile that doesn't fit starts the next row; egui would
                    // otherwise squeeze it into what is left of this one.
                    let tile = ELEMENT_TILE_WIDTH + 22.0;
                    if ui.available_size_before_wrap().x < tile && ui.min_rect().width() > 0.0 {
                        ui.end_row();
                    }
                    let id = egui::Id::unique(("element", source.id));
                    let selected = self.selected_source == Some(source.id)
                        || (self.picks.elements.many() && self.picks.elements.contains(source.id));
                    let body = ui.scope(|ui| {
                        egui::Frame::NONE
                            .fill(if selected {
                                palette::ACCENT_BG
                            } else {
                                palette::BG_RAISED
                            })
                            .stroke(Stroke::new(1.0, palette::BORDER))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                // A fixed size: in a wrapping row a tile
                                // would get only what is left of the row
                                // and wrap its name one letter per line.
                                ui.set_width(ELEMENT_TILE_WIDTH);
                                ui.vertical(|ui| {
                                    ui.add(
                                        egui::Label::new(&source.name).truncate().selectable(false),
                                    );
                                    let warning = match &source.kind {
                                        SourceKind::Image { path } => self
                                            .media_status
                                            .get(path)
                                            .filter(|s| **s != MediaStatus::Loading)
                                            .and_then(status_warning),
                                        SourceKind::Video { .. } | SourceKind::Audio { .. } => {
                                            match self.video_status.get(&source.id) {
                                                Some(PlayStatus::Failed(why)) => {
                                                    Some(tf("video-failed", &[("reason", why)]))
                                                }
                                                _ => None,
                                            }
                                        }
                                        SourceKind::Slideshow { folder, files, .. } => {
                                            slideshow_warning(
                                                folder.as_deref(),
                                                probs_render::slide_files(
                                                    folder.as_deref(),
                                                    files,
                                                    &self.slide_folders,
                                                ),
                                            )
                                        }
                                        _ => None,
                                    };
                                    if crate::inputs::is_input(&source.kind) {
                                        self.live_tile_detail(ui, source);
                                    } else {
                                        let detail = match warning {
                                            Some(warning) => {
                                                RichText::new(warning).small().color(palette::WARN)
                                            }
                                            None => RichText::new(source.kind.label())
                                                .small()
                                                .color(palette::TEXT_DIM),
                                        };
                                        ui.add(
                                            egui::Label::new(detail).truncate().selectable(false),
                                        );
                                    }
                                });
                            });
                    });
                    // Click selects (the Inspector), drag adds it to a scene,
                    // right-click opens its menu (FB-15).
                    let response = ui
                        .interact(body.response.rect, id, Sense::click_and_drag())
                        .on_hover_text(&source.name);
                    response.dnd_set_drag_payload(source.id);
                    if response.dragged() {
                        drag_ghost(ui.ctx(), &source.name);
                    }
                    if response.clicked() {
                        // Shift and ⌘ pick elements (FB-18).
                        let order: Vec<SourceId> = shown.iter().map(|s| s.id).collect();
                        let modifiers = ui.input(|i| i.modifiers);
                        self.picks.only(multi::List::Elements);
                        self.picks.elements.click(source.id, &order, modifiers);
                        self.selected_source = if self.picks.elements.contains(source.id) {
                            Some(source.id)
                        } else {
                            self.picks.elements.ids.last().copied()
                        };
                        self.selected_item = None;
                    }
                    if self.picks.elements.many() && self.picks.elements.contains(source.id) {
                        response.context_menu(|ui| self.elements_menu(ui, snap));
                    } else {
                        response.context_menu(|ui| self.element_menu(ui, &snap.project, source));
                    }
                }
            });
            if none_yet {
                ui.label(RichText::new(t("no-elements")).color(palette::TEXT_DIM));
            } else if shown.is_empty() {
                ui.label(RichText::new(t("no-elements-match")).color(palette::TEXT_DIM));
            }
        });
        if empty.clicked() {
            self.close_inspector();
        }
    }

    /// Right-click on an element in the Elements library: Rename…,
    /// Duplicate, the scenes using it, Delete (FB-15).
    fn element_menu(&mut self, ui: &mut egui::Ui, project: &Project, source: &Source) {
        if ui.button(t("rename")).clicked() {
            self.rename = Some(Rename {
                target: RenameTarget::Source(source.id),
                text: source.name.clone(),
            });
        }
        if ui.button(t("duplicate-element")).clicked() {
            ui.close();
            if let Some(reply) = self.run(Command::SourceDuplicate {
                source: Ref::from(source.id),
                name: None,
            }) {
                self.selected_source = reply.created.and_then(|id| id.parse().ok());
                self.selected_item = None;
            }
        }
        // The scenes using it; clicking one shows its layers on the
        // screens that show the element.
        let used: Vec<(&SceneDef, Vec<ScreenId>)> = project
            .scenes
            .iter()
            .filter_map(|scene| {
                let screens: Vec<ScreenId> = project
                    .screens
                    .iter()
                    .filter(|screen| {
                        screen
                            .instances
                            .get(&scene.id)
                            .is_some_and(|i| i.items.iter().any(|item| item.source == source.id))
                    })
                    .map(|screen| screen.id)
                    .collect();
                (!screens.is_empty()).then_some((scene, screens))
            })
            .collect();
        ui.menu_button(t("element-used-in"), |ui| {
            if used.is_empty() {
                ui.label(RichText::new(t("element-used-nowhere")).color(palette::TEXT_DIM));
            }
            for (scene, screens) in &used {
                if ui.button(&scene.name).clicked() {
                    ui.close();
                    for screen in screens {
                        self.editing.insert(*screen, scene.id);
                    }
                    self.active_screen = screens.first().copied();
                }
            }
        });
        ui.separator();
        if ui
            .button(t("delete-element"))
            .on_hover_text(t("delete-element-hint"))
            .clicked()
        {
            ui.close();
            self.run(Command::SourceDelete {
                source: Ref::from(source.id),
            });
        }
    }

    fn create_source(&mut self, name: &str, kind: SourceKind) {
        if let Some(reply) = self.run(Command::SourceCreate {
            name: name.to_owned(),
            kind,
            props: None,
        }) {
            self.selected_source = reply.created.and_then(|id| id.parse().ok());
            self.selected_item = None;
        }
    }

    // ── Dialogs ────────────────────────────────────────────────────────

    /// Duplicate…: a new name, and Shared or Copy for each of the scene's
    /// elements (FB-14).
    fn duplicate_dialog(&mut self, ctx: &egui::Context, project: &Project, mut d: DuplicateScene) {
        let Some(scene) = project.scene(d.scene) else {
            return;
        };
        // The scene's elements, top layer first, with the screens showing them.
        let mut elements: Vec<(&Source, Vec<&str>)> = Vec::new();
        for screen in &project.screens {
            let Some(instance) = screen.instances.get(&d.scene) else {
                continue;
            };
            for item in instance.items.iter().rev() {
                let Some(source) = project.sources.get(&item.source) else {
                    continue;
                };
                match elements.iter_mut().find(|(s, _)| s.id == source.id) {
                    Some((_, screens)) if !screens.contains(&screen.name.as_str()) => {
                        screens.push(&screen.name);
                    }
                    Some(_) => {}
                    None => elements.push((source, vec![screen.name.as_str()])),
                }
            }
        }
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("duplicate-scene")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(tf("duplicate-scene-title", &[("scene", &scene.name)]));
            ui.add_space(4.0);
            let field = ui.add(
                egui::TextEdit::singleline(&mut d.name)
                    .hint_text(format!("{} {}", scene.name, t("copy-suffix")))
                    .desired_width(f32::INFINITY),
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(8.0);
            if elements.is_empty() {
                ui.label(RichText::new(t("duplicate-no-elements")).color(palette::TEXT_DIM));
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new("duplicate-elements")
                        .num_columns(3)
                        .spacing([12.0, 6.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for (source, screens) in &elements {
                                ui.vertical(|ui| {
                                    ui.set_width(170.0);
                                    ui.add(egui::Label::new(&source.name).truncate())
                                        .on_hover_text(&source.name);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(source.kind.label())
                                                .small()
                                                .color(palette::TEXT_DIM),
                                        )
                                        .truncate(),
                                    );
                                });
                                ui.label(
                                    RichText::new(screens.join(" · ")).color(palette::TEXT_DIM),
                                );
                                let copy = d.copies.contains(&source.id);
                                ui.horizontal(|ui| {
                                    if ui
                                        .selectable_label(!copy, t("duplicate-shared"))
                                        .on_hover_text(t("duplicate-shared-hint"))
                                        .clicked()
                                    {
                                        d.copies.retain(|id| *id != source.id);
                                    }
                                    let builtin = source.kind.is_builtin();
                                    let button = ui
                                        .add_enabled(
                                            !builtin,
                                            egui::Button::selectable(copy, t("duplicate-copy")),
                                        )
                                        .on_hover_text(t("duplicate-copy-hint"))
                                        .on_disabled_hover_text(t("duplicate-builtin-hint"));
                                    if button.clicked() && !copy {
                                        d.copies.push(source.id);
                                    }
                                });
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(t("cancel")).clicked() {
                    done = Some(false);
                }
                if ui.button(t("duplicate-scene-run")).clicked() || enter {
                    done = Some(true);
                }
            });
        });
        match done {
            Some(true) => {
                let name = d.name.trim();
                // In the scene's order, so the copies line up in the library.
                let copies = elements
                    .iter()
                    .filter(|(s, _)| d.copies.contains(&s.id))
                    .map(|(s, _)| Ref::from(s.id))
                    .collect();
                if let Some(reply) = self.run(Command::SceneDuplicate {
                    scene: Ref::from(d.scene),
                    name: (!name.is_empty()).then(|| name.to_owned()),
                    copies,
                }) && let Some(id) = reply.created.and_then(|id| id.parse().ok())
                {
                    self.editing.insert(d.screen, id);
                }
            }
            Some(false) => {}
            None if !modal.should_close() => self.duplicate = Some(d),
            None => {}
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        self.themes_window(ctx, snap);
        self.song_dialogs(ctx, snap);
        self.bible_dialogs(ctx, snap);
        if let Some(duplicate) = self.duplicate.take() {
            self.duplicate_dialog(ctx, &snap.project, duplicate);
        }
        if let Some(mut rename) = self.rename.take() {
            let mut done = None;
            let modal = egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
                ui.set_width(320.0);
                ui.heading(t("rename"));
                let field = ui.text_edit_singleline(&mut rename.text);
                field.request_focus();
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button(t("cancel")).clicked() {
                        done = Some(false);
                    }
                    if ui.button(t("ok")).clicked() || enter {
                        done = Some(true);
                    }
                });
            });
            match done {
                Some(true) => {
                    let name = Some(rename.text.clone());
                    self.run(match rename.target {
                        RenameTarget::Scene(id) => Command::SceneUpdate {
                            scene: Ref::from(id),
                            name,
                            color: None,
                            clear_color: false,
                            hotkey: None,
                        },
                        RenameTarget::Section(id) => Command::SectionUpdate {
                            section: Ref::from(id),
                            name,
                            color: None,
                            clear_color: false,
                        },
                        RenameTarget::Source(id) => Command::SourceUpdate {
                            source: Ref::from(id),
                            name,
                            kind: None,
                        },
                        RenameTarget::Message(id) => Command::MessageUpdate {
                            message: Ref::from(id),
                            name,
                            text: None,
                        },
                    });
                }
                Some(false) => {}
                None if !modal.should_close() => self.rename = Some(rename),
                None => {}
            }
        }

        self.screens_window(ctx, snap);

        if let Some(message) = self.dialog.clone() {
            let modal = egui::Modal::new(egui::Id::unique("notice")).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(message);
                ui.add_space(8.0);
                ui.button(t("ok")).clicked()
            });
            if modal.inner || modal.should_close() {
                self.dialog = None;
            }
        }
    }

    fn screen_settings_ui(&mut self, ui: &mut egui::Ui, screen: &Screen) {
        let mut update = screen_update(screen.id, |_| {});
        let mut changed = false;
        let mut reset_transition = false;
        let mut logo: Option<Option<SourceId>> = None;
        let mut output_commands = Vec::new();
        let snap = self.engine.snapshot();
        let project_transition = snap.project.settings.default_transition;
        let images: Vec<(SourceId, String)> = snap
            .project
            .sources
            .values()
            .filter(|s| matches!(s.kind, SourceKind::Image { .. }))
            .map(|s| (s.id, s.name.clone()))
            .collect();
        egui::Grid::new("screen-settings-grid")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(t("name"));
                let key = egui::Id::unique(("screen-name", screen.id));
                if let Some(name) = text_field(ui, key, &screen.name) {
                    if let Command::ScreenUpdate { name: n, .. } = &mut update {
                        *n = Some(name);
                    }
                    changed = true;
                }
                ui.end_row();

                ui.label(t("canvas"));
                let (mut w, mut h) = (screen.canvas.width, screen.canvas.height);
                ui.horizontal(|ui| {
                    let a = ui
                        .add(egui::DragValue::new(&mut w).range(16..=16_384))
                        .changed();
                    ui.label("×");
                    let b = ui
                        .add(egui::DragValue::new(&mut h).range(16..=16_384))
                        .changed();
                    if (a || b)
                        && let Command::ScreenUpdate { width, height, .. } = &mut update
                    {
                        *width = Some(w);
                        *height = Some(h);
                        changed = true;
                    }
                });
                ui.end_row();

                ui.label(t("frame-rate"));
                let mut fps = screen.fps;
                egui::ComboBox::from_id_salt("fps")
                    .selected_text(fps.label())
                    .show_ui(ui, |ui| {
                        for rate in FrameRate::ALL {
                            ui.selectable_value(&mut fps, rate, rate.label());
                        }
                    });
                if fps != screen.fps
                    && let Command::ScreenUpdate { fps: f, .. } = &mut update
                {
                    *f = Some(fps);
                    changed = true;
                }
                ui.end_row();

                ui.label(t("mode"));
                let mut mode = screen.mode;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut mode, ModeOverride::Inherit, t("mode-inherit"));
                    ui.selectable_value(&mut mode, ModeOverride::Studio, t("mode-studio"));
                    ui.selectable_value(&mut mode, ModeOverride::Direct, t("mode-direct"));
                });
                if mode != screen.mode
                    && let Command::ScreenUpdate { mode: m, .. } = &mut update
                {
                    *m = Some(mode);
                    changed = true;
                }
                ui.end_row();

                ui.label(t("transition"));
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let own = screen.transition.is_some();
                        if ui.selectable_label(!own, t("transition-inherit")).clicked() && own {
                            reset_transition = true;
                        }
                        if ui.selectable_label(own, t("transition-custom")).clicked()
                            && !own
                            && let Command::ScreenUpdate { transition, .. } = &mut update
                        {
                            *transition = Some(project_transition);
                            changed = true;
                        }
                    });
                    if let Some(mut spec) = screen.transition
                        && transition_editor(ui, &mut spec)
                        && let Command::ScreenUpdate { transition, .. } = &mut update
                    {
                        *transition = Some(spec);
                        changed = true;
                    }
                });
                ui.end_row();

                ui.label(t("logo"));
                let name_of = |id: Option<SourceId>| {
                    id.and_then(|id| images.iter().find(|(i, _)| *i == id))
                        .map_or_else(|| t("logo-none").to_owned(), |(_, n)| n.clone())
                };
                let mut picked = screen.logo;
                egui::ComboBox::from_id_salt("logo")
                    .selected_text(name_of(picked))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut picked, None, t("logo-none"));
                        for (id, name) in &images {
                            ui.selectable_value(&mut picked, Some(*id), name);
                        }
                    })
                    .response
                    .on_hover_text(t("logo-hint"));
                if picked != screen.logo {
                    logo = Some(picked);
                }
                ui.end_row();

                ui.label(t("audio"));
                ui.horizontal(|ui| {
                    // The theme draws a slider's rail in the panel colour.
                    ui.visuals_mut().widgets.inactive.bg_fill = palette::BORDER;
                    let mut gain = screen.audio.gain_db;
                    let slider = ui.add_enabled(
                        !screen.audio.muted,
                        egui::Slider::new(&mut gain, -60.0..=12.0)
                            .suffix(" dB")
                            .fixed_decimals(1),
                    );
                    if slider.changed() {
                        output_commands.push(Command::ScreenSetAudio {
                            screen: Ref::from(screen.id),
                            gain_db: Some(gain),
                            muted: None,
                        });
                    }
                    if slider.double_clicked() {
                        output_commands.push(Command::ScreenSetAudio {
                            screen: Ref::from(screen.id),
                            gain_db: Some(0.0),
                            muted: None,
                        });
                    }
                    let mut muted = screen.audio.muted;
                    if ui.checkbox(&mut muted, t("audio-mute")).changed() {
                        output_commands.push(Command::ScreenSetAudio {
                            screen: Ref::from(screen.id),
                            gain_db: None,
                            muted: Some(muted),
                        });
                    }
                })
                .response
                .on_hover_text(t("audio-hint"));
                ui.end_row();

                ui.label(t("output"));
                ui.vertical(|ui| {
                    let choices = OutputChoices {
                        displays: &self.displays,
                        audio_devices: &self.audio_devices,
                        ndi_installed: self.ndi_installed,
                        ndi_status: &self.ndi_status,
                        decklink: &self.devices.decklink,
                        decklink_status: &self.decklink_status,
                    };
                    outputs_editor(ui, &snap, screen.id, &choices, &mut output_commands)
                });
                ui.end_row();
            });
        // What the column header showed before FB-12.
        ui.add_space(6.0);
        ui.separator();
        ui.label(RichText::new(t("screen-details")).strong());
        let mode = match snap.project.mode_of(screen) {
            Mode::Studio => t("mode-studio"),
            Mode::Direct => t("mode-direct"),
        };
        ui.label(
            RichText::new(format!(
                "{} · {}×{} · {} fps · {}",
                self.output_summary(&snap, screen.id),
                screen.canvas.width,
                screen.canvas.height,
                screen.fps.label(),
                mode
            ))
            .small()
            .color(palette::TEXT_DIM),
        );
        let stats = self
            .render_stats
            .get(&screen.id)
            .map_or_else(|| t("render-none").to_owned(), render_stats);
        ui.label(RichText::new(stats).small().color(palette::TEXT_DIM));
        if changed {
            self.run(update);
        }
        if reset_transition {
            self.run(Command::ScreenResetTransition {
                screen: Ref::from(screen.id),
            });
        }
        for command in output_commands {
            self.run(command);
        }
        if let Some(logo) = logo {
            self.run(Command::ScreenSetLogo {
                screen: Ref::from(screen.id),
                source: logo.map(Ref::from),
            });
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let index = self
                .engine
                .snapshot()
                .project
                .screens
                .iter()
                .position(|s| s.id == screen.id);
            if let Some(index) = index {
                if ui
                    .add_enabled(index > 0, egui::Button::new(t("move-left")))
                    .clicked()
                {
                    self.run(Command::ScreenMove {
                        screen: Ref::from(screen.id),
                        index: index - 1,
                    });
                }
                if ui.button(t("move-right")).clicked() {
                    self.run(Command::ScreenMove {
                        screen: Ref::from(screen.id),
                        index: index + 1,
                    });
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let delete =
                    egui::Button::new(RichText::new(t("delete-screen")).color(palette::LIVE_TEXT));
                if ui.add(delete).clicked() {
                    self.run(Command::ScreenDelete {
                        screen: Ref::from(screen.id),
                    });
                    self.screen_settings = None;
                }
            });
        });
    }

    /// The status-bar notice, cleared after a few seconds.
    pub(crate) fn current_notice(&mut self) -> Option<&str> {
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(6))
        {
            self.notice = None;
        }
        self.notice.as_ref().map(|(text, _)| text.as_str())
    }
}

struct DockViewer<'a> {
    workspace: &'a mut Workspace,
    snap: &'a Snapshot,
}

impl TabViewer for DockViewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::unique(("dock-tab", *tab))
    }

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        tab.title().into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        let later = |ui: &mut egui::Ui, key: &'static str| {
            ui.add_space(16.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(t(key)).color(palette::TEXT_DIM));
            });
        };
        match tab {
            Tab::Elements => self.workspace.elements(ui, self.snap),
            Tab::Lyrics => self.workspace.lyrics_tab(ui, self.snap),
            Tab::Bible => self.workspace.bible_tab(ui, self.snap),
            Tab::Media => later(ui, "tab-media-later"),
            Tab::Timers => self.workspace.timers_tab(ui, self.snap),
            Tab::Themes => self.workspace.themes_tab(ui, self.snap),
            Tab::Audio => self.workspace.audio_tab(ui, self.snap),
        }
    }

    fn is_closeable(&self, _tab: &Tab) -> bool {
        false
    }
}

// ── Helpers ────────────────────────────────────────────────────────────

/// A scene being dragged in a scene list (FB-07).
#[derive(Clone, Copy)]
struct SceneDrag(SceneId);

/// A layer being dragged in a layer list (FB-07).
#[derive(Clone, Copy)]
struct LayerDrag(ItemId);

/// A section header being dragged in a scene list (FB-08).
#[derive(Clone, Copy)]
struct SectionDrag(SectionId);

/// One row of a column's scene list (FB-08).
enum SceneRow<'a> {
    Header(&'a SceneSection),
    /// A scene and its place in its section.
    Scene(&'a SceneDef, usize),
}

/// The scene list as it shows: the scenes above the first header, then each
/// header with its scenes, unless it is collapsed.
fn scene_rows(project: &Project) -> Vec<SceneRow<'_>> {
    let group = |section| {
        project
            .scenes_in(section)
            .enumerate()
            .map(|(i, scene)| SceneRow::Scene(scene, i))
    };
    let mut rows: Vec<SceneRow<'_>> = group(None).collect();
    for section in &project.sections {
        rows.push(SceneRow::Header(section));
        if !section.collapsed {
            rows.extend(group(Some(section.id)));
        }
    }
    rows
}

/// The Colour submenu of scenes and sections: None and the palette. Returns
/// the choice (`Some(None)`: no colour).
fn colour_menu(ui: &mut egui::Ui, current: Option<Rgba>) -> Option<Option<Rgba>> {
    let mut chosen = None;
    if ui
        .add_enabled(current.is_some(), egui::Button::new(t("colour-none")))
        .clicked()
    {
        chosen = Some(None);
    }
    for color in SCENE_COLOURS {
        let (rect, r) = ui.allocate_exact_size(vec2(60.0, 16.0), Sense::click());
        ui.painter().rect_filled(rect, 3.0, to_color32(color));
        if r.clicked() {
            chosen = Some(Some(color));
        }
    }
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

/// The kind chips of the Elements tab (FB-09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ElementFilter {
    All,
    Text,
    Image,
    Video,
    Audio,
    Slideshow,
    Colour,
    Timer,
    Inputs,
}

impl ElementFilter {
    const ALL: [Self; 9] = [
        Self::All,
        Self::Text,
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Slideshow,
        Self::Colour,
        Self::Timer,
        Self::Inputs,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => t("filter-all"),
            Self::Text => t("kind-text"),
            Self::Image => t("kind-image"),
            Self::Video => t("kind-video"),
            Self::Audio => t("kind-audio"),
            Self::Slideshow => t("kind-slideshow"),
            Self::Colour => t("kind-colour"),
            Self::Timer => t("kind-timer"),
            Self::Inputs => t("filter-inputs"),
        }
    }

    fn matches(self, kind: &SourceKind) -> bool {
        match self {
            Self::All => true,
            Self::Text => matches!(kind, SourceKind::Text),
            Self::Image => matches!(kind, SourceKind::Image { .. }),
            Self::Video => matches!(kind, SourceKind::Video { .. }),
            Self::Audio => matches!(kind, SourceKind::Audio { .. }),
            Self::Slideshow => matches!(kind, SourceKind::Slideshow { .. }),
            Self::Colour => matches!(kind, SourceKind::Color),
            Self::Timer => matches!(kind, SourceKind::Timer { .. }),
            Self::Inputs => crate::inputs::is_input(kind),
        }
    }
}

/// The name of what is being dragged, following the pointer.
fn drag_ghost(ctx: &egui::Context, name: &str) {
    let Some(pointer) = ctx.pointer_interact_pos() else {
        return;
    };
    egui::Area::new(egui::Id::unique("drag-ghost"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + vec2(12.0, 8.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(palette::BG_RAISED)
                .stroke(Stroke::new(1.0, palette::ACCENT))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| ui.label(name));
        });
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
}

/// While a `P` is dragged over `row`, draws where it would land and returns
/// whether the pointer is in the row's lower half. The line goes below the
/// row then, or above it.
fn drop_target<P: std::any::Any + Send + Sync>(
    ui: &egui::Ui,
    row: &egui::Response,
) -> Option<bool> {
    row.dnd_hover_payload::<P>()?;
    let pointer = ui.ctx().pointer_interact_pos()?;
    let below = pointer.y > row.rect.center().y;
    let y = if below {
        row.rect.bottom() + 1.0
    } else {
        row.rect.top() - 1.0
    };
    ui.painter()
        .hline(row.rect.x_range(), y, Stroke::new(2.0, palette::ACCENT));
    Some(below)
}

/// The index a dragged entry moves to: dropped on row `target`, before it or
/// `after` it. `from` is where it is now; the move takes it out first.
fn drop_index(from: usize, target: usize, after: bool) -> usize {
    let to = if after { target + 1 } else { target };
    if from < to { to - 1 } else { to }
}

const SCENE_COLOURS: [Rgba; 6] = [
    Rgba::rgb(0xc6, 0x2a, 0x2f),
    Rgba::rgb(0xf2, 0x99, 0x4a),
    Rgba::rgb(0xf2, 0xc9, 0x4c),
    Rgba::rgb(0x6f, 0xdc, 0x9f),
    Rgba::rgb(0x8a, 0xb4, 0xf8),
    Rgba::rgb(0xbb, 0x86, 0xfc),
];

fn simple_kinds() -> [(&'static str, SourceKind); 2] {
    [
        (t("kind-text"), SourceKind::Text),
        (t("kind-colour"), SourceKind::Color),
    ]
}

/// The built-in elements (FB-09): one each, placed with + in a scene.
fn builtin_kinds() -> [(&'static str, SourceKind); 6] {
    [
        (t("kind-lyrics-current"), SourceKind::LyricsCurrent),
        (t("kind-lyrics-next"), SourceKind::LyricsNext),
        (t("kind-bible-verse"), SourceKind::BibleVerse),
        (t("kind-bible-reference"), SourceKind::BibleReference),
        (t("kind-clock"), SourceKind::Clock),
        (t("kind-stage-message"), SourceKind::StageMessage),
    ]
}

/// The kinds of element made from one file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Image,
    Video,
    Audio,
}

impl FileKind {
    fn of(kind: &SourceKind) -> Option<(&PathBuf, Self)> {
        match kind {
            SourceKind::Image { path } => Some((path, Self::Image)),
            SourceKind::Video { path, .. } => Some((path, Self::Video)),
            SourceKind::Audio { path, .. } => Some((path, Self::Audio)),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Image => t("kind-image"),
            Self::Video => t("kind-video"),
            Self::Audio => t("kind-audio"),
        }
    }

    /// The element for `path`, keeping `looping` from the one it replaces.
    fn source(self, path: PathBuf, looping: bool) -> SourceKind {
        match self {
            Self::Image => SourceKind::Image { path },
            Self::Video => SourceKind::Video { path, looping },
            Self::Audio => SourceKind::Audio { path, looping },
        }
    }
}

fn pick_media(kind: FileKind) -> Option<PathBuf> {
    let extensions: &[&str] = match kind {
        FileKind::Video => &["mp4", "mov", "m4v"],
        FileKind::Audio => &["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac", "caf"],
        FileKind::Image => &["png", "jpg", "jpeg", "heic", "tif", "tiff", "gif", "webp"],
    };
    let name = kind.label();
    rfd::FileDialog::new()
        .add_filter(name, extensions)
        .pick_file()
}

fn screen_update(screen: ScreenId, set: impl FnOnce(&mut Command)) -> Command {
    let mut command = Command::ScreenUpdate {
        screen: Ref::from(screen),
        name: None,
        width: None,
        height: None,
        fps: None,
        linked: None,
        mode: None,
        transition: None,
    };
    set(&mut command);
    command
}

fn item_update(item: ItemId, set: impl FnOnce(&mut Command)) -> Command {
    let mut command = Command::ItemUpdate {
        item,
        name: None,
        transform: None,
        opacity: None,
        visible: None,
        locked: None,
        blend: None,
    };
    set(&mut command);
    command
}

fn item_name(project: &Project, item: &SceneItem) -> String {
    item.name.clone().unwrap_or_else(|| {
        project
            .sources
            .get(&item.source)
            .map_or_else(|| "?".to_owned(), |s| s.name.clone())
    })
}

/// A small heading in the inspector. Its response takes a tooltip.
pub(super) fn section(ui: &mut egui::Ui, title: &str) -> egui::Response {
    let heading = ui.label(
        RichText::new(title.to_uppercase())
            .small()
            .color(palette::TEXT_DIM),
    );
    ui.add_space(2.0);
    heading
}

/// The kind of element under its name in the inspector; hover tells what it
/// does (FB-12: explanations are tooltips, not lines of text).
fn kind_label(ui: &mut egui::Ui, kind: &SourceKind, text: String) {
    let label = ui.label(RichText::new(text).small().color(palette::TEXT_DIM));
    let hint = match kind {
        SourceKind::Timer { .. } => "timer-element-hint",
        SourceKind::Clock => "clock-element-hint",
        SourceKind::StageMessage => "message-element-hint",
        SourceKind::LyricsCurrent => "lyrics-current-element-hint",
        SourceKind::LyricsNext => "lyrics-next-element-hint",
        SourceKind::BibleVerse => "bible-verse-element-hint",
        SourceKind::BibleReference => "bible-reference-element-hint",
        SourceKind::Audio { .. } => "audio-element-hint",
        SourceKind::Video { .. } => "video-hint",
        SourceKind::Camera { .. } => "camera-element-hint",
        SourceKind::ScreenCapture { .. } => "capture-element-hint",
        SourceKind::NdiIn { .. } => "ndi-element-hint",
        SourceKind::NoInput { .. } => "live-video-element-hint",
        _ => return,
    };
    label.on_hover_text(t(hint));
}

/// Filled: overridden on this item. Hollow: inherited from the element.
pub(super) fn override_dot(ui: &mut egui::Ui, overridden: bool) {
    let (rect, response) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    let center = rect.center();
    if overridden {
        ui.painter().circle_filled(center, 4.0, palette::ACCENT);
    } else {
        ui.painter()
            .circle_stroke(center, 3.5, Stroke::new(1.0, palette::TEXT_DIM));
    }
    response.on_hover_text(if overridden {
        t("overridden")
    } else {
        t("inherited")
    });
}

/// What a screen's outputs can be: the connected displays and sound
/// devices, NDI, and DeckLink connectors.
struct OutputChoices<'a> {
    displays: &'a [DisplayChoice],
    audio_devices: &'a [AudioDevice],
    ndi_installed: bool,
    ndi_status: &'a HashMap<OutputId, NdiOutStatus>,
    decklink: &'a Driver,
    decklink_status: &'a HashMap<OutputId, DeckLinkOutStatus>,
}

/// A screen's outputs in Screen settings: each with its state, engage and
/// remove (and a DeckLink output's mode), plus pickers to add a connected
/// display, a sound device, NDI or a DeckLink connector.
fn outputs_editor(
    ui: &mut egui::Ui,
    snap: &Snapshot,
    screen: ScreenId,
    choices: &OutputChoices<'_>,
    commands: &mut Vec<Command>,
) {
    let (displays, audio_devices) = (choices.displays, choices.audio_devices);
    let screen_name = snap.project.screen(screen).map_or("", |s| s.name.as_str());
    let bindings: Vec<&OutputBinding> = snap.outputs.of(screen).collect();
    if bindings.is_empty() {
        ui.label(RichText::new(t("placeholder")).color(palette::TEXT_DIM))
            .on_hover_text(t("output-none-hint"));
    }
    for binding in &bindings {
        let (name, connected) = match &binding.target {
            OutputTarget::Display { uuid, name } => {
                (name.clone(), displays.iter().any(|d| d.uuid == *uuid))
            }
            OutputTarget::AudioDevice { uid, name } => {
                (name.clone(), audio_devices.iter().any(|d| d.uid == *uid))
            }
            OutputTarget::Ndi { .. } => (
                format!(
                    "NDI · {}",
                    binding.target.ndi_name(screen_name).unwrap_or_default()
                ),
                choices.ndi_installed,
            ),
            OutputTarget::DeckLink { device, name, .. } => {
                (name.clone(), choices.decklink.device(device).is_some())
            }
        };
        let engaged = snap.live.engaged.contains(&binding.id);
        let ndi = matches!(binding.target, OutputTarget::Ndi { .. });
        let decklink = matches!(binding.target, OutputTarget::DeckLink { .. });
        ui.horizontal(|ui| {
            ui.label(name);
            if ndi && !connected {
                inputs::ndi_runtime_missing(ui);
            } else if decklink && !connected && *choices.decklink != Driver::Missing {
                if let Driver::Unusable(why) = choices.decklink {
                    ui.label(RichText::new(why).small().color(palette::WARN));
                } else {
                    let missing = RichText::new(t("output-not-connected")).small();
                    ui.label(missing.color(palette::WARN));
                }
            } else if decklink && !connected {
                inputs::decklink_missing(ui);
            } else if let (true, Some(status)) = (engaged, choices.decklink_status.get(&binding.id))
            {
                decklink_status(ui, status);
            } else if let (true, Some(status)) = (engaged, choices.ndi_status.get(&binding.id)) {
                match status {
                    NdiOutStatus::Sending { watching } => {
                        ui.label(
                            RichText::new(t("output-on-air"))
                                .small()
                                .color(palette::LIVE_TEXT),
                        );
                        if *watching > 0 {
                            let count = watching.to_string();
                            ui.label(
                                RichText::new(tf("ndi-watching", &[("count", &count)]))
                                    .small()
                                    .color(palette::TEXT_DIM),
                            );
                        }
                    }
                    NdiOutStatus::NoRuntime => inputs::ndi_runtime_missing(ui),
                    NdiOutStatus::Failed(why) => {
                        ui.label(RichText::new(why).small().color(palette::WARN));
                    }
                }
            } else {
                let (state, colour) = match (connected, engaged) {
                    (false, _) => (t("output-not-connected"), palette::WARN),
                    (true, true) => (t("output-on-air"), palette::LIVE_TEXT),
                    (true, false) => (t("output-off"), palette::TEXT_DIM),
                };
                ui.label(RichText::new(state).small().color(colour));
            }
            let toggle = if engaged {
                t("output-disengage")
            } else {
                t("output-engage")
            };
            if ui.small_button(toggle).clicked() {
                let output = Some(binding.id);
                commands.push(if engaged {
                    Command::OutputDisengage {
                        screen: None,
                        output,
                    }
                } else {
                    Command::OutputEngage {
                        screen: None,
                        output,
                    }
                });
            }
            if ui.small_button(t("remove")).clicked() {
                commands.push(Command::OutputRemove { output: binding.id });
            }
        });
        if let (OutputTarget::DeckLink { device, .. }, Some(screen)) =
            (&binding.target, snap.project.screen(screen))
            && let Some(connector) = choices.decklink.device(device)
        {
            decklink_mode(ui, binding, connector, screen, commands);
        }
    }
    let unused: Vec<&DisplayChoice> = displays
        .iter()
        .filter(|d| {
            !bindings
                .iter()
                .any(|b| matches!(&b.target, OutputTarget::Display { uuid, .. } if *uuid == d.uuid))
        })
        .collect();
    ui.menu_button(t("output-add-display"), |ui| {
        if unused.is_empty() {
            ui.label(RichText::new(t("output-no-displays")).color(palette::TEXT_DIM));
        }
        for display in unused {
            let mut label = format!("{} · {}×{}", display.name, display.size[0], display.size[1]);
            if display.hosts_control {
                label = tf("output-display-control", &[("display", &label)]);
            }
            if ui.button(label).clicked() {
                commands.push(Command::OutputAdd {
                    screen: Ref::from(screen),
                    target: OutputTarget::Display {
                        uuid: display.uuid.clone(),
                        name: display.name.clone(),
                    },
                });
                ui.close();
            }
        }
    });
    let unused: Vec<&AudioDevice> = audio_devices
        .iter()
        .filter(|d| {
            !bindings.iter().any(
                |b| matches!(&b.target, OutputTarget::AudioDevice { uid, .. } if *uid == d.uid),
            )
        })
        .collect();
    let has_ndi = bindings
        .iter()
        .any(|b| matches!(b.target, OutputTarget::Ndi { .. }));
    if !has_ndi
        && ui
            .button(t("output-add-ndi"))
            .on_hover_text(tf("output-add-ndi-hint", &[("name", &screen_name)]))
            .clicked()
    {
        commands.push(Command::OutputAdd {
            screen: Ref::from(screen),
            target: OutputTarget::Ndi {
                name: String::new(),
            },
        });
    }
    ui.menu_button(t("output-add-decklink"), |ui| {
        let free: Vec<&probs_decklink_sys::Device> = choices
            .decklink
            .devices()
            .iter()
            .filter(|d| {
                !d.output_modes.is_empty()
                    && !snap.outputs.bindings.iter().any(
                        |b| matches!(&b.target, OutputTarget::DeckLink { device, .. } if *device == d.id),
                    )
            })
            .collect();
        match choices.decklink {
            Driver::Missing => inputs::decklink_missing(ui),
            Driver::Unusable(why) => {
                ui.label(RichText::new(why).color(palette::WARN));
            }
            Driver::Ready { .. } if free.is_empty() => {
                ui.label(RichText::new(t("decklink-no-outputs")).color(palette::TEXT_DIM))
                    .on_hover_text(t("decklink-no-outputs-hint"));
            }
            Driver::Ready { .. } => {}
        }
        for connector in free {
            if ui.button(&connector.name).clicked() {
                commands.push(Command::OutputAdd {
                    screen: Ref::from(screen),
                    target: OutputTarget::DeckLink {
                        device: connector.id.clone(),
                        name: connector.name.clone(),
                        mode: String::new(),
                    },
                });
                ui.close();
            }
        }
    });
    ui.menu_button(t("output-add-sound"), |ui| {
        if unused.is_empty() {
            ui.label(RichText::new(t("output-no-sound")).color(palette::TEXT_DIM));
        }
        for device in unused {
            if ui.button(&device.name).clicked() {
                commands.push(Command::OutputAdd {
                    screen: Ref::from(screen),
                    target: OutputTarget::AudioDevice {
                        uid: device.uid.clone(),
                        name: device.name.clone(),
                    },
                });
                ui.close();
            }
        }
    });
}

/// An engaged DeckLink output's state: on air in its mode (and frames it
/// missed), or what is wrong.
fn decklink_status(ui: &mut egui::Ui, status: &DeckLinkOutStatus) {
    let warn = |ui: &mut egui::Ui, text: &str| {
        ui.label(RichText::new(text).small().color(palette::WARN));
    };
    match status {
        DeckLinkOutStatus::Playing { mode, missed } => {
            let on_air = tf("decklink-playing", &[("mode", mode)]);
            ui.label(RichText::new(on_air).small().color(palette::LIVE_TEXT));
            if *missed > 0 {
                let count = missed.to_string();
                ui.label(
                    RichText::new(tf("decklink-missed", &[("count", &count)]))
                        .small()
                        .color(palette::WARN),
                )
                .on_hover_text(t("decklink-missed-hint"));
            }
        }
        DeckLinkOutStatus::NoDriver(why) | DeckLinkOutStatus::Failed(why) => warn(ui, why),
        DeckLinkOutStatus::NotConnected => warn(ui, t("output-not-connected")),
        DeckLinkOutStatus::InUse => warn(ui, t("decklink-in-use")),
    }
}

/// A DeckLink output's video mode: the screen's (the one that fits its
/// canvas and frame rate), or one the connector offers.
fn decklink_mode(
    ui: &mut egui::Ui,
    binding: &OutputBinding,
    connector: &probs_decklink_sys::Device,
    screen: &Screen,
    commands: &mut Vec<Command>,
) {
    let OutputTarget::DeckLink { device, name, mode } = &binding.target else {
        return;
    };
    let canvas = [screen.canvas.width, screen.canvas.height];
    let fitting = decklink::output_mode(connector, "", canvas, screen.fps);
    let fitting = match fitting {
        Some(m) => m.name.as_str(),
        None => t("decklink-mode-none"),
    };
    let screens = tf("decklink-mode-screen", &[("mode", &fitting)]);
    let selected = if mode.is_empty() {
        screens.clone()
    } else {
        decklink::output_mode(connector, mode, canvas, screen.fps)
            .map_or_else(|| mode.clone(), |m| m.name.clone())
    };
    let mut chosen: Option<String> = None;
    ui.horizontal(|ui| {
        // Indented: it belongs to the output above.
        ui.add_space(14.0);
        ui.label(
            RichText::new(t("decklink-mode"))
                .small()
                .color(palette::TEXT_DIM),
        );
        egui::ComboBox::from_id_salt(("decklink-mode", binding.id))
            .selected_text(selected)
            .height(360.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(mode.is_empty(), &screens).clicked() {
                    chosen = Some(String::new());
                }
                for m in &connector.output_modes {
                    let code = m.fourcc();
                    if ui.selectable_label(*mode == code, &m.name).clicked() {
                        chosen = Some(code);
                    }
                }
            })
            .response
            .on_hover_text(t("decklink-mode-hint"));
    });
    if let Some(chosen) = chosen
        && chosen != *mode
    {
        commands.push(Command::OutputUpdate {
            output: binding.id,
            target: OutputTarget::DeckLink {
                device: device.clone(),
                name: name.clone(),
                mode: chosen,
            },
        });
    }
}

/// "1:05" or "1:02:03".
fn clock_time(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A slideshow that changes slides every 5 s with a 1 s dissolve.
fn new_slideshow(folder: Option<PathBuf>, files: Vec<PathBuf>) -> SourceKind {
    SourceKind::Slideshow {
        folder,
        files,
        interval_ms: 5000,
        fade_ms: 1000,
    }
}

fn pick_images() -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new()
        .add_filter(t("kind-image"), &probs_media::slides::IMAGE_EXTENSIONS)
        .pick_files()
        .filter(|files| !files.is_empty())
}

/// What to tell the operator about a slideshow, if anything: its folder is
/// missing, or it has no images.
fn slideshow_warning(folder: Option<&std::path::Path>, slides: &[PathBuf]) -> Option<String> {
    if !slides.is_empty() {
        return None;
    }
    Some(match folder {
        Some(folder) if !folder.is_dir() => t("slideshow-folder-missing").to_owned(),
        _ => t("slideshow-empty").to_owned(),
    })
}

/// What to tell the operator about an image file, if anything.
fn status_warning(status: &MediaStatus) -> Option<String> {
    match status {
        MediaStatus::Ready => None,
        MediaStatus::Loading => Some(t("media-loading").to_owned()),
        MediaStatus::Missing => Some(t("media-missing").to_owned()),
        MediaStatus::OnlineOnly => Some(t("media-online-only").to_owned()),
        MediaStatus::Unreadable(why) => Some(tf("media-unreadable", &[("reason", why)])),
    }
}

/// "Fade · 0.5 s", "Dip · 1 s" or "Cut".
fn transition_summary(spec: &TransitionSpec) -> String {
    let kind = match spec.kind {
        TransitionKind::Cut => return t("transition-cut").to_owned(),
        TransitionKind::Fade => t("transition-fade"),
        TransitionKind::Dip => t("transition-dip"),
    };
    let seconds = format!("{}", f64::from(spec.duration_ms) / 1000.0);
    tf(
        "transition-summary",
        &[
            ("kind", &kind),
            ("seconds", &seconds),
            ("unit", &t("seconds-unit")),
        ],
    )
}

/// Kind, duration and dip colour of a transition; returns whether it changed.
fn transition_editor(ui: &mut egui::Ui, spec: &mut TransitionSpec) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        for (kind, label) in [
            (TransitionKind::Cut, t("transition-cut")),
            (TransitionKind::Fade, t("transition-fade")),
            (TransitionKind::Dip, t("transition-dip-to")),
        ] {
            changed |= ui.selectable_value(&mut spec.kind, kind, label).changed();
        }
    });
    if spec.kind != TransitionKind::Cut {
        ui.horizontal(|ui| {
            ui.label(t("transition-duration"));
            let mut seconds = spec.duration_ms as f32 / 1000.0;
            let drag = egui::DragValue::new(&mut seconds)
                .range(0.05..=10.0)
                .speed(0.02)
                .max_decimals(2)
                .suffix(format!(" {}", t("seconds-unit")));
            if ui.add(drag).changed() {
                spec.duration_ms = (seconds * 1000.0).round() as u32;
                changed = true;
            }
        });
    }
    if spec.kind == TransitionKind::Dip {
        ui.horizontal(|ui| {
            ui.label(t("colour"));
            let mut color = to_color32(spec.color);
            if ui.color_edit_button_srgba(&mut color).changed() {
                let [r, g, b, _] = color.to_srgba_unmultiplied();
                spec.color = Rgba { r, g, b, a: 255 };
                changed = true;
            }
        });
    }
    changed
}

pub(super) fn to_color32(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

/// An editor for one property value; returns the new value when changed.
pub(super) fn prop_editor(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &PropValue,
) -> Option<PropValue> {
    match value {
        PropValue::Bool(b) => {
            let mut b = *b;
            ui.checkbox(&mut b, "")
                .changed()
                .then_some(PropValue::Bool(b))
        }
        PropValue::Number(n) => {
            let mut n = *n;
            ui.add(egui::DragValue::new(&mut n).speed(0.5))
                .changed()
                .then_some(PropValue::Number(n))
        }
        PropValue::Color(c) => {
            let mut color = to_color32(*c);
            ui.color_edit_button_srgba(&mut color).changed().then(|| {
                let [r, g, b, a] = color.to_srgba_unmultiplied();
                PropValue::Color(Rgba { r, g, b, a })
            })
        }
        PropValue::Text(text) => text_field(ui, egui::Id::unique(id), text).map(PropValue::Text),
    }
}

/// A text field over a value that lives in the engine. While it has focus it
/// edits a local copy, so a slow round trip never moves the cursor; every
/// change is still sent at once.
pub(super) fn text_field(ui: &mut egui::Ui, id: egui::Id, current: &str) -> Option<String> {
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_owned());
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(150.0),
    );
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    (response.changed() && !text.trim().is_empty()).then_some(text)
}

/// A monitor: the canvas in proportion, with a wireframe of the scene.
/// "50 fps · CPU 0.4 ms · GPU 1.1 ms · 0 dropped", or idle.
fn render_stats(stats: &ScreenStats) -> String {
    if stats.fps < 0.5 {
        return tf("render-idle", &[("target", &stats.target_fps)]);
    }
    tf(
        "render-stats",
        &[
            ("fps", &format!("{:.0}", stats.fps)),
            ("cpu", &format!("{:.1}", stats.frame_ms)),
            ("gpu", &format!("{:.1}", stats.gpu_ms)),
            ("dropped", &stats.dropped),
        ],
    )
}

/// A program or preview monitor: the rendered canvas when the render thread
/// runs, else a wireframe of the scene.
#[allow(clippy::too_many_arguments)]
fn monitor(
    ui: &mut egui::Ui,
    project: &Project,
    screen: &Screen,
    scene: Option<SceneId>,
    canvas: Option<egui::TextureId>,
    border: Color32,
    label: &str,
    status: Option<&str>,
) -> egui::Response {
    let width = ui.available_width();
    let aspect = screen.canvas.height as f32 / screen.canvas.width.max(1) as f32;
    let height = (width * aspect).clamp(40.0, 260.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::BLACK);
    let scale = rect.width() / screen.canvas.width.max(1) as f32;
    if let Some(texture) = canvas {
        // Keep the canvas aspect inside the monitor (it may be clamped).
        let fit = (rect.width() / screen.canvas.width.max(1) as f32)
            .min(rect.height() / screen.canvas.height.max(1) as f32);
        let size = vec2(
            screen.canvas.width as f32 * fit,
            screen.canvas.height as f32 * fit,
        );
        let image = egui::Rect::from_center_size(rect.center(), size);
        painter.image(
            texture,
            image,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else if let Some(instance) = scene.and_then(|s| screen.instances.get(&s)) {
        for item in instance.items.iter().filter(|i| i.visible) {
            let Some(source) = project.sources.get(&item.source) else {
                continue;
            };
            let Transform {
                x,
                y,
                width,
                height,
                ..
            } = item.transform;
            let r = egui::Rect::from_min_size(
                rect.min + vec2(x * scale, y * scale),
                vec2(width * scale, height * scale),
            );
            let props = project.effective_props(item);
            let alpha = (item.opacity * 255.0) as u8;
            match &source.kind {
                SourceKind::Color => {
                    if let Some(PropValue::Color(c)) = props.get(probs_core::props::keys::COLOR) {
                        painter.rect_filled(
                            r,
                            0.0,
                            to_color32(Rgba {
                                a: c.a.min(alpha),
                                ..*c
                            }),
                        );
                    }
                }
                kind => {
                    painter.rect_stroke(
                        r,
                        2.0,
                        Stroke::new(1.0, palette::BORDER),
                        StrokeKind::Inside,
                    );
                    let text = match props.get(probs_core::props::keys::TEXT) {
                        Some(PropValue::Text(text)) if !text.is_empty() => text.clone(),
                        _ => format!("{} · {}", kind.label(), source.name),
                    };
                    painter.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        text,
                        egui::FontId::proportional(11.0),
                        palette::TEXT_DIM,
                    );
                }
            }
        }
    }
    painter.rect_stroke(rect, 4.0, Stroke::new(2.0, border), StrokeKind::Inside);
    let name = match status {
        Some(status) => status.to_owned(),
        None => scene
            .and_then(|s| project.scene(s))
            .map_or_else(|| t("nothing").to_owned(), |s| s.name.clone()),
    };
    let chip = egui::Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(0.0, 0.0));
    let galley = painter.layout_no_wrap(
        format!("{label} · {name}"),
        egui::FontId::proportional(10.5),
        Color32::WHITE,
    );
    let bg = egui::Rect::from_min_size(chip.min, galley.size() + vec2(8.0, 4.0));
    painter.rect_filled(bg, 3.0, border.gamma_multiply(0.85));
    painter.galley(bg.min + vec2(4.0, 2.0), galley, Color32::WHITE);
    if scene.is_some() {
        response.on_hover_text(t("edit-canvas-hint"))
    } else {
        response
    }
}

#[cfg(test)]
mod tests {
    use super::{Workspace, WorkspacePrefs, drop_index};
    use probs_core::ids::ItemId;
    use probs_core::{Command, Engine, EngineConfig, Origin};

    /// A workspace on an engine with one screen, one scene and a text layer.
    fn workspace() -> (Engine, Workspace, ItemId) {
        let engine = Engine::start(
            probs_core::model::Project::default(),
            None,
            EngineConfig::default(),
        );
        let h = engine.handle();
        let mut item = None;
        for json in [
            r#"{"type":"screen.create","name":"Wall"}"#,
            r#"{"type":"scene.create","name":"Welcome"}"#,
            r#"{"type":"item.create","screen":"Wall","scene":"Welcome","kind":{"type":"text"},"name":"Title"}"#,
        ] {
            let command: Command = serde_json::from_str(json).unwrap();
            item = h.execute(command, Origin::Ui).unwrap().created;
        }
        let workspace = Workspace::new(h, WorkspacePrefs::default(), None, None);
        (engine, workspace, item.unwrap().parse().unwrap())
    }

    /// Runs one frame of the workspace with `events`.
    fn frame(ctx: &egui::Context, workspace: &mut Workspace, n: u32, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(f64::from(n) * 0.1),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| workspace.show(ui));
        // Nothing paints here: drop the font atlas upload on purpose.
        output.textures_delta.clear();
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx
    }

    /// FB-05: on the main screen, a click on an empty spot deselects the
    /// layer, and the inspector goes away.
    #[test]
    fn a_click_on_an_empty_spot_clears_the_selection() {
        let (_engine, mut workspace, item) = workspace();
        workspace.selected_item = Some(item);
        let ctx = context();
        frame(&ctx, &mut workspace, 0, Vec::new());
        assert!(workspace.inspector_shown());
        // Right of the only column and its Add Screen button.
        let spot = egui::pos2(700.0, 300.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: spot,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &ctx,
            &mut workspace,
            1,
            vec![egui::Event::PointerMoved(spot), button(true)],
        );
        frame(&ctx, &mut workspace, 2, vec![button(false)]);
        assert_eq!(workspace.selected_item, None);
        assert!(!workspace.inspector_shown());
    }

    /// FB-09: ⌘C copies the selected layer; ⌘V pastes the same element,
    /// ⇧⌘V an independent copy; other clipboard text pastes no layer.
    #[test]
    fn layers_copy_and_paste_with_the_keyboard() {
        let (_engine, mut workspace, item) = workspace();
        let ctx = context();
        let snap = workspace.engine().snapshot();
        let (screen, scene, _) = snap.project.item(item).unwrap();
        workspace.selected_item = Some(item);
        frame(&ctx, &mut workspace, 0, Vec::new());
        frame(&ctx, &mut workspace, 1, vec![egui::Event::Copy]);
        assert_eq!(workspace.copied, Some((item, "Title".to_owned())));
        let layers = |w: &Workspace| {
            let snap = w.engine().snapshot();
            let items = snap.project.screen(screen).unwrap().instances[&scene]
                .items
                .clone();
            (items, snap.project.sources.len())
        };
        frame(
            &ctx,
            &mut workspace,
            2,
            vec![egui::Event::Paste("something else".into())],
        );
        assert_eq!(layers(&workspace).0.len(), 1, "not our clipboard");
        frame(
            &ctx,
            &mut workspace,
            3,
            vec![egui::Event::Paste("Title".into())],
        );
        let (items, sources) = layers(&workspace);
        assert_eq!((items.len(), sources), (2, 1));
        assert_eq!(items[1].source, items[0].source, "the same element");
        assert_eq!(workspace.selected_item, Some(items[1].id));
        let shift_v = egui::Event::Key {
            key: egui::Key::V,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        };
        frame(&ctx, &mut workspace, 4, vec![shift_v]);
        let (items, sources) = layers(&workspace);
        assert_eq!((items.len(), sources), (3, 2), "an independent copy");
    }

    #[test]
    fn dropped_rows_land_where_the_line_shows() {
        // Rows 0..4; drag row 1.
        assert_eq!(drop_index(1, 3, false), 2, "above row 3");
        assert_eq!(drop_index(1, 3, true), 3, "below row 3");
        assert_eq!(drop_index(1, 0, false), 0, "above the first row");
        assert_eq!(drop_index(1, 1, true), 1, "onto itself: no move");
        assert_eq!(drop_index(3, 0, true), 1, "upwards, below row 0");
        assert_eq!(drop_index(3, 4, true), 4, "below the last row");
    }
}
