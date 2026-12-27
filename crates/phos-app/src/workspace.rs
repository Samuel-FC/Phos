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
use phos_core::command::Ref;
use phos_core::ids::{ItemId, OutputId, SceneId, ScreenId, SectionId, SourceId, ThemeId};
use phos_core::live::Panic;
use phos_core::model::{
    Mode, Project, SceneDef, SceneItem, SceneSection, Screen, Source, SourceKind, Transform,
    TransitionKind, TransitionSpec,
};
use phos_core::outputs::OutputTarget;
use phos_core::props::{PropValue, Rgba};
use phos_core::slideshow::{Slide, SlideContent, Slideshow};
use phos_core::{Command, EngineHandle, Origin, Reply, Snapshot};
use phos_media::MediaStatus;
use phos_render::thread::{EditTarget, ScreenStats};
use serde::{Deserialize, Serialize};

use crate::canvas_editor::{CanvasEditor, EditorAction};
use crate::decklink::DeckLinkOutStatus;
use crate::fonts;
use crate::i18n::{t, tf};
use crate::inputs::{Devices, InputStatus};
use crate::kit::{self, IconLook};
use crate::media::PlayStatus;
use crate::ndi_out::NdiOutStatus;
use crate::symbols::Sym;
use crate::theme::palette;
use phos_platform_macos::audio::AudioDevice;

mod arrange;
mod audio;
mod bible;
mod drop;
mod format;
mod icons;
mod inputs;
mod inspector;
mod lyrics;
mod multi;
mod paths;
mod screen_header;
mod screens;
mod service_import;
mod slides;

pub(crate) use bible::open_bibles;
pub(crate) use paths::path_labels;
mod text_style;
mod themes;
mod timers;
mod video;

const MIN_COLUMN: f32 = 240.0;
/// How short and tall the monitors can be dragged (FB-53).
const MIN_MONITOR: f32 = 60.0;
const MAX_MONITOR: f32 = 480.0;
/// How narrow and wide the scene bar can be dragged (FB-53).
const MIN_BAR: f32 = 160.0;
const MAX_BAR: f32 = 420.0;
/// The width of an element tile in the Elements tab, inside its margin.
const ELEMENT_TILE_WIDTH: f32 = 150.0;
const MAX_COLUMN: f32 = 640.0;

/// Tabs of the bottom dock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Tab {
    Elements,
    Lyrics,
    Bible,
    /// Gone (FB-55): only read from layouts saved before, then dropped.
    Media,
    Timers,
    Audio,
    /// FB-20; added after the others, so saved layouts get it at the end.
    Themes,
    /// FB-55: stage messages, once half of Timers & Messages.
    Messages,
}

impl Tab {
    fn title(self) -> &'static str {
        match self {
            Self::Elements => t("tab-elements"),
            Self::Lyrics => t("tab-lyrics"),
            Self::Bible => t("tab-bible"),
            Self::Media => "",
            Self::Timers => t("tab-timers"),
            Self::Messages => t("tab-messages"),
            Self::Audio => t("tab-audio"),
            Self::Themes => t("tab-themes"),
        }
    }

    /// Its icon, before the title (FB-53).
    fn symbol(self) -> crate::symbols::Sym {
        use crate::symbols::Sym;
        match self {
            Self::Elements => Sym::Elements,
            Self::Lyrics => Sym::Lyrics,
            Self::Bible => Sym::Bible,
            Self::Timers => Sym::Timer,
            Self::Messages | Self::Media => Sym::Message,
            Self::Audio => Sym::Audio,
            Self::Themes => Sym::Theme,
        }
    }
}

/// View preferences kept between launches (per Mac), next to settings.json,
/// and the missing files not to warn about.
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
    /// The Inspector's sections opened or closed (FB-53), by key.
    pub(crate) folds: std::collections::BTreeMap<String, bool>,
    /// The height of every column's Live and Preview monitors (FB-53).
    pub(crate) preview_height: f32,
    /// View → Previews → Fill: a screen wider than its column fills the
    /// monitor and its sides are cut; else it fits (FB-53).
    pub(crate) previews_fill: bool,
    /// View → Scene Bar: one scene list left of the screens (FB-53).
    pub(crate) scene_bar: bool,
    /// The scene bar's width.
    pub(crate) scene_bar_width: f32,
    /// Files (and folders) that are often missing on purpose, such as
    /// files that rotate: the Missing files window doesn't list them, for
    /// any project on this Mac (FB-60). Settings → Media lists them.
    pub(crate) ignored_missing: std::collections::BTreeSet<PathBuf>,
}

impl Default for WorkspacePrefs {
    fn default() -> Self {
        Self {
            last_project: None,
            column_width: 320.0,
            column_widths: HashMap::new(),
            bible_translation: None,
            folds: std::collections::BTreeMap::new(),
            preview_height: 170.0,
            previews_fill: false,
            scene_bar: false,
            scene_bar_width: 220.0,
            ignored_missing: std::collections::BTreeSet::new(),
            dock: DockState::new(vec![
                Tab::Elements,
                Tab::Lyrics,
                Tab::Bible,
                Tab::Timers,
                Tab::Messages,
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
        prefs.upgrade_dock();
        prefs
    }

    /// A layout saved before a tab existed gets it (FB-20: Themes; FB-55:
    /// Messages, after Timers), and the Media tab goes (FB-55).
    fn upgrade_dock(&mut self) {
        self.dock.retain_tabs(|tab| *tab != Tab::Media);
        if self.dock.find_tab(&Tab::Themes).is_none() {
            self.dock.push_to_first_leaf(Tab::Themes);
        }
        if self.dock.find_tab(&Tab::Messages).is_none() {
            match self.dock.find_tab(&Tab::Timers) {
                Some(path) => self.dock[path.surface][path.node]
                    .insert_tab(egui_dock::TabIndex(path.tab.0 + 1), Tab::Messages),
                None => self.dock.push_to_first_leaf(Tab::Messages),
            }
        }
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
    Message(phos_core::ids::MessageId),
    /// A slide of a slideshow (FB-10); an empty name takes its own away.
    Slide(SourceId, phos_core::ids::SlideId),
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
    /// A timer picked in the Timers tab, shown in the Inspector (FB-55).
    selected_timer: Option<phos_core::ids::TimerId>,
    /// The inspector's title being renamed (FB-15).
    title_edit: Option<TitleEdit>,
    /// Whether a layer's W and H keep its shape (the chain, FB-53), where
    /// switched from the default.
    keep_shape: HashMap<ItemId, bool>,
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
    /// The scene picked last on a linked screen: the scene bar's (FB-53).
    bar_pick: Option<SceneId>,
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
    /// The project's missing files that aren't ignored (FB-42, FB-60),
    /// while the Missing files window is open.
    missing_files: Option<Vec<phos_core::paths::MissingPath>>,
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
    /// "Update to x.y.z" in the toolbar, set by the app each frame (FB-55).
    pub(crate) update_badge: Option<String>,
    /// The toolbar's update badge was clicked this frame.
    pub(crate) update_badge_clicked: bool,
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
    pub(crate) slide_tiles: Option<(SourceId, HashMap<phos_core::ids::SlideId, egui::TextureId>)>,
    /// The slideshow whose slides the Inspector showed this frame.
    tiles_shown: Option<SourceId>,
    /// A slide to bring into view in the slide tiles or the slideshow
    /// editor's list (one just added or opened).
    scroll_to_slide: Option<phos_core::ids::SlideId>,
    /// The slide whose settings the Inspector shows (FB-10).
    selected_slide: Option<(SourceId, phos_core::ids::SlideId)>,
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
    library: Option<Arc<phos_lyrics::Library>>,
    lyrics: lyrics::LyricsView,
    /// This Mac's Bible library (`None` if it could not be opened).
    bibles: Option<Arc<phos_bible::Bibles>>,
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
        library: Option<Arc<phos_lyrics::Library>>,
        bibles: Option<Arc<phos_bible::Bibles>>,
    ) -> Self {
        Self {
            engine,
            prefs,
            selected_item: None,
            selected_source: None,
            title_edit: None,
            keep_shape: HashMap::new(),
            inspector_open: false,
            reveal_column: None,
            column_rects: HashMap::new(),
            columns_scroll: None,
            inspector_rect: None,
            editing: HashMap::new(),
            bar_pick: None,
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
            update_badge: None,
            update_badge_clicked: false,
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
            selected_timer: None,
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

    fn rename_message(&mut self, id: phos_core::ids::MessageId, name: &str) {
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
    fn open_slide_editor(&mut self, source: SourceId, slide: phos_core::ids::SlideId) {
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
            // From a scene's canvas: Done goes back to it (FB-57).
            Some(editor) if matches!(editor.target, EditTarget::Scene(..)) => {
                let back = editor.target;
                let mut slides = CanvasEditor::new(target);
                slides.back_to = Some(back);
                slides.snapping = editor.snapping;
                slides.safe_areas = editor.safe_areas;
                self.canvas_editor = Some(slides);
            }
            _ => self.canvas_editor = Some(CanvasEditor::new(target)),
        }
    }

    /// Closes the slideshow editor: back to the scene's canvas it was
    /// opened from (FB-57), else to the screens.
    fn close_slide_editor(&mut self) {
        let back = self.canvas_editor.as_ref().and_then(|e| e.back_to);
        match back {
            Some(EditTarget::Scene(screen, scene)) => {
                let snapping = self.canvas_editor.as_ref().is_none_or(|e| e.snapping);
                let safe_areas = self.canvas_editor.as_ref().is_some_and(|e| e.safe_areas);
                self.open_editor(screen, scene);
                if let Some(editor) = &mut self.canvas_editor {
                    editor.snapping = snapping;
                    editor.safe_areas = safe_areas;
                }
                self.selected_item = None;
                self.selected_source = None;
                self.selected_slide = None;
            }
            _ => self.canvas_editor = None,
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
        slide: phos_core::ids::SlideId,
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
        slide: phos_core::ids::SlideId,
        layer: ItemId,
    ) {
        self.open_slide_editor(source, slide);
        self.selected_item = Some(layer);
    }

    /// Selects a timer and closes the canvas editor, for the UI snapshot
    /// test.
    #[cfg(test)]
    pub(crate) fn select_timer_for_test(&mut self, timer: phos_core::ids::TimerId) {
        self.canvas_editor = None;
        self.selected_item = None;
        self.selected_source = None;
        self.selected_timer = Some(timer);
    }

    /// Selects an element, for the UI snapshot test.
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
            phos_core::apply::resolve_screen(project, r)
                .ok()
                .and_then(|id| project.screen(id))
                .map(|s| s.canvas)
        };
        let show_size = |r: &Ref| {
            phos_core::apply::resolve_source(project, r)
                .ok()
                .and_then(|id| match &project.sources.get(&id)?.kind {
                    SourceKind::Slideshow(show) => Some(show.size),
                    _ => None,
                })
        };
        let element_kind = |r: &Ref| {
            phos_core::apply::resolve_source(project, r)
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
            *transform = Some(phos_core::model::Transform::fitted(shape, canvas));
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
    /// The project's name (FB-53: unsaved changes show as a dot, not as
    /// "— Edited").
    pub(crate) fn title(snap: &Snapshot) -> String {
        snap.path.as_ref().and_then(|p| p.file_stem()).map_or_else(
            || t("untitled").to_owned(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    /// Draws the workspace inside the window (below the status bar).
    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        let snap = self.engine.snapshot();
        self.sync_folds(ui.ctx());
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

    /// The Inspector's open and closed sections: from the prefs on the
    /// first frame, back into them when one is opened or closed.
    fn sync_folds(&mut self, ctx: &egui::Context) {
        let id = crate::kit::folds_id();
        let loaded = id.with("loaded");
        if !ctx.data(|d| d.get_temp::<bool>(loaded).unwrap_or(false)) {
            let folds = crate::kit::Folds {
                open: self.prefs.folds.clone(),
                changed: false,
            };
            ctx.data_mut(|d| {
                d.insert_temp(id, folds);
                d.insert_temp(loaded, true);
            });
            return;
        }
        let changed = ctx.data_mut(|d| {
            let folds = d.get_temp_mut_or_default::<crate::kit::Folds>(id);
            std::mem::take(&mut folds.changed).then(|| folds.open.clone())
        });
        if let Some(open) = changed {
            self.prefs.folds = open;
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
            || self
                .selected_timer
                .is_some_and(|id| project.timers.contains_key(&id))
    }

    /// Shows or hides the inspector; hiding it also clears the selection.
    fn toggle_inspector(&mut self, snap: &Snapshot) {
        if self.inspector_visible(snap) {
            self.close_inspector();
        } else {
            self.inspector_open = true;
        }
    }

    /// Whether the inspector shows now, for tests.
    #[cfg(test)]
    pub(crate) fn inspector_shown(&self) -> bool {
        self.inspector_visible(&self.engine.snapshot())
    }

    fn close_inspector(&mut self) {
        self.inspector_open = false;
        self.selected_item = None;
        self.selected_source = None;
        self.selected_timer = None;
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
        self.arrange_keys(ctx, snap);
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
    /// independent copies, into the scene worked in (FB-09) or onto the
    /// slide being edited (FB-62).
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
            && let Some(target) = self.paste_target(snap)
        {
            self.paste_into(target, independent);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        use crate::symbols::Sym;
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
                    // FB-53: unsaved changes are a small dot after the name.
                    if snap.edited {
                        let (dot, response) =
                            ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot.center(), 3.0, palette::TEXT_DIM);
                        response.on_hover_text(t("unsaved-changes"));
                    }
                    ui.add_space(12.0);
                    let all = egui::Button::new(
                        RichText::new(t("transition-all"))
                            .color(Color32::WHITE)
                            .strong(),
                    )
                    .fill(palette::LIVE);
                    // FB-34: in Direct mode a click already goes live. With
                    // the scene bar it is on top of the bar (FB-53).
                    let in_bar = self
                        .bar_screen(&snap.project)
                        .is_some_and(|s| snap.project.mode_of(s) == Mode::Studio);
                    if any_studio(&snap.project)
                        && !in_bar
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
                    ui.add_space(4.0);
                    let filled = IconLook {
                        filled: true,
                        size: vec2(28.0, crate::theme::CONTROL_HEIGHT),
                        ..IconLook::default()
                    };
                    let spec = snap.project.settings.default_transition;
                    let picker = tf(
                        "transition-picker",
                        &[("summary", &transition_summary(&spec))],
                    );
                    let hint = format!("{picker}\n{}", t("transition-default-hint"));
                    kit::icon_menu(ui, Sym::Transition, &hint, filled, |ui| {
                        ui.label(RichText::new(t("transition-default")).strong());
                        let mut edited = spec;
                        if transition_editor(ui, &mut edited) {
                            self.run(Command::ProjectUpdate {
                                mode: None,
                                transition: Some(edited),
                            });
                        }
                    });
                    self.theme_picker(ui, snap, filled);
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
                    // FB-53: Open and Save are in the File menu (⌘O, ⌘S).
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let redo = IconLook {
                            enabled: snap.can_redo,
                            ..filled
                        };
                        let hint = format!("{} (⇧⌘Z)", t("redo"));
                        if kit::icon_button_with(ui, Sym::Redo, &hint, redo).clicked() {
                            self.run(Command::Redo);
                        }
                        let undo = IconLook {
                            enabled: snap.can_undo,
                            ..filled
                        };
                        let hint = format!("{} (⌘Z)", t("undo"));
                        if kit::icon_button_with(ui, Sym::Undo, &hint, undo).clicked() {
                            self.run(Command::Undo);
                        }
                        // FB-55: the update badge left of Undo/Redo, now
                        // that there is no status bar.
                        if let Some(version) = &self.update_badge {
                            ui.add_space(6.0);
                            if update_badge(ui, version).clicked() {
                                self.update_badge_clicked = true;
                            }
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
        // FB-53: the scene bar, left of the columns, full height.
        if let Some(screen) = self.bar_screen(&snap.project).cloned() {
            ui.horizontal_top(|ui| {
                self.scene_bar(ui, snap, &screen);
                ui.vertical(|ui| self.column_area(ui, snap, inspector, reveal, clicked));
            });
            return;
        }
        self.column_area(ui, snap, inspector, reveal, clicked);
    }

    /// The columns side by side, scrolling sideways.
    fn column_area(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        inspector: bool,
        reveal: Option<ScreenId>,
        clicked: Option<egui::Pos2>,
    ) {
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

    /// In a column whose screen leaves the scene bar's scene out (FB-53):
    /// says so, with a button that adds it here.
    fn not_on_screen(&mut self, ui: &mut egui::Ui, screen: ScreenId, scene: SceneId) {
        ui.label(crate::kit::caption(t("layers")));
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(t("not-on-screen")).color(palette::TEXT_DIM));
            ui.add_space(4.0);
            if ui.button(t("include-here")).clicked() {
                self.run(Command::SceneSetExcluded {
                    screen: Ref::from(screen),
                    scene: Ref::from(scene),
                    excluded: false,
                });
            }
        });
    }

    /// Selects a scene in a column; on a linked screen in every linked
    /// column that has it, so all Layers panes show it (FB-33).
    fn select_scene(&mut self, project: &Project, screen: &Screen, scene: SceneId) {
        self.editing.insert(screen.id, scene);
        if screen.linked {
            self.bar_pick = Some(scene);
        }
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
            palette::accent()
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

    /// The bottom edge of a monitor: dragging it makes every column's
    /// monitors taller or shorter (FB-53).
    fn height_handle(
        &mut self,
        ui: &mut egui::Ui,
        screen: ScreenId,
        which: &str,
        monitor: egui::Rect,
    ) {
        let edge = egui::Rect::from_min_max(
            egui::pos2(monitor.left(), monitor.bottom() - 3.0),
            egui::pos2(monitor.right(), monitor.bottom() + 3.0),
        );
        let response = ui
            .interact(
                edge,
                egui::Id::unique(("monitor-height", screen, which)),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeVertical);
        if response.hovered() || response.dragged() {
            ui.painter().hline(
                monitor.x_range().shrink(6.0),
                monitor.bottom(),
                Stroke::new(2.0, palette::accent()),
            );
        }
        if response.dragged() {
            self.prefs.preview_height = (self.prefs.preview_height + response.drag_delta().y)
                .clamp(MIN_MONITOR, MAX_MONITOR);
        }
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
                        let height = self.prefs.preview_height;
                        let fill = self.prefs.previews_fill;
                        let program = monitor(
                            ui,
                            project,
                            screen,
                            live.program,
                            canvas.map(|c| c[0]),
                            palette::LIVE,
                            status,
                            (height, fill),
                        );
                        self.mini_meter(ui, screen.id, program.rect);
                        self.height_handle(ui, screen.id, "live", program.rect);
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
                            // FB-53: linked screens go with Transition All;
                            // an unlinked one has a slim bar of its own.
                            if screen.linked {
                                ui.add_space(4.0);
                            } else if transition_bar(ui).clicked() {
                                self.run(Command::SceneTake {
                                    scene: None,
                                    screen: Some(Ref::from(screen.id)),
                                });
                            }
                            let preview = monitor(
                                ui,
                                project,
                                screen,
                                live.preview,
                                canvas.map(|c| c[1]),
                                palette::PREVIEW,
                                None,
                                (height, fill),
                            );
                            self.height_handle(ui, screen.id, "preview", preview.rect);
                            if preview.double_clicked()
                                && let Some(scene) = live.preview
                            {
                                self.open_editor(screen.id, scene);
                            }
                        }
                        ui.add_space(8.0);

                        // FB-53: with the scene bar, a linked screen shows
                        // the bar's scene, its layers across the column.
                        if screen.linked && self.bar_screen(project).is_some() {
                            match self.bar_scene(snap, screen.id) {
                                Some(scene) if screen.excludes(scene) => {
                                    self.not_on_screen(ui, screen.id, scene);
                                }
                                Some(scene) => self.layer_stack(ui, snap, screen, scene),
                                None => {}
                            }
                        } else {
                            let editing = self.shown_scene(snap, screen.id);
                            ui.columns(2, |cols| {
                                self.scene_list(&mut cols[0], snap, screen, editing);
                                if let Some(scene) = editing {
                                    self.layer_stack(&mut cols[1], snap, screen, scene);
                                }
                            });
                        }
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
        ui.horizontal(|ui| {
            ui.label(crate::kit::caption(t("scenes")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.scene_add_menu(ui, snap, screen.id, editing);
            });
        });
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
    }

    /// The + of a scene list (FB-53): a new scene or a new section.
    fn scene_add_menu(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        screen: ScreenId,
        editing: Option<SceneId>,
    ) {
        use crate::kit::{IconLook, icon_menu};
        let small = IconLook {
            size: vec2(20.0, 20.0),
            ..IconLook::default()
        };
        icon_menu(
            ui,
            crate::symbols::Sym::Plus,
            t("add-scene-hint"),
            small,
            |ui| {
                if ui.button(t("new-scene")).clicked() {
                    self.add_scene(snap, screen, editing, None);
                }
                if ui
                    .button(t("new-section"))
                    .on_hover_text(t("add-section-hint"))
                    .clicked()
                {
                    self.add_section(snap, None);
                }
            },
        );
    }

    /// The scene bar (FB-53, View ▸ Scene Bar): every scene and section of
    /// the linked screens left of the columns, with Transition All on top
    /// in Studio mode. A click cues on every linked screen, as in a column.
    fn scene_bar(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        let width = self.prefs.scene_bar_width.clamp(MIN_BAR, MAX_BAR);
        let height = ui.available_height();
        ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            egui::Frame::NONE
                .fill(palette::BG_PANEL)
                .stroke(Stroke::new(1.0, palette::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    if snap.project.mode_of(screen) == Mode::Studio {
                        let all = egui::Button::new(
                            RichText::new(t("transition-all"))
                                .color(Color32::WHITE)
                                .strong(),
                        )
                        .fill(palette::LIVE)
                        .min_size(vec2(ui.available_width(), 30.0));
                        if ui
                            .add(all)
                            .on_hover_text(t("transition-all-hint"))
                            .clicked()
                        {
                            self.run(Command::TransitionAll);
                        }
                        ui.add_space(6.0);
                    }
                    let editing = self.bar_scene(snap, screen.id);
                    self.scene_list(ui, snap, screen, editing);
                });
        });
        let (rect, response) = ui.allocate_exact_size(vec2(8.0, height), Sense::drag());
        let colour = if response.hovered() || response.dragged() {
            palette::accent()
        } else {
            Color32::TRANSPARENT
        };
        ui.painter()
            .vline(rect.center().x, rect.y_range(), Stroke::new(1.0, colour));
        if response.dragged() {
            self.prefs.scene_bar_width = (width + response.drag_delta().x).clamp(MIN_BAR, MAX_BAR);
        }
        response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    }

    /// The linked screen the scene bar shows and cues: the first one.
    fn bar_screen<'a>(&self, project: &'a Project) -> Option<&'a Screen> {
        if !self.prefs.scene_bar {
            return None;
        }
        project.screens.iter().find(|s| s.linked)
    }

    /// The scene picked in the scene bar: what the linked columns show.
    fn bar_scene(&self, snap: &Snapshot, screen: ScreenId) -> Option<SceneId> {
        self.bar_pick
            .filter(|s| snap.project.scene(*s).is_some())
            .or_else(|| self.shown_scene(snap, screen))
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
            ui.label(crate::kit::caption(t("layers")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let small = crate::kit::IconLook {
                    size: vec2(20.0, 20.0),
                    ..crate::kit::IconLook::default()
                };
                let (menu, _) = crate::kit::icon_menu(
                    ui,
                    crate::symbols::Sym::Plus,
                    t("add-layer-hint"),
                    small,
                    |ui| {
                        self.add_layer_menu(ui, snap, EditTarget::Scene(screen.id, scene));
                    },
                );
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
        if self.copied.is_some() {
            ui.separator();
            self.paste_buttons(ui, snap, target);
        }
    }

    /// Paste and Paste as Copy into a scene on a screen or onto a slide.
    fn paste_buttons(&mut self, ui: &mut egui::Ui, snap: &Snapshot, target: EditTarget) {
        let count = self.copied.as_ref().map_or(0, |(items, _)| {
            items
                .iter()
                .filter(|i| arrange::placed(&snap.project, **i).is_some())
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
                self.paste_into(target, independent);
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
    /// or slide (bottom first) when it is one of them, else it alone (FB-18).
    fn layers_to_copy(&self, project: &Project, item: ItemId) -> Vec<ItemId> {
        let Some(of) = arrange::placed(project, item).map(|p| p.of) else {
            return Vec::new();
        };
        let picked = self.picks.layers_in(of);
        if !picked.contains(&item) {
            return vec![item];
        }
        arrange::layers_of(project, of)
            .map(|(_, items)| {
                items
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
            .filter_map(|i| arrange::placed(project, *i))
            .map(|p| item_name(project, p.item))
            .collect();
        if names.is_empty() {
            return;
        }
        let text = names.join("\n");
        ctx.copy_text(text.clone());
        self.copied = Some((items, text));
    }

    /// Pastes the copied layers into a scene on a screen or onto a slide, in
    /// their order, as one undo step; the pasted layers are picked. A
    /// slideshow can't go on a slide: those are left out, and it says so.
    fn paste_into(&mut self, target: EditTarget, independent: bool) {
        let Some((items, _)) = self.copied.clone() else {
            return;
        };
        let snap = self.engine.snapshot();
        let project = &snap.project;
        let on_slide = matches!(target, EditTarget::Slide(..));
        let mut refused = false;
        let mut commands = Vec::new();
        for item in items {
            let Some(p) = arrange::placed(project, item) else {
                continue;
            };
            let kind = project.sources.get(&p.item.source).map(|s| &s.kind);
            if on_slide && matches!(kind, Some(SourceKind::Slideshow(_))) {
                refused = true;
                continue;
            }
            commands.push(match target {
                EditTarget::Scene(screen, scene) => Command::ItemCopy {
                    item,
                    screen: Ref::from(screen),
                    scene: Ref::from(scene),
                    independent,
                },
                EditTarget::Slide(source, slide) => Command::SlideshowItemCopy {
                    item,
                    source: Ref::from(source),
                    slide,
                    independent,
                },
            });
        }
        let reply = self.run_batch(commands);
        self.select_layers(target, drop::created_ids(reply));
        if refused {
            self.notice(t("slideshow-not-on-slide").to_owned());
        }
    }

    /// Selects the layers just made (pasted or dropped): the top one, and
    /// all of them picked when there are several.
    fn select_layers(&mut self, target: EditTarget, created: Vec<ItemId>) {
        if let Some(last) = created.last() {
            self.selected_item = Some(*last);
            self.selected_source = None;
            self.picks.layers.clear();
            if let EditTarget::Scene(screen, _) = target {
                self.active_screen = Some(screen);
            }
        }
        if created.len() > 1 {
            self.picks.pick_layers(target, created);
        }
    }

    /// Where ⌘V pastes: the canvas editor's scene or slide, else the scene
    /// shown in the column worked in last (or the copied layer's column).
    fn paste_target(&self, snap: &Snapshot) -> Option<EditTarget> {
        if let Some(editor) = &self.canvas_editor {
            return Some(editor.target);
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
        Some(EditTarget::Scene(screen, self.shown_scene(snap, screen)?))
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
                let now = phos_core::clock::now_ms();
                if now < gone {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(gone - now));
                }
                now >= gone
            }
            _ => false,
        };
        let of = EditTarget::Scene(screen.id, scene);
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
            // FB-66: a problem with the element, as on its tile in Elements.
            let warning = project
                .sources
                .get(&item.source)
                .and_then(|s| self.element_warning(s));
            if let Some(warning) = &warning {
                hover.push('\n');
                hover.push_str(warning);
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
                        // FB-53: the kind of element before its name; the
                        // amber sign instead when it has a problem (FB-66).
                        if let Some(source) = project.sources.get(&item.source) {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let (sym, colour) = if warning.is_some() {
                                (crate::symbols::Sym::Warning, palette::WARN)
                            } else {
                                (crate::symbols::of_kind(&source.kind), palette::TEXT_DIM)
                            };
                            crate::kit::icon(ui, sym, 11.0, colour).on_hover_text(&hover);
                        }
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
                    self.paste_buttons(ui, &snap, of);
                }
                ui.separator();
                self.layer_format_menu(ui, project, item.id);
                self.arrange_menu(ui, project, &[item.id]);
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
        let (Some(screen), Some(_)) = (project.screen(screen_id), project.scene(scene_id)) else {
            self.canvas_editor = None;
            return;
        };
        let live = snap.live.screen(screen_id);
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("edit-canvas-title")).font(fonts::semibold(15.0)));
            // FB-57: no canvas size; the screen and scene are in the left
            // column, with arrows to step through them.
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

        let excluded = screen.excludes(scene_id);
        let items = screen
            .instances
            .get(&scene_id)
            .map(|i| i.items.as_slice())
            .unwrap_or_default();
        let selected = self
            .selected_item
            .filter(|id| items.iter().any(|i| i.id == *id));
        // FB-57: no help line under the canvas.
        let mut area = ui.available_rect_before_wrap();
        let layers = egui::Rect::from_min_size(area.min, vec2(200.0, area.height()));
        area.min.x = layers.max.x + 8.0;
        let mut step = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(layers), |ui| {
            step = self.canvas_steppers(ui, project, screen_id, scene_id);
            ui.add_space(6.0);
            if excluded {
                self.not_on_screen(ui, screen_id, scene_id);
            } else {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.layer_stack(ui, snap, screen, scene_id));
            }
        });
        if let Some((screen, scene)) = step {
            self.step_editor(screen, scene);
            return;
        }
        if excluded {
            // A screen that leaves this scene out has no canvas for it.
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                t("not-on-screen"),
                egui::FontId::proportional(13.0),
                palette::TEXT_DIM,
            );
            let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if close || (escape && !ui.ctx().egui_wants_keyboard_input()) {
                self.canvas_editor = None;
            }
            return;
        }
        let texture = self
            .editor_canvas
            .filter(|(target, _)| *target == EditTarget::Scene(screen_id, scene_id))
            .map(|(_, texture)| texture);
        let canvas = [screen.canvas.width, screen.canvas.height];
        // The other picked layers move with the selected one (FB-18).
        let others: Vec<ItemId> = self
            .picks
            .layers_in(EditTarget::Scene(screen_id, scene_id))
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
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let dragging = self
            .canvas_editor
            .as_ref()
            .is_some_and(CanvasEditor::dragging);
        if close || (escape && !dragging && !ui.ctx().egui_wants_keyboard_input()) {
            self.canvas_editor = None;
        }
    }

    /// The canvas editor's screen and scene, each with arrows (FB-57):
    /// ◀ ▶ step through the screens in column order, ▲ ▼ through the
    /// scenes in their order; an arrow at either end is greyed. Returns
    /// the screen and scene to edit next, when an arrow was clicked.
    fn canvas_steppers(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        screen: ScreenId,
        scene: SceneId,
    ) -> Option<(ScreenId, SceneId)> {
        let screens: Vec<(ScreenId, &str)> = project
            .screens
            .iter()
            .map(|s| (s.id, s.name.as_str()))
            .collect();
        let scenes: Vec<(SceneId, &str)> = project
            .scenes
            .iter()
            .map(|s| (s.id, s.name.as_str()))
            .collect();
        let mut step = None;
        if let Some(to) = stepper(
            ui,
            &screens,
            screen,
            [Sym::ChevronLeft, Sym::ChevronRight],
            [
                t("edit-canvas-screen-previous"),
                t("edit-canvas-screen-next"),
            ],
        ) {
            step = Some((to, scene));
        }
        if let Some(to) = stepper(
            ui,
            &scenes,
            scene,
            [Sym::ChevronUp, Sym::ChevronDown],
            [t("edit-canvas-scene-previous"), t("edit-canvas-scene-next")],
        ) {
            step = Some((screen, to));
        }
        step
    }

    /// Edits another screen's or scene's canvas, keeping Snap and Safe
    /// areas as they were (FB-57).
    fn step_editor(&mut self, screen: ScreenId, scene: SceneId) {
        let kept = self
            .canvas_editor
            .as_ref()
            .map(|e| (e.snapping, e.safe_areas));
        self.open_editor(screen, scene);
        if let (Some(editor), Some((snapping, safe_areas))) = (&mut self.canvas_editor, kept) {
            editor.snapping = snapping;
            editor.safe_areas = safe_areas;
        }
        self.selected_item = None;
        self.selected_source = None;
        self.picks.layers.clear();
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

    /// FB-38: a text element's text from a URL: the URL, the value to pick
    /// from its JSON and how often; under them the last value or the error.
    fn text_url(&mut self, ui: &mut egui::Ui, source: &Source) {
        use phos_core::props::keys;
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
        // FB-53: rows of the Inspector's form.
        let width = crate::kit::controls_width(ui.available_width()) - 4.0;
        crate::kit::row(ui, None, t("text-url"), |ui| {
            let id = egui::Id::unique(("text-url", source.id));
            if let Some(new) = text_field_wide(ui, id, &url, true, width) {
                let new = new.trim().to_owned();
                commands.push(set(
                    keys::TEXT_URL,
                    (!new.is_empty()).then_some(PropValue::Text(new)),
                ));
            }
        });
        if !url.is_empty() {
            crate::kit::row(ui, None, t("text-url-path"), |ui| {
                let id = egui::Id::unique(("text-url-path", source.id));
                if let Some(new) = text_field_wide(ui, id, &text(keys::TEXT_URL_PATH), true, width)
                {
                    let new = new.trim().to_owned();
                    commands.push(set(
                        keys::TEXT_URL_PATH,
                        (!new.is_empty()).then_some(PropValue::Text(new)),
                    ));
                }
            });
            crate::kit::row(ui, None, t("text-url-every"), |ui| {
                let every = match source.props.get(keys::TEXT_URL_EVERY) {
                    Some(PropValue::Number(n)) => *n,
                    _ => 5.0,
                };
                let num = crate::kit::Num::whole(1.0, 3600.0)
                    .decimals(1)
                    .step(0.5)
                    .suffix(" s");
                let id = egui::Id::unique(("text-url-every", source.id));
                if let Some(every) = crate::kit::number(ui, id, every, &num, 78.0) {
                    commands.push(set(keys::TEXT_URL_EVERY, Some(PropValue::Number(every))));
                }
            });
        }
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
        // FB-55: the kind filter, search and + New Element on one line.
        ui.horizontal(|ui| {
            let options: Vec<(ElementFilter, crate::kit::Seg<'_>)> = ElementFilter::ALL
                .iter()
                .map(|filter| {
                    let seg = match filter.symbol() {
                        Some(sym) => crate::kit::Seg::Icon(sym, filter.label()),
                        None => crate::kit::Seg::Text(filter.label()),
                    };
                    (*filter, seg)
                })
                .collect();
            if let Some(filter) =
                crate::kit::segmented(ui, Some(self.element_filter), &options, None)
            {
                self.element_filter = filter;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(t("new-element"), |ui| self.new_element_menu(ui, snap));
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
        let used = snap.project.used_sources();
        egui::ScrollArea::vertical().show(ui, |ui| {
            // Rows of whole tiles, lined up by their tops (FB-53).
            let tile = ELEMENT_TILE_WIDTH + 22.0 + ui.spacing().item_spacing.x;
            let per_row = ((ui.available_width() / tile).floor() as usize).max(1);
            for row in shown.chunks(per_row) {
                ui.horizontal_top(|ui| {
                    for source in row.iter().copied() {
                        let id = egui::Id::unique(("element", source.id));
                        let selected = self.selected_source == Some(source.id)
                            || (self.picks.elements.many()
                                && self.picks.elements.contains(source.id));
                        let unused = !used.contains(&source.id);
                        let warning = self.element_warning(source);
                        let body = ui.scope(|ui| {
                            egui::Frame::NONE
                                .fill(if selected {
                                    palette::accent_bg()
                                } else if unused {
                                    palette::BG_PANEL
                                } else {
                                    palette::BG_RAISED
                                })
                                .stroke(Stroke::new(1.0, palette::BORDER))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(egui::Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    // A fixed size: in a wrapping row a tile
                                    // would get only what is left of the row
                                    // and wrap its name one letter per line.
                                    ui.set_width(ELEMENT_TILE_WIDTH);
                                    ui.set_height(18.0);
                                    // FB-55: one line, the kind's icon
                                    // instead of its name; greyed when no
                                    // scene or slide uses it.
                                    let (text, icon) = if unused && !selected {
                                        (palette::TEXT_DIM, palette::TEXT_DIM.gamma_multiply(0.6))
                                    } else {
                                        (palette::TEXT, palette::TEXT_DIM)
                                    };
                                    ui.horizontal_centered(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        crate::kit::icon(
                                            ui,
                                            crate::symbols::of_kind(&source.kind),
                                            14.0,
                                            icon,
                                        );
                                        // The name, then the sign at
                                        // the right of the tile.
                                        let room = ui.available_width()
                                            - if warning.is_some() { 18.0 } else { 0.0 };
                                        ui.allocate_ui_with_layout(
                                            vec2(room, 18.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&source.name).color(text),
                                                    )
                                                    .truncate()
                                                    .selectable(false),
                                                );
                                            },
                                        );
                                        if let Some(warning) = &warning {
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    crate::kit::icon(
                                                        ui,
                                                        crate::symbols::Sym::Warning,
                                                        12.0,
                                                        palette::WARN,
                                                    )
                                                    .on_hover_text(warning);
                                                },
                                            );
                                        }
                                    });
                                });
                        });
                        // Click selects (the Inspector), drag adds it to a scene,
                        // right-click opens its menu (FB-15).
                        let mut hover = source.name.clone();
                        if let Some(warning) = &warning {
                            hover = format!("{hover}\n{warning}");
                        }
                        if unused {
                            hover = format!("{hover}\n{}", t("element-unused"));
                        }
                        let response = ui
                            .interact(body.response.rect, id, Sense::click_and_drag())
                            .on_hover_text(hover);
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
                            response
                                .context_menu(|ui| self.element_menu(ui, &snap.project, source));
                        }
                    }
                });
            }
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

    /// What is wrong with an element, for the amber sign on its tile
    /// (FB-55): a file not found, a video that can't play, an input not
    /// connected.
    fn element_warning(&self, source: &Source) -> Option<String> {
        match &source.kind {
            SourceKind::Image { path } => self
                .media_status
                .get(path)
                .filter(|s| **s != MediaStatus::Loading)
                .and_then(status_warning),
            SourceKind::Video { .. } | SourceKind::Audio { .. } => {
                match self.video_status.get(&source.id) {
                    Some(PlayStatus::Failed(why)) => Some(tf("video-failed", &[("reason", why)])),
                    _ => None,
                }
            }
            SourceKind::Slideshow(show) => slideshow_warning(show),
            kind if crate::inputs::is_input(kind) => self.input_problem(source),
            _ => None,
        }
    }

    /// + New Element's menu: every kind of element.
    fn new_element_menu(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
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
                    self.create_source(&timer.name, SourceKind::Timer { timer: timer.id });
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
                    let name = path
                        .file_stem()
                        .map_or_else(|| label.to_owned(), |n| n.to_string_lossy().into_owned());
                    self.create_source(&name, kind.source(path, true));
                }
            }
        }
        ui.separator();
        if let Some((name, kind)) = self.input_menus(ui) {
            self.create_source(&name, kind);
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

    /// The notice shown as a toast (FB-55), cleared after a few seconds.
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
        // Room for the icon, drawn over the tab in `on_tab_button`.
        format!("\u{2003}\u{2002}{}", tab.title()).into()
    }

    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
        let rect = response.rect;
        let at = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 17.0, rect.center().y),
            vec2(16.0, 16.0),
        );
        let painter = response
            .ctx
            .layer_painter(response.layer_id)
            .with_clip_rect(rect);
        let colour = if response.hovered() {
            palette::TEXT
        } else {
            palette::TEXT_DIM
        };
        crate::symbols::paint(&response.ctx, &painter, at, tab.symbol(), 12.0, colour);
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        match tab {
            Tab::Elements => self.workspace.elements(ui, self.snap),
            Tab::Lyrics => self.workspace.lyrics_tab(ui, self.snap),
            Tab::Bible => self.workspace.bible_tab(ui, self.snap),
            Tab::Media => {}
            Tab::Timers => self.workspace.timers_tab(ui, self.snap),
            Tab::Messages => self.workspace.messages_tab(ui, self.snap),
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

    /// Its icon in the filter pill; All is a word.
    fn symbol(self) -> Option<crate::symbols::Sym> {
        use crate::symbols::Sym;
        Some(match self {
            Self::All => return None,
            Self::Text => Sym::Text,
            Self::Image => Sym::Image,
            Self::Video => Sym::Video,
            Self::Audio => Sym::Audio,
            Self::Slideshow => Sym::Slideshow,
            Self::Colour => Sym::Colour,
            Self::Timer => Sym::Timer,
            Self::Inputs => Sym::Camera,
        })
    }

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
                .stroke(Stroke::new(1.0, palette::accent()))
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
        .hline(row.rect.x_range(), y, Stroke::new(2.0, palette::accent()));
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
            Self::Image => &phos_media::slides::IMAGE_EXTENSIONS,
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
                playback: phos_core::model::Playback::default(),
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
    phos_media::slides::natural_cmp(&a.to_lowercase(), &b.to_lowercase())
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
pub(super) fn timers_by_name(project: &Project) -> Vec<&phos_core::model::TimerDef> {
    let mut timers: Vec<_> = project.timers.values().collect();
    timers.sort_by(|a, b| by_name(&a.name, &b.name));
    timers
}

/// Reads a picture's shape (width and height, or the same proportions)
/// for placing it (FB-44); the media side does it.
pub(crate) trait ShapeReader: Send + Sync {
    fn shape(&self, kind: &SourceKind) -> Option<[u32; 2]>;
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
    let heading = ui.label(crate::kit::caption(title));
    ui.add_space(2.0);
    heading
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
        .add_filter(t("kind-image"), &phos_media::slides::IMAGE_EXTENSIONS)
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
        .any(|s| project.mode_of(s) == phos_core::model::Mode::Studio)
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
    phos_core::props::keys::TEXT_URL,
    phos_core::props::keys::TEXT_URL_PATH,
    phos_core::props::keys::TEXT_URL_EVERY,
];

/// An editor for one property value, its text or number field `width`
/// points wide; returns the new value when changed.
pub(super) fn prop_editor_wide(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &PropValue,
    width: f32,
) -> Option<PropValue> {
    match value {
        PropValue::Bool(b) => {
            let mut b = *b;
            ui.checkbox(&mut b, "")
                .changed()
                .then_some(PropValue::Bool(b))
        }
        PropValue::Number(n) => {
            let decimals = if n.fract() == 0.0 { 0 } else { 2 };
            let num = crate::kit::Num::whole(-1.0e9, 1.0e9).decimals(decimals);
            crate::kit::number(ui, id, *n, &num, width.min(90.0)).map(PropValue::Number)
        }
        PropValue::Color(c) => {
            let mut color = to_color32(*c);
            ui.color_edit_button_srgba(&mut color).changed().then(|| {
                let [r, g, b, a] = color.to_srgba_unmultiplied();
                PropValue::Color(Rgba { r, g, b, a })
            })
        }
        // FB-38: a text can be emptied (then nothing shows).
        PropValue::Text(text) => text_field_wide(ui, id, text, true, width).map(PropValue::Text),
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
    let focused = ui.memory(|m| m.has_focus(id));
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .frame(crate::kit::field_frame(focused))
            .desired_width(width - 12.0),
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
    status: Option<&str>,
    (height, fill): (f32, bool),
) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    // FB-58: everything sits inside the border, its round corners included
    // (half a point under it, so no seam shows).
    let inner = rect.shrink(MONITOR_BORDER - 0.5);
    let painter = ui.painter_at(inner);
    ui.painter()
        .rect_filled(rect, MONITOR_RADIUS, Color32::BLACK);
    // FB-53: every monitor is as tall as the others; the canvas fits in it,
    // or with Fill covers it and its sides are cut.
    let (cw, ch) = (
        screen.canvas.width.max(1) as f32,
        screen.canvas.height.max(1) as f32,
    );
    let scale = if fill {
        (inner.width() / cw).max(inner.height() / ch)
    } else {
        (inner.width() / cw).min(inner.height() / ch)
    };
    let image = egui::Rect::from_center_size(inner.center(), vec2(cw * scale, ch * scale));
    // FB-58: a faint checkerboard in the bars beside the screen, so a black
    // screen shows where it ends.
    bars_checker(ui.ctx(), &painter, inner);
    let visible = image.intersect(inner);
    let corners = touching_corners(visible, inner, MONITOR_RADIUS - MONITOR_BORDER + 0.5);
    if let Some(texture) = canvas {
        let uv = egui::Rect::from_min_max(
            ((visible.min - image.min) / image.size()).to_pos2(),
            ((visible.max - image.min) / image.size()).to_pos2(),
        );
        painter.add(
            egui::epaint::RectShape::filled(visible, corners, Color32::WHITE)
                .with_texture(texture, uv),
        );
    } else if let Some(instance) = scene.and_then(|s| screen.instances.get(&s)) {
        painter.rect_filled(visible, corners, Color32::BLACK);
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
                image.min + vec2(x * scale, y * scale),
                vec2(width * scale, height * scale),
            );
            let props = project.effective_props(item);
            let alpha = (item.opacity * 255.0) as u8;
            match &source.kind {
                SourceKind::Color => {
                    if let Some(PropValue::Color(c)) = props.get(phos_core::props::keys::COLOR) {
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
                    let text = match props.get(phos_core::props::keys::TEXT) {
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
    ui.painter().rect_stroke(
        rect,
        MONITOR_RADIUS,
        Stroke::new(MONITOR_BORDER, border),
        StrokeKind::Inside,
    );
    // FB-53: a small pill with the scene's name; its colour says Live or
    // Preview.
    let name = match status {
        Some(status) => status.to_owned(),
        None => scene
            .and_then(|s| project.scene(s))
            .map_or_else(|| t("nothing").to_owned(), |s| s.name.clone()),
    };
    crate::kit::pill(
        &painter,
        rect.min + vec2(6.0, 6.0),
        &name,
        "",
        border.gamma_multiply(0.9),
    );
    if scene.is_some() {
        response.on_hover_text(t("edit-canvas-hint"))
    } else {
        response
    }
}

/// A name with two arrows at its right (FB-57): the arrows step to the
/// item before or after `current` in `list`, greyed at either end.
/// Returns the item stepped to.
fn stepper<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    list: &[(T, &str)],
    current: T,
    arrows: [Sym; 2],
    hints: [&str; 2],
) -> Option<T> {
    let index = list.iter().position(|(id, _)| *id == current)?;
    let mut to = None;
    ui.horizontal(|ui| {
        ui.set_min_height(crate::theme::CONTROL_HEIGHT);
        ui.spacing_mut().item_spacing.x = 2.0;
        let look = IconLook {
            size: vec2(22.0, 22.0),
            ..IconLook::default()
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let next = IconLook {
                enabled: index + 1 < list.len(),
                ..look
            };
            if kit::icon_button_with(ui, arrows[1], hints[1], next).clicked() {
                to = list.get(index + 1).map(|(id, _)| *id);
            }
            let previous = IconLook {
                enabled: index > 0,
                ..look
            };
            if kit::icon_button_with(ui, arrows[0], hints[0], previous).clicked() {
                to = index
                    .checked_sub(1)
                    .and_then(|i| list.get(i))
                    .map(|(id, _)| *id);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(RichText::new(list[index].1).font(fonts::semibold(13.0)))
                        .truncate(),
                );
            });
        });
    });
    to
}

/// A monitor's border: its width and its corner radius.
const MONITOR_BORDER: f32 = 2.0;
const MONITOR_RADIUS: f32 = 6.0;

/// Rounded corners for the part of the picture that is shown: round where
/// it reaches a corner of the monitor, square where it stops short of it.
fn touching_corners(visible: egui::Rect, inner: egui::Rect, radius: f32) -> CornerRadius {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let (left, right) = (
        near(visible.left(), inner.left()),
        near(visible.right(), inner.right()),
    );
    let (top, bottom) = (
        near(visible.top(), inner.top()),
        near(visible.bottom(), inner.bottom()),
    );
    let r = |on: bool| if on { radius.round() as u8 } else { 0 };
    CornerRadius {
        nw: r(left && top),
        ne: r(right && top),
        sw: r(left && bottom),
        se: r(right && bottom),
    }
}

/// The faint checkerboard behind a monitor's picture (FB-58): it shows in
/// the bars when the screen's shape differs from the monitor's.
fn bars_checker(ctx: &egui::Context, painter: &egui::Painter, inner: egui::Rect) {
    const CELL: f32 = 6.0;
    let id = egui::Id::unique("monitor-bars-checker");
    let texture = ctx
        .data_mut(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let (dark, light) = (
                Color32::from_rgb(0x0c, 0x0c, 0x0d),
                Color32::from_rgb(0x15, 0x15, 0x17),
            );
            let image = egui::ColorImage::new([2, 2], vec![dark, light, light, dark]);
            let handle = ctx.load_texture(
                "monitor-bars-checker",
                image,
                egui::TextureOptions::NEAREST_REPEAT,
            );
            ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
            handle
        });
    let uv = egui::Rect::from_min_size(egui::Pos2::ZERO, inner.size() / (2.0 * CELL));
    let radius = (MONITOR_RADIUS - MONITOR_BORDER + 0.5).round() as u8;
    painter.add(
        egui::epaint::RectShape::filled(inner, radius, Color32::WHITE)
            .with_texture(texture.id(), uv),
    );
}

/// The slim Transition bar of an unlinked Studio screen (FB-53), between
/// its Live and Preview monitors.
fn transition_bar(ui: &mut egui::Ui) -> egui::Response {
    ui.add_space(3.0);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        palette::mix(palette::BG_HOVER, Color32::WHITE, 0.1)
    } else if response.hovered() {
        palette::BG_HOVER
    } else {
        palette::BG_RAISED
    };
    ui.painter().rect_filled(rect, 5.0, fill);
    let colour = if response.hovered() {
        Color32::WHITE
    } else {
        palette::TEXT_DIM
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        t("transition").to_uppercase(),
        fonts::semibold(9.5),
        colour,
    );
    ui.add_space(3.0);
    response
        .on_hover_text(t("transition-screen-hint"))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "Update to <version>": the toolbar's (and the start screen's) way to
/// the update dialog (FB-55).
pub(crate) fn update_badge(ui: &mut egui::Ui, version: &str) -> egui::Response {
    let badge = egui::Button::new(
        RichText::new(tf("update-badge", &[("version", &version)]))
            .color(palette::accent())
            .small(),
    )
    .fill(palette::accent_bg());
    ui.add(badge)
}

#[cfg(test)]
mod tests {
    use super::{Workspace, WorkspacePrefs, drop_index};
    use phos_core::ids::ItemId;
    use phos_core::ids::SourceId;
    use phos_core::{Command, Engine, EngineConfig, Origin};
    use phos_render::thread::EditTarget;

    /// A workspace on an engine with one screen, one scene and a text layer.
    fn workspace() -> (Engine, Workspace, ItemId) {
        let engine = Engine::start(
            phos_core::model::Project::default(),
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
        use phos_core::model::SourceKind;
        use phos_core::props::{PropValue, keys};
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
        let squashed = phos_core::model::Transform {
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
        use phos_core::model::{Source, SourceKind};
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
            .pick_layers(EditTarget::Scene(screen, scene), vec![boxed, title]);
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
            workspace.picks.layers_in(EditTarget::Scene(screen, scene)),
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
        let dir = std::env::temp_dir().join(format!("phos-dropped-{}", std::process::id()));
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
            Some(phos_core::model::SourceKind::Slideshow(show))
                if show.folders().eq([folder.as_path()])
        ));
        assert_eq!(
            workspace
                .picks
                .layers_in(EditTarget::Scene(screen, scene))
                .len(),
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

    /// FB-60: a missing file ignored on this Mac doesn't open the Missing
    /// files window; another missing file still does, listed alone.
    #[test]
    fn ignored_missing_files_keep_the_window_closed() {
        let (engine, mut workspace, _) = workspace();
        let h = engine.handle();
        let weekly = std::path::PathBuf::from("/nowhere/phos-fb-60/Weekly/week-50.mp4");
        let logo = std::path::PathBuf::from("/nowhere/phos-fb-60/Logos/logo.png");
        let add = |name: &str, path: &std::path::Path| {
            let command: Command = serde_json::from_value(serde_json::json!({
                "type": "source.create", "name": name,
                "kind": {"type": "image", "path": path}
            }))
            .unwrap();
            h.execute(command, Origin::Ui).unwrap();
        };
        add("Weekly", &weekly);
        workspace.check_missing_files();
        let listed = |w: &Workspace| -> Option<Vec<std::path::PathBuf>> {
            w.missing_files
                .as_ref()
                .map(|m| m.iter().map(|m| m.path.clone()).collect())
        };
        assert_eq!(listed(&workspace), Some(vec![weekly.clone()]));
        workspace.prefs.ignored_missing.insert(weekly);
        workspace.check_missing_files();
        assert_eq!(listed(&workspace), None, "only an ignored file: no window");
        add("Logo", &logo);
        workspace.check_missing_files();
        assert_eq!(listed(&workspace), Some(vec![logo]));
    }

    /// FB-55: a layout saved with the Media tab and Timers & Messages
    /// loses Media and gets Messages right after Timers.
    #[test]
    fn saved_layouts_lose_media_and_get_messages() {
        use super::Tab;
        let mut prefs = WorkspacePrefs {
            dock: egui_dock::DockState::new(vec![
                Tab::Elements,
                Tab::Media,
                Tab::Timers,
                Tab::Audio,
            ]),
            ..WorkspacePrefs::default()
        };
        prefs.upgrade_dock();
        let tabs: Vec<Tab> = prefs.dock.iter_all_tabs().map(|(_, t)| *t).collect();
        assert_eq!(
            tabs,
            [
                Tab::Elements,
                Tab::Timers,
                Tab::Messages,
                Tab::Audio,
                Tab::Themes
            ]
        );
        // Upgrading again changes nothing.
        prefs.upgrade_dock();
        assert_eq!(prefs.dock.iter_all_tabs().count(), 5);
    }

    /// FB-57: the canvas editor steps to the next screen (same scene) and
    /// the next scene (same screen), keeping Snap; Edit Slideshow opened
    /// from it comes back to it.
    #[test]
    fn the_canvas_editor_steps_and_comes_back() {
        let (engine, mut workspace, _) = workspace();
        let h = engine.handle();
        for json in [
            r#"{"type":"screen.create","name":"Stage"}"#,
            r#"{"type":"scene.create","name":"Sermon"}"#,
        ] {
            let command: Command = serde_json::from_str(json).unwrap();
            h.execute(command, Origin::Ui).unwrap();
        }
        let project = h.snapshot().project.clone();
        let (wall, stage) = (project.screens[0].id, project.screens[1].id);
        let (welcome, sermon) = (project.scenes[0].id, project.scenes[1].id);
        workspace.open_editor(wall, welcome);
        if let Some(editor) = &mut workspace.canvas_editor {
            editor.snapping = false;
        }
        workspace.step_editor(stage, welcome);
        assert_eq!(
            workspace.editor_target(),
            Some(EditTarget::Scene(stage, welcome))
        );
        assert!(
            workspace
                .canvas_editor
                .as_ref()
                .is_some_and(|e| !e.snapping)
        );
        workspace.step_editor(stage, sermon);
        assert_eq!(
            workspace.editor_target(),
            Some(EditTarget::Scene(stage, sermon))
        );
        // Edit Slideshow from this canvas, then Done: back on it.
        let show: Command = serde_json::from_str(
            r#"{"type":"source.create","name":"Show","kind":{"type":"slideshow"}}"#,
        )
        .unwrap();
        let source = h
            .execute(show, Origin::Ui)
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        let slide = phos_core::ids::SlideId::new();
        workspace.open_slide_editor(source, slide);
        assert_eq!(
            workspace.editor_target(),
            Some(EditTarget::Slide(source, slide))
        );
        workspace.close_slide_editor();
        assert_eq!(
            workspace.editor_target(),
            Some(EditTarget::Scene(stage, sermon))
        );
        // Opened from the screens, Done closes it.
        workspace.canvas_editor = None;
        workspace.open_slide_editor(source, slide);
        workspace.close_slide_editor();
        assert_eq!(workspace.editor_target(), None);
    }

    /// FB-62: layers go from a scene onto a slide and back with ⌘C and ⌘V,
    /// several together, and their format with ⌥⌘C and ⌥⌘V. FB-63: ⌘F and
    /// ⌘D work there too.
    #[test]
    fn slide_layers_copy_paste_and_arrange_with_the_keyboard() {
        use phos_core::model::{SourceKind, Transform};
        let (_engine, mut workspace, title) = workspace();
        let h = workspace.engine().clone();
        let run = |json: &str| {
            let command: Command = serde_json::from_str(json).unwrap();
            h.execute(command, Origin::Ui).unwrap().created.unwrap()
        };
        let source: SourceId =
            run(r#"{"type":"source.create","name":"Show","kind":{"type":"slideshow"}}"#)
                .parse()
                .unwrap();
        let slide: phos_core::ids::SlideId =
            run(r#"{"type":"slideshow.slide_add","source":"Show"}"#)
                .parse()
                .unwrap();
        let on_slide = || {
            let snap = h.snapshot();
            let SourceKind::Slideshow(show) = &snap.project.sources[&source].kind else {
                panic!("not a slideshow");
            };
            (show.size, show.slide(slide).unwrap().items().to_vec())
        };
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let copied = |w: &Workspace| egui::Event::Paste(w.copied.as_ref().unwrap().1.clone());
        let ctx = context();
        let command = egui::Modifiers::COMMAND;
        let format = command | egui::Modifiers::ALT;

        // A layer that doesn't fill the screen yet.
        let mut update = super::item_update(title, |_| {});
        if let Command::ItemUpdate { transform, .. } = &mut update {
            *transform = Some(Transform {
                width: 500.0,
                height: 100.0,
                ..h.snapshot().project.item(title).unwrap().2.transform
            });
        }
        h.execute(update, Origin::Ui).unwrap();

        // From the scene onto the slide, twice.
        workspace.selected_item = Some(title);
        frame(&ctx, &mut workspace, 0, Vec::new());
        frame(&ctx, &mut workspace, 1, vec![egui::Event::Copy]);
        workspace.open_slide_editor(source, slide);
        let paste = copied(&workspace);
        frame(&ctx, &mut workspace, 2, vec![paste.clone()]);
        frame(&ctx, &mut workspace, 3, vec![paste]);
        let (size, items) = on_slide();
        assert_eq!(items.len(), 2);
        let element = h.snapshot().project.item(title).unwrap().2.source;
        assert!(items.iter().all(|i| i.source == element), "the same one");
        assert_eq!(workspace.selected_item, Some(items[1].id));

        // Full screen on one, then its format onto the other.
        frame(&ctx, &mut workspace, 4, vec![key(egui::Key::F, command)]);
        assert_eq!(on_slide().1[1].transform, Transform::fill(size));
        assert_ne!(on_slide().1[0].transform, Transform::fill(size));
        frame(&ctx, &mut workspace, 5, vec![key(egui::Key::C, format)]);
        workspace.selected_item = Some(items[0].id);
        frame(&ctx, &mut workspace, 6, vec![key(egui::Key::V, format)]);
        assert_eq!(on_slide().1[0].transform, Transform::fill(size));

        // A small layer in the corner, centred; a locked one stays.
        let small = Transform {
            width: 200.0,
            height: 100.0,
            ..Transform::fill(size)
        };
        let set = |change: fn(&mut Command, Transform)| {
            let mut update = super::item_update(items[0].id, |_| {});
            change(&mut update, small);
            h.execute(update, Origin::Ui).unwrap();
        };
        set(|u, small| {
            if let Command::ItemUpdate {
                transform, locked, ..
            } = u
            {
                *transform = Some(small);
                *locked = Some(true);
            }
        });
        frame(&ctx, &mut workspace, 7, vec![key(egui::Key::D, command)]);
        assert_eq!(on_slide().1[0].transform, small, "locked");
        set(|u, _| {
            if let Command::ItemUpdate { locked, .. } = u {
                *locked = Some(false);
            }
        });
        frame(&ctx, &mut workspace, 8, vec![key(egui::Key::D, command)]);
        let centred = on_slide().1[0].transform;
        assert_eq!(centred.x * 2.0 + centred.width, size.width as f32);
        assert_eq!(centred.y * 2.0 + centred.height, size.height as f32);

        // Both back into the scene, as one undo step.
        let of = EditTarget::Slide(source, slide);
        workspace
            .picks
            .pick_layers(of, items.iter().map(|i| i.id).collect());
        frame(&ctx, &mut workspace, 9, vec![egui::Event::Copy]);
        workspace.close_slide_editor();
        let snap = h.snapshot();
        let (screen, scene, _) = snap.project.item(title).unwrap();
        let count = || {
            let snap = h.snapshot();
            snap.project.screen(screen).unwrap().instances[&scene]
                .items
                .len()
        };
        let before = count();
        workspace.active_screen = Some(screen);
        workspace.paste_into(EditTarget::Scene(screen, scene), false);
        assert_eq!(count(), before + 2);
        h.execute(Command::Undo, Origin::Ui).unwrap();
        assert_eq!(count(), before);

        // A slideshow layer doesn't go on a slide: it says so.
        let show_layer: ItemId =
            run(r#"{"type":"item.add","screen":"Wall","scene":"Welcome","source":"Show"}"#)
                .parse()
                .unwrap();
        workspace.copied = Some((vec![show_layer], "Show".into()));
        workspace.paste_into(of, false);
        assert_eq!(on_slide().1.len(), 2);
        assert!(workspace.notice.is_some());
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
