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
use probs_core::ids::{ItemId, OutputId, SceneId, ScreenId, SectionId, SourceId, ThemeId};
use probs_core::live::{LiveState, Panic};
use probs_core::model::{
    Mode, Project, SceneDef, SceneItem, SceneSection, Screen, Source, SourceKind, Transform,
    TransitionKind, TransitionSpec,
};
use probs_core::outputs::OutputTarget;
use probs_core::props::{PropValue, Rgba, effective};
use probs_core::slideshow::{Slide, SlideContent, Slideshow};
use probs_core::{Command, EngineHandle, Origin, Reply, Snapshot};
use probs_media::MediaStatus;
use probs_render::thread::{EditTarget, ScreenStats};
use serde::{Deserialize, Serialize};

use crate::canvas_editor::{CanvasEditor, EditorAction};
use crate::decklink::DeckLinkOutStatus;
use crate::fonts;
use crate::i18n::{t, tf};
use crate::inputs::{Devices, InputStatus};
use crate::media::PlayStatus;
use crate::ndi_out::NdiOutStatus;
use crate::theme::palette;
use probs_platform_macos::audio::AudioDevice;

mod audio;
mod bible;
mod drop;
mod format;
mod icons;
mod inputs;
mod lyrics;
mod multi;
mod paths;
mod screen_header;
mod screens;
mod service_import;
mod slides;

pub(crate) use bible::open_bibles;
mod text_style;
mod themes;
mod timers;
mod video;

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
    /// A slide of a slideshow (FB-10); an empty name takes its own away.
    Slide(SourceId, probs_core::ids::SlideId),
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
    /// FB-40: the column clicked while the Inspector was closed. If that
    /// click opens it, the columns scroll so this one stays in view,
    /// against the Inspector, for a few frames (the Inspector may still
    /// widen to fit what it shows).
    reveal_column: Option<(ScreenId, u8)>,
    /// Where each column and the Inspector were drawn last, and the
    /// columns' scroll offset and view.
    column_rects: HashMap<ScreenId, egui::Rect>,
    columns_scroll: Option<(f32, egui::Rect)>,
    inspector_rect: Option<egui::Rect>,
    /// The scene whose layers each column shows.
    editing: HashMap<ScreenId, SceneId>,
    /// The column worked in last: ⌘V pastes into its scene (FB-09).
    active_screen: Option<ScreenId>,
    /// The layers ⌘C copied (the bottom of the stack first), and the text
    /// it put on the clipboard: ⌘V pastes them while the clipboard still
    /// holds that text.
    copied: Option<(Vec<ItemId>, String)>,
    /// The Elements tab's kind filter and search text (FB-09).
    element_filter: ElementFilter,
    element_search: String,
    rename: Option<Rename>,
    /// The Duplicate dialog of a scene (FB-14).
    duplicate: Option<DuplicateScene>,
    screen_settings: Option<ScreenId>,
    /// The folders of the project's missing files (FB-42), while the
    /// Missing files window is open.
    missing_files: Option<Vec<probs_core::paths::MissingFolder>>,
    /// File → Replace File Paths…, while open.
    replace_paths: Option<paths::ReplacePaths>,
    /// Opens the first column's + of LAYERS once, for the UI snapshot test.
    #[cfg(test)]
    add_menu_for_test: bool,
    /// Opens the first running stream icon's popup once, for the UI snapshot
    /// test (L-03).
    #[cfg(test)]
    stream_popup_for_test: bool,
    /// Asks to stop the first streaming screen, as a click on its dot does,
    /// for the UI snapshot test (L-03).
    #[cfg(test)]
    stop_both_for_test: bool,
    /// Where the header's buttons were drawn ("dot", "stream", and in their
    /// popups "stop-both" and "stop-stream"), for the click tests.
    #[cfg(test)]
    pub(crate) test_rects: HashMap<(ScreenId, &'static str), egui::Rect>,
    /// Acts as if files from Finder hover, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) hover_files_for_test: bool,
    /// A message for the status bar, e.g. a refused command.
    pub(crate) notice: Option<(String, Instant)>,
    /// The format Copy Format took (FB-32).
    format: Option<format::CopiedFormat>,
    /// Files from Finder this frame (FB-27).
    files: drop::FileDrop,
    /// A one-off message shown as a dialog (e.g. restored changes).
    pub(crate) dialog: Option<String>,
    /// A file action the toolbar asked for, picked up by the shell.
    pub(crate) file_request: Option<FileAction>,
    /// Each screen's program and preview canvases, drawn by the render thread.
    pub(crate) canvases: HashMap<ScreenId, [egui::TextureId; 2]>,
    pub(crate) render_stats: HashMap<ScreenId, ScreenStats>,
    /// Image files that are missing, online-only, unreadable or loading.
    pub(crate) media_status: HashMap<PathBuf, MediaStatus>,
    /// Reads the shape of pictures being placed (FB-44); set by the shell
    /// once the media side runs.
    pub(crate) shapes: Option<Arc<dyn ShapeReader>>,
    /// Connected displays, for the output pickers.
    pub(crate) displays: Vec<DisplayChoice>,
    /// The canvas editor, when open (it replaces the columns).
    canvas_editor: Option<CanvasEditor>,
    /// The editor's canvas as the render thread draws it: screen, scene,
    /// texture.
    pub(crate) editor_canvas: Option<(EditTarget, egui::TextureId)>,
    /// The slide tiles' pictures as the render thread draws them (FB-10b):
    /// the slideshow, and a texture per slide.
    pub(crate) slide_tiles: Option<(SourceId, HashMap<probs_core::ids::SlideId, egui::TextureId>)>,
    /// The slideshow whose slides the Inspector showed this frame.
    tiles_shown: Option<SourceId>,
    /// A slide to bring into view in the slide tiles or the slideshow
    /// editor's list (one just added or opened).
    scroll_to_slide: Option<probs_core::ids::SlideId>,
    /// The slide whose settings the Inspector shows (FB-10).
    selected_slide: Option<(SourceId, probs_core::ids::SlideId)>,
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
    /// How each started livestream is doing (L-03).
    pub(crate) stream_status: HashMap<OutputId, crate::stream_out::StreamOutStatus>,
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
    /// Each Live sound element's meter (FB-41), shown in its Inspector.
    pub(crate) source_meters: audio::Meters<SourceId>,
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
    /// Where Voordienst and Vertaling are (FB-49); set by the shell from
    /// Settings → Integrations.
    pub(crate) addresses: crate::integrations::SharedAddresses,
    /// The Voordienst and Vertaling import windows, when open (FB-49).
    setlist_import: Option<service_import::SetlistImport>,
    sermon_import: Option<service_import::SermonImport>,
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
            reveal_column: None,
            column_rects: HashMap::new(),
            columns_scroll: None,
            inspector_rect: None,
            editing: HashMap::new(),
            active_screen: None,
            copied: None,
            element_filter: ElementFilter::All,
            element_search: String::new(),
            rename: None,
            duplicate: None,
            screen_settings: None,
            missing_files: None,
            replace_paths: None,
            #[cfg(test)]
            add_menu_for_test: false,
            #[cfg(test)]
            stream_popup_for_test: false,
            #[cfg(test)]
            stop_both_for_test: false,
            #[cfg(test)]
            test_rects: HashMap::new(),
            #[cfg(test)]
            hover_files_for_test: false,
            notice: None,
            format: None,
            files: drop::FileDrop::default(),
            dialog: None,
            file_request: None,
            canvases: HashMap::new(),
            render_stats: HashMap::new(),
            media_status: HashMap::new(),
            shapes: None,
            displays: Vec::new(),
            canvas_editor: None,
            editor_canvas: None,
            slide_tiles: None,
            tiles_shown: None,
            scroll_to_slide: None,
            selected_slide: None,
            video_status: HashMap::new(),
            audio_devices: Vec::new(),
            input_status: HashMap::new(),
            ndi_status: HashMap::new(),
            decklink_status: HashMap::new(),
            stream_status: HashMap::new(),
            devices: Arc::default(),
            ndi_installed: false,
            wants_windows: false,
            timer_edit: None,
            quick_message: String::new(),
            themes: themes::ThemesView::default(),
            meters: audio::Meters::default(),
            source_meters: audio::Meters::default(),
            input_sound: HashMap::new(),
            picks: multi::Picks::default(),
            library,
            lyrics: lyrics::LyricsView::default(),
            bibles,
            bible: bible::BibleView::default(),
            addresses: crate::integrations::SharedAddresses::default(),
            setlist_import: None,
            sermon_import: None,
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

    /// The scene or slide the canvas editor shows, for the render thread.
    pub(crate) fn editor_target(&self) -> Option<EditTarget> {
        self.canvas_editor.as_ref().map(|e| e.target)
    }

    /// The slideshow whose slide tiles show (FB-10b), in the Inspector or
    /// the slideshow editor, and the slide of it being edited.
    pub(crate) fn slide_tiles_target(&self) -> Option<crate::media::SlideTilesFor> {
        let editing = match self.editor_target() {
            Some(EditTarget::Slide(source, slide)) => Some((source, slide)),
            _ => None,
        };
        self.tiles_shown.map(|source| {
            let slide = editing
                .filter(|(s, _)| *s == source)
                .map(|(_, slide)| slide);
            (source, slide)
        })
    }

    fn open_editor(&mut self, screen: ScreenId, scene: SceneId) {
        self.editing.insert(screen, scene);
        self.canvas_editor = Some(CanvasEditor::new(EditTarget::Scene(screen, scene)));
    }

    /// Opens the slideshow editor on one of its slides (FB-10, slideshow
    /// feedback). The Inspector shows the slideshow and that slide.
    fn open_slide_editor(&mut self, source: SourceId, slide: probs_core::ids::SlideId) {
        self.selected_item = None;
        self.selected_source = Some(source);
        self.selected_slide = Some((source, slide));
        self.picks.layers.clear();
        self.scroll_to_slide = Some(slide);
        let target = EditTarget::Slide(source, slide);
        match &mut self.canvas_editor {
            // Another slide of the same editor: snapping and the safe
            // areas stay as they were.
            Some(editor) if matches!(editor.target, EditTarget::Slide(s, _) if s == source) => {
                editor.target = target;
            }
            _ => self.canvas_editor = Some(CanvasEditor::new(target)),
        }
    }

    /// Closes the Duplicate… dialog, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn close_duplicate_for_test(&mut self) {
        self.duplicate = None;
    }

    /// Types in the Elements tab's search field, for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn search_elements_for_test(&mut self, text: &str) {
        text.clone_into(&mut self.element_search);
    }

    #[cfg(test)]
    pub(crate) fn selected_source_for_test(&self) -> Option<SourceId> {
        self.selected_source
    }

    /// Selects a slide of a slideshow (its settings in the Inspector), for
    /// the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn select_slide_for_test(
        &mut self,
        source: SourceId,
        slide: probs_core::ids::SlideId,
    ) {
        self.select_source_for_test(source);
        self.selected_slide = Some((source, slide));
    }

    /// Opens a designed slide in the canvas editor with one of its layers
    /// selected (as a click on it does), for the UI snapshot test.
    #[cfg(test)]
    pub(crate) fn edit_slide_for_test(
        &mut self,
        source: SourceId,
        slide: probs_core::ids::SlideId,
        layer: ItemId,
    ) {
        self.open_slide_editor(source, slide);
        self.selected_item = Some(layer);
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

    /// Opens the popup of a running stream's icon, for the UI snapshot test
    /// (L-03).
    #[cfg(test)]
    pub(crate) fn open_stream_popup_for_test(&mut self) {
        self.screen_settings = None;
        self.stream_popup_for_test = true;
    }

    /// Asks "Take … off air and stop the livestream?" under the dot of the
    /// first streaming screen, for the UI snapshot test (L-03).
    #[cfg(test)]
    pub(crate) fn ask_stop_both_for_test(&mut self) {
        self.screen_settings = None;
        self.stop_both_for_test = true;
    }

    /// Opens the + of LAYERS in the first column, for the UI snapshot test
    /// (FB-28).
    #[cfg(test)]
    pub(crate) fn open_add_menu_for_test(&mut self) {
        self.screen_settings = None;
        self.add_menu_for_test = true;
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
    pub(crate) fn run(&mut self, mut command: Command) -> Option<Reply> {
        self.shape_new_layers(&mut command);
        match self.engine.execute(command, Origin::Ui) {
            Ok(reply) => Some(reply),
            Err(error) => {
                self.notice = Some((error.to_string(), Instant::now()));
                None
            }
        }
    }

    /// FB-44: a new image or video layer without a box of its own gets the
    /// picture's shape, as large as fits its canvas, centred. Without the
    /// shape (an online-only file) it keeps the whole canvas, and the
    /// picture is fitted inside it.
    fn shape_new_layers(&self, command: &mut Command) {
        let Some(shapes) = &self.shapes else {
            return;
        };
        let snap = self.engine.snapshot();
        let project = &snap.project;
        let screen_canvas = |r: &Ref| {
            probs_core::apply::resolve_screen(project, r)
                .ok()
                .and_then(|id| project.screen(id))
                .map(|s| s.canvas)
        };
        let show_size = |r: &Ref| {
            probs_core::apply::resolve_source(project, r)
                .ok()
                .and_then(|id| match &project.sources.get(&id)?.kind {
                    SourceKind::Slideshow(show) => Some(show.size),
                    _ => None,
                })
        };
        let element_kind = |r: &Ref| {
            probs_core::apply::resolve_source(project, r)
                .ok()
                .and_then(|id| project.sources.get(&id))
                .map(|s| s.kind.clone())
        };
        let (kind, canvas, transform) = match command {
            Command::Batch { commands } => {
                for command in commands {
                    self.shape_new_layers(command);
                }
                return;
            }
            Command::ItemCreate {
                screen,
                kind,
                transform,
                ..
            } => (Some(kind.clone()), screen_canvas(screen), transform),
            Command::ItemAdd {
                screen,
                source,
                transform,
                ..
            } => (element_kind(source), screen_canvas(screen), transform),
            Command::SlideshowItemCreate {
                source,
                kind,
                transform,
                ..
            } => (Some(kind.clone()), show_size(source), transform),
            Command::SlideshowItemAdd {
                source,
                element,
                transform,
                ..
            } => (element_kind(element), show_size(source), transform),
            _ => return,
        };
        if transform.is_none()
            && let (Some(kind), Some(canvas)) = (kind, canvas)
            && let Some(shape) = shapes.shape(&kind)
        {
            *transform = Some(probs_core::model::Transform::fitted(shape, canvas));
        }
    }

    /// Reset to Original (FB-44): the picture's own proportions, no rotation
    /// and no crop, keeping the layer's centre and width.
    fn reset_to_original(&mut self, project: &Project, item: &SceneItem) {
        let kind = project.sources.get(&item.source).map(|s| s.kind.clone());
        let shape = kind
            .as_ref()
            .and_then(|kind| self.shapes.as_ref()?.shape(kind));
        let Some(shape) = shape else {
            self.notice = Some((t("reset-original-failed").to_owned(), Instant::now()));
            return;
        };
        let transform = item.transform.with_shape(shape);
        self.run(item_update(item.id, |u| {
            if let Command::ItemUpdate { transform: t, .. } = u {
                *t = Some(transform);
            }
        }));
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
        self.files_begin(ui.ctx());
        self.shortcuts(ui.ctx(), &snap);
        self.toolbar(ui, &snap);
        self.tiles_shown = None;
        self.inspector_rect = None;
        if self.inspector_visible(&snap) {
            let panel = egui::Panel::right("inspector")
                .resizable(true)
                .default_size(300.0)
                .min_size(240.0)
                .frame(
                    egui::Frame::NONE
                        .fill(palette::BG_PANEL)
                        .inner_margin(egui::Margin::same(10)),
                )
                .show(ui, |ui| self.inspector(ui, &snap));
            self.inspector_rect = Some(panel.response.rect);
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
        self.files_end();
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
                .is_some_and(|id| project.item(id).is_some() || project.slide_item(id).is_some())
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
        // An open menu or list has the keys: typing in the font list
        // (FB-24) must not step the slides on air with Space or the arrows.
        if ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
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
        self.format_keys(ctx, snap);
        self.transition_key(ctx, snap);
        self.slide_keys(ctx, snap);
    }

    /// Space is Transition All while a screen is in Studio mode (FB-51);
    /// in Direct mode it does nothing. As with the slide keys, not while a
    /// control has the keyboard focus (Space would press it too) or in the
    /// canvas editor. Holding Space down transitions once: a repeat would
    /// swap Program and Preview back (FB-16).
    fn transition_key(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let focused = ctx.memory(|m| m.focused().is_some());
        if focused || self.canvas_editor.is_some() || !space_pressed(ctx) {
            return;
        }
        if any_studio(&snap.project) {
            self.run(Command::TransitionAll);
        }
    }

    /// ⌘C copies the selected layer, or all picked layers when it is one of
    /// them (FB-18); ⌘V pastes them as the same elements and ⇧⌘V as
    /// independent copies, into the scene worked in (FB-09).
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
            let items = self.layers_to_copy(&snap.project, item);
            self.copy_layers(ctx, &snap.project, items);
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
                    // FB-34: in Direct mode a click already goes live.
                    if any_studio(&snap.project)
                        && ui
                            .add(all)
                            .on_hover_text(t("transition-all-hint"))
                            .clicked()
                    {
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
        // FB-40: when a click in a column opened the Inspector, that column
        // moves into view against it instead of staying under it. Columns
        // already in view don't move, and nothing else scrolls.
        let inspector = self.inspector_visible(snap);
        let reveal = match self.reveal_column.take() {
            Some((screen, frames)) if inspector => {
                if frames > 1 {
                    self.reveal_column = Some((screen, frames - 1));
                }
                Some(screen)
            }
            _ => None,
        };
        let clicked = ui.input(|i| {
            i.pointer
                .primary_clicked()
                .then(|| i.pointer.interact_pos())
                .flatten()
        });
        let mut area = egui::ScrollArea::horizontal().auto_shrink([false, false]);
        // Scroll just far enough that the column's right edge meets the
        // view's (now narrower) right edge, from where it was drawn last.
        if let Some(screen) = reveal
            && let Some((offset, view)) = self.columns_scroll
            && let Some(rect) = self.column_rects.get(&screen)
        {
            let right = rect.max.x - view.min.x + offset;
            let wanted = right - ui.available_width();
            if wanted > offset + 0.5 {
                area = area.horizontal_scroll_offset(wanted);
            }
        }
        let output = area.show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let height = ui.available_height();
                for screen in &snap.project.screens {
                    let width = self.column_width(screen.id);
                    let rect = ui
                        .push_id(screen.id, |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(width, height),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(width);
                                    self.column(ui, snap, screen);
                                },
                            )
                            .response
                            .rect
                        })
                        .inner;
                    if !inspector && clicked.is_some_and(|at| rect.contains(at)) {
                        self.reveal_column = Some((screen.id, REVEAL_FRAMES));
                    }
                    self.column_rects.insert(screen.id, rect);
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
        self.columns_scroll = Some((output.state.clamped_offset().x, output.inner_rect));
    }

    /// Selects a scene in a column; on a linked screen in every linked
    /// column that has it, so all Layers panes show it (FB-33).
    fn select_scene(&mut self, project: &Project, screen: &Screen, scene: SceneId) {
        self.editing.insert(screen.id, scene);
        if screen.linked && !screen.excludes(scene) {
            for other in &project.screens {
                if other.linked && !other.excludes(scene) {
                    self.editing.insert(other.id, scene);
                }
            }
        }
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
        self.file_drop_zone(
            ui,
            response.rect,
            drop::DropTarget::Scene(screen.id, scene.id),
        );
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
            self.select_scene(project, screen, scene.id);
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
                let menu = ui
                    .menu_button(RichText::new("+").strong(), |ui| {
                        self.add_layer_menu(ui, snap, EditTarget::Scene(screen.id, scene));
                    })
                    .response
                    .on_hover_text(t("add-layer-hint"));
                #[cfg(test)]
                if std::mem::take(&mut self.add_menu_for_test) {
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&menu));
                }
                #[cfg(not(test))]
                let _ = menu;
            });
        });
        let frame = egui::Frame::NONE.inner_margin(egui::Margin::same(2));
        let (zone, dropped) = ui.dnd_drop_zone::<SourceId, ()>(frame, |ui| {
            ui.set_min_size(vec2(ui.available_width(), 120.0));
            if items.is_empty() {
                ui.label(
                    RichText::new(t("drop-elements-here"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            // The theme this scene shows in (FB-25: layers hidden in it are
            // greyed out).
            let theme = project.theme_of(Some(scene), snap.live.theme);
            // When this scene went on air on this screen (FB-36: layers that
            // have hidden themselves are greyed out too).
            let since = snap
                .live
                .screens
                .get(&screen.id)
                .filter(|l| l.program == Some(scene) && l.panic.is_none())
                .map(|l| l.since_ms);
            // Top of the stack first.
            for (index, item) in items.iter().enumerate().rev() {
                let shown = (scene, theme, since);
                self.layer_row(ui, project, screen, shown, item, index, items);
            }
        });
        if let Some(source) = dropped {
            self.place(EditTarget::Scene(screen.id, scene), *source);
        }
        self.file_drop_zone(
            ui,
            zone.response.rect,
            drop::DropTarget::Scene(screen.id, scene),
        );
        self.scene_actions(ui, snap, scene);
    }

    /// The + of a scene's layers (FB-09), or of a designed slide's (FB-10):
    /// make any kind of element and place it here at once, place a
    /// built-in one, or one from the library.
    fn add_layer_menu(&mut self, ui: &mut egui::Ui, snap: &Snapshot, target: EditTarget) {
        for (label, kind) in simple_kinds() {
            if ui.button(label).clicked() {
                self.create_item(target, None, kind);
            }
        }
        for kind in [FileKind::Image, FileKind::Video, FileKind::Audio] {
            let label = kind.label();
            if ui.button(format!("{label}…")).clicked() {
                ui.close();
                if let Some(path) = pick_media(kind) {
                    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned());
                    self.create_item(target, name, kind.source(path, true));
                }
            }
        }
        // FB-28: the ways to make a slideshow in a submenu; greyed out on a
        // slide, as a slideshow cannot go on a slide.
        let on_slide = matches!(target, EditTarget::Slide(..));
        ui.add_enabled_ui(!on_slide, |ui| {
            ui.menu_button(t("kind-slideshow"), |ui| {
                if ui.button(t("menu-slideshow-empty")).clicked() {
                    ui.close();
                    let name = Some(t("kind-slideshow").to_owned());
                    self.create_item(target, name, empty_slideshow());
                }
                if ui.button(t("menu-slideshow-folder")).clicked() {
                    ui.close();
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
                        self.create_item(target, name, new_slideshow(Some(folder), Vec::new()));
                    }
                }
                if ui.button(t("menu-slideshow-images")).clicked() {
                    ui.close();
                    if let Some(files) = pick_images() {
                        let name = Some(t("kind-slideshow").to_owned());
                        self.create_item(target, name, new_slideshow(None, files));
                    }
                }
            })
            .response
            .on_disabled_hover_text(t("slideshow-not-on-slide"));
        });
        ui.menu_button(t("kind-timer"), |ui| {
            if snap.project.timers.is_empty() {
                ui.label(
                    RichText::new(t("kind-timer-none"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            for timer in timers_by_name(&snap.project) {
                if ui.button(&timer.name).clicked() {
                    let kind = SourceKind::Timer { timer: timer.id };
                    self.create_item(target, Some(timer.name.clone()), kind);
                }
            }
            if let Some((video, name)) = video_countdown_menu(ui, &snap.project) {
                let kind = SourceKind::VideoCountdown { video };
                self.create_item(target, Some(name), kind);
            }
        });
        ui.separator();
        if let Some((name, kind)) = self.input_menus(ui) {
            self.create_item(target, Some(name), kind);
        }
        ui.separator();
        // FB-28: Lyrics ▸ and Bible ▸, then the other built-ins.
        for (menu, kinds) in builtin_menus() {
            ui.menu_button(menu, |ui| {
                for (label, kind) in kinds {
                    if ui.button(label).clicked() {
                        self.create_item(target, None, kind);
                    }
                }
            });
        }
        for (label, kind) in builtin_kinds() {
            if ui.button(label).clicked() {
                self.create_item(target, None, kind);
            }
        }
        ui.separator();
        ui.menu_button(t("from-library"), |ui| {
            let mut elements: Vec<&Source> = snap
                .project
                .sources
                .values()
                .filter(|s| !s.slide_only)
                .collect();
            elements.sort_by(|a, b| library_order(a, b));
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
                        let fits = !on_slide || !matches!(source.kind, SourceKind::Slideshow(_));
                        if ui
                            .add_enabled(fits, egui::Button::new(label))
                            .on_disabled_hover_text(t("slideshow-not-on-slide"))
                            .clicked()
                        {
                            self.place(target, source.id);
                            ui.close();
                        }
                    }
                });
        });
        if let (Some(_), EditTarget::Scene(screen, scene)) = (&self.copied, target) {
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
        let count = self.copied.as_ref().map_or(0, |(items, _)| {
            items
                .iter()
                .filter(|i| snap.project.item(**i).is_some())
                .count()
        });
        let labels = if count > 1 {
            [
                tf("paste-layers", &[("count", &count)]),
                tf("paste-layers-copy", &[("count", &count)]),
            ]
        } else {
            [
                t("paste-layer").to_owned(),
                t("paste-layer-copy").to_owned(),
            ]
        };
        for ((label, shortcut), independent) in
            labels.into_iter().zip(["⌘V", "⇧⌘V"]).zip([false, true])
        {
            let ready = count > 0;
            let button = egui::Button::new(label).shortcut_text(shortcut);
            if ui.add_enabled(ready, button).clicked() {
                self.paste_into(screen, scene, independent);
                ui.close();
            }
        }
    }

    /// Makes an element and places it on top of a scene, selected.
    fn create_item(&mut self, target: EditTarget, name: Option<String>, kind: SourceKind) {
        let command = match target {
            EditTarget::Scene(screen, scene) => Command::ItemCreate {
                screen: Ref::from(screen),
                scene: Ref::from(scene),
                kind,
                name,
                props: None,
                transform: None,
            },
            EditTarget::Slide(source, slide) => Command::SlideshowItemCreate {
                source: Ref::from(source),
                slide,
                kind,
                name,
                props: None,
                transform: None,
            },
        };
        let reply = self.run(command);
        self.select_created(target, reply);
    }

    /// Places a library element on top of a scene or a designed slide,
    /// selected.
    fn place(&mut self, target: EditTarget, element: SourceId) {
        let command = match target {
            EditTarget::Scene(screen, scene) => Command::ItemAdd {
                screen: Ref::from(screen),
                scene: Ref::from(scene),
                source: Ref::from(element),
                transform: None,
            },
            EditTarget::Slide(source, slide) => Command::SlideshowItemAdd {
                source: Ref::from(source),
                slide,
                element: Ref::from(element),
                transform: None,
            },
        };
        let reply = self.run(command);
        self.select_created(target, reply);
    }

    fn select_created(&mut self, target: EditTarget, reply: Option<Reply>) {
        if let Some(item) = reply.and_then(|r| r.created).and_then(|id| id.parse().ok()) {
            self.selected_item = Some(item);
            self.selected_source = None;
            if let EditTarget::Scene(screen, _) = target {
                self.active_screen = Some(screen);
            }
        }
    }

    /// What ⌘C copies with `item` selected: every picked layer of its scene
    /// (bottom first) when it is one of them, else it alone (FB-18).
    fn layers_to_copy(&self, project: &Project, item: ItemId) -> Vec<ItemId> {
        let Some((screen, scene, _)) = project.item(item) else {
            return Vec::new();
        };
        let picked = self.picks.layers_in((screen, scene));
        if !picked.contains(&item) {
            return vec![item];
        }
        project
            .screen(screen)
            .and_then(|s| s.instances.get(&scene))
            .map(|i| {
                i.items
                    .iter()
                    .map(|l| l.id)
                    .filter(|id| picked.contains(id))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// ⌘C on layers (FB-09, FB-18): remembers them and puts their names on
    /// the clipboard, so ⌘V knows nothing else was copied since.
    fn copy_layers(&mut self, ctx: &egui::Context, project: &Project, items: Vec<ItemId>) {
        let names: Vec<String> = items
            .iter()
            .filter_map(|i| project.item(*i))
            .map(|(_, _, layer)| item_name(project, layer))
            .collect();
        if names.is_empty() {
            return;
        }
        let text = names.join("\n");
        ctx.copy_text(text.clone());
        self.copied = Some((items, text));
    }

    /// Pastes the copied layers into a scene on a screen, in their order,
    /// as one undo step; the pasted layers are picked.
    fn paste_into(&mut self, screen: ScreenId, scene: SceneId, independent: bool) {
        let Some((items, _)) = self.copied.clone() else {
            return;
        };
        let snap = self.engine.snapshot();
        let commands: Vec<Command> = items
            .into_iter()
            .filter(|i| snap.project.item(*i).is_some())
            .map(|item| Command::ItemCopy {
                item,
                screen: Ref::from(screen),
                scene: Ref::from(scene),
                independent,
            })
            .collect();
        let reply = self.run_batch(commands);
        self.select_layers(screen, scene, drop::created_ids(reply));
    }

    /// Selects the layers just made (pasted or dropped): the top one, and
    /// all of them picked when there are several.
    fn select_layers(&mut self, screen: ScreenId, scene: SceneId, created: Vec<ItemId>) {
        if let Some(last) = created.last() {
            self.selected_item = Some(*last);
            self.selected_source = None;
            self.active_screen = Some(screen);
        }
        if created.len() > 1 {
            self.picks.pick_layers((screen, scene), created);
        }
    }

    /// Where ⌘V pastes: the canvas editor's scene, else the scene shown in
    /// the column worked in last (or the copied layer's column).
    fn paste_target(&self, snap: &Snapshot) -> Option<(ScreenId, SceneId)> {
        if let Some(editor) = &self.canvas_editor {
            return match editor.target {
                EditTarget::Scene(screen, scene) => Some((screen, scene)),
                EditTarget::Slide(..) => None,
            };
        }
        let project = &snap.project;
        let copied_from = self
            .copied
            .as_ref()
            .and_then(|(items, _)| items.iter().find_map(|i| project.item(*i)))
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
        (scene, theme, since): (SceneId, ThemeId, Option<u64>),
        item: &SceneItem,
        index: usize,
        items: &[SceneItem],
    ) {
        let count = items.len();
        let name = item_name(project, item);
        // FB-25: the element doesn't show in the theme this scene is in.
        let theme_hidden = project
            .sources
            .get(&item.source)
            .is_some_and(|s| !s.shows_in(theme));
        // FB-36: on air, it has faded out after its time.
        let faded = match (since, item.hide_after) {
            (Some(since), Some(hide)) => {
                let gone = since + hide.gone_ms();
                let now = probs_core::clock::now_ms();
                if now < gone {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(gone - now));
                }
                now >= gone
            }
            _ => false,
        };
        let of = (screen.id, scene);
        let picked = self.picks.layers_in(of).contains(&item.id);
        ui.horizontal(|ui| {
            // FB-23: the name on the left, then an eye and a lock on the
            // right. The usual states (visible, unlocked) are dim; hidden
            // and locked stand out. On a picked layer, every picked layer
            // follows (FB-18).
            let targets: Vec<ItemId> = if picked {
                self.picks.layers_in(of).to_vec()
            } else {
                vec![item.id]
            };
            let name_width = (ui.available_width() - LAYER_ICONS).max(24.0);
            let mut text = RichText::new(&name);
            if !item.visible || theme_hidden || faded {
                text = text.color(palette::TEXT_DIM);
            }
            if theme_hidden || faded {
                text = text.italics();
            }
            let theme_name = project
                .theme(theme)
                .map_or_else(|| t("theme-default").to_owned(), |th| th.name.clone());
            let mut hover = name.clone();
            if theme_hidden {
                hover.push('\n');
                hover.push_str(&tf("layer-theme-hidden", &[("theme", &theme_name)]));
            }
            if let Some(hide) = item.hide_after {
                let seconds = format!("{}", hide.after_ms as f64 / 1000.0);
                let key = if faded {
                    "layer-faded"
                } else {
                    "layer-hides-after"
                };
                hover.push('\n');
                hover.push_str(&tf(key, &[("seconds", &seconds)]));
            }
            let response = ui
                .allocate_ui_with_layout(
                    vec2(name_width, ui.spacing().interact_size.y),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Button::selectable(
                                self.selected_item == Some(item.id) || picked,
                                text,
                            )
                            .truncate(),
                        )
                    },
                )
                .inner
                .interact(Sense::drag())
                .on_hover_text(hover);
            let mut toggled: Option<(Option<bool>, Option<bool>)> = None;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let lock_hint = if item.locked { t("unlock") } else { t("lock") };
                if icons::toggle(ui, lock_hint, |p, rect, hovered| {
                    icons::lock(p, rect, item.locked, hovered);
                })
                .clicked()
                {
                    toggled = Some((None, Some(!item.locked)));
                }
                let eye_hint = if item.visible {
                    t("hide-layers")
                } else {
                    t("show-layers")
                };
                if icons::toggle(ui, eye_hint, |p, rect, hovered| {
                    icons::eye(p, rect, item.visible, hovered);
                })
                .clicked()
                {
                    toggled = Some((Some(!item.visible), None));
                }
            });
            if let Some((visible, locked)) = toggled {
                let commands = targets
                    .iter()
                    .map(|id| {
                        item_update(*id, |u| {
                            if let Command::ItemUpdate {
                                visible: v,
                                locked: l,
                                ..
                            } = u
                            {
                                *v = visible;
                                *l = locked;
                            }
                        })
                    })
                    .collect();
                self.run_batch(commands);
            }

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
                if let Some(source) = project.sources.get(&item.source) {
                    self.edit_slideshow_button(ui, source);
                    if ui.button(t("rename")).clicked() {
                        self.rename = Some(Rename {
                            target: RenameTarget::Source(source.id),
                            text: source.name.clone(),
                        });
                        ui.close();
                    }
                }
                if ui
                    .add(egui::Button::new(t("copy-layer")).shortcut_text("⌘C"))
                    .clicked()
                {
                    self.copy_layers(ui.ctx(), project, vec![item.id]);
                    ui.close();
                }
                if self.copied.is_some() {
                    let snap = self.engine.snapshot();
                    self.paste_buttons(ui, &snap, screen.id, scene);
                }
                ui.separator();
                self.layer_format_menu(ui, project, item.id);
                self.reset_original_button(ui, project, item);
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
            // A scene's layer, or a designed slide's (FB-10).
            let item = self.selected_item.and_then(|id| {
                project
                    .item(id)
                    .map(|(_, _, item)| item)
                    .or_else(|| project.slide_item(id).map(|(_, _, item)| item))
            });
            if let Some(item) = item {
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
                self.live_sound(ui, source);
                self.video_controls(ui, project, &snap.live, source);
                self.slideshow(ui, &snap.live, source);
                self.component_info(ui, project, source);
                self.countdown_video(ui, project, source);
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
        if shows_picture(&source.kind) {
            self.scale_row(ui, source, item);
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
        self.hide_after_row(ui, item);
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
            .filter(|k| !FEED_KEYS.contains(&k.as_str()))
            // Scale has its own row under Transform (FB-44).
            .filter(|k| k.as_str() != probs_core::props::keys::FIT)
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
        self.live_sound(ui, source);
        self.video_controls(ui, project, live, source);
        self.slideshow(ui, live, source);
        self.component_info(ui, project, source);
        self.countdown_video(ui, project, source);
        self.source_defaults(ui, source);
    }

    /// Reset to Original in a layer's right-click menu (FB-44), for an
    /// image or video.
    pub(super) fn reset_original_button(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        item: &SceneItem,
    ) {
        let picture = project
            .sources
            .get(&item.source)
            .is_some_and(|s| matches!(s.kind, SourceKind::Image { .. } | SourceKind::Video { .. }));
        if picture && ui.button(t("reset-original")).clicked() {
            self.reset_to_original(project, item);
            ui.close();
        }
    }

    /// Scale (FB-44): Fit, Fill or Stretch for this layer, and for an
    /// image or video Reset to Original.
    fn scale_row(&mut self, ui: &mut egui::Ui, source: &Source, item: &SceneItem) {
        use probs_core::props::keys;
        let current = match effective(&source.props, &item.overrides, keys::FIT) {
            Some((PropValue::Text(fit), _)) => fit.clone(),
            _ => keys::FIT_STRETCH.to_owned(),
        };
        if let Some(value) = scale_choice(ui, &current) {
            self.run(Command::ItemSetOverride {
                item: item.id,
                key: keys::FIT.to_owned(),
                value: PropValue::Text(value.to_owned()),
            });
        }
        if matches!(
            source.kind,
            SourceKind::Image { .. } | SourceKind::Video { .. }
        ) && ui
            .button(t("reset-original"))
            .on_hover_text(t("reset-original-hint"))
            .clicked()
        {
            let snap = self.engine.snapshot();
            self.reset_to_original(&snap.project, item);
        }
    }

    /// Hide after x seconds (FB-36): the layer fades out a while after its
    /// scene went on air, for a banner on the livestream.
    fn hide_after_row(&mut self, ui: &mut egui::Ui, item: &SceneItem) {
        use probs_core::model::HideAfter;
        let mut new = item.hide_after;
        ui.horizontal(|ui| {
            let mut on = new.is_some();
            if ui
                .checkbox(&mut on, t("hide-after"))
                .on_hover_text(t("hide-after-hint"))
                .changed()
            {
                new = on.then_some(HideAfter {
                    after_ms: 30_000,
                    fade_ms: 1000,
                });
            }
            if let Some(hide) = &mut new {
                let mut after = hide.after_ms as f64 / 1000.0;
                if ui
                    .add(
                        egui::DragValue::new(&mut after)
                            .range(0.5..=3600.0)
                            .speed(0.5)
                            .max_decimals(1)
                            .suffix(" s"),
                    )
                    .changed()
                {
                    hide.after_ms = (after * 1000.0).round() as u64;
                }
                ui.label(RichText::new(t("hide-after-fade")).color(palette::TEXT_DIM));
                let mut fade = hide.fade_ms as f64 / 1000.0;
                if ui
                    .add(
                        egui::DragValue::new(&mut fade)
                            .range(0.0..=10.0)
                            .speed(0.05)
                            .fixed_decimals(1)
                            .suffix(" s"),
                    )
                    .changed()
                {
                    hide.fade_ms = (fade * 1000.0).round() as u64;
                }
            }
        });
        if new != item.hide_after {
            self.run(Command::ItemSetHideAfter {
                item: item.id,
                hide_after: new,
            });
        }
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
                    for other in timers_by_name(project) {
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

    /// The canvas editor in place of the columns: a header, the scene's
    /// layers on the left, and the canvas with handles.
    fn editor_panel(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let project = &snap.project;
        let Some(editor) = &self.canvas_editor else {
            return;
        };
        let (screen_id, scene_id) = match editor.target {
            EditTarget::Scene(screen, scene) => (screen, scene),
            EditTarget::Slide(source, slide) => {
                self.slide_editor_panel(ui, snap, source, slide);
                return;
            }
        };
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
            .filter(|(target, _)| *target == EditTarget::Scene(screen_id, scene_id))
            .map(|(_, texture)| texture);
        let canvas = [screen.canvas.width, screen.canvas.height];
        // The other picked layers move with the selected one (FB-18).
        let others: Vec<ItemId> = self
            .picks
            .layers_in((screen_id, scene_id))
            .iter()
            .copied()
            .filter(|id| Some(*id) != selected)
            .collect();
        self.file_drop_zone(ui, area, drop::DropTarget::Scene(screen_id, scene_id));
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
            OutputTarget::Stream { .. } => true,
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
            // FB-50: the path stays as it is; a sign says when no file is
            // there (or it can't be read), its tooltip says why.
            // Images have the loader's status; a video or sound file is
            // looked up here (one file, while the inspector shows it).
            let missing = || {
                Some(tf(
                    "media-missing-at",
                    &[("path", &path.display().to_string())],
                ))
            };
            let warning = match self.media_status.get(path) {
                Some(MediaStatus::Missing) => missing(),
                Some(MediaStatus::Loading) => None,
                Some(status) => status_warning(status),
                None if !path.as_os_str().is_empty() && !path.exists() => missing(),
                None => None,
            };
            if let Some(warning) = warning {
                icons::warning(ui, &warning);
            }
            if ui.small_button(t("change-file")).clicked()
                && let Some(new) = pick_media(kind)
            {
                let looping = matches!(
                    source.kind,
                    SourceKind::Video { looping: true, .. }
                        | SourceKind::Audio { looping: true, .. }
                );
                let mut new_kind = kind.source(new, looping);
                // FB-29: a new file keeps how it ends, not the old trim.
                if let (
                    SourceKind::Video { playback: old, .. },
                    SourceKind::Video { playback, .. },
                ) = (&source.kind, &mut new_kind)
                {
                    playback.end = old.end;
                    playback.end_fade_ms = old.end_fade_ms;
                }
                self.run(Command::SourceUpdate {
                    source: Ref::from(source.id),
                    name: None,
                    kind: Some(new_kind),
                });
            }
        });
        ui.add_space(6.0);
    }

    fn source_defaults(&mut self, ui: &mut egui::Ui, source: &Source) {
        let styled = text_style::is_text(&source.kind);
        let props: Vec<_> = source
            .props
            .0
            .iter()
            .filter(|(k, _)| !styled || !text_style::STYLE_KEYS.contains(&k.as_str()))
            .filter(|(k, _)| !FEED_KEYS.contains(&k.as_str()))
            .filter(|(k, _)| k.as_str() != probs_core::props::keys::FIT)
            .collect();
        if matches!(source.kind, SourceKind::Text) {
            self.text_url(ui, source);
        }
        // FB-44: the element's Scale, for its layers without their own.
        if shows_picture(&source.kind) {
            use probs_core::props::keys;
            let current = match source.props.get(keys::FIT) {
                Some(PropValue::Text(fit)) => fit.clone(),
                _ => keys::FIT_STRETCH.to_owned(),
            };
            if let Some(value) = scale_choice(ui, &current) {
                self.run(Command::SourceSetProp {
                    source: Ref::from(source.id),
                    key: keys::FIT.to_owned(),
                    value: PropValue::Text(value.to_owned()),
                });
            }
        }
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

    /// FB-38: a text element's text from a URL: the URL, the value to pick
    /// from its JSON and how often; under them the last value or the error.
    fn text_url(&mut self, ui: &mut egui::Ui, source: &Source) {
        use probs_core::props::keys;
        let text = |key| match source.props.get(key) {
            Some(PropValue::Text(t)) => t.clone(),
            _ => String::new(),
        };
        let url = text(keys::TEXT_URL);
        let mut commands = Vec::new();
        let set = |key: &str, value: Option<PropValue>| match value {
            Some(value) => Command::SourceSetProp {
                source: Ref::from(source.id),
                key: key.to_owned(),
                value,
            },
            None => Command::SourceRemoveProp {
                source: Ref::from(source.id),
                key: key.to_owned(),
            },
        };
        let dim = |s: &str| RichText::new(s.to_owned()).color(palette::TEXT_DIM);
        egui::Grid::new(("text-url", source.id))
            .num_columns(2)
            .spacing([6.0, 4.0])
            .show(ui, |ui| {
                ui.label(dim(t("text-url")))
                    .on_hover_text(t("text-url-hint"));
                let id = egui::Id::unique(("text-url", source.id));
                if let Some(new) = text_field(ui, id, &url, true) {
                    let new = new.trim().to_owned();
                    commands.push(set(
                        keys::TEXT_URL,
                        (!new.is_empty()).then_some(PropValue::Text(new)),
                    ));
                }
                ui.end_row();
                if url.is_empty() {
                    return;
                }
                ui.label(dim(t("text-url-path")))
                    .on_hover_text(t("text-url-path-hint"));
                let id = egui::Id::unique(("text-url-path", source.id));
                if let Some(new) = text_field(ui, id, &text(keys::TEXT_URL_PATH), true) {
                    let new = new.trim().to_owned();
                    commands.push(set(
                        keys::TEXT_URL_PATH,
                        (!new.is_empty()).then_some(PropValue::Text(new)),
                    ));
                }
                ui.end_row();
                ui.label(dim(t("text-url-every")));
                let mut every = match source.props.get(keys::TEXT_URL_EVERY) {
                    Some(PropValue::Number(n)) => *n,
                    _ => 5.0,
                };
                if ui
                    .add(
                        egui::DragValue::new(&mut every)
                            .range(1.0..=3600.0)
                            .speed(0.5)
                            .suffix(" s"),
                    )
                    .changed()
                {
                    commands.push(set(keys::TEXT_URL_EVERY, Some(PropValue::Number(every))));
                }
                ui.end_row();
            });
        if !url.is_empty() {
            // The fetcher works in the background: look again shortly.
            ui.ctx().request_repaint_after(Duration::from_secs(1));
            let status = crate::feeds::status(source.id).unwrap_or_default();
            if let Some(error) = status.error {
                ui.label(
                    RichText::new(tf("text-url-error", &[("error", &error)]))
                        .small()
                        .color(palette::WARN),
                );
            } else if let Some(value) = status.value {
                ui.label(
                    RichText::new(tf("text-url-now", &[("value", &value)]))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
        }
        ui.add_space(6.0);
        for command in commands {
            self.run(command);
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
        self.file_drop_zone(ui, ui.max_rect(), drop::DropTarget::Library);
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
                        for timer in timers_by_name(&snap.project) {
                            if ui.button(&timer.name).clicked() {
                                self.create_source(
                                    &timer.name,
                                    SourceKind::Timer { timer: timer.id },
                                );
                                ui.close();
                            }
                        }
                        if let Some((video, name)) = video_countdown_menu(ui, &snap.project) {
                            self.create_source(&name, SourceKind::VideoCountdown { video });
                        }
                    });
                    ui.separator();
                    // FB-28: the ways to make a slideshow in a submenu.
                    ui.menu_button(t("kind-slideshow"), |ui| {
                        if ui.button(t("menu-slideshow-folder")).clicked() {
                            ui.close();
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                let name = folder.file_name().map_or_else(
                                    || t("kind-slideshow").to_owned(),
                                    |n| n.to_string_lossy().into_owned(),
                                );
                                self.create_source(&name, new_slideshow(Some(folder), Vec::new()));
                            }
                        }
                        if ui.button(t("menu-slideshow-images")).clicked() {
                            ui.close();
                            if let Some(files) = pick_images() {
                                self.create_source(t("kind-slideshow"), new_slideshow(None, files));
                            }
                        }
                    });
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
        let mut shown: Vec<&Source> = snap
            .project
            .sources
            .values()
            // A slide's own images belong to their slide (slideshow feedback).
            .filter(|s| !s.slide_only)
            .filter(|s| self.element_filter.matches(&s.kind))
            .filter(|s| search.is_empty() || s.name.to_lowercase().contains(&search))
            .collect();
        // Built-ins first, then A–Z (FB-45).
        shown.sort_by(|a, b| library_order(a, b));
        // The built-in elements are always there (FB-35).
        let none_yet = snap.project.sources.values().all(|s| s.slide_only);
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
                                        SourceKind::Slideshow(show) => slideshow_warning(show),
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
        self.edit_slideshow_button(ui, source);
        if ui.button(t("rename")).clicked() {
            self.rename = Some(Rename {
                target: RenameTarget::Source(source.id),
                text: source.name.clone(),
            });
        }
        // A built-in element exists once: no copies, no deleting (FB-35).
        let builtin = source.kind.is_builtin();
        if !builtin && ui.button(t("duplicate-element")).clicked() {
            ui.close();
            if let Some(reply) = self.run(Command::SourceDuplicate {
                source: Ref::from(source.id),
                name: None,
            }) {
                self.selected_source = reply.created.and_then(|id| id.parse().ok());
                self.selected_item = None;
            }
        }
        ui.separator();
        self.element_format_menu(ui, source);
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
        if builtin {
            return;
        }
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
            ui.add(
                egui::TextEdit::singleline(&mut d.name)
                    .hint_text(format!("{} {}", scene.name, t("copy-suffix")))
                    .desired_width(f32::INFINITY),
            );
            // FB-39: Return anywhere in the popup is OK.
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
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
        self.import_windows(ctx, snap);
        if let Some(duplicate) = self.duplicate.take() {
            self.duplicate_dialog(ctx, &snap.project, duplicate);
        }
        if let Some(mut rename) = self.rename.take() {
            let mut done = None;
            let modal = egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
                ui.set_width(320.0);
                ui.heading(t("rename"));
                let field = ui.text_edit_singleline(&mut rename.text);
                // FB-39: Return anywhere in the popup saves (the field
                // drops its focus on Return, so its "lost focus" is not
                // reliable while it is focused again every frame).
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if !enter {
                    field.request_focus();
                }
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
                        RenameTarget::Slide(source, slide) => Command::SlideshowSlideUpdate {
                            source: Ref::from(source),
                            slide,
                            name: Some(rename.text.trim().to_owned()),
                            time: None,
                            transition: None,
                            show_transition: false,
                            content: None,
                        },
                    });
                }
                Some(false) => {}
                None if !modal.should_close() => self.rename = Some(rename),
                None => {}
            }
        }

        self.screens_window(ctx, snap);
        self.paths_windows(ctx, snap);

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
            // The built-in text elements are text too (FB-35).
            Self::Text => matches!(
                kind,
                SourceKind::Text
                    | SourceKind::StageMessage
                    | SourceKind::LyricsCurrent
                    | SourceKind::LyricsNext
                    | SourceKind::BibleVerse
                    | SourceKind::BibleReference
            ),
            Self::Image => matches!(kind, SourceKind::Image { .. }),
            Self::Video => matches!(kind, SourceKind::Video { .. }),
            Self::Audio => matches!(
                kind,
                SourceKind::Audio { .. } | SourceKind::LiveSound { .. }
            ),
            Self::Slideshow => matches!(kind, SourceKind::Slideshow(_)),
            Self::Colour => matches!(kind, SourceKind::Color),
            Self::Timer => matches!(
                kind,
                SourceKind::Timer { .. } | SourceKind::Clock | SourceKind::VideoCountdown { .. }
            ),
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

/// For how many frames after a click opened the Inspector its column is
/// kept in view (FB-40).
const REVEAL_FRAMES: u8 = 8;

/// Room for a layer row's eye and lock (FB-23).
const LAYER_ICONS: f32 = 44.0;

fn simple_kinds() -> [(&'static str, SourceKind); 2] {
    [
        (t("kind-text"), SourceKind::Text),
        (t("kind-colour"), SourceKind::Color),
    ]
}

/// The built-in elements (FB-09): one each, placed with + in a scene.
/// Lyrics and Bible have their own submenus (FB-28).
fn builtin_kinds() -> [(&'static str, SourceKind); 2] {
    [
        (t("kind-clock"), SourceKind::Clock),
        (t("kind-stage-message"), SourceKind::StageMessage),
    ]
}

/// Lyrics ▸ (Current, Next) and Bible ▸ (Verse, Reference) in a scene's +
/// menu (FB-28).
type KindMenu = (&'static str, [(&'static str, SourceKind); 2]);
fn builtin_menus() -> [KindMenu; 2] {
    [
        (
            t("menu-lyrics"),
            [
                (t("menu-lyrics-current"), SourceKind::LyricsCurrent),
                (t("menu-lyrics-next"), SourceKind::LyricsNext),
            ],
        ),
        (
            t("menu-bible"),
            [
                (t("menu-bible-verse"), SourceKind::BibleVerse),
                (t("menu-bible-reference"), SourceKind::BibleReference),
            ],
        ),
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

    /// The extensions of its files (lower case).
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Video => &["mp4", "mov", "m4v"],
            Self::Audio => &["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac", "caf"],
            Self::Image => &probs_media::slides::IMAGE_EXTENSIONS,
        }
    }

    /// The kind of a file, by its extension.
    fn of_path(path: &std::path::Path) -> Option<Self> {
        let ext = path.extension()?.to_string_lossy().to_lowercase();
        [Self::Image, Self::Video, Self::Audio]
            .into_iter()
            .find(|k| k.extensions().contains(&ext.as_str()))
    }

    /// The element for `path`, keeping `looping` from the one it replaces.
    fn source(self, path: PathBuf, looping: bool) -> SourceKind {
        match self {
            Self::Image => SourceKind::Image { path },
            Self::Video => SourceKind::Video {
                path,
                looping,
                playback: probs_core::model::Playback::default(),
            },
            Self::Audio => SourceKind::Audio { path, looping },
        }
    }
}

fn pick_media(kind: FileKind) -> Option<PathBuf> {
    let name = kind.label();
    rfd::FileDialog::new()
        .add_filter(name, kind.extensions())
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

/// Natural A–Z with case ignored (FB-45): "Element 2" before "Element 10".
pub(super) fn by_name(a: &str, b: &str) -> std::cmp::Ordering {
    probs_media::slides::natural_cmp(&a.to_lowercase(), &b.to_lowercase())
}

/// The library's order (FB-45): the built-in elements first, in their
/// menu order, then the project's elements A–Z.
pub(super) fn library_order(a: &Source, b: &Source) -> std::cmp::Ordering {
    let rank = |s: &Source| {
        SourceKind::builtins()
            .iter()
            .position(|k| k.same_kind(&s.kind))
            .unwrap_or(usize::MAX)
    };
    rank(a)
        .cmp(&rank(b))
        .then_with(|| by_name(&a.name, &b.name))
}

/// The project's timers A–Z (FB-45).
pub(super) fn timers_by_name(project: &Project) -> Vec<&probs_core::model::TimerDef> {
    let mut timers: Vec<_> = project.timers.values().collect();
    timers.sort_by(|a, b| by_name(&a.name, &b.name));
    timers
}

/// Reads a picture's shape (width and height, or the same proportions)
/// for placing it (FB-44); the media side does it.
pub(crate) trait ShapeReader: Send + Sync {
    fn shape(&self, kind: &SourceKind) -> Option<[u32; 2]>;
}

/// Scale: Fit, Fill or Stretch (FB-44), `current` marked. Returns the one
/// clicked, if it changed.
fn scale_choice(ui: &mut egui::Ui, current: &str) -> Option<&'static str> {
    use probs_core::props::keys;
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(t("scale")).color(palette::TEXT_DIM))
            .on_hover_text(t("scale-hint"));
        for (value, label) in [
            (keys::FIT_CONTAIN, t("scale-fit")),
            (keys::FIT_COVER, t("scale-fill")),
            (keys::FIT_STRETCH, t("scale-stretch")),
        ] {
            if ui.selectable_label(current == value, label).clicked() && current != value {
                picked = Some(value);
            }
        }
    });
    picked
}

/// Whether a layer of `kind` shows a picture that can fit, fill or stretch
/// its box (FB-44).
fn shows_picture(kind: &SourceKind) -> bool {
    matches!(
        kind,
        SourceKind::Image { .. }
            | SourceKind::Video { .. }
            | SourceKind::Camera { .. }
            | SourceKind::ScreenCapture { .. }
            | SourceKind::NdiIn { .. }
            | SourceKind::DeckLinkIn { .. }
    )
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
        SourceKind::LiveSound { .. } => "live-sound-element-hint",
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
/// Timer ▸ Video countdown ▸ (FB-29): the project's videos; the one
/// clicked, with its name.
/// Timer ▸ Video countdown ▸ "Any video on air" or a video (FB-29): what
/// it counts down, and the new element's name.
fn video_countdown_menu(
    ui: &mut egui::Ui,
    project: &Project,
) -> Option<(Option<SourceId>, String)> {
    let mut picked = None;
    ui.separator();
    ui.menu_button(t("kind-video-countdown"), |ui| {
        if ui.button(t("countdown-any")).clicked() {
            picked = Some((None, t("kind-video-countdown").to_owned()));
            ui.close();
        }
        let videos = video::videos(project);
        if !videos.is_empty() {
            ui.separator();
        }
        for v in videos {
            if ui.button(&v.name).clicked() {
                let name = tf("countdown-name", &[("video", &v.name)]);
                picked = Some((Some(v.id), name));
                ui.close();
            }
        }
    });
    picked
}

/// A slideshow of a folder's images, else of `files`.
fn new_slideshow(folder: Option<PathBuf>, files: Vec<PathBuf>) -> SourceKind {
    SourceKind::Slideshow(match folder {
        Some(folder) => Slideshow::of_folder(folder),
        None => Slideshow::of_images(files),
    })
}

/// A slideshow with one empty designed slide (FB-10).
fn empty_slideshow() -> SourceKind {
    SourceKind::Slideshow(Slideshow::new(vec![Slide::new(SlideContent::Designed {
        items: Vec::new(),
    })]))
}

fn pick_images() -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new()
        .add_filter(t("kind-image"), &probs_media::slides::IMAGE_EXTENSIONS)
        .pick_files()
        .filter(|files| !files.is_empty())
}

/// What to tell the operator about a slideshow, if anything: it has no
/// slides, or a folder of one is missing.
fn slideshow_warning(show: &Slideshow) -> Option<String> {
    if show.slides.is_empty() {
        return Some(t("slideshow-no-slides").to_owned());
    }
    show.folders()
        .any(|folder| !folder.is_dir())
        .then(|| t("slideshow-folder-missing").to_owned())
}

/// Whether a screen is in Studio mode, so Transition All means something.
fn any_studio(project: &Project) -> bool {
    project
        .screens
        .iter()
        .any(|s| project.mode_of(s) == probs_core::model::Mode::Studio)
}

/// Whether Space went down this frame on its own: no modifiers, and not a
/// key repeat from holding it.
fn space_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Space,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.is_none()
            )
        })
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

/// A text element's URL settings (FB-38): edited in their own rows, on the
/// element only.
const FEED_KEYS: [&str; 3] = [
    probs_core::props::keys::TEXT_URL,
    probs_core::props::keys::TEXT_URL_PATH,
    probs_core::props::keys::TEXT_URL_EVERY,
];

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
        // FB-38: a text can be emptied (then nothing shows).
        PropValue::Text(text) => {
            text_field(ui, egui::Id::unique(id), text, true).map(PropValue::Text)
        }
    }
}

/// A text field over a value that lives in the engine. While it has focus it
/// edits a local copy, so a slow round trip never moves the cursor; every
/// change is still sent at once. A blank value is sent only when `blank` is
/// allowed (names never are).
pub(super) fn text_field(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &str,
    blank: bool,
) -> Option<String> {
    text_field_wide(ui, id, current, blank, 150.0)
}

/// [`text_field`] `width` points wide.
pub(super) fn text_field_wide(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &str,
    blank: bool,
    width: f32,
) -> Option<String> {
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_owned());
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(width),
    );
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    (response.changed() && (blank || !text.trim().is_empty())).then_some(text)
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

    /// FB-44: a new picture gets its own shape, as large as fits and
    /// centred, and Fit; Reset to Original puts its shape back after it was
    /// squashed and turned.
    #[test]
    fn pictures_are_placed_in_their_own_shape() {
        use probs_core::model::SourceKind;
        use probs_core::props::{PropValue, keys};
        struct Portrait;
        impl super::ShapeReader for Portrait {
            fn shape(&self, kind: &SourceKind) -> Option<[u32; 2]> {
                matches!(kind, SourceKind::Image { .. }).then_some([3, 4])
            }
        }
        let (_engine, mut workspace, _) = workspace();
        workspace.shapes = Some(std::sync::Arc::new(Portrait));
        let item: ItemId = workspace
            .run(Command::ItemCreate {
                screen: "Wall".into(),
                scene: "Welcome".into(),
                kind: SourceKind::Image {
                    path: "/photos/portrait.jpg".into(),
                },
                name: None,
                props: None,
                transform: None,
            })
            .and_then(|r| r.created)
            .unwrap()
            .parse()
            .unwrap();
        let layer = |w: &Workspace| {
            let snap = w.engine.snapshot();
            let (_, _, item) = snap.project.item(item).unwrap();
            (
                item.clone(),
                snap.project.sources[&item.source].props.clone(),
            )
        };
        let canvas = workspace.engine.snapshot().project.screens[0].canvas;
        let (placed, props) = layer(&workspace);
        let t = placed.transform;
        assert_eq!(t.height, canvas.height as f32, "as large as fits");
        assert_eq!(t.width, canvas.height as f32 * 0.75, "its own shape");
        assert_eq!(t.x * 2.0 + t.width, canvas.width as f32, "centred");
        assert_eq!(
            props.get(keys::FIT),
            Some(&PropValue::Text(keys::FIT_CONTAIN.into()))
        );

        // Squashed and turned, then reset: its shape, upright, same centre.
        let squashed = probs_core::model::Transform {
            height: 200.0,
            rotation: 20.0,
            ..t
        };
        workspace.run(super::item_update(item, |u| {
            if let Command::ItemUpdate { transform, .. } = u {
                *transform = Some(squashed);
            }
        }));
        let (squashed_item, _) = layer(&workspace);
        let snap = workspace.engine.snapshot();
        workspace.reset_to_original(&snap.project, &squashed_item);
        let (reset, _) = layer(&workspace);
        let r = reset.transform;
        assert_eq!(
            (r.width, r.height, r.rotation),
            (t.width, t.width * 4.0 / 3.0, 0.0)
        );
        assert_eq!(r.y + r.height / 2.0, squashed.y + squashed.height / 2.0);
    }

    /// FB-45: the built-in elements first, in their menu order, then the
    /// others A–Z, digits by value and case ignored.
    #[test]
    fn the_library_is_sorted_by_name() {
        use probs_core::model::{Source, SourceKind};
        let mut list = [
            Source::new("element 10", SourceKind::Text),
            Source::new("Clock", SourceKind::Clock),
            Source::new("Element 2", SourceKind::Text),
            Source::new("Lyrics", SourceKind::LyricsCurrent),
            Source::new("apple", SourceKind::Color),
        ];
        list.sort_by(super::library_order);
        let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Lyrics", "Clock", "apple", "Element 2", "element 10"]
        );
    }

    /// FB-39: Return in the rename popup saves the name and closes it.
    #[test]
    fn return_saves_a_rename() {
        let (_engine, mut workspace, item) = workspace();
        let ctx = context();
        let source = workspace
            .engine()
            .snapshot()
            .project
            .item(item)
            .unwrap()
            .2
            .source;
        workspace.rename = Some(super::Rename {
            target: super::RenameTarget::Source(source),
            text: "Title".into(),
        });
        frame(&ctx, &mut workspace, 0, Vec::new());
        frame(
            &ctx,
            &mut workspace,
            1,
            vec![egui::Event::Text(" two".into())],
        );
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut workspace, 2, vec![key(true)]);
        frame(&ctx, &mut workspace, 3, vec![key(false)]);
        assert!(workspace.rename.is_none(), "closed");
        let snap = workspace.engine().snapshot();
        assert_eq!(snap.project.sources[&source].name, "Title two");
    }

    /// FB-40: a click in the right-most column that opens the Inspector
    /// scrolls that column into view against it; a click in a column that
    /// stays in view scrolls nothing.
    #[test]
    fn the_inspector_pushes_the_clicked_column_into_view() {
        let (engine, mut workspace, wall_item) = workspace();
        let h = engine.handle();
        let mut stage_item = None;
        for json in [
            r#"{"type":"screen.create","name":"Side"}"#,
            r#"{"type":"screen.create","name":"Stage"}"#,
            r#"{"type":"item.create","screen":"Stage","scene":"Welcome","kind":{"type":"text"}}"#,
        ] {
            let command: Command = serde_json::from_str(json).unwrap();
            stage_item = h.execute(command, Origin::Ui).unwrap().created;
        }
        let stage_item: ItemId = stage_item.unwrap().parse().unwrap();
        let snap = h.snapshot();
        let stage = snap.project.screens[2].id;
        let wall = snap.project.screens[0].id;
        let ctx = context();
        let mut n = 0;
        let mut run = |workspace: &mut Workspace, events: Vec<egui::Event>| {
            frame(&ctx, workspace, n, events);
            n += 1;
        };
        run(&mut workspace, Vec::new());
        assert!(!workspace.inspector_shown());
        let click = |rect: egui::Rect,
                     workspace: &mut Workspace,
                     run: &mut dyn FnMut(&mut Workspace, Vec<egui::Event>)| {
            // On the column's header, where nothing else takes the click.
            let at = egui::pos2(rect.center().x, rect.min.y + 6.0);
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(workspace, vec![egui::Event::PointerMoved(at), button(true)]);
            run(workspace, vec![button(false)]);
        };
        let stage_at = workspace.column_rects[&stage];
        click(stage_at, &mut workspace, &mut run);
        assert_eq!(
            workspace.reveal_column.map(|r| r.0),
            Some(stage),
            "remembered"
        );
        // As a click on one of its layers does.
        workspace.selected_item = Some(stage_item);
        for _ in 0..10 {
            run(&mut workspace, Vec::new());
        }
        let inspector = workspace.inspector_rect.expect("the Inspector shows");
        let column = workspace.column_rects[&stage];
        assert!(
            column.max.x <= inspector.min.x + 1.0 && column.max.x > inspector.min.x - 40.0,
            "the column {column:?} ends against the Inspector {inspector:?}"
        );
        assert!(column.min.x < stage_at.min.x, "scrolled");

        // Closed again; a click in the first column scrolls nothing.
        workspace.close_inspector();
        for _ in 0..10 {
            run(&mut workspace, Vec::new());
        }
        let wall_at = workspace.column_rects[&wall];
        click(wall_at, &mut workspace, &mut run);
        workspace.selected_item = Some(wall_item);
        for _ in 0..10 {
            run(&mut workspace, Vec::new());
        }
        assert!(workspace.inspector_shown());
        assert_eq!(workspace.column_rects[&wall], wall_at, "stays");
    }

    /// L-03 (Samuel's feedback): the dot puts the outputs on air and starts
    /// the stream; off, it asks first and then stops both. The stream icon
    /// starts the stream alone, and its popup stops it.
    #[test]
    fn the_dot_and_the_stream_icon_start_and_stop_the_stream() {
        let (engine, mut workspace, _) = workspace();
        let h = engine.handle();
        for json in [
            r#"{"type":"output.add","screen":"Wall","target":{"type":"ndi"}}"#,
            r#"{"type":"output.add","screen":"Wall","target":{"type":"stream","name":"YouTube","server":"rtmp://127.0.0.1/live"}}"#,
        ] {
            let command: Command = serde_json::from_str(json).unwrap();
            h.execute(command, Origin::Ui).unwrap();
        }
        let wall = h.snapshot().project.screens[0].id;
        let ctx = context();
        let mut n = 0;
        let mut run = |workspace: &mut Workspace, events: Vec<egui::Event>| {
            frame(&ctx, workspace, n, events);
            n += 1;
        };
        let mut click = |workspace: &mut Workspace, what: &'static str| {
            // A frame first, so the button (or its popup) is where it was
            // last drawn.
            run(workspace, Vec::new());
            let at = workspace.test_rects[&(wall, what)].center();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(workspace, vec![egui::Event::PointerMoved(at), button(true)]);
            run(workspace, vec![button(false)]);
            run(workspace, Vec::new());
        };
        let on_air = || {
            let snap = h.snapshot();
            let engaged = snap
                .outputs
                .of(wall)
                .any(|b| snap.live.engaged.contains(&b.id));
            let streaming = snap
                .outputs
                .of(wall)
                .any(|b| snap.live.streaming.contains(&b.id));
            (engaged, streaming)
        };

        click(&mut workspace, "dot");
        assert_eq!(on_air(), (true, true), "the dot starts both");
        click(&mut workspace, "dot");
        assert_eq!(on_air(), (true, true), "it asks before stopping");
        click(&mut workspace, "stop-both");
        assert_eq!(on_air(), (false, false), "then stops both");

        click(&mut workspace, "stream");
        assert_eq!(on_air(), (false, true), "the icon starts only the stream");
        click(&mut workspace, "stream");
        assert_eq!(on_air(), (false, true), "a second click opens its popup");
        click(&mut workspace, "stop-stream");
        assert_eq!(on_air(), (false, false), "whose button stops it");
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
        assert_eq!(workspace.copied, Some((vec![item], "Title".to_owned())));
        let layers = |w: &Workspace| {
            let snap = w.engine().snapshot();
            let items = snap.project.screen(screen).unwrap().instances[&scene]
                .items
                .clone();
            let made = snap.project.sources.values();
            (items, made.filter(|s| !s.kind.is_builtin()).count())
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

    /// FB-18 follow-up: ⌘C with several layers picked copies them all;
    /// ⌘V pastes them in their order as one undo step, and picks them.
    #[test]
    fn a_scene_click_selects_it_on_every_linked_screen() {
        let (_engine, mut workspace, _) = workspace();
        let h = workspace.engine().clone();
        for json in [
            r#"{"type":"screen.create","name":"Side"}"#,
            r#"{"type":"screen.create","name":"Stage"}"#,
            r#"{"type":"screen.update","screen":"Stage","linked":false}"#,
            r#"{"type":"scene.create","name":"Sermon"}"#,
        ] {
            h.execute(serde_json::from_str(json).unwrap(), Origin::Ui)
                .unwrap();
        }
        let snap = h.snapshot();
        let project = &snap.project;
        let screen = |name: &str| project.screens.iter().find(|s| s.name == name).unwrap();
        let scene = |name: &str| project.scenes.iter().find(|s| s.name == name).unwrap().id;
        let (welcome, sermon) = (scene("Welcome"), scene("Sermon"));
        for name in ["Wall", "Side", "Stage"] {
            workspace.select_scene(project, screen(name), welcome);
        }
        workspace.select_scene(project, screen("Wall"), sermon);
        let shown = |w: &Workspace, name: &str| w.shown_scene(&snap, screen(name).id);
        assert_eq!(shown(&workspace, "Wall"), Some(sermon));
        assert_eq!(shown(&workspace, "Side"), Some(sermon), "linked: follows");
        assert_eq!(
            shown(&workspace, "Stage"),
            Some(welcome),
            "not linked: stays"
        );
        // An unlinked screen's click stays its own.
        workspace.select_scene(project, screen("Stage"), sermon);
        workspace.select_scene(project, screen("Side"), welcome);
        assert_eq!(shown(&workspace, "Wall"), Some(welcome));
        assert_eq!(shown(&workspace, "Stage"), Some(sermon));
    }

    #[test]
    fn picked_layers_copy_and_paste_together() {
        let (_engine, mut workspace, title) = workspace();
        let h = workspace.engine().clone();
        let command: Command = serde_json::from_str(
            r#"{"type":"item.create","screen":"Wall","scene":"Welcome","kind":{"type":"color"},"name":"Box"}"#,
        )
        .unwrap();
        let boxed: ItemId = h
            .execute(command, Origin::Ui)
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        let snap = h.snapshot();
        let (screen, scene, _) = snap.project.item(title).unwrap();
        let layers = || {
            let snap = h.snapshot();
            snap.project.screen(screen).unwrap().instances[&scene]
                .items
                .iter()
                .map(|i| (i.id, i.source))
                .collect::<Vec<_>>()
        };
        let before = layers();
        workspace
            .picks
            .pick_layers((screen, scene), vec![boxed, title]);
        workspace.selected_item = Some(boxed);
        let ctx = context();
        frame(&ctx, &mut workspace, 0, Vec::new());
        frame(&ctx, &mut workspace, 1, vec![egui::Event::Copy]);
        let text = workspace.copied.as_ref().map(|(_, t)| t.clone());
        assert_eq!(
            workspace.copied.as_ref().map(|(items, _)| items.clone()),
            Some(vec![title, boxed]),
            "both, the bottom of the stack first"
        );
        frame(
            &ctx,
            &mut workspace,
            2,
            vec![egui::Event::Paste(text.unwrap_or_default())],
        );
        let after = layers();
        assert_eq!(after.len(), 4);
        assert_eq!(
            [after[2].1, after[3].1],
            [before[0].1, before[1].1],
            "the same elements, in the same order, on top"
        );
        assert_eq!(
            workspace.picks.layers_in((screen, scene)),
            &[after[2].0, after[3].0],
            "the pasted layers are picked"
        );
        h.execute(Command::Undo, Origin::Ui).unwrap();
        assert_eq!(layers(), before, "one undo takes both away");
    }

    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("not read".into())
        }
    }

    /// FB-27: three images, a folder and a text file dropped on the canvas
    /// editor give four layers on top (and four elements), one skipped
    /// file, and one undo step.
    #[test]
    fn files_dropped_on_a_scene_become_layers_in_one_undo_step() {
        let (_engine, mut workspace, title) = workspace();
        let h = workspace.engine().clone();
        let snap = h.snapshot();
        let (screen, scene, _) = snap.project.item(title).unwrap();
        workspace.open_editor(screen, scene);
        let dir = std::env::temp_dir().join(format!("probs-dropped-{}", std::process::id()));
        let folder = dir.join("Announcements");
        std::fs::create_dir_all(&folder).unwrap();
        let paths: Vec<std::path::PathBuf> = ["a.png", "b.jpg", "c.heic", "notes.txt"]
            .iter()
            .map(|n| dir.join(n))
            .chain([folder.clone()])
            .collect();
        let ctx = context();
        let over = egui::pos2(800.0, 400.0);
        frame(
            &ctx,
            &mut workspace,
            0,
            vec![egui::Event::PointerMoved(over)],
        );
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(0.1),
            events: vec![egui::Event::PointerMoved(over)],
            dropped_files: paths
                .iter()
                .map(|p| -> egui::DroppedFileHandle { std::sync::Arc::new(Dropped(p.clone())) })
                .collect(),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| workspace.show(ui));
        output.textures_delta.clear();
        let layers = || {
            let snap = h.snapshot();
            let items = snap.project.screen(screen).unwrap().instances[&scene]
                .items
                .clone();
            let names: Vec<String> = items
                .iter()
                .map(|i| snap.project.sources[&i.source].name.clone())
                .collect();
            let made = snap.project.sources.values();
            (names, made.filter(|s| !s.kind.is_builtin()).count())
        };
        let (names, sources) = layers();
        assert_eq!(names, ["Title", "a", "b", "c", "Announcements"]);
        assert_eq!(sources, 5, "four new elements");
        assert!(matches!(
            h.snapshot().project.sources.values().find(|s| s.name == "Announcements").map(|s| &s.kind),
            Some(probs_core::model::SourceKind::Slideshow(show))
                if show.folders().eq([folder.as_path()])
        ));
        assert_eq!(
            workspace.picks.layers_in((screen, scene)).len(),
            4,
            "picked"
        );
        assert!(
            workspace
                .notice
                .as_ref()
                .is_some_and(|(n, _)| n.starts_with("Skipped 1:")),
            "{:?}",
            workspace.notice
        );
        h.execute(Command::Undo, Origin::Ui).unwrap();
        assert_eq!(layers(), (vec!["Title".to_owned()], 1), "one undo");
        std::fs::remove_dir_all(&dir).unwrap();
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
