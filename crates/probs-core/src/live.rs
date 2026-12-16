//! Live state: what each screen shows. Kept apart from the [`crate::model::Project`]
//! because it is not part of the document: taking a scene is not undoable and
//! does not make the project "edited".

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bible::BibleLive;
use crate::clock;
use crate::command::Presenting;
use crate::ids::{OutputId, SceneId, ScreenId, SlideId, SourceId, ThemeId, TimerId};
use crate::model::{Project, TransitionKind, TransitionSpec};
use crate::songs::LyricsLive;
use crate::timers::{MessageContent, MessageLive, TimerLive};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LiveState {
    pub screens: BTreeMap<ScreenId, ScreenLive>,
    /// The outputs showing their screen right now (see [`crate::outputs`]).
    #[serde(default)]
    pub engaged: BTreeSet<OutputId>,
    /// Where each slideshow is; one without an entry has played from slide
    /// 1 since launch.
    #[serde(default)]
    pub slideshows: BTreeMap<SourceId, SlideshowLive>,
    /// What the media side knows about each slideshow (FB-10).
    #[serde(default)]
    pub slide_facts: BTreeMap<SourceId, SlideFacts>,
    /// Where each video and audio element is. It starts from the beginning
    /// when it goes on air (its scene is taken on some screen); one without
    /// an entry stands at its start.
    #[serde(default)]
    pub media: BTreeMap<SourceId, MediaLive>,
    /// Running and stopped timers; one without an entry stands at its start.
    #[serde(default)]
    pub timers: BTreeMap<TimerId, TimerLive>,
    /// The stage message on air.
    #[serde(default)]
    pub message: MessageLive,
    /// The lyrics on air and the selected song (M4).
    #[serde(default)]
    pub lyrics: LyricsLive,
    /// The Bible passage on air and the selected one (M5).
    #[serde(default)]
    pub bible: BibleLive,
    /// What the arrow keys step through: lyrics or Bible, whichever was
    /// picked or shown last.
    #[serde(default)]
    pub presenting: Presenting,
    /// The theme on air (FB-20); the default one at launch.
    #[serde(default)]
    pub theme: ThemeId,
    /// Text from outside per text element (FB-38): fetched from its URL or
    /// pushed with `text.feed`. Shown instead of the element's own text.
    #[serde(default)]
    pub feeds: BTreeMap<SourceId, String>,
}

/// A video's position, anchored in time like a slideshow's: at `since_ms`
/// it was at `position_ms`, and it runs on from there while playing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MediaLive {
    pub position_ms: u64,
    pub since_ms: u64,
    pub playing: bool,
}

impl MediaLive {
    /// Where the video is at `now_ms`, from its start (it may run past the
    /// end: looping wraps it, otherwise the last frame stays).
    pub fn media_ms(&self, now_ms: u64) -> u64 {
        if self.playing {
            self.position_ms + now_ms.saturating_sub(self.since_ms)
        } else {
            self.position_ms
        }
    }

    /// Playing from the start, now.
    pub fn started(now_ms: u64) -> Self {
        Self {
            position_ms: 0,
            since_ms: now_ms,
            playing: true,
        }
    }

    pub fn set_playing(&self, playing: bool, now_ms: u64) -> Self {
        Self {
            position_ms: self.media_ms(now_ms),
            since_ms: now_ms,
            playing,
        }
    }
}

/// The video and audio sources on air: in a scene that is the program (or
/// still fading out) of some screen.
pub fn media_on_air(project: &Project, live: &LiveState) -> BTreeSet<SourceId> {
    media_on_air_by_screen(project, live)
        .into_values()
        .flatten()
        .collect()
}

/// The videos a video countdown counts down (FB-29): its own video while
/// that is on air, or for "any video" every video on air. The countdown
/// shows the one with the most time left.
pub fn countdown_videos(
    project: &Project,
    live: &LiveState,
    video: Option<SourceId>,
) -> Vec<SourceId> {
    media_on_air(project, live)
        .into_iter()
        .filter(|id| video.is_none_or(|v| v == *id))
        .filter(|id| {
            matches!(
                project.sources.get(id).map(|s| &s.kind),
                Some(crate::model::SourceKind::Video { .. })
            )
        })
        .collect()
}

/// [`media_on_air`], screen by screen.
pub fn media_on_air_by_screen(
    project: &Project,
    live: &LiveState,
) -> BTreeMap<ScreenId, BTreeSet<SourceId>> {
    on_air_by_screen(project, live, |kind| {
        matches!(
            kind,
            crate::model::SourceKind::Video { .. } | crate::model::SourceKind::Audio { .. }
        )
    })
}

/// The elements whose sound plays, screen by screen (on that screen's sound
/// outputs and NDI): videos, audio, and live inputs with their sound on.
pub fn sound_on_air_by_screen(
    project: &Project,
    live: &LiveState,
) -> BTreeMap<ScreenId, BTreeSet<SourceId>> {
    on_air_by_screen(project, live, crate::model::SourceKind::plays_sound)
}

/// The visible elements of the kinds `wanted` picks, in a scene that is a
/// screen's program or still fading out, screen by screen.
fn on_air_by_screen(
    project: &Project,
    live: &LiveState,
    wanted: impl Fn(&crate::model::SourceKind) -> bool,
) -> BTreeMap<ScreenId, BTreeSet<SourceId>> {
    let now = clock::now_ms();
    let mut on_air = BTreeMap::new();
    for screen in &project.screens {
        let slot = live.screen(screen.id);
        let fading = slot.transition.filter(|t| t.progress(now) < 1.0);
        let from = fading.and_then(|t| t.from.map(|s| (s, t.from_theme.unwrap_or(live.theme))));
        let mut sources = BTreeSet::new();
        // Each scene in the theme it shows in (FB-25: an element hidden in
        // that theme is not on air).
        for (scene, theme) in slot
            .program
            .map(|s| (s, live.theme))
            .into_iter()
            .chain(from)
        {
            let Some(instance) = screen.instances.get(&scene) else {
                continue;
            };
            for item in instance.items.iter().filter(|i| i.visible) {
                let Some(source) = project.sources.get(&item.source) else {
                    continue;
                };
                if !source.shows_in(theme) {
                    continue;
                }
                if wanted(&source.kind) {
                    sources.insert(item.source);
                }
                // The layers of the slides a slideshow shows (FB-10).
                if let crate::model::SourceKind::Slideshow(show) = &source.kind {
                    for slide in slides_on_air(show, source.id, live, now) {
                        for layer in show.slides[slide].items().iter().filter(|i| i.visible) {
                            if project
                                .sources
                                .get(&layer.source)
                                .is_some_and(|s| s.shows_in(theme) && wanted(&s.kind))
                            {
                                sources.insert(layer.source);
                            }
                        }
                    }
                }
            }
        }
        if !sources.is_empty() {
            on_air.insert(screen.id, sources);
        }
    }
    on_air
}

/// The slides of `show` on air at `now`: the one shown and, while changing,
/// the one before (as indexes into its list).
pub fn slides_on_air(
    show: &crate::slideshow::Slideshow,
    id: SourceId,
    live: &LiveState,
    now: u64,
) -> Vec<usize> {
    let steps = show.timeline(live.slide_facts.get(&id));
    let pos = live.slideshow(id).at(now, &steps);
    std::iter::once(pos.current)
        .chain(pos.previous)
        .filter_map(|n| slide_index(n, steps.len()).map(|i| steps[i].slide))
        .collect()
}

/// A slideshow's position, anchored in time: `slide` was shown at
/// `since_ms` ([`clock::now_ms`]), and while playing it moves on when each
/// slide's time is up. Slide numbers count from 0 over the slides as shown
/// ([`crate::slideshow::Slideshow::timeline`]) and wrap around, so they can
/// be any integer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SlideshowLive {
    pub slide: i64,
    pub since_ms: u64,
    pub playing: bool,
    /// The slide shown before a jump (next, previous, go to), to change from.
    #[serde(default)]
    pub from: Option<i64>,
}

impl Default for SlideshowLive {
    fn default() -> Self {
        Self {
            slide: 0,
            since_ms: 0,
            playing: true,
            from: None,
        }
    }
}

/// What a slideshow shows at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlidePosition {
    pub current: i64,
    /// When `current` came up.
    pub since_ms: u64,
    /// The slide changing out, while `fade` < 1.
    pub previous: Option<i64>,
    /// Progress of the change into `current`, 0 to 1 (1: done).
    pub fade: f32,
    /// When the picture changes next (`u64::MAX`: not by itself).
    pub next_change_ms: u64,
}

/// Slides never change faster than this, whatever the project says.
pub const MIN_SLIDE_MS: u32 = 500;

impl SlideshowLive {
    /// Where the show is at `now_ms`, over `steps` (one per slide as shown).
    pub fn at(&self, now_ms: u64, steps: &[SlideStep]) -> SlidePosition {
        let time = |n: i64| {
            slide_index(n, steps.len())
                .map_or(u64::MAX, |i| steps[i].time_ms.max(u64::from(MIN_SLIDE_MS)))
        };
        let elapsed = now_ms.saturating_sub(self.since_ms);
        let mut current = self.slide;
        let mut into = elapsed;
        if self.playing && !steps.is_empty() {
            // Whole rounds first, then slide by slide.
            let round: u64 = (0..steps.len() as i64).map(|k| time(self.slide + k)).sum();
            let rounds = into / round;
            into -= rounds * round;
            current += i64::try_from(rounds).unwrap_or(0) * steps.len() as i64;
            while into >= time(current) {
                into -= time(current);
                current += 1;
            }
        }
        let since_ms = now_ms - into;
        let previous = if current != self.slide {
            Some(current - 1)
        } else {
            self.from
        };
        let fade_ms =
            slide_index(current, steps.len()).map_or(0, |i| steps[i].fade_ms.min(time(current)));
        let fade = match previous {
            Some(_) if fade_ms > 0 && into < fade_ms => into as f32 / fade_ms as f32,
            _ => 1.0,
        };
        let next_change_ms = if fade < 1.0 {
            now_ms
        } else if self.playing && !steps.is_empty() {
            since_ms.saturating_add(time(current))
        } else {
            u64::MAX
        };
        SlidePosition {
            current,
            since_ms,
            previous: previous.filter(|_| fade < 1.0),
            fade,
            next_change_ms,
        }
    }

    /// Jumps to `slide` now, changing from what is shown.
    pub fn jump(&self, slide: i64, now_ms: u64, steps: &[SlideStep]) -> Self {
        let current = self.at(now_ms, steps).current;
        Self {
            slide,
            since_ms: now_ms,
            playing: self.playing,
            from: (slide != current).then_some(current),
        }
    }

    /// Plays or pauses on the slide shown now.
    pub fn set_playing(&self, playing: bool, now_ms: u64, steps: &[SlideStep]) -> Self {
        Self {
            slide: self.at(now_ms, steps).current,
            since_ms: now_ms,
            playing,
            from: None,
        }
    }

    /// The same moment over new steps (a folder gained an image, a video's
    /// length became known): the slide shown stays, with its time so far.
    pub fn rebase(&self, now_ms: u64, old: &[SlideStep]) -> Self {
        let pos = self.at(now_ms, old);
        Self {
            slide: pos.current,
            since_ms: pos.since_ms,
            playing: self.playing,
            from: pos.previous,
        }
    }
}

/// One slide as shown, in a slideshow's timeline (FB-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlideStep {
    /// The slide in the slideshow's list.
    pub slide: usize,
    /// The image of a folder or images slide.
    pub image: usize,
    pub time_ms: u64,
    /// How long the change into it takes (0: cut).
    pub fade_ms: u64,
}

/// What only the media side knows about a slideshow (FB-10): how many
/// images each folder slide has now and how long each until-its-video-ends
/// slide's video plays. The app reports it (`slideshow.facts`), so the
/// playhead counts the same slides and times everywhere.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SlideFacts {
    #[serde(default)]
    pub images: BTreeMap<SlideId, usize>,
    #[serde(default)]
    pub video_ms: BTreeMap<SlideId, u64>,
}

/// Slide `n` of a show with `count` slides (`None` when it has none).
pub fn slide_index(n: i64, count: usize) -> Option<usize> {
    let count = i64::try_from(count).ok().filter(|c| *c > 0)?;
    usize::try_from(n.rem_euclid(count)).ok()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenLive {
    /// On air.
    pub program: Option<SceneId>,
    /// Cued (Studio mode).
    pub preview: Option<SceneId>,
    /// The transition to `program`, while it runs (and a little after).
    #[serde(default)]
    pub transition: Option<Transition>,
    /// A panic button is active: black or the logo is shown instead of
    /// `program` until a scene is taken or the screen is restored.
    #[serde(default)]
    pub panic: Option<Panic>,
    /// [`clock::now_ms`] when `program` went on air (FB-36: layers that
    /// hide after a while count from here).
    #[serde(default)]
    pub since_ms: u64,
}

/// A transition from one scene to the current program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Transition {
    /// What was on air before (`None`: black).
    pub from: Option<SceneId>,
    pub spec: TransitionSpec,
    /// [`clock::now_ms`] when it started.
    pub started_ms: u64,
    /// The theme `from` shows in when the theme changed with it (FB-20);
    /// `None`: the theme on air.
    #[serde(default)]
    pub from_theme: Option<ThemeId>,
    /// When `from` went on air (FB-36).
    #[serde(default)]
    pub from_since_ms: u64,
}

impl Transition {
    /// How far along it is at `now_ms`, from 0 to 1.
    pub fn progress(&self, now_ms: u64) -> f32 {
        if self.spec.kind == TransitionKind::Cut || self.spec.duration_ms == 0 {
            return 1.0;
        }
        let elapsed = now_ms.saturating_sub(self.started_ms) as f32;
        (elapsed / self.spec.duration_ms as f32).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Panic {
    Black,
    Logo,
}

impl ScreenLive {
    /// Puts `scene` on air with a transition, and ends any panic. Returns
    /// whether anything changed.
    pub fn go_live(&mut self, scene: Option<SceneId>, spec: TransitionSpec) -> bool {
        if self.program == scene && self.panic.is_none() {
            return false;
        }
        let from = if self.panic.is_some() {
            None
        } else {
            self.program
        };
        let now = clock::now_ms();
        self.transition = Some(Transition {
            from,
            spec,
            started_ms: now,
            from_theme: None,
            from_since_ms: self.since_ms,
        });
        self.program = scene;
        self.since_ms = now;
        self.panic = None;
        true
    }

    /// Takes the preview ("Transition"): it goes on air, and the scene that
    /// was on air goes into Preview, so a second take goes back (FB-16).
    /// Nothing happens without a preview.
    pub fn take_preview(&mut self, spec: TransitionSpec) -> bool {
        let Some(next) = self.preview else {
            return false;
        };
        let was = self.program;
        let changed = self.go_live(Some(next), spec);
        self.preview = was;
        changed
    }
}

impl LiveState {
    pub fn screen(&self, id: ScreenId) -> ScreenLive {
        self.screens.get(&id).copied().unwrap_or_default()
    }

    pub fn slideshow(&self, id: SourceId) -> SlideshowLive {
        self.slideshows.get(&id).copied().unwrap_or_default()
    }

    pub fn media(&self, id: SourceId) -> MediaLive {
        self.media.get(&id).copied().unwrap_or_default()
    }

    pub fn timer(&self, id: TimerId) -> TimerLive {
        self.timers.get(&id).copied().unwrap_or_default()
    }

    /// Starts the videos that just went on air from the beginning, and
    /// forgets the ones that left (so they stand on their first frame).
    pub fn follow_media(&mut self, before: &BTreeSet<SourceId>, after: &BTreeSet<SourceId>) {
        let now = clock::now_ms();
        for id in after.difference(before) {
            self.media.insert(*id, MediaLive::started(now));
        }
        for id in before.difference(after) {
            self.media.remove(id);
        }
    }

    /// Drops what no longer exists after a document change or undo: removed
    /// screens, and scenes that were deleted.
    pub fn retain_valid(&mut self, project: &Project) {
        self.screens.retain(|id, _| project.screen(*id).is_some());
        self.slideshows
            .retain(|id, _| project.sources.contains_key(id));
        self.media.retain(|id, _| project.sources.contains_key(id));
        self.timers.retain(|id, _| project.timers.contains_key(id));
        let gone = |c: &Option<MessageContent>| matches!(c, Some(MessageContent::Saved { message }) if !project.messages.contains_key(message));
        if gone(&self.message.current) {
            self.message.current = None;
        }
        if gone(&self.message.previous) {
            self.message.previous = None;
        }
        for live in self.screens.values_mut() {
            for slot in [&mut live.program, &mut live.preview] {
                if slot.is_some_and(|s| project.scene(s).is_none()) {
                    *slot = None;
                }
            }
        }
    }
}
