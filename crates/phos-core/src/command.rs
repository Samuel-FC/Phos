//! Every change to Phos is a [`Command`] (ARCHITECTURE §5). The UI, the API,
//! Companion and later MCP all send the same commands, so everything the UI
//! can do is reachable remotely.
//!
//! JSON form: `{"type": "scene.take", "scene": "Welcome"}`. References accept
//! an id or a unique name (case-insensitive), so Stream Deck buttons stay
//! readable.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bible::{BibleText, Split};
use crate::ids::{EntryId, ItemId, OutputId, SlideId};
use crate::live::{Panic, SlideFacts};
use crate::model::{
    BlendMode, FrameRate, HideAfter, Mode, ModeOverride, PlaylistKind, SceneAction, Size,
    SourceKind, TimerKind, Transform, TransitionSpec,
};
use crate::outputs::OutputTarget;
use crate::props::{PropValue, PropertyBag, Rgba};
use crate::slideshow::{SlideContent, SlideTime};
use crate::songs::Song;

/// An id or a unique name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Ref(pub String);

impl<T: ToString> From<T> for Ref {
    fn from(value: T) -> Self {
        Self(value.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
pub enum Command {
    // ── Project ────────────────────────────────────────────────────────
    /// Moves every file path under `from` to the same place under `to`
    /// (FB-42), in one undo step: for a project made on another Mac. With
    /// `only_found`, only paths whose file is missing and is found at the
    /// new place change. The reply's `changed` says how many did.
    #[serde(rename = "project.replace_paths")]
    ProjectReplacePaths {
        from: std::path::PathBuf,
        to: std::path::PathBuf,
        #[serde(default)]
        only_found: bool,
    },
    /// The mode of screens without their own, and the default transition.
    #[serde(rename = "project.update")]
    ProjectUpdate {
        #[serde(default)]
        mode: Option<Mode>,
        #[serde(default)]
        transition: Option<TransitionSpec>,
    },

    // ── Screens ────────────────────────────────────────────────────────
    /// Adds a screen at the end, with an instance of every scene.
    #[serde(rename = "screen.create")]
    ScreenCreate {
        name: String,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        fps: Option<FrameRate>,
    },
    /// Changes the given fields of a screen.
    #[serde(rename = "screen.update")]
    ScreenUpdate {
        screen: Ref,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        width: Option<u32>,
        #[serde(default)]
        height: Option<u32>,
        #[serde(default)]
        fps: Option<FrameRate>,
        #[serde(default)]
        linked: Option<bool>,
        #[serde(default)]
        mode: Option<ModeOverride>,
        /// `{"transition": null}` is not distinguishable from leaving it out;
        /// use `screen.reset_transition` to go back to the project default.
        #[serde(default)]
        transition: Option<TransitionSpec>,
    },
    #[serde(rename = "screen.reset_transition")]
    ScreenResetTransition { screen: Ref },
    #[serde(rename = "screen.delete")]
    ScreenDelete { screen: Ref },
    /// Moves a screen to column `index` (0 = leftmost).
    #[serde(rename = "screen.move")]
    ScreenMove { screen: Ref, index: usize },

    // ── Scenes ─────────────────────────────────────────────────────────
    /// Adds a scene on every screen: right below `after` (in its section),
    /// at the end of `section`, or else at the end of the list (in the last
    /// section).
    #[serde(rename = "scene.create")]
    SceneCreate {
        name: String,
        #[serde(default)]
        color: Option<Rgba>,
        #[serde(default)]
        after: Option<Ref>,
        #[serde(default)]
        section: Option<Ref>,
    },
    #[serde(rename = "scene.update")]
    SceneUpdate {
        scene: Ref,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<Rgba>,
        /// Removes the colour (`{"clear_color": true}`); wins over `color`.
        #[serde(default)]
        clear_color: bool,
        #[serde(default)]
        hotkey: Option<String>,
    },
    /// Copies a scene to "<name> copy" right below it. On every screen the
    /// copy gets that screen's layers (same elements, new placements) and
    /// whether the screen excludes the scene; the hotkey is not copied.
    /// The copy's layers share their elements with the original, except the
    /// elements in `copies` (FB-14): each of those gets one new element
    /// ("<name> copy") that all the copy's layers showing it use, on every
    /// screen. Built-in elements can only be shared.
    #[serde(rename = "scene.duplicate")]
    SceneDuplicate {
        scene: Ref,
        /// The copy's name; defaults to "<name> copy".
        #[serde(default)]
        name: Option<String>,
        /// Elements of the scene that the copy gets new copies of.
        #[serde(default)]
        copies: Vec<Ref>,
    },
    #[serde(rename = "scene.delete")]
    SceneDelete { scene: Ref },
    /// Moves a scene to `index` within its section (0 = first). With
    /// `section` it moves into that section; with `"no_section": true` to
    /// the scenes above the first header.
    #[serde(rename = "scene.move")]
    SceneMove {
        scene: Ref,
        index: usize,
        #[serde(default)]
        section: Option<Ref>,
        #[serde(default)]
        no_section: bool,
    },
    // ── Scene sections (FB-08) ─────────────────────────────────────────
    /// Adds a section header. With `scene`, the header goes right above that
    /// scene: it and the scenes below it in its section move into the new
    /// one. Without, an empty section at the end.
    #[serde(rename = "section.create")]
    SectionCreate {
        name: String,
        #[serde(default)]
        color: Option<Rgba>,
        #[serde(default)]
        scene: Option<Ref>,
    },
    #[serde(rename = "section.update")]
    SectionUpdate {
        section: Ref,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<Rgba>,
        /// Removes the colour; wins over `color`.
        #[serde(default)]
        clear_color: bool,
    },
    /// Removes a header; its scenes join the section above it.
    #[serde(rename = "section.delete")]
    SectionDelete { section: Ref },
    /// Moves a section, with its scenes, to `index` among the sections.
    /// With `scene`, the header goes right above that scene instead (FB-08):
    /// its own scenes come along, and that scene and the ones below it in
    /// its section join it, as with a new header there. `index` is ignored
    /// then.
    #[serde(rename = "section.move")]
    SectionMove {
        section: Ref,
        #[serde(default)]
        index: usize,
        #[serde(default)]
        scene: Option<Ref>,
    },
    /// Folds a section's scenes away (or opens them) in every column.
    #[serde(rename = "section.set_collapsed")]
    SectionSetCollapsed { section: Ref, collapsed: bool },

    /// Makes one screen ignore (or stop ignoring) a scene.
    #[serde(rename = "scene.set_excluded")]
    SceneSetExcluded {
        screen: Ref,
        scene: Ref,
        excluded: bool,
    },

    // ── Themes and scene actions (FB-20) ──────────────────────────────
    /// Adds a theme; replies with its id.
    #[serde(rename = "theme.create")]
    ThemeCreate { name: String },
    #[serde(rename = "theme.rename")]
    ThemeRename { theme: Ref, name: String },
    /// Removes a theme, the elements' files for it and the scene actions
    /// that set it. While it is on air, the default theme comes on.
    #[serde(rename = "theme.delete")]
    ThemeDelete { theme: Ref },
    /// Moves a theme to `index` in the menu.
    #[serde(rename = "theme.move")]
    ThemeMove { theme: Ref, index: usize },
    /// Puts a theme on air: "Default", a name or an id. Elements with a file
    /// for it show that file, crossfading with each screen's transition.
    #[serde(rename = "theme.set")]
    ThemeSet { theme: Ref },
    /// Sets an image, video or slideshow element's file (a slideshow's
    /// folder) for a theme; without `path`, removes it.
    #[serde(rename = "source.set_theme_file")]
    SourceSetThemeFile {
        source: Ref,
        theme: Ref,
        #[serde(default)]
        path: Option<PathBuf>,
    },
    /// Shows an element only while one of `themes` is on air ("Default",
    /// names or ids), in every scene that uses it (FB-25). Without
    /// `themes` it shows on all themes (the default); an empty list hides
    /// it on every theme.
    #[serde(rename = "source.set_themes")]
    SourceSetThemes {
        source: Ref,
        #[serde(default)]
        themes: Option<Vec<Ref>>,
    },
    /// Adds an action to a scene, run when the scene goes on air (a take,
    /// or a click in Direct mode): once per take, also across linked
    /// screens. Without `index`, at the end.
    #[serde(rename = "scene.add_action")]
    SceneAddAction {
        scene: Ref,
        action: SceneAction,
        #[serde(default)]
        index: Option<usize>,
    },
    /// Replaces a scene's action at `index`.
    #[serde(rename = "scene.update_action")]
    SceneUpdateAction {
        scene: Ref,
        index: usize,
        action: SceneAction,
    },
    #[serde(rename = "scene.remove_action")]
    SceneRemoveAction { scene: Ref, index: usize },

    // ── Live ───────────────────────────────────────────────────────────
    /// Cues a scene: preview on Studio screens, program at once on Direct
    /// screens. Without `screen`, on every linked screen; on a linked screen,
    /// on every linked screen. Screens that exclude the scene are left alone.
    #[serde(rename = "scene.cue")]
    SceneCue {
        scene: Ref,
        #[serde(default)]
        screen: Option<Ref>,
    },
    /// Puts a scene on program, or with no `scene` the cued preview
    /// ("Take"). Taking the preview puts the scene that was on program into
    /// Preview, so a second take goes back; a named scene leaves Preview
    /// alone. Targets screens like `scene.cue`.
    #[serde(rename = "scene.take")]
    SceneTake {
        #[serde(default)]
        scene: Option<Ref>,
        #[serde(default)]
        screen: Option<Ref>,
    },
    /// Takes the preview of every screen that has one ("Transition All"),
    /// swapping it with program like `scene.take` without a scene.
    #[serde(rename = "transition.all")]
    TransitionAll,
    /// Clears program and preview of a screen (or all screens).
    #[serde(rename = "screen.clear")]
    ScreenClear {
        #[serde(default)]
        screen: Option<Ref>,
    },
    /// Panic button: cut a screen (or every screen) to black or its logo at
    /// once. Program and preview are kept; taking a scene or
    /// `screen.restore` ends it.
    #[serde(rename = "screen.panic")]
    ScreenPanic {
        #[serde(default)]
        screen: Option<Ref>,
        to: Panic,
    },
    /// Ends a panic and fades back to the program.
    #[serde(rename = "screen.restore")]
    ScreenRestore {
        #[serde(default)]
        screen: Option<Ref>,
    },
    /// Shows the next slide of a slideshow (on every screen it is placed).
    #[serde(rename = "slideshow.next")]
    SlideshowNext { source: Ref },
    #[serde(rename = "slideshow.previous")]
    SlideshowPrevious { source: Ref },
    /// Shows slide `slide`, counted from 0 in the order shown (each image
    /// of a folder or images slide counts as one); or, with `name`, the
    /// first image of the slide with that name or id (FB-10).
    #[serde(rename = "slideshow.go_to")]
    SlideshowGoTo {
        source: Ref,
        #[serde(default)]
        slide: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Moves on by itself every interval (the default).
    #[serde(rename = "slideshow.play")]
    SlideshowPlay { source: Ref },
    /// Stays on the slide shown until next, previous, go to or play.
    #[serde(rename = "slideshow.pause")]
    SlideshowPause { source: Ref },
    /// What the media side knows about a slideshow: the video length of
    /// each until-its-video-ends slide (FB-10). The app sends it; the slide
    /// shown stays.
    #[serde(rename = "slideshow.facts")]
    SlideshowFacts { source: Ref, facts: SlideFacts },
    /// What a folder the slideshow follows holds now: its images' file
    /// names, in name order. The app lists the folder and sends it. New
    /// images join as slides after the folder's slides; the slides of
    /// images that went go too, unless layers were added to them. Not an
    /// edit to undo: the folder decides. The slide shown stays.
    #[serde(rename = "slideshow.folder_sync")]
    SlideshowFolderSync {
        source: Ref,
        folder: PathBuf,
        files: Vec<String>,
    },
    /// Stops following a folder: its slides stay, as slides of their own.
    #[serde(rename = "slideshow.unfollow")]
    SlideshowUnfollow { source: Ref, folder: PathBuf },
    /// A slideshow's slide size, interval and transition (FB-10).
    #[serde(rename = "slideshow.update")]
    SlideshowUpdate {
        source: Ref,
        #[serde(default)]
        size: Option<Size>,
        #[serde(default)]
        interval_ms: Option<u32>,
        #[serde(default)]
        transition: Option<TransitionSpec>,
    },
    /// Adds a slide (an empty designed one by default) at `at` (default:
    /// the end). Replies with its id.
    #[serde(rename = "slideshow.slide_add")]
    SlideshowSlideAdd {
        source: Ref,
        #[serde(default)]
        content: Option<SlideContent>,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Changes a slide: its name ("" takes it away), time, transition
    /// (`show_transition`: the slideshow's again) or content.
    #[serde(rename = "slideshow.slide_update")]
    SlideshowSlideUpdate {
        source: Ref,
        slide: SlideId,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        time: Option<SlideTime>,
        #[serde(default)]
        transition: Option<TransitionSpec>,
        #[serde(default)]
        show_transition: bool,
        #[serde(default)]
        content: Option<SlideContent>,
    },
    #[serde(rename = "slideshow.slide_move")]
    SlideshowSlideMove {
        source: Ref,
        slide: SlideId,
        to: usize,
    },
    /// A copy of a slide right after it, its layers sharing their
    /// elements. Replies with its id.
    #[serde(rename = "slideshow.slide_duplicate")]
    SlideshowSlideDuplicate { source: Ref, slide: SlideId },
    #[serde(rename = "slideshow.slide_remove")]
    SlideshowSlideRemove { source: Ref, slide: SlideId },
    /// A layer showing `element` on a designed slide (by default filling
    /// it). Replies with its id; the item commands change it from there.
    #[serde(rename = "slideshow.item_add")]
    SlideshowItemAdd {
        source: Ref,
        slide: SlideId,
        element: Ref,
        #[serde(default)]
        transform: Option<Transform>,
    },
    /// Makes a new element of `kind` and places it on top of a designed
    /// slide (the + in a slide's layers), like `item.create` does in a
    /// scene. A built-in kind places the one built-in element. Replies with
    /// the new layer's id.
    #[serde(rename = "slideshow.item_create")]
    SlideshowItemCreate {
        source: Ref,
        slide: SlideId,
        kind: SourceKind,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        props: Option<PropertyBag>,
        #[serde(default)]
        transform: Option<Transform>,
    },
    /// Places a copy of a layer (of a scene or a slide) on top of a designed
    /// slide, like `item.copy` does in a scene. Refused for a layer that
    /// shows a slideshow. Replies with the new layer's id.
    #[serde(rename = "slideshow.item_copy")]
    SlideshowItemCopy {
        item: ItemId,
        source: Ref,
        slide: SlideId,
        #[serde(default)]
        independent: bool,
    },
    /// Plays a video on from where it is (videos start by themselves when
    /// they go on air).
    #[serde(rename = "media.play")]
    MediaPlay { source: Ref },
    #[serde(rename = "media.pause")]
    MediaPause { source: Ref },
    /// Plays a video from the beginning.
    #[serde(rename = "media.restart")]
    MediaRestart { source: Ref },
    /// Moves a video or audio element to `position_ms` from its cut-in
    /// point, playing or paused as it was (FB-29: scrubbing the timeline).
    #[serde(rename = "media.seek")]
    MediaSeek { source: Ref, position_ms: u64 },

    // ── Timers (M3-01) ─────────────────────────────────────────────────
    /// Adds a timer. Show it by placing a Timer element, or by writing its
    /// name in braces in a stage message.
    #[serde(rename = "timer.create")]
    TimerCreate {
        name: String,
        kind: TimerKind,
        /// Count past zero into overtime instead of stopping at 0:00.
        #[serde(default)]
        overrun: bool,
    },
    #[serde(rename = "timer.update")]
    TimerUpdate {
        timer: Ref,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        kind: Option<TimerKind>,
        #[serde(default)]
        overrun: Option<bool>,
    },
    /// Deletes a timer; Timer elements showing it go blank.
    #[serde(rename = "timer.delete")]
    TimerDelete { timer: Ref },
    #[serde(rename = "timer.start")]
    TimerStart { timer: Ref },
    #[serde(rename = "timer.stop")]
    TimerStop { timer: Ref },
    /// Stops it and goes back to its full time (a stopwatch to 0:00).
    #[serde(rename = "timer.reset")]
    TimerReset { timer: Ref },
    /// Sets the time it shows: what is left on a countdown, what a
    /// stopwatch has counted. It keeps running or stays stopped.
    #[serde(rename = "timer.set")]
    TimerSet { timer: Ref, seconds: i64 },
    /// Adds time (or takes it off, with a negative number): +60 gives a
    /// countdown a minute more.
    #[serde(rename = "timer.adjust")]
    TimerAdjust { timer: Ref, seconds: i64 },

    // ── Stage messages (M3-03) ─────────────────────────────────────────
    #[serde(rename = "message.create")]
    MessageCreate { name: String, text: String },
    #[serde(rename = "message.update")]
    MessageUpdate {
        message: Ref,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        text: Option<String>,
    },
    #[serde(rename = "message.delete")]
    MessageDelete { message: Ref },
    /// Shows a saved message wherever a Stage message element is on air,
    /// replacing the one shown.
    #[serde(rename = "message.show")]
    MessageShow { message: Ref },
    /// Shows text typed for the moment, without saving it.
    #[serde(rename = "message.show_text")]
    MessageShowText { text: String },
    #[serde(rename = "message.hide")]
    MessageHide,
    /// A text element shows this text from outside (FB-38) instead of its
    /// own, until the next one; not saved. Its URL fetches send this too.
    /// Without `text` it shows its own text again.
    #[serde(rename = "text.feed")]
    TextFeed {
        source: Ref,
        #[serde(default)]
        text: Option<String>,
    },
    /// Sends a screen to a display, a sound device, NDI or a DeckLink
    /// connector on this Mac. Replies with the new output's id. Outputs
    /// start disengaged.
    #[serde(rename = "output.add")]
    OutputAdd { screen: Ref, target: OutputTarget },
    /// Changes an output's settings (a DeckLink output's mode, an NDI
    /// output's name); its kind stays.
    #[serde(rename = "output.update")]
    OutputUpdate {
        output: OutputId,
        target: OutputTarget,
    },
    #[serde(rename = "output.remove")]
    OutputRemove { output: OutputId },
    /// Puts outputs on air: one `output`, every output of a `screen`, or
    /// every output when neither is given.
    #[serde(rename = "output.engage")]
    OutputEngage {
        #[serde(default)]
        screen: Option<Ref>,
        #[serde(default)]
        output: Option<OutputId>,
    },
    /// Takes outputs off air (same targets as `output.engage`).
    #[serde(rename = "output.disengage")]
    OutputDisengage {
        #[serde(default)]
        screen: Option<Ref>,
        #[serde(default)]
        output: Option<OutputId>,
    },
    /// Starts livestreams (L-03): one `output`, every livestream of a
    /// `screen`, or all of them. They run apart from engaging.
    #[serde(rename = "stream.start")]
    StreamStart {
        #[serde(default)]
        screen: Option<Ref>,
        #[serde(default)]
        output: Option<OutputId>,
    },
    #[serde(rename = "stream.stop")]
    StreamStop {
        #[serde(default)]
        screen: Option<Ref>,
        #[serde(default)]
        output: Option<OutputId>,
    },
    /// How a running livestream is doing (sent by the app; `null`: not
    /// started yet).
    #[serde(rename = "stream.report")]
    StreamReport {
        output: OutputId,
        #[serde(default)]
        report: Option<crate::outputs::StreamReport>,
    },
    /// A screen's audio: gain in dB and mute (only the fields given).
    #[serde(rename = "screen.set_audio")]
    ScreenSetAudio {
        screen: Ref,
        #[serde(default)]
        gain_db: Option<f32>,
        #[serde(default)]
        muted: Option<bool>,
    },
    /// The image element "Clear to logo" shows on a screen (`null`: none).
    #[serde(rename = "screen.set_logo")]
    ScreenSetLogo {
        screen: Ref,
        #[serde(default)]
        source: Option<Ref>,
    },

    // ── Sources ────────────────────────────────────────────────────────
    #[serde(rename = "source.create")]
    SourceCreate {
        name: String,
        kind: SourceKind,
        /// Extra properties on top of the kind's defaults.
        #[serde(default)]
        props: Option<PropertyBag>,
    },
    #[serde(rename = "source.update")]
    SourceUpdate {
        source: Ref,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        kind: Option<SourceKind>,
    },
    /// An element's sound (FB-41): level in dB, mute and a delay in ms that
    /// lines it up with the picture (only the fields given).
    #[serde(rename = "source.set_sound")]
    SourceSetSound {
        source: Ref,
        #[serde(default)]
        gain_db: Option<f32>,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        delay_ms: Option<u32>,
    },
    /// Sets a global default: every item without an override follows.
    #[serde(rename = "source.set_prop")]
    SourceSetProp {
        source: Ref,
        key: String,
        value: PropValue,
    },
    #[serde(rename = "source.remove_prop")]
    SourceRemoveProp { source: Ref, key: String },
    /// Deletes a source and every item that shows it.
    #[serde(rename = "source.delete")]
    SourceDelete { source: Ref },
    /// Makes a separate copy of an element ("Logo copy"), with the same
    /// file and settings, used by no scene yet. Built-in elements exist
    /// once and cannot be copied.
    #[serde(rename = "source.duplicate")]
    SourceDuplicate {
        source: Ref,
        #[serde(default)]
        name: Option<String>,
    },

    // ── Items (layers) ─────────────────────────────────────────────────
    /// Adds a source to a scene on a screen, on top. Without `transform` it
    /// fills the canvas.
    #[serde(rename = "item.add")]
    ItemAdd {
        screen: Ref,
        scene: Ref,
        source: Ref,
        #[serde(default)]
        transform: Option<Transform>,
    },
    #[serde(rename = "item.update")]
    ItemUpdate {
        item: ItemId,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        transform: Option<Transform>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
        #[serde(default)]
        blend: Option<BlendMode>,
    },
    /// Makes a new element of `kind` and places it on top of a scene on a
    /// screen (the + in a scene's layers). A built-in kind (Bible verse,
    /// lyrics, clock, stage message) places the one built-in element
    /// instead. Without `transform` it fills the canvas. Replies with the
    /// new item's id.
    #[serde(rename = "item.create")]
    ItemCreate {
        screen: Ref,
        scene: Ref,
        kind: SourceKind,
        /// The element's name; defaults to the kind ("Text").
        #[serde(default)]
        name: Option<String>,
        /// Extra properties on top of the kind's defaults.
        #[serde(default)]
        props: Option<PropertyBag>,
        #[serde(default)]
        transform: Option<Transform>,
    },
    /// Places a copy of a layer on top of a scene on a screen (paste): the
    /// same element, with the layer's position and size (scaled to that
    /// screen's canvas), opacity, blend and style. With `independent` it
    /// shows a new copy of the element instead ("<name> copy"), except for
    /// built-in elements. Replies with the new item's id.
    #[serde(rename = "item.copy")]
    ItemCopy {
        item: ItemId,
        screen: Ref,
        scene: Ref,
        #[serde(default)]
        independent: bool,
    },
    /// Moves an item within its layer stack (0 = bottom).
    #[serde(rename = "item.move")]
    ItemMove { item: ItemId, index: usize },
    #[serde(rename = "item.remove")]
    ItemRemove { item: ItemId },
    #[serde(rename = "item.set_override")]
    ItemSetOverride {
        item: ItemId,
        key: String,
        value: PropValue,
    },
    /// Back to the source's default.
    #[serde(rename = "item.reset_override")]
    ItemResetOverride { item: ItemId, key: String },
    /// The layer fades out a while after its scene went on air (FB-36);
    /// `null`: it stays.
    #[serde(rename = "item.set_hide_after")]
    ItemSetHideAfter {
        item: ItemId,
        #[serde(default)]
        hide_after: Option<HideAfter>,
    },
    /// Copies the layers of a scene from one screen to another, scaling the
    /// transforms to the target canvas. They are added on top.
    #[serde(rename = "items.copy_to_screen")]
    ItemsCopyToScreen { scene: Ref, from: Ref, to: Ref },

    // ── Songs and lyrics (M4) ──────────────────────────────────────────
    /// Adds a song to this Mac's song library. Without an id it gets a new
    /// one, which the reply reports.
    #[serde(rename = "song.create")]
    SongCreate { song: Box<Song> },
    /// Replaces the song with the same id. Shown lyrics follow at once.
    #[serde(rename = "song.update")]
    SongUpdate { song: Box<Song> },
    /// Deletes a song from the library. Lyrics on air stay until changed.
    #[serde(rename = "song.delete")]
    SongDelete { song: Ref },
    /// Makes a song the one the dock and `lyrics.next` work on, in its own
    /// arrangement. Nothing on screen changes.
    #[serde(rename = "lyrics.select_song")]
    LyricsSelectSong { song: Ref },
    /// Shows the selected song in another arrangement; none: each section
    /// once. A slide of it on air keeps its place.
    #[serde(rename = "lyrics.set_arrangement")]
    LyricsSetArrangement {
        #[serde(default)]
        arrangement: Option<String>,
    },
    /// Shows the slide at `position` (from 0, in the arrangement's order) of
    /// the given song, or of the selected one.
    #[serde(rename = "lyrics.show_slide")]
    LyricsShowSlide {
        #[serde(default)]
        song: Option<Ref>,
        position: usize,
    },
    /// Shows the next time a section starts (e.g. "Chorus"), from the
    /// current slide on.
    #[serde(rename = "lyrics.show_section")]
    LyricsShowSection { section: String },
    /// Shows the next slide; after another song was selected, its first.
    #[serde(rename = "lyrics.next")]
    LyricsNext,
    #[serde(rename = "lyrics.previous")]
    LyricsPrevious,
    /// Hides the lyrics everywhere; `lyrics.next` goes on from there.
    #[serde(rename = "lyrics.clear")]
    LyricsClear,

    // ── Playlists (FB-13) ──────────────────────────────────────────────
    /// Adds a song of this Mac's library (id or title) to the project's
    /// song playlist, at `index` or at the end. Replies with the entry's id.
    #[serde(rename = "playlist.add_song")]
    PlaylistAddSong {
        song: Ref,
        #[serde(default)]
        index: Option<usize>,
    },
    /// Adds a Bible passage ("Joh 3:16-20", "Psalm 23") to the Bible
    /// playlist, at `index` or at the end. It is read in the translation in
    /// use. Replies with the entry's id.
    #[serde(rename = "playlist.add_passage")]
    PlaylistAddPassage {
        reference: String,
        #[serde(default)]
        index: Option<usize>,
    },
    /// Fills a playlist at once (FB-49: a Voordienst setlist, a sermon's
    /// references from Vertaling): songs of this Mac's library (ids or
    /// titles) or passages ("JHN 3:16-18"), in order, at the end or, with
    /// `replace`, in place of everything the playlist holds. One undo step;
    /// nothing changes when one of them cannot be found. Replies with the
    /// new entries' ids, in `replies`.
    #[serde(rename = "playlist.import")]
    PlaylistImport {
        #[serde(default)]
        list: PlaylistKind,
        items: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        replace: bool,
    },
    /// Takes an entry out of its playlist; the song stays in the library.
    #[serde(rename = "playlist.remove")]
    PlaylistRemove { entry: EntryId },
    /// Moves an entry within its playlist (0 = first).
    #[serde(rename = "playlist.move")]
    PlaylistMove { entry: EntryId, index: usize },
    /// The arrangement a song entry is sung in; none: the song's own.
    #[serde(rename = "playlist.set_arrangement")]
    PlaylistSetArrangement {
        entry: EntryId,
        #[serde(default)]
        arrangement: Option<String>,
    },
    /// The translation a passage entry is read in, by abbreviation; none:
    /// the one in Bible Settings, like every other passage. Changing the
    /// translation in Bible Settings leaves an entry with its own.
    #[serde(rename = "playlist.set_translation")]
    PlaylistSetTranslation {
        entry: EntryId,
        #[serde(default)]
        translation: Option<String>,
    },
    /// Selects an entry: its song or passage, whose slides appear. Nothing
    /// changes on screen until a slide is shown.
    #[serde(rename = "playlist.select")]
    PlaylistSelect { entry: EntryId },
    /// Selects the next song or passage of a playlist (Next Song), or its
    /// first when none of it is selected. Nothing changes on screen, unless
    /// `show`: then its first slide goes on air (↓ in the app, FB-46). At
    /// the end of the playlist nothing changes either way.
    #[serde(rename = "playlist.next")]
    PlaylistNext {
        #[serde(default)]
        list: PlaylistKind,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        show: bool,
    },
    /// Selects the previous song or passage of a playlist (Previous Song),
    /// or its last when none of it is selected; with `show`, its first
    /// slide goes on air (↑ in the app).
    #[serde(rename = "playlist.previous")]
    PlaylistPrevious {
        #[serde(default)]
        list: PlaylistKind,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        show: bool,
    },

    // ── Bible (M5) ─────────────────────────────────────────────────────
    /// Makes a passage ("Joh 3:16-18", "1 Kor 13") the one the Bible tab
    /// and `bible.next` work on. Without a translation: the one used last.
    /// Nothing on screen changes.
    #[serde(rename = "bible.select")]
    BibleSelect {
        reference: String,
        #[serde(default)]
        translation: Option<String>,
    },
    /// Selects a passage and shows its first slide.
    #[serde(rename = "bible.show")]
    BibleShow {
        reference: String,
        #[serde(default)]
        translation: Option<String>,
    },
    /// Shows the selected passage, and the verses on air, in another
    /// translation (by abbreviation).
    #[serde(rename = "bible.set_translation")]
    BibleSetTranslation { translation: String },
    /// How passages are split into slides: one verse each, or combined.
    #[serde(rename = "bible.set_split")]
    BibleSetSplit { split: Split },
    /// Shows the slide at `position` (from 0) of the selected passage.
    #[serde(rename = "bible.show_slide")]
    BibleShowSlide { position: usize },
    /// Shows the next slide; after another passage was selected, its first.
    #[serde(rename = "bible.next")]
    BibleNext,
    #[serde(rename = "bible.previous")]
    BiblePrevious,
    /// Hides the verse and reference everywhere.
    #[serde(rename = "bible.clear")]
    BibleClear,
    /// Adds a translation to this Mac's Bible library (replacing one with
    /// the same abbreviation). The app imports files and sends this.
    #[serde(rename = "bible.add_translation")]
    BibleAddTranslation { bible: Box<BibleText> },
    #[serde(rename = "bible.delete_translation")]
    BibleDeleteTranslation { translation: String },

    // ── Batches (FB-18) ────────────────────────────────────────────────
    /// Several project edits at once, as one undo step: all of them in
    /// order, or none when one fails. Only edits (no live, output, library
    /// or history commands) and no batch inside a batch. Replies with one
    /// reply per command, in `replies`.
    #[serde(rename = "batch")]
    Batch { commands: Vec<Command> },

    // ── History ────────────────────────────────────────────────────────
    #[serde(rename = "undo")]
    Undo,
    #[serde(rename = "redo")]
    Redo,
}

/// What a command changes, which decides undo and the "edited" state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Changes the project: undoable, marks it edited.
    Document,
    /// Changes what is on air: never undone.
    Live,
    /// Undo and redo themselves.
    History,
    /// This Mac's outputs (`output.*`): saved per Mac, never undone.
    Outputs,
    /// This Mac's song library (`song.*`): saved at once, never undone.
    Library,
}

impl Command {
    pub fn effect(&self) -> Effect {
        match self {
            Self::SceneCue { .. }
            | Self::SceneTake { .. }
            | Self::TransitionAll
            | Self::ScreenClear { .. }
            | Self::ScreenPanic { .. }
            | Self::ScreenRestore { .. }
            | Self::SlideshowNext { .. }
            | Self::SlideshowPrevious { .. }
            | Self::SlideshowGoTo { .. }
            | Self::SlideshowPlay { .. }
            | Self::SlideshowPause { .. }
            | Self::SlideshowFacts { .. }
            | Self::SlideshowFolderSync { .. }
            | Self::MediaPlay { .. }
            | Self::MediaPause { .. }
            | Self::MediaRestart { .. }
            | Self::MediaSeek { .. }
            | Self::TimerStart { .. }
            | Self::TimerStop { .. }
            | Self::TimerReset { .. }
            | Self::TimerSet { .. }
            | Self::TimerAdjust { .. }
            | Self::MessageShow { .. }
            | Self::MessageShowText { .. }
            | Self::MessageHide
            | Self::TextFeed { .. }
            | Self::LyricsSelectSong { .. }
            | Self::LyricsSetArrangement { .. }
            | Self::LyricsShowSlide { .. }
            | Self::LyricsShowSection { .. }
            | Self::LyricsNext
            | Self::LyricsPrevious
            | Self::LyricsClear
            | Self::BibleSelect { .. }
            | Self::BibleShow { .. }
            | Self::BibleSetTranslation { .. }
            | Self::BibleSetSplit { .. }
            | Self::BibleShowSlide { .. }
            | Self::BibleNext
            | Self::BiblePrevious
            | Self::BibleClear
            | Self::PlaylistSelect { .. }
            | Self::PlaylistNext { .. }
            | Self::PlaylistPrevious { .. }
            | Self::ThemeSet { .. } => Effect::Live,
            Self::SongCreate { .. }
            | Self::SongUpdate { .. }
            | Self::SongDelete { .. }
            | Self::BibleAddTranslation { .. }
            | Self::BibleDeleteTranslation { .. } => Effect::Library,
            Self::Undo | Self::Redo => Effect::History,
            Self::OutputAdd { .. }
            | Self::OutputUpdate { .. }
            | Self::OutputRemove { .. }
            | Self::OutputEngage { .. }
            | Self::OutputDisengage { .. }
            | Self::StreamStart { .. }
            | Self::StreamStop { .. }
            | Self::StreamReport { .. } => Effect::Outputs,
            _ => Effect::Document,
        }
    }

    /// Whether the engine applies it with the song library
    /// ([`crate::songs::apply_songs`]).
    pub fn uses_songs(&self) -> bool {
        matches!(
            self,
            Self::SongCreate { .. }
                | Self::SongUpdate { .. }
                | Self::SongDelete { .. }
                | Self::LyricsSelectSong { .. }
                | Self::LyricsSetArrangement { .. }
                | Self::LyricsShowSlide { .. }
                | Self::LyricsShowSection { .. }
                | Self::LyricsNext
                | Self::LyricsPrevious
                | Self::LyricsClear
        )
    }

    /// Whether the engine applies it with the Bible library
    /// ([`crate::bible::apply_bible`]).
    pub fn uses_bible(&self) -> bool {
        matches!(
            self,
            Self::BibleSelect { .. }
                | Self::BibleShow { .. }
                | Self::BibleSetTranslation { .. }
                | Self::BibleSetSplit { .. }
                | Self::BibleShowSlide { .. }
                | Self::BibleNext
                | Self::BiblePrevious
                | Self::BibleClear
                | Self::BibleAddTranslation { .. }
                | Self::BibleDeleteTranslation { .. }
        )
    }

    /// Whether the engine applies it with both libraries and the project
    /// ([`crate::playlist`]).
    pub fn uses_playlist(&self) -> bool {
        matches!(
            self,
            Self::PlaylistAddSong { .. }
                | Self::PlaylistAddPassage { .. }
                | Self::PlaylistImport { .. }
                | Self::PlaylistRemove { .. }
                | Self::PlaylistMove { .. }
                | Self::PlaylistSetArrangement { .. }
                | Self::PlaylistSetTranslation { .. }
                | Self::PlaylistSelect { .. }
                | Self::PlaylistNext { .. }
                | Self::PlaylistPrevious { .. }
        )
    }

    /// Which of lyrics or Bible this command puts in front: the arrow keys
    /// step through whatever was picked or shown last (Samuel, 2026-12-13).
    /// A playlist step puts its own playlist in front (decided where it is
    /// applied).
    pub fn presents(&self) -> Option<Presenting> {
        match self {
            Self::LyricsSelectSong { .. }
            | Self::LyricsSetArrangement { .. }
            | Self::LyricsShowSlide { .. }
            | Self::LyricsShowSection { .. }
            | Self::LyricsNext
            | Self::LyricsPrevious => Some(Presenting::Lyrics),
            Self::BibleSelect { .. }
            | Self::BibleShow { .. }
            | Self::BibleSetTranslation { .. }
            | Self::BibleSetSplit { .. }
            | Self::BibleShowSlide { .. }
            | Self::BibleNext
            | Self::BiblePrevious => Some(Presenting::Bible),
            _ => None,
        }
    }

    /// The `type` tag, e.g. "scene.take", for logs and events.
    pub fn name(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_owned))
            .unwrap_or_default()
    }
}

/// What the arrow keys step through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Presenting {
    #[default]
    Lyrics,
    Bible,
}

/// Who sent a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Ui,
    Api,
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_use_the_dotted_type_tag() {
        let cmd: Command =
            serde_json::from_str(r#"{"type":"scene.take","scene":"Welcome"}"#).expect("parses");
        assert_eq!(
            cmd,
            Command::SceneTake {
                scene: Some(Ref("Welcome".into())),
                screen: None
            }
        );
        assert_eq!(cmd.name(), "scene.take");
        assert_eq!(cmd.effect(), Effect::Live);
        let undo: Command = serde_json::from_str(r#"{"type":"undo"}"#).expect("parses");
        assert_eq!(undo, Command::Undo);
    }

    #[test]
    fn source_kinds_nest_with_their_own_tag() {
        let cmd: Command = serde_json::from_str(
            r#"{"type":"source.create","name":"Logo","kind":{"type":"image","path":"/x/logo.png"}}"#,
        )
        .expect("parses");
        assert!(matches!(
            cmd,
            Command::SourceCreate {
                kind: SourceKind::Image { .. },
                ..
            }
        ));
    }

    #[test]
    fn the_command_schema_generates() {
        let schema = serde_json::to_string(&schemars::schema_for!(Command)).unwrap();
        assert!(schema.contains("scene.take") && schema.contains("item.set_override"));
    }
}
