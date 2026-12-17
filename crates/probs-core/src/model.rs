//! The document: what a `.probs` file holds (ARCHITECTURE §4, ADR-009).
//!
//! Live state (what is on program and preview) is separate, in [`crate::live`].
//! The physical output bindings of a screen (display, DeckLink, NDI) are stored
//! per Mac in the app settings, keyed by screen id, so a project opened on
//! another Mac does not fight over devices.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{
    EntryId, ItemId, MessageId, SceneId, ScreenId, SectionId, SlideId, SongId, SourceId, ThemeId,
    TimerId,
};
use crate::props::{PropValue, PropertyBag, Rgba, keys};

/// The project file format version. Bump it with a migration in
/// [`crate::persist`] whenever a saved file would read differently.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    pub schema_version: u32,
    /// In column order.
    pub screens: Vec<Screen>,
    /// The global, ordered scene list. Every screen has an instance of each.
    /// Kept grouped by section: scenes without one first, then each
    /// section's scenes in section order ([`Project::order_scenes`]).
    pub scenes: Vec<SceneDef>,
    /// Header rows of the scene list, in order, shared by every screen
    /// (FB-08).
    #[serde(default)]
    pub sections: Vec<SceneSection>,
    /// Reusable elements, in library order.
    pub sources: IndexMap<SourceId, Source>,
    pub timers: IndexMap<TimerId, TimerDef>,
    pub messages: IndexMap<MessageId, StageMessage>,
    pub settings: ProjectSettings,
    /// The service's songs and Bible passages, in order (FB-13).
    #[serde(default)]
    pub playlists: Playlists,
    /// The themes besides the default one, in menu order (FB-20).
    #[serde(default)]
    pub themes: Vec<Theme>,
    /// The media folder of the Mac that saved the file (FB-42): opening it
    /// on a Mac with another media folder moves the paths under this one
    /// there ([`crate::persist::load_on_this_mac`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_folder: Option<PathBuf>,
}

/// A theme (FB-20): a named look, such as "Sermon". Image, video and
/// slideshow elements can have a file for it
/// ([`Source::theme_files`]); while it is on air they show that file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Theme {
    pub id: ThemeId,
    pub name: String,
}

/// Something a scene does when it goes on air (FB-20).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SceneAction {
    /// Puts a theme on air ([`ThemeId::DEFAULT`]: the default one).
    SetTheme { theme: ThemeId },
    /// Starts, stops, resets or sets a timer (`seconds` for `set`).
    Timer {
        timer: TimerId,
        op: TimerOp,
        #[serde(default)]
        seconds: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimerOp {
    Start,
    Stop,
    Reset,
    Set,
}

/// The project's two playlists (FB-13). Songs stay in the Mac's library;
/// an entry names one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Playlists {
    #[serde(default)]
    pub songs: Vec<SongEntry>,
    #[serde(default)]
    pub passages: Vec<PassageEntry>,
}

/// A song in the song playlist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SongEntry {
    pub id: EntryId,
    pub song: SongId,
    /// The title when it was added: shown when the song is not in this
    /// Mac's library, and used to find it there by title.
    pub title: String,
    /// The arrangement it is sung in; none: the song's own.
    #[serde(default)]
    pub arrangement: Option<String>,
}

/// A Bible passage in the Bible playlist, read in the translation in use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PassageEntry {
    pub id: EntryId,
    /// Language-neutral ("JHN 3:16-20"), so any translation reads it.
    pub reference: String,
    /// As it read when it was added ("Johannes 3:16-20").
    pub title: String,
    /// Its own translation (abbreviation); none: the one in Bible Settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
}

/// Which playlist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistKind {
    #[default]
    Songs,
    Passages,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            screens: Vec::new(),
            scenes: Vec::new(),
            sections: Vec::new(),
            sources: IndexMap::new(),
            timers: IndexMap::new(),
            messages: IndexMap::new(),
            settings: ProjectSettings::default(),
            playlists: Playlists::default(),
            themes: Vec::new(),
            media_folder: None,
        }
    }
}

impl Project {
    /// A new project to start from: one 1080p screen and one scene.
    pub fn starter() -> Self {
        let mut project = Self::default();
        let scene = SceneDef::new("Scene 1");
        let mut screen = Screen::new("Screen 1", Size::HD_1080, FrameRate::Fps50);
        screen.instances.insert(scene.id, SceneInstance::default());
        project.scenes.push(scene);
        project.screens.push(screen);
        project.tidy();
        project
    }

    pub fn screen(&self, id: ScreenId) -> Option<&Screen> {
        self.screens.iter().find(|s| s.id == id)
    }

    pub fn screen_mut(&mut self, id: ScreenId) -> Option<&mut Screen> {
        self.screens.iter_mut().find(|s| s.id == id)
    }

    pub fn scene(&self, id: SceneId) -> Option<&SceneDef> {
        self.scenes.iter().find(|s| s.id == id)
    }

    pub fn theme(&self, id: ThemeId) -> Option<&Theme> {
        self.themes.iter().find(|t| t.id == id)
    }

    /// The theme a scene shows in: the one it puts on air, else `on_air`.
    /// A cued scene shows in Preview as it will look after the take.
    pub fn theme_of(&self, scene: Option<SceneId>, on_air: ThemeId) -> ThemeId {
        scene
            .and_then(|s| self.scene(s))
            .and_then(SceneDef::sets_theme)
            .filter(|t| t.is_default() || self.theme(*t).is_some())
            .unwrap_or(on_air)
    }

    pub fn section(&self, id: SectionId) -> Option<&SceneSection> {
        self.sections.iter().find(|s| s.id == id)
    }

    /// The scenes of a section in order (`None`: the scenes above the first
    /// header).
    pub fn scenes_in(&self, section: Option<SectionId>) -> impl Iterator<Item = &SceneDef> {
        self.scenes.iter().filter(move |s| s.section == section)
    }

    /// Keeps the scene list grouped: scenes without a section first, then
    /// each section's scenes in section order, each group in its own order.
    /// A scene whose section is gone has none.
    pub fn order_scenes(&mut self) {
        let rank = |sections: &[SceneSection], id: SectionId| {
            sections.iter().position(|s| s.id == id).map(|i| i + 1)
        };
        for scene in &mut self.scenes {
            if let Some(id) = scene.section
                && rank(&self.sections, id).is_none()
            {
                scene.section = None;
            }
        }
        let sections = &self.sections;
        self.scenes
            .sort_by_key(|s| s.section.and_then(|id| rank(sections, id)).unwrap_or(0));
    }

    /// The built-in element of a kind such as Bible verse (FB-09), if it
    /// exists yet.
    pub fn builtin(&self, kind: &SourceKind) -> Option<SourceId> {
        self.sources
            .values()
            .find(|s| s.kind.same_kind(kind))
            .map(|s| s.id)
    }

    /// Repairs what older files or versions may hold: more than one of a
    /// built-in element (merged into the first, each placement keeping its
    /// look) and a scene list out of section order. Run on every project
    /// that is loaded or started.
    pub fn tidy(&mut self) {
        self.merge_builtins();
        self.add_builtins();
        self.order_scenes();
        // Themes no longer change slideshows (FB-10): a folder per theme
        // from before is dropped.
        for source in self.sources.values_mut() {
            if !source.kind.themeable() {
                source.theme_files.clear();
            }
        }
        // Folder and images slides become a slide per image (Samuel's
        // slideshow feedback, 2026-12-16).
        crate::slideshow::settle(self);
        crate::slideshow::refresh_slide_images(self);
        crate::slideshow::drop_unused_slide_images(self);
    }

    /// Every built-in element exists from the start (FB-35), so the library
    /// lists them; none can be made, copied or deleted.
    fn add_builtins(&mut self) {
        for kind in SourceKind::builtins() {
            if self.builtin(&kind).is_none() {
                let source = Source::new(kind.label(), kind);
                self.sources.insert(source.id, source);
            }
        }
    }

    fn merge_builtins(&mut self) {
        let mut kept: Vec<(SourceKind, SourceId)> = Vec::new();
        let mut merges = Vec::new();
        for source in self.sources.values().filter(|s| s.kind.is_builtin()) {
            match kept.iter().find(|(kind, _)| kind.same_kind(&source.kind)) {
                Some((_, keep)) => merges.push((source.id, *keep)),
                None => kept.push((source.kind.clone(), source.id)),
            }
        }
        for (duplicate, keep) in merges {
            let Some(old) = self.sources.shift_remove(&duplicate) else {
                continue;
            };
            let defaults = self
                .sources
                .get(&keep)
                .map(|s| s.props.clone())
                .unwrap_or_default();
            let items = self
                .screens
                .iter_mut()
                .flat_map(|s| s.instances.values_mut())
                .flat_map(|i| i.items.iter_mut())
                .filter(|i| i.source == duplicate);
            for item in items {
                item.source = keep;
                // What the duplicate's own defaults gave this placement
                // becomes an override, so it looks the same.
                for (key, value) in &old.props.0 {
                    if defaults.get(key) != Some(value) && !item.overrides.contains(key) {
                        item.overrides.set(key.clone(), value.clone());
                    }
                }
            }
        }
    }

    /// The item with `id`, and the screen and scene it is in.
    pub fn item(&self, id: ItemId) -> Option<(ScreenId, SceneId, &SceneItem)> {
        self.screens.iter().find_map(|screen| {
            screen.instances.iter().find_map(|(scene, instance)| {
                instance
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .map(|item| (screen.id, *scene, item))
            })
        })
    }

    pub fn item_mut(&mut self, id: ItemId) -> Option<&mut SceneItem> {
        let list = self.item_list_mut(id)?;
        list.iter_mut().find(|i| i.id == id)
    }

    /// A layer, in a scene or on a slide, with the size of its canvas.
    pub fn item_canvas(&self, id: ItemId) -> Option<(Size, &SceneItem)> {
        if let Some((screen, _, item)) = self.item(id) {
            return Some((self.screen(screen)?.canvas, item));
        }
        let (show, _, item) = self.slide_item(id)?;
        match &self.sources.get(&show)?.kind {
            SourceKind::Slideshow(show) => Some((show.size, item)),
            _ => None,
        }
    }

    /// A layer of a designed slide (FB-10): its slideshow, slide and item.
    pub fn slide_item(&self, id: ItemId) -> Option<(SourceId, SlideId, &SceneItem)> {
        self.sources.values().find_map(|source| match &source.kind {
            SourceKind::Slideshow(show) => show.slides.iter().find_map(|slide| {
                slide
                    .items()
                    .iter()
                    .find(|i| i.id == id)
                    .map(|item| (source.id, slide.id, item))
            }),
            _ => None,
        })
    }

    /// Every element placed somewhere: a layer in a scene on any screen, or
    /// on a slide of a slideshow. The others are greyed in Elements (FB-55).
    pub fn used_sources(&self) -> BTreeSet<SourceId> {
        let scenes = self
            .screens
            .iter()
            .flat_map(|screen| screen.instances.values())
            .flat_map(|instance| instance.items.iter());
        let slides = self.sources.values().flat_map(|source| match &source.kind {
            SourceKind::Slideshow(show) => show
                .slides
                .iter()
                .flat_map(|slide| slide.items().iter())
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        });
        scenes.chain(slides).map(|item| item.source).collect()
    }

    /// The layers `id` is one of: a scene's on a screen, or a designed
    /// slide's (FB-10).
    pub fn item_list_mut(&mut self, id: ItemId) -> Option<&mut Vec<SceneItem>> {
        let in_scene = self.screens.iter().any(|screen| {
            screen
                .instances
                .values()
                .any(|instance| instance.items.iter().any(|i| i.id == id))
        });
        if in_scene {
            return self.screens.iter_mut().find_map(|screen| {
                screen
                    .instances
                    .values_mut()
                    .map(|instance| &mut instance.items)
                    .find(|items| items.iter().any(|i| i.id == id))
            });
        }
        self.sources
            .values_mut()
            .find_map(|source| match &mut source.kind {
                SourceKind::Slideshow(show) => {
                    show.slides
                        .iter_mut()
                        .find_map(|slide| match &mut slide.content {
                            crate::slideshow::SlideContent::Designed { items }
                                if items.iter().any(|i| i.id == id) =>
                            {
                                Some(items)
                            }
                            _ => None,
                        })
                }
                _ => None,
            })
    }

    /// The effective properties of an item: its source's defaults with the
    /// item's overrides on top.
    pub fn effective_props(&self, item: &SceneItem) -> PropertyBag {
        match self.sources.get(&item.source) {
            Some(source) => source.props.merged(&item.overrides),
            None => item.overrides.clone(),
        }
    }

    /// The mode a screen runs in: its override, else the project's.
    /// The transition a screen uses: its own, else the project's.
    pub fn transition_of(&self, screen: &Screen) -> TransitionSpec {
        screen
            .transition
            .unwrap_or(self.settings.default_transition)
    }

    pub fn mode_of(&self, screen: &Screen) -> Mode {
        match screen.mode {
            ModeOverride::Inherit => self.settings.mode,
            ModeOverride::Studio => Mode::Studio,
            ModeOverride::Direct => Mode::Direct,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub const HD_1080: Self = Self {
        width: 1920,
        height: 1080,
    };
}

/// Canvas frame rates. All outputs of a screen run at its rate (ADR-011).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum FrameRate {
    #[serde(rename = "25")]
    Fps25,
    #[serde(rename = "29.97")]
    Fps29_97,
    #[serde(rename = "30")]
    Fps30,
    #[default]
    #[serde(rename = "50")]
    Fps50,
    #[serde(rename = "59.94")]
    Fps59_94,
    #[serde(rename = "60")]
    Fps60,
}

impl FrameRate {
    pub const ALL: [Self; 6] = [
        Self::Fps25,
        Self::Fps29_97,
        Self::Fps30,
        Self::Fps50,
        Self::Fps59_94,
        Self::Fps60,
    ];

    /// The rate as a fraction, for outputs that need it exact (NDI).
    pub fn ratio(self) -> (i32, i32) {
        match self {
            Self::Fps25 => (25, 1),
            Self::Fps29_97 => (30_000, 1001),
            Self::Fps30 => (30, 1),
            Self::Fps50 => (50, 1),
            Self::Fps59_94 => (60_000, 1001),
            Self::Fps60 => (60, 1),
        }
    }

    pub fn as_f64(self) -> f64 {
        match self {
            Self::Fps25 => 25.0,
            Self::Fps29_97 => 30_000.0 / 1001.0,
            Self::Fps30 => 30.0,
            Self::Fps50 => 50.0,
            Self::Fps59_94 => 60_000.0 / 1001.0,
            Self::Fps60 => 60.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fps25 => "25",
            Self::Fps29_97 => "29.97",
            Self::Fps30 => "30",
            Self::Fps50 => "50",
            Self::Fps59_94 => "59.94",
            Self::Fps60 => "60",
        }
    }
}

/// Studio: scenes are cued to preview and taken to program. Direct: a scene
/// goes to program at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Studio,
    Direct,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModeOverride {
    #[default]
    Inherit,
    Studio,
    Direct,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Cut,
    #[default]
    Fade,
    /// Fade to a colour, then from it to the new scene.
    Dip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TransitionSpec {
    pub kind: TransitionKind,
    pub duration_ms: u32,
    /// The colour of a dip.
    #[serde(default = "black")]
    pub color: Rgba,
}

fn black() -> Rgba {
    Rgba::BLACK
}

impl Default for TransitionSpec {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Fade,
            duration_ms: 500,
            color: Rgba::BLACK,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectSettings {
    /// The mode of every screen without its own override.
    pub mode: Mode,
    pub default_transition: TransitionSpec,
}

/// An output canvas. With no output bound on this Mac it is a placeholder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Screen {
    pub id: ScreenId,
    pub name: String,
    pub canvas: Size,
    pub fps: FrameRate,
    #[serde(default)]
    pub mode: ModeOverride,
    /// Linked screens follow scene switches together ("Transition All").
    pub linked: bool,
    /// `None`: the project's default transition.
    #[serde(default)]
    pub transition: Option<TransitionSpec>,
    /// This screen's instance of every scene.
    pub instances: BTreeMap<SceneId, SceneInstance>,
    /// The image element "Clear to logo" shows on this screen.
    #[serde(default)]
    pub logo: Option<SourceId>,
    /// The screen's audio bus: the sound of its videos and audio elements.
    #[serde(default)]
    pub audio: ScreenAudio,
}

/// A screen's audio bus (ARCHITECTURE §9): what its audio outputs play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenAudio {
    /// Gain in dB (0: as recorded).
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub muted: bool,
}

impl ScreenAudio {
    /// The linear gain to multiply samples by (0 when muted).
    pub fn linear(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            10f32.powf(self.gain_db.clamp(-96.0, 24.0) / 20.0)
        }
    }
}

impl Screen {
    pub fn new(name: impl Into<String>, canvas: Size, fps: FrameRate) -> Self {
        Self {
            id: ScreenId::new(),
            name: name.into(),
            canvas,
            fps,
            mode: ModeOverride::Inherit,
            linked: true,
            transition: None,
            instances: BTreeMap::new(),
            logo: None,
            audio: ScreenAudio::default(),
        }
    }

    /// Whether this screen ignores `scene` (excluded, or no instance).
    pub fn excludes(&self, scene: SceneId) -> bool {
        self.instances.get(&scene).is_none_or(|i| i.excluded)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneDef {
    pub id: SceneId,
    pub name: String,
    #[serde(default)]
    pub color: Option<Rgba>,
    /// A keyboard shortcut such as "F1"; handled by the app.
    #[serde(default)]
    pub hotkey: Option<String>,
    /// The section it is in (`None`: above the first header).
    #[serde(default)]
    pub section: Option<SectionId>,
    /// What it does when it goes on air (FB-20), in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<SceneAction>,
}

impl SceneDef {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: SceneId::new(),
            name: name.into(),
            color: None,
            hotkey: None,
            section: None,
            actions: Vec::new(),
        }
    }

    /// The theme this scene puts on air, if one of its actions sets one
    /// (the last, if several do).
    pub fn sets_theme(&self) -> Option<ThemeId> {
        self.actions.iter().rev().find_map(|a| match a {
            SceneAction::SetTheme { theme } => Some(*theme),
            SceneAction::Timer { .. } => None,
        })
    }
}

/// A header row in the scene list (FB-08). The scenes below it, up to the
/// next header, are in it. Shared by every screen, collapsed state included.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneSection {
    pub id: SectionId,
    pub name: String,
    #[serde(default)]
    pub color: Option<Rgba>,
    /// Its scenes are hidden in every column.
    #[serde(default)]
    pub collapsed: bool,
}

impl SceneSection {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: SectionId::new(),
            name: name.into(),
            color: None,
            collapsed: false,
        }
    }
}

/// A scene as it looks on one screen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneInstance {
    /// This screen ignores the scene: linked switches to it leave it alone.
    #[serde(default)]
    pub excluded: bool,
    /// Layers, bottom to top.
    #[serde(default)]
    pub items: Vec<SceneItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneItem {
    pub id: ItemId,
    pub source: SourceId,
    /// Shown instead of the source's name in the layer stack.
    #[serde(default)]
    pub name: Option<String>,
    pub transform: Transform,
    pub opacity: f32,
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub blend: BlendMode,
    /// Sparse overrides of the source's properties.
    #[serde(default)]
    pub overrides: PropertyBag,
    /// Fades out this long after its scene went on air (FB-36): a banner
    /// for 30 seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_after: Option<HideAfter>,
}

/// A layer that hides itself a while after its scene went on air (FB-36).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HideAfter {
    /// How long it shows, from the moment its scene went on air.
    pub after_ms: u64,
    /// How long it then fades out.
    #[serde(default = "default_hide_fade")]
    pub fade_ms: u64,
}

fn default_hide_fade() -> u64 {
    1000
}

impl HideAfter {
    /// How much of the layer shows `on_air_ms` after its scene went on air:
    /// 1 until the time, down to 0 over the fade.
    pub fn level(&self, on_air_ms: u64) -> f32 {
        if on_air_ms < self.after_ms {
            1.0
        } else if self.fade_ms == 0 {
            0.0
        } else {
            let into = (on_air_ms - self.after_ms) as f32 / self.fade_ms as f32;
            (1.0 - into).max(0.0)
        }
    }

    /// When (after going on air) it is gone.
    pub fn gone_ms(&self) -> u64 {
        self.after_ms + self.fade_ms
    }
}

impl SceneItem {
    pub fn new(source: SourceId, transform: Transform) -> Self {
        Self {
            id: ItemId::new(),
            source,
            name: None,
            transform,
            opacity: 1.0,
            visible: true,
            locked: false,
            blend: BlendMode::Normal,
            overrides: PropertyBag::new(),
            hide_after: None,
        }
    }
}

/// Position and size in canvas pixels; rotation in degrees around the centre;
/// crop in source pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transform {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub crop: Crop,
}

impl Transform {
    /// Fills a canvas of `size`.
    pub fn fill(size: Size) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: size.width as f32,
            height: size.height as f32,
            rotation: 0.0,
            crop: Crop::default(),
        }
    }

    /// A box with a picture's shape (`shape`: its width and height, or the
    /// same proportions), as large as fits a canvas of `size`, centred
    /// (FB-44: new images and videos).
    pub fn fitted(shape: [u32; 2], size: Size) -> Self {
        let (w, h) = (shape[0].max(1) as f32, shape[1].max(1) as f32);
        let (cw, ch) = (size.width as f32, size.height as f32);
        let scale = (cw / w).min(ch / h);
        let (width, height) = (w * scale, h * scale);
        Self {
            x: (cw - width) / 2.0,
            y: (ch - height) / 2.0,
            width,
            height,
            rotation: 0.0,
            crop: Crop::default(),
        }
    }

    /// Reset to Original (FB-44): the picture's own proportions, no rotation
    /// and no crop, keeping the box's centre and width.
    pub fn with_shape(&self, shape: [u32; 2]) -> Self {
        let height = self.width * shape[1].max(1) as f32 / shape[0].max(1) as f32;
        Self {
            y: self.y + (self.height - height) / 2.0,
            height,
            rotation: 0.0,
            crop: Crop::default(),
            ..*self
        }
    }

    /// This transform moved from a canvas of `from` to one of `to`, keeping its
    /// place and size in proportion ("Copy layers to screen…").
    pub fn scaled(&self, from: Size, to: Size) -> Self {
        let sx = to.width as f32 / from.width.max(1) as f32;
        let sy = to.height as f32 / from.height.max(1) as f32;
        Self {
            x: self.x * sx,
            y: self.y * sy,
            width: self.width * sx,
            height: self.height * sy,
            ..*self
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Source {
    pub id: SourceId,
    pub name: String,
    pub kind: SourceKind,
    /// The global defaults of its properties.
    #[serde(default)]
    pub props: PropertyBag,
    /// Its file per theme (FB-20): an image's or video's file, or a
    /// slideshow's folder. A theme without one shows the element's own.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub theme_files: BTreeMap<ThemeId, PathBuf>,
    /// The themes it shows on (FB-25), in every scene that uses it: `None`
    /// (the default) all of them; otherwise only while one of these is on
    /// air ([`ThemeId::DEFAULT`] for the default theme).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub themes: Option<BTreeSet<ThemeId>>,
    /// Its sound's level, mute and delay (FB-41).
    #[serde(default, skip_serializing_if = "SourceSound::is_default")]
    pub sound: SourceSound,
    /// Made for a slide (the image of a slide made from an image): kept out
    /// of the Elements library, and dropped once no layer shows it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slide_only: bool,
}

impl Source {
    pub fn new(name: impl Into<String>, kind: SourceKind) -> Self {
        let props = kind.default_props();
        Self {
            id: SourceId::new(),
            name: name.into(),
            kind,
            props,
            theme_files: BTreeMap::new(),
            themes: None,
            sound: SourceSound::default(),
            slide_only: false,
        }
    }

    /// Whether it shows while `theme` is on air (FB-25).
    pub fn shows_in(&self, theme: ThemeId) -> bool {
        self.themes.as_ref().is_none_or(|t| t.contains(&theme))
    }

    /// The theme whose file it shows while `theme` is on air: `theme` when
    /// it has a file for it, else the default.
    pub fn theme_key(&self, theme: ThemeId) -> ThemeId {
        if self.theme_files.contains_key(&theme) {
            theme
        } else {
            ThemeId::DEFAULT
        }
    }

    /// What it shows while `theme` is on air: its kind, with the theme's
    /// file in place of its own.
    pub fn kind_in(&self, theme: ThemeId) -> Cow<'_, SourceKind> {
        let Some(file) = self.theme_files.get(&theme) else {
            return Cow::Borrowed(&self.kind);
        };
        let mut kind = self.kind.clone();
        match &mut kind {
            SourceKind::Image { path } | SourceKind::Video { path, .. } => *path = file.clone(),
            _ => return Cow::Borrowed(&self.kind),
        }
        Cow::Owned(kind)
    }

    /// Every file it may show: its own and one per theme (for loading
    /// ahead, so a theme change is instant).
    pub fn all_kinds(&self) -> impl Iterator<Item = Cow<'_, SourceKind>> {
        std::iter::once(ThemeId::DEFAULT)
            .chain(self.theme_files.keys().copied())
            .map(|theme| self.kind_in(theme))
    }
}

impl SourceKind {
    /// Whether it can have a file per theme (FB-20). Not slideshows: their
    /// designed slides follow themes through their own layers (FB-10).
    pub fn themeable(&self) -> bool {
        matches!(self, Self::Image { .. } | Self::Video { .. })
    }
}

/// What a source shows. Media is referenced by path and never copied (ADR-009).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SourceKind {
    Color,
    Image {
        path: PathBuf,
    },
    Video {
        path: PathBuf,
        #[serde(default)]
        looping: bool,
        /// Trim points and how it ends (FB-29).
        #[serde(default, skip_serializing_if = "Playback::is_default")]
        playback: Playback,
    },
    /// Sound only (background music, a jingle): plays on the screen's audio
    /// outputs while its scene is on air there.
    Audio {
        path: PathBuf,
        #[serde(default = "default_true")]
        looping: bool,
    },
    /// Slides one after the other (FB-10): designed slides with their own
    /// layers, every image of a folder, or a list of images.
    Slideshow(crate::slideshow::Slideshow),
    Text,
    /// Shows a timer (M3-01); its look is set per placement.
    Timer {
        timer: TimerId,
    },
    /// The time left of a video (FB-29) while it is on air on any screen,
    /// counting down to its cut-off point; blank otherwise. Without a
    /// video it counts down whichever video is on air, the one with the
    /// most time left when there are several.
    VideoCountdown {
        #[serde(default)]
        video: Option<SourceId>,
    },
    /// The time of day.
    Clock,
    /// The stage message on air (M3-03), wherever this is placed.
    StageMessage,
    LyricsCurrent,
    LyricsNext,
    BibleVerse,
    BibleReference,
    /// A camera or capture card (AVFoundation, M7-06), by its unique ID on
    /// this Mac; its `name` finds it again on another Mac.
    Camera {
        device_uid: String,
        #[serde(default)]
        name: String,
        /// The picture size and rate to capture; none: the device's own.
        #[serde(default)]
        format: Option<CaptureFormat>,
        /// Play its sound (M7-08), off by default.
        #[serde(default)]
        sound: bool,
        /// The Mac sound input its sound comes from (CoreAudio UID); empty:
        /// the input with the camera's name (capture cards are both).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        sound_input: String,
    },
    /// A DeckLink connector's signal (M7-03), by the connector's id on this
    /// Mac; its mode is detected.
    #[serde(rename = "decklink_in")]
    DeckLinkIn {
        device: String,
        /// The connector's name when chosen, shown while it is missing.
        #[serde(default)]
        name: String,
        #[serde(default)]
        sound: bool,
    },
    /// An NDI source on the network (M7-05), by its full name
    /// ("STUDIO-PC (Camera 1)").
    NdiIn {
        name: String,
        /// Play the sound the source sends (M7-08).
        #[serde(default)]
        sound: bool,
    },
    /// A display (by UUID) or one window, captured with ScreenCaptureKit
    /// (M7-07).
    ScreenCapture {
        #[serde(default)]
        display_uuid: String,
        /// A window instead of the display, found by its app and title.
        #[serde(default)]
        window: Option<CaptureWindow>,
        /// Show the mouse pointer.
        #[serde(default)]
        cursor: bool,
        /// Play the sound of the display, or of the window's app (M7-08).
        #[serde(default)]
        sound: bool,
    },
    /// A live video element whose input is not chosen yet (FB-21): it
    /// shows black. Choosing an input turns it into that input's kind,
    /// keeping the element, its layers and its settings.
    NoInput {
        /// "Play its sound", kept for the input chosen next.
        #[serde(default)]
        sound: bool,
    },
    /// Sound from a Mac sound input (FB-41): Dante Virtual Soundcard, a USB
    /// interface, a microphone. No picture: heard on the screens where a
    /// scene with it is on air, like a camera's sound.
    LiveSound {
        /// The input's CoreAudio UID on this Mac (empty: not chosen yet).
        #[serde(default)]
        input: String,
        /// The input's name, which finds it again on another Mac.
        #[serde(default)]
        name: String,
        /// The input's channels it plays, left and right, counted from 0
        /// (the same one twice: one channel on both sides).
        #[serde(default = "first_pair")]
        channels: [u16; 2],
    },
}

fn first_pair() -> [u16; 2] {
    [0, 1]
}

/// An element's sound (FB-41, later every sound source with L-02): its
/// level, mute and a delay that lines it up with the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceSound {
    /// Gain in dB (0: as it comes in).
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub muted: bool,
    /// Played this much later (0 to [`SourceSound::MAX_DELAY_MS`]).
    #[serde(default)]
    pub delay_ms: u32,
}

impl SourceSound {
    pub const MAX_DELAY_MS: u32 = 1000;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The linear gain to multiply samples by, mute left out (the meter
    /// shows a muted element's level).
    pub fn level(&self) -> f32 {
        10f32.powf(self.gain_db.clamp(-96.0, 24.0) / 20.0)
    }
}

/// The picture size and frame rate a camera or capture card delivers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureFormat {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
}

/// A window to capture: its app (bundle ID) and title, which find it again
/// after the app restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureWindow {
    pub app: String,
    pub title: String,
}

/// A video's trim points and end (FB-29). Its position on air counts from
/// the cut-in point.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Playback {
    /// The cut-in point in the file.
    #[serde(default)]
    pub in_ms: u64,
    /// The cut-off point in the file; `None`: its end.
    #[serde(default)]
    pub out_ms: Option<u64>,
    /// How it ends when it doesn't loop.
    #[serde(default)]
    pub end: VideoEnd,
    /// The fade before the cut-off point, for the fading ends.
    #[serde(default = "default_end_fade")]
    pub end_fade_ms: u64,
}

/// How a video that doesn't loop ends (FB-29).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VideoEnd {
    /// Its last frame stays.
    #[default]
    Hold,
    /// It fades out, showing what is under it.
    FadeClear,
    /// It fades to black and stays black.
    FadeBlack,
}

fn default_end_fade() -> u64 {
    1000
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            in_ms: 0,
            out_ms: None,
            end: VideoEnd::Hold,
            end_fade_ms: default_end_fade(),
        }
    }
}

impl Playback {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Where it starts and stops in a file of `duration_ms`.
    pub fn span(&self, duration_ms: u64) -> (u64, u64) {
        let end = self.out_ms.map_or(duration_ms, |o| o.min(duration_ms));
        (self.in_ms.min(end), end)
    }

    /// How long it plays, trimmed, in a file of `duration_ms`.
    pub fn length(&self, duration_ms: u64) -> u64 {
        let (start, end) = self.span(duration_ms);
        end - start
    }

    /// The time left at `media_ms` (from the cut-in point); a looping
    /// video starts over at the cut-off point.
    pub fn left(&self, duration_ms: u64, media_ms: u64, looping: bool) -> u64 {
        let length = self.length(duration_ms);
        if length == 0 {
            0
        } else if looping {
            length - media_ms % length
        } else {
            length.saturating_sub(media_ms)
        }
    }

    /// How much of the picture (and sound) is left at `media_ms`: 1 until
    /// the end fade starts, then down to 0 at the cut-off point. Always 1
    /// when it holds or loops.
    pub fn end_level(&self, duration_ms: u64, media_ms: u64, looping: bool) -> f32 {
        if looping || self.end == VideoEnd::Hold || duration_ms == 0 {
            return 1.0;
        }
        let left = self.left(duration_ms, media_ms, false);
        if self.end_fade_ms == 0 {
            return if left == 0 { 0.0 } else { 1.0 };
        }
        (left as f32 / self.end_fade_ms as f32).clamp(0.0, 1.0)
    }
}

fn default_true() -> bool {
    true
}

impl SourceKind {
    /// Built-in elements exist once per project (FB-09): each shows one
    /// thing (the lyrics, the verse, the clock, the stage message), so more
    /// than one would only differ in style, which is set per placement.
    /// Every project has them from the start, listed in the library (FB-35).
    pub fn is_builtin(&self) -> bool {
        matches!(
            self,
            Self::Clock
                | Self::StageMessage
                | Self::LyricsCurrent
                | Self::LyricsNext
                | Self::BibleVerse
                | Self::BibleReference
        )
    }

    /// The built-in kinds, one element each per project.
    pub fn builtins() -> [Self; 6] {
        [
            Self::LyricsCurrent,
            Self::LyricsNext,
            Self::BibleVerse,
            Self::BibleReference,
            Self::StageMessage,
            Self::Clock,
        ]
    }

    /// Whether both are the same kind, whatever their settings.
    pub fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Whether its sound plays on the screens it is on air on (M7-08):
    /// always for videos and audio, for a live input when asked.
    pub fn plays_sound(&self) -> bool {
        match self {
            Self::Video { .. } | Self::Audio { .. } | Self::LiveSound { .. } => true,
            Self::Camera { sound, .. }
            | Self::DeckLinkIn { sound, .. }
            | Self::NdiIn { sound, .. }
            | Self::ScreenCapture { sound, .. }
            | Self::NoInput { sound } => *sound,
            _ => false,
        }
    }

    /// A live input's "Play its sound" switch, if it has one.
    pub fn sound_switch(&mut self) -> Option<&mut bool> {
        match self {
            Self::Camera { sound, .. }
            | Self::DeckLinkIn { sound, .. }
            | Self::NdiIn { sound, .. }
            | Self::ScreenCapture { sound, .. }
            | Self::NoInput { sound } => Some(sound),
            _ => None,
        }
    }

    /// A short label for the element library.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Color => "Colour",
            Self::Image { .. } => "Image",
            Self::Video { .. } => "Video",
            Self::Audio { .. } => "Audio",
            Self::Slideshow { .. } => "Slideshow",
            Self::Text => "Text",
            Self::Timer { .. } => "Timer",
            Self::VideoCountdown { .. } => "Video countdown",
            Self::Clock => "Clock",
            Self::StageMessage => "Stage message",
            Self::LyricsCurrent => "Lyrics (current)",
            Self::LyricsNext => "Lyrics (next)",
            Self::BibleVerse => "Bible verse",
            Self::BibleReference => "Bible reference",
            Self::Camera { .. } => "Camera",
            Self::DeckLinkIn { .. } => "DeckLink input",
            Self::NdiIn { .. } => "NDI input",
            Self::ScreenCapture { .. } => "Screen capture",
            Self::NoInput { .. } => "Live video",
            Self::LiveSound { .. } => "Live sound",
        }
    }

    /// Whether it is a live video element (FB-21): a camera, screen
    /// capture, NDI or DeckLink input, or one without its input yet.
    pub fn is_live_video(&self) -> bool {
        matches!(
            self,
            Self::Camera { .. }
                | Self::ScreenCapture { .. }
                | Self::NdiIn { .. }
                | Self::DeckLinkIn { .. }
                | Self::NoInput { .. }
        )
    }

    /// The properties a new source of this kind starts with.
    pub fn default_props(&self) -> PropertyBag {
        let text = || {
            PropertyBag::new()
                .with(keys::FONT_FAMILY, PropValue::Text("Inter".into()))
                .with(keys::FONT_SIZE, PropValue::Number(64.0))
                .with(keys::COLOR, PropValue::Color(Rgba::WHITE))
                .with(keys::ALIGN, PropValue::Text("center".into()))
        };
        // Changing content crossfades (M3-05).
        let fading = || text().with(keys::FADE_MS, PropValue::Number(400.0));
        match self {
            Self::Color => PropertyBag::new().with(keys::COLOR, PropValue::Color(Rgba::BLACK)),
            Self::Text => text().with(keys::TEXT, PropValue::Text(String::new())),
            Self::VideoCountdown { .. } => text().with(
                keys::FORMAT,
                PropValue::Text(crate::timers::TIMER_FORMAT.into()),
            ),
            Self::Timer { .. } => text()
                .with(
                    keys::FORMAT,
                    PropValue::Text(crate::timers::TIMER_FORMAT.into()),
                )
                .with(
                    keys::OVERRUN_COLOR,
                    PropValue::Color(Rgba::rgb(0xff, 0x3b, 0x30)),
                ),
            Self::Clock => text().with(
                keys::FORMAT,
                PropValue::Text(crate::timers::CLOCK_FORMAT.into()),
            ),
            Self::LyricsNext => fading().with(keys::LINES, PropValue::Text("slide".into())),
            Self::BibleReference => fading()
                .with(keys::BOOK_NAMES, PropValue::Text("full".into()))
                .with(keys::SHOW_TRANSLATION, PropValue::Bool(false)),
            Self::StageMessage | Self::LyricsCurrent | Self::BibleVerse => fading(),
            // FB-44: a picture keeps its shape in its box.
            Self::Image { .. } | Self::Video { .. } => {
                PropertyBag::new().with(keys::FIT, PropValue::Text(keys::FIT_CONTAIN.into()))
            }
            _ => PropertyBag::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimerDef {
    pub id: TimerId,
    pub name: String,
    pub kind: TimerKind,
    /// A countdown keeps counting past zero (shown as -0:12) instead of
    /// stopping at 0:00, the default (Samuel, 2026-12-12).
    #[serde(default)]
    pub overrun: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TimerKind {
    /// Counts down from a duration.
    Countdown { seconds: u32 },
    /// Counts down to a time of day, "HH:MM" local time. It follows the
    /// clock, so it needs no start or stop.
    CountdownTo { time: String },
    /// Counts up from zero.
    Stopwatch,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StageMessage {
    pub id: MessageId,
    pub name: String,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FB-44: a portrait photo on a 16:9 canvas is a centred portrait box;
    /// Reset to Original keeps the centre and width.
    #[test]
    fn pictures_keep_their_shape() {
        let canvas = Size {
            width: 1920,
            height: 1080,
        };
        let t = Transform::fitted([3024, 4032], canvas);
        assert_eq!((t.x, t.y, t.width, t.height), (555.0, 0.0, 810.0, 1080.0));
        let wide = Transform::fitted([4000, 1000], canvas);
        assert_eq!(
            (wide.x, wide.y, wide.width, wide.height),
            (0.0, 300.0, 1920.0, 480.0)
        );
        let stretched = Transform {
            height: 300.0,
            rotation: 12.0,
            ..t
        };
        let reset = stretched.with_shape([3024, 4032]);
        assert_eq!(
            (reset.x, reset.width, reset.height, reset.rotation),
            (555.0, 810.0, 1080.0, 0.0)
        );
        assert_eq!(reset.y + reset.height / 2.0, 150.0, "same centre");
    }

    /// Inputs saved before M7 (only a device or display) still load.
    #[test]
    fn older_input_elements_load() {
        let camera: SourceKind =
            serde_json::from_str(r#"{"type":"camera","device_uid":"cam"}"#).expect("camera");
        assert_eq!(
            camera,
            SourceKind::Camera {
                device_uid: "cam".into(),
                name: String::new(),
                format: None,
                sound: false,
                sound_input: String::new(),
            }
        );
        let capture: SourceKind =
            serde_json::from_str(r#"{"type":"screen_capture","display_uuid":"d"}"#)
                .expect("capture");
        assert_eq!(
            capture,
            SourceKind::ScreenCapture {
                display_uuid: "d".into(),
                window: None,
                cursor: false,
                sound: false,
            }
        );
    }

    #[test]
    fn a_project_survives_a_json_round_trip() {
        let mut project = Project::starter();
        let source = Source::new("Welcome", SourceKind::Text);
        let scene = project.scenes[0].id;
        let screen = &mut project.screens[0];
        let mut item = SceneItem::new(source.id, Transform::fill(screen.canvas));
        item.overrides.set(keys::FONT_SIZE, PropValue::Number(48.0));
        screen
            .instances
            .get_mut(&scene)
            .expect("starter scene")
            .items
            .push(item);
        project.sources.insert(source.id, source);
        let timer = TimerDef {
            id: TimerId::new(),
            name: "Countdown".into(),
            kind: TimerKind::Countdown { seconds: 300 },
            overrun: false,
        };
        project.timers.insert(timer.id, timer);

        let json = serde_json::to_string_pretty(&project).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(back, project);
        assert!(json.contains("\"fps\": \"50\""));
        assert!(json.contains("\"type\": \"text\""));
    }

    /// FB-55: an element counts as used once it is a layer in a scene.
    #[test]
    fn used_sources_are_the_placed_ones() {
        let mut project = Project::starter();
        let placed = Source::new("Welcome", SourceKind::Text);
        let spare = Source::new("Spare", SourceKind::Text);
        let scene = project.scenes[0].id;
        let screen = &mut project.screens[0];
        let item = SceneItem::new(placed.id, Transform::fill(screen.canvas));
        screen
            .instances
            .get_mut(&scene)
            .expect("starter scene")
            .items
            .push(item);
        let (placed, spare) = (placed.id, spare.id);
        let used = project.used_sources();
        assert!(used.contains(&placed));
        assert!(!used.contains(&spare));
    }

    #[test]
    fn effective_props_merge_source_and_item() {
        let mut project = Project::default();
        let source = Source::new("Lyrics", SourceKind::LyricsCurrent);
        let mut item = SceneItem::new(source.id, Transform::default());
        item.overrides.set(keys::FONT_SIZE, PropValue::Number(40.0));
        project.sources.insert(source.id, source);
        let props = project.effective_props(&item);
        assert_eq!(props.get(keys::FONT_SIZE), Some(&PropValue::Number(40.0)));
        assert_eq!(props.get(keys::COLOR), Some(&PropValue::Color(Rgba::WHITE)));
    }

    #[test]
    fn transforms_scale_between_canvases() {
        let t = Transform {
            x: 960.0,
            y: 540.0,
            width: 960.0,
            height: 540.0,
            ..Transform::default()
        };
        let s = t.scaled(
            Size::HD_1080,
            Size {
                width: 3840,
                height: 1080,
            },
        );
        assert_eq!(
            (s.x, s.y, s.width, s.height),
            (1920.0, 540.0, 1920.0, 540.0)
        );
    }

    #[test]
    fn the_schema_generates() {
        let schema = schemars::schema_for!(Project);
        let json = serde_json::to_string(&schema).unwrap();
        assert!(json.contains("SceneItem"));
    }
}
