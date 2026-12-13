//! Applying a [`Command`] to the project and the live state. Pure and
//! synchronous, so every rule is unit-tested without the engine thread.
//! Undo and redo are the engine's job ([`crate::engine`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::command::{Command, Ref};
use crate::ids::{ItemId, MessageId, SceneId, ScreenId, SourceId, TimerId};
use crate::live::LiveState;
use crate::model::{
    Mode, Project, SceneDef, SceneInstance, SceneItem, Screen, Size, Source, SourceKind,
    StageMessage, TimerDef, TimerKind, Transform,
};
use crate::timers::{self, MessageContent, TimerAction};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum CommandError {
    #[error("no {kind} matches {reference:?}")]
    NotFound { kind: String, reference: String },
    #[error("more than one {kind} is called {reference:?}: use its id")]
    Ambiguous { kind: String, reference: String },
    #[error("{message}")]
    Invalid { message: String },
}

impl CommandError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid {
            message: message.into(),
        }
    }

    fn not_found(kind: &str, reference: impl ToString) -> Self {
        Self::NotFound {
            kind: kind.into(),
            reference: reference.to_string(),
        }
    }
}

/// What a successful command reports back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reply {
    /// The id of what a `*.create` or `item.add` command made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
}

impl Reply {
    fn created(id: impl ToString) -> Self {
        Self {
            created: Some(id.to_string()),
        }
    }
}

/// Applies `command`. On error nothing has changed only if the caller works
/// on a copy, which the engine does.
pub fn apply(
    project: &mut Project,
    live: &mut LiveState,
    command: &Command,
) -> Result<Reply, CommandError> {
    let media_before = crate::live::media_on_air(project, live);
    let reply = match command {
        Command::ProjectUpdate { mode, transition } => {
            if let Some(mode) = mode {
                project.settings.mode = *mode;
            }
            if let Some(transition) = transition {
                project.settings.default_transition = *transition;
            }
            Reply::default()
        }
        Command::ScreenCreate {
            name,
            width,
            height,
            fps,
        } => {
            let size = Size {
                width: width.unwrap_or(1920),
                height: height.unwrap_or(1080),
            };
            check_size(size)?;
            let mut screen = Screen::new(non_empty(name)?, size, fps.unwrap_or_default());
            for scene in &project.scenes {
                screen.instances.insert(scene.id, SceneInstance::default());
            }
            let id = screen.id;
            project.screens.push(screen);
            Reply::created(id)
        }
        Command::ScreenUpdate {
            screen,
            name,
            width,
            height,
            fps,
            linked,
            mode,
            transition,
        } => {
            let id = resolve_screen(project, screen)?;
            let name = name.as_deref().map(non_empty).transpose()?;
            let s = screen_mut(project, id)?;
            let size = Size {
                width: width.unwrap_or(s.canvas.width),
                height: height.unwrap_or(s.canvas.height),
            };
            check_size(size)?;
            s.canvas = size;
            if let Some(name) = name {
                s.name = name;
            }
            if let Some(fps) = fps {
                s.fps = *fps;
            }
            if let Some(linked) = linked {
                s.linked = *linked;
            }
            if let Some(mode) = mode {
                s.mode = *mode;
            }
            if let Some(transition) = transition {
                s.transition = Some(*transition);
            }
            Reply::default()
        }
        Command::ScreenResetTransition { screen } => {
            let id = resolve_screen(project, screen)?;
            screen_mut(project, id)?.transition = None;
            Reply::default()
        }
        Command::ScreenDelete { screen } => {
            let id = resolve_screen(project, screen)?;
            project.screens.retain(|s| s.id != id);
            live.screens.remove(&id);
            Reply::default()
        }
        Command::ScreenMove { screen, index } => {
            let id = resolve_screen(project, screen)?;
            move_to(&mut project.screens, |s| s.id == id, *index);
            Reply::default()
        }

        Command::SceneCreate { name, color } => {
            let mut scene = SceneDef::new(non_empty(name)?);
            scene.color = *color;
            let id = scene.id;
            for screen in &mut project.screens {
                screen.instances.insert(id, SceneInstance::default());
            }
            project.scenes.push(scene);
            Reply::created(id)
        }
        Command::SceneUpdate {
            scene,
            name,
            color,
            clear_color,
            hotkey,
        } => {
            let id = resolve_scene(project, scene)?;
            let name = name.as_deref().map(non_empty).transpose()?;
            let s = project
                .scenes
                .iter_mut()
                .find(|s| s.id == id)
                .ok_or_else(|| CommandError::not_found("scene", id))?;
            if let Some(name) = name {
                s.name = name;
            }
            if *clear_color {
                s.color = None;
            } else if let Some(color) = color {
                s.color = Some(*color);
            }
            if let Some(hotkey) = hotkey {
                s.hotkey = (!hotkey.is_empty()).then(|| hotkey.clone());
            }
            Reply::default()
        }
        Command::SceneDuplicate { scene, name } => {
            let id = resolve_scene(project, scene)?;
            let index = project
                .scenes
                .iter()
                .position(|s| s.id == id)
                .ok_or_else(|| CommandError::not_found("scene", id))?;
            let original = &project.scenes[index];
            let name = match name {
                Some(name) => non_empty(name)?,
                None => copy_name(project, &original.name),
            };
            let mut copy = SceneDef::new(name);
            copy.color = original.color;
            let new_id = copy.id;
            for screen in &mut project.screens {
                let instance = screen
                    .instances
                    .get(&id)
                    .map(|i| SceneInstance {
                        excluded: i.excluded,
                        items: i
                            .items
                            .iter()
                            .map(|item| SceneItem {
                                id: ItemId::new(),
                                ..item.clone()
                            })
                            .collect(),
                    })
                    .unwrap_or_default();
                screen.instances.insert(new_id, instance);
            }
            project.scenes.insert(index + 1, copy);
            Reply::created(new_id)
        }
        Command::SceneDelete { scene } => {
            let id = resolve_scene(project, scene)?;
            project.scenes.retain(|s| s.id != id);
            for screen in &mut project.screens {
                screen.instances.remove(&id);
            }
            live.retain_valid(project);
            Reply::default()
        }
        Command::SceneMove { scene, index } => {
            let id = resolve_scene(project, scene)?;
            move_to(&mut project.scenes, |s| s.id == id, *index);
            Reply::default()
        }
        Command::SceneSetExcluded {
            screen,
            scene,
            excluded,
        } => {
            let screen = resolve_screen(project, screen)?;
            let scene = resolve_scene(project, scene)?;
            screen_mut(project, screen)?
                .instances
                .entry(scene)
                .or_default()
                .excluded = *excluded;
            Reply::default()
        }

        Command::SceneCue { scene, screen } => {
            let scene = resolve_scene(project, scene)?;
            for id in targets(project, screen.as_ref())? {
                let Some(s) = project.screen(id) else {
                    continue;
                };
                if s.excludes(scene) {
                    continue;
                }
                let slot = live.screens.entry(id).or_default();
                match project.mode_of(s) {
                    Mode::Studio => slot.preview = Some(scene),
                    Mode::Direct => slot.go_live(Some(scene), project.transition_of(s)),
                }
            }
            Reply::default()
        }
        Command::SceneTake { scene, screen } => {
            let scene = scene
                .as_ref()
                .map(|r| resolve_scene(project, r))
                .transpose()?;
            for id in targets(project, screen.as_ref())? {
                let Some(s) = project.screen(id) else {
                    continue;
                };
                let slot = live.screens.entry(id).or_default();
                let next = scene.or(slot.preview);
                if let Some(next) = next.filter(|n| !s.excludes(*n)) {
                    slot.go_live(Some(next), project.transition_of(s));
                }
            }
            Reply::default()
        }
        Command::TransitionAll => {
            for (id, slot) in &mut live.screens {
                let Some(screen) = project.screen(*id) else {
                    continue;
                };
                if slot.preview.is_some() {
                    slot.go_live(slot.preview, project.transition_of(screen));
                }
            }
            Reply::default()
        }
        Command::ScreenPanic { screen, to } => {
            let ids = match screen {
                Some(r) => vec![resolve_screen(project, r)?],
                None => project.screens.iter().map(|s| s.id).collect(),
            };
            for id in ids {
                let slot = live.screens.entry(id).or_default();
                slot.panic = Some(*to);
                slot.transition = None;
            }
            Reply::default()
        }
        Command::ScreenRestore { screen } => {
            let ids = match screen {
                Some(r) => vec![resolve_screen(project, r)?],
                None => project.screens.iter().map(|s| s.id).collect(),
            };
            for id in ids {
                let Some(s) = project.screen(id) else {
                    continue;
                };
                let spec = project.transition_of(s);
                let slot = live.screens.entry(id).or_default();
                if slot.panic.is_some() {
                    let program = slot.program;
                    slot.program = None;
                    slot.go_live(program, spec);
                }
            }
            Reply::default()
        }
        Command::SlideshowNext { source }
        | Command::SlideshowPrevious { source }
        | Command::SlideshowGoTo { source, .. }
        | Command::SlideshowPlay { source }
        | Command::SlideshowPause { source } => {
            let id = resolve_source(project, source)?;
            let Some(SourceKind::Slideshow { interval_ms, .. }) =
                project.sources.get(&id).map(|s| &s.kind)
            else {
                return Err(CommandError::invalid(format!(
                    "{} is not a slideshow",
                    project.sources.get(&id).map_or("the element", |s| &s.name)
                )));
            };
            let now = clock::now_ms();
            let state = live.slideshow(id);
            let shown = state.at(now, *interval_ms, 0).current;
            let next = match command {
                Command::SlideshowNext { .. } => state.jump(shown + 1, now, *interval_ms),
                Command::SlideshowPrevious { .. } => state.jump(shown - 1, now, *interval_ms),
                Command::SlideshowGoTo { slide, .. } => {
                    state.jump(i64::try_from(*slide).unwrap_or(0), now, *interval_ms)
                }
                Command::SlideshowPlay { .. } => state.set_playing(true, now, *interval_ms),
                _ => state.set_playing(false, now, *interval_ms),
            };
            live.slideshows.insert(id, next);
            Reply::default()
        }
        Command::MediaPlay { source }
        | Command::MediaPause { source }
        | Command::MediaRestart { source } => {
            let id = resolve_source(project, source)?;
            if !matches!(
                project.sources.get(&id).map(|s| &s.kind),
                Some(SourceKind::Video { .. } | SourceKind::Audio { .. })
            ) {
                return Err(CommandError::invalid(format!(
                    "{} is not a video or audio element",
                    project.sources.get(&id).map_or("the element", |s| &s.name)
                )));
            }
            let now = clock::now_ms();
            let state = live.media(id);
            let next = match command {
                Command::MediaPlay { .. } => state.set_playing(true, now),
                Command::MediaPause { .. } => state.set_playing(false, now),
                _ => crate::live::MediaLive::started(now),
            };
            live.media.insert(id, next);
            return Ok(Reply::default());
        }
        Command::TimerCreate {
            name,
            kind,
            overrun,
        } => {
            check_timer_kind(kind)?;
            let timer = TimerDef {
                id: TimerId::new(),
                name: non_empty(name)?,
                kind: kind.clone(),
                overrun: *overrun,
            };
            let id = timer.id;
            project.timers.insert(id, timer);
            Reply::created(id)
        }
        Command::TimerUpdate {
            timer,
            name,
            kind,
            overrun,
        } => {
            let id = resolve_timer(project, timer)?;
            let name = name.as_deref().map(non_empty).transpose()?;
            if let Some(kind) = kind {
                check_timer_kind(kind)?;
            }
            let def = project
                .timers
                .get_mut(&id)
                .ok_or_else(|| CommandError::not_found("timer", id))?;
            if let Some(name) = name {
                def.name = name;
            }
            if let Some(kind) = kind {
                if *kind != def.kind {
                    // A new kind or duration starts from the top.
                    live.timers.remove(&id);
                }
                def.kind = kind.clone();
            }
            if let Some(overrun) = overrun {
                def.overrun = *overrun;
            }
            Reply::default()
        }
        Command::TimerDelete { timer } => {
            let id = resolve_timer(project, timer)?;
            project.timers.shift_remove(&id);
            live.timers.remove(&id);
            Reply::default()
        }
        Command::TimerStart { timer }
        | Command::TimerStop { timer }
        | Command::TimerReset { timer }
        | Command::TimerSet { timer, .. }
        | Command::TimerAdjust { timer, .. } => {
            let id = resolve_timer(project, timer)?;
            let def = project
                .timers
                .get(&id)
                .ok_or_else(|| CommandError::not_found("timer", id))?;
            if matches!(def.kind, TimerKind::CountdownTo { .. }) {
                return Err(CommandError::invalid(format!(
                    "{} counts down to a time of day: change its time instead",
                    def.name
                )));
            }
            let action = match command {
                Command::TimerStart { .. } => TimerAction::Start,
                Command::TimerStop { .. } => TimerAction::Stop,
                Command::TimerReset { .. } => TimerAction::Reset,
                Command::TimerSet { seconds, .. } => TimerAction::Set(*seconds),
                Command::TimerAdjust { seconds, .. } => TimerAction::Adjust(*seconds),
                _ => return Err(CommandError::invalid("not a timer action")),
            };
            let next = timers::act(def, &live.timer(id), action, clock::now_ms());
            live.timers.insert(id, next);
            Reply::default()
        }
        Command::MessageCreate { name, text } => {
            let message = StageMessage {
                id: MessageId::new(),
                name: non_empty(name)?,
                text: text.clone(),
            };
            let id = message.id;
            project.messages.insert(id, message);
            Reply::created(id)
        }
        Command::MessageUpdate {
            message,
            name,
            text,
        } => {
            let id = resolve_message(project, message)?;
            let name = name.as_deref().map(non_empty).transpose()?;
            let m = project
                .messages
                .get_mut(&id)
                .ok_or_else(|| CommandError::not_found("message", id))?;
            if let Some(name) = name {
                m.name = name;
            }
            if let Some(text) = text {
                m.text.clone_from(text);
            }
            Reply::default()
        }
        Command::MessageDelete { message } => {
            let id = resolve_message(project, message)?;
            project.messages.shift_remove(&id);
            live.retain_valid(project);
            Reply::default()
        }
        Command::MessageShow { message } => {
            let id = resolve_message(project, message)?;
            live.message
                .change(Some(MessageContent::Saved { message: id }), clock::now_ms());
            Reply::default()
        }
        Command::MessageShowText { text } => {
            if text.trim().is_empty() {
                return Err(CommandError::invalid("the message is empty"));
            }
            live.message.change(
                Some(MessageContent::Text { text: text.clone() }),
                clock::now_ms(),
            );
            Reply::default()
        }
        Command::MessageHide => {
            live.message.change(None, clock::now_ms());
            Reply::default()
        }
        Command::ScreenSetAudio {
            screen,
            gain_db,
            muted,
        } => {
            let id = resolve_screen(project, screen)?;
            let audio = &mut screen_mut(project, id)?.audio;
            if let Some(gain) = gain_db {
                if !gain.is_finite() {
                    return Err(CommandError::invalid("the gain must be a number"));
                }
                audio.gain_db = gain.clamp(-96.0, 24.0);
            }
            if let Some(muted) = muted {
                audio.muted = *muted;
            }
            Reply::default()
        }
        Command::ScreenSetLogo { screen, source } => {
            let id = resolve_screen(project, screen)?;
            let source = source
                .as_ref()
                .map(|r| resolve_source(project, r))
                .transpose()?;
            screen_mut(project, id)?.logo = source;
            Reply::default()
        }
        Command::ScreenClear { screen } => {
            match screen {
                Some(r) => {
                    let id = resolve_screen(project, r)?;
                    live.screens.remove(&id);
                }
                None => live.screens.clear(),
            }
            Reply::default()
        }

        Command::SourceCreate { name, kind, props } => {
            let mut source = Source::new(non_empty(name)?, kind.clone());
            if let Some(props) = props {
                source.props = source.props.merged(props);
            }
            let id = source.id;
            project.sources.insert(id, source);
            Reply::created(id)
        }
        Command::SourceUpdate { source, name, kind } => {
            let id = resolve_source(project, source)?;
            let name = name.as_deref().map(non_empty).transpose()?;
            let s = source_mut(project, id)?;
            if let Some(name) = name {
                s.name = name;
            }
            if let Some(kind) = kind {
                s.kind = kind.clone();
            }
            Reply::default()
        }
        Command::SourceSetProp { source, key, value } => {
            let id = resolve_source(project, source)?;
            source_mut(project, id)?
                .props
                .set(non_empty(key)?, value.clone());
            Reply::default()
        }
        Command::SourceRemoveProp { source, key } => {
            let id = resolve_source(project, source)?;
            source_mut(project, id)?.props.remove(key);
            Reply::default()
        }
        Command::SourceDelete { source } => {
            let id = resolve_source(project, source)?;
            project.sources.shift_remove(&id);
            for screen in &mut project.screens {
                for instance in screen.instances.values_mut() {
                    instance.items.retain(|i| i.source != id);
                }
            }
            Reply::default()
        }

        Command::ItemAdd {
            screen,
            scene,
            source,
            transform,
        } => {
            let screen = resolve_screen(project, screen)?;
            let scene = resolve_scene(project, scene)?;
            let source = resolve_source(project, source)?;
            let s = screen_mut(project, screen)?;
            let item = SceneItem::new(source, transform.unwrap_or(Transform::fill(s.canvas)));
            let id = item.id;
            s.instances.entry(scene).or_default().items.push(item);
            Reply::created(id)
        }
        Command::ItemUpdate {
            item,
            name,
            transform,
            opacity,
            visible,
            locked,
            blend,
        } => {
            let i = item_mut(project, *item)?;
            if let Some(name) = name {
                i.name = (!name.trim().is_empty()).then(|| name.trim().to_owned());
            }
            if let Some(transform) = transform {
                i.transform = *transform;
            }
            if let Some(opacity) = opacity {
                i.opacity = opacity.clamp(0.0, 1.0);
            }
            if let Some(visible) = visible {
                i.visible = *visible;
            }
            if let Some(locked) = locked {
                i.locked = *locked;
            }
            if let Some(blend) = blend {
                i.blend = *blend;
            }
            Reply::default()
        }
        Command::ItemMove { item, index } => {
            let (screen, scene, _) = project
                .item(*item)
                .ok_or_else(|| CommandError::not_found("item", item))?;
            let items = &mut screen_mut(project, screen)?
                .instances
                .entry(scene)
                .or_default()
                .items;
            move_to(items, |i| i.id == *item, *index);
            Reply::default()
        }
        Command::ItemRemove { item } => {
            let (screen, scene, _) = project
                .item(*item)
                .ok_or_else(|| CommandError::not_found("item", item))?;
            screen_mut(project, screen)?
                .instances
                .entry(scene)
                .or_default()
                .items
                .retain(|i| i.id != *item);
            Reply::default()
        }
        Command::ItemSetOverride { item, key, value } => {
            let key = non_empty(key)?;
            item_mut(project, *item)?.overrides.set(key, value.clone());
            Reply::default()
        }
        Command::ItemResetOverride { item, key } => {
            item_mut(project, *item)?.overrides.remove(key);
            Reply::default()
        }
        Command::ItemsCopyToScreen { scene, from, to } => {
            let scene = resolve_scene(project, scene)?;
            let from = resolve_screen(project, from)?;
            let to = resolve_screen(project, to)?;
            if from == to {
                return Err(CommandError::invalid("copy to the same screen"));
            }
            let source = project
                .screen(from)
                .ok_or_else(|| CommandError::not_found("screen", from))?;
            let from_size = source.canvas;
            let items = source
                .instances
                .get(&scene)
                .map(|i| i.items.clone())
                .unwrap_or_default();
            let target = screen_mut(project, to)?;
            let to_size = target.canvas;
            let instance = target.instances.entry(scene).or_default();
            for item in items {
                instance.items.push(SceneItem {
                    id: ItemId::new(),
                    transform: item.transform.scaled(from_size, to_size),
                    ..item
                });
            }
            Reply::default()
        }

        Command::OutputAdd { .. }
        | Command::OutputRemove { .. }
        | Command::OutputEngage { .. }
        | Command::OutputDisengage { .. } => {
            return Err(CommandError::invalid(
                "output commands are applied by the engine",
            ));
        }
        Command::Undo | Command::Redo => {
            return Err(CommandError::invalid(
                "undo and redo are handled by the engine",
            ));
        }
        Command::SongCreate { .. }
        | Command::SongUpdate { .. }
        | Command::SongDelete { .. }
        | Command::LyricsSelectSong { .. }
        | Command::LyricsSetArrangement { .. }
        | Command::LyricsShowSlide { .. }
        | Command::LyricsShowSection { .. }
        | Command::LyricsNext
        | Command::LyricsPrevious
        | Command::LyricsClear
        | Command::BibleSelect { .. }
        | Command::BibleShow { .. }
        | Command::BibleSetTranslation { .. }
        | Command::BibleSetSplit { .. }
        | Command::BibleShowSlide { .. }
        | Command::BibleNext
        | Command::BiblePrevious
        | Command::BibleClear
        | Command::BibleAddTranslation { .. }
        | Command::BibleDeleteTranslation { .. } => {
            return Err(CommandError::invalid(
                "song, lyrics and Bible commands are applied by the engine",
            ));
        }
    };
    let media_after = crate::live::media_on_air(project, live);
    if media_after != media_before {
        live.follow_media(&media_before, &media_after);
    }
    Ok(reply)
}

/// The screens a live command acts on: the given one (plus, if it is linked,
/// every linked screen), or every linked screen.
fn targets(project: &Project, screen: Option<&Ref>) -> Result<Vec<ScreenId>, CommandError> {
    let linked = || {
        project
            .screens
            .iter()
            .filter(|s| s.linked)
            .map(|s| s.id)
            .collect()
    };
    match screen {
        None => Ok(linked()),
        Some(r) => {
            let id = resolve_screen(project, r)?;
            let linked_screen = project.screen(id).is_some_and(|s| s.linked);
            Ok(if linked_screen { linked() } else { vec![id] })
        }
    }
}

/// Resolves `r` against items with an id and a name: exact id first, then a
/// unique case-insensitive name.
fn resolve<I: Copy + ToString>(
    kind: &str,
    r: &Ref,
    all: impl Iterator<Item = (I, String)> + Clone,
) -> Result<I, CommandError> {
    let wanted = r.0.trim();
    if let Some((id, _)) = all.clone().find(|(id, _)| id.to_string() == wanted) {
        return Ok(id);
    }
    let mut named = all.filter(|(_, name)| name.trim().eq_ignore_ascii_case(wanted));
    match (named.next(), named.next()) {
        (Some((id, _)), None) => Ok(id),
        (Some(_), Some(_)) => Err(CommandError::Ambiguous {
            kind: kind.into(),
            reference: wanted.into(),
        }),
        (None, _) => Err(CommandError::not_found(kind, wanted)),
    }
}

pub fn resolve_screen(project: &Project, r: &Ref) -> Result<ScreenId, CommandError> {
    resolve(
        "screen",
        r,
        project.screens.iter().map(|s| (s.id, s.name.clone())),
    )
}

pub fn resolve_scene(project: &Project, r: &Ref) -> Result<SceneId, CommandError> {
    resolve(
        "scene",
        r,
        project.scenes.iter().map(|s| (s.id, s.name.clone())),
    )
}

pub fn resolve_source(project: &Project, r: &Ref) -> Result<SourceId, CommandError> {
    resolve(
        "source",
        r,
        project.sources.values().map(|s| (s.id, s.name.clone())),
    )
}

pub fn resolve_timer(project: &Project, r: &Ref) -> Result<TimerId, CommandError> {
    resolve(
        "timer",
        r,
        project.timers.values().map(|t| (t.id, t.name.clone())),
    )
}

pub fn resolve_message(project: &Project, r: &Ref) -> Result<MessageId, CommandError> {
    resolve(
        "message",
        r,
        project.messages.values().map(|m| (m.id, m.name.clone())),
    )
}

fn check_timer_kind(kind: &TimerKind) -> Result<(), CommandError> {
    match kind {
        TimerKind::Countdown { seconds } if i64::from(*seconds) > timers::MAX_SECONDS => {
            Err(CommandError::invalid("a countdown can be at most 99 hours"))
        }
        TimerKind::CountdownTo { time } if timers::parse_time_of_day(time).is_none() => Err(
            CommandError::invalid(format!("{time:?} is not a time like 10:30")),
        ),
        _ => Ok(()),
    }
}

fn screen_mut(project: &mut Project, id: ScreenId) -> Result<&mut Screen, CommandError> {
    project
        .screen_mut(id)
        .ok_or_else(|| CommandError::not_found("screen", id))
}

fn source_mut(project: &mut Project, id: SourceId) -> Result<&mut Source, CommandError> {
    project
        .sources
        .get_mut(&id)
        .ok_or_else(|| CommandError::not_found("source", id))
}

fn item_mut(project: &mut Project, id: ItemId) -> Result<&mut SceneItem, CommandError> {
    project
        .item_mut(id)
        .ok_or_else(|| CommandError::not_found("item", id))
}

fn non_empty(text: &str) -> Result<String, CommandError> {
    let text = text.trim();
    if text.is_empty() {
        Err(CommandError::invalid("a name cannot be empty"))
    } else {
        Ok(text.to_owned())
    }
}

fn check_size(size: Size) -> Result<(), CommandError> {
    const MAX: u32 = 16_384;
    if size.width == 0 || size.height == 0 || size.width > MAX || size.height > MAX {
        return Err(CommandError::invalid(format!(
            "a canvas must be between 1×1 and {MAX}×{MAX} pixels"
        )));
    }
    Ok(())
}

/// Moves the element matching `is` to `index` (clamped to the end).
/// "<name> copy", or "<name> copy 2", 3, … when that name is taken.
fn copy_name(project: &Project, name: &str) -> String {
    let taken = |candidate: &str| {
        project
            .scenes
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(candidate))
    };
    let first = format!("{name} copy");
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|n| format!("{name} copy {n}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or(first)
}

fn move_to<T>(list: &mut Vec<T>, is: impl Fn(&T) -> bool, index: usize) {
    if let Some(from) = list.iter().position(is) {
        let element = list.remove(from);
        list.insert(index.min(list.len()), element);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModeOverride;
    use crate::props::{PropValue, Rgba, keys};

    struct Fixture {
        project: Project,
        live: LiveState,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                project: Project::default(),
                live: LiveState::default(),
            }
        }

        fn run(&mut self, command: Command) -> Result<Reply, CommandError> {
            apply(&mut self.project, &mut self.live, &command)
        }

        fn ok(&mut self, json: &str) -> Option<String> {
            let command: Command = serde_json::from_str(json).expect("valid command JSON");
            self.run(command).expect("command succeeds").created
        }
    }

    #[test]
    fn scenes_appear_on_every_screen_old_and_new() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"LED wall","width":3840,"height":1080}"#);
        f.ok(r#"{"type":"scene.create","name":"Welcome"}"#);
        f.ok(r#"{"type":"scene.create","name":"Worship"}"#);
        f.ok(r#"{"type":"screen.create","name":"Stage","fps":"60"}"#);
        for screen in &f.project.screens {
            assert_eq!(screen.instances.len(), 2, "{} misses scenes", screen.name);
        }
        f.ok(r#"{"type":"scene.delete","scene":"welcome"}"#);
        assert!(f.project.screens.iter().all(|s| s.instances.len() == 1));
        assert_eq!(f.project.screens[1].fps.label(), "60");
    }

    #[test]
    fn references_take_ids_or_unique_names() {
        let mut f = Fixture::new();
        let id = f.ok(r#"{"type":"scene.create","name":"Welcome"}"#).unwrap();
        let by_id = format!(r#"{{"type":"scene.update","scene":"{id}","name":"Hello"}}"#);
        f.ok(&by_id);
        assert_eq!(f.project.scenes[0].name, "Hello");
        f.ok(r#"{"type":"scene.create","name":"hello"}"#);
        let err = f
            .run(Command::SceneDelete {
                scene: "HELLO".into(),
            })
            .unwrap_err();
        assert!(matches!(err, CommandError::Ambiguous { .. }));
        let err = f
            .run(Command::SceneDelete {
                scene: "nope".into(),
            })
            .unwrap_err();
        assert_eq!(err.to_string(), r#"no scene matches "nope""#);
    }

    #[test]
    fn linked_screens_switch_together_except_where_excluded() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"screen.create","name":"Side"}"#);
        f.ok(r#"{"type":"screen.create","name":"Stream"}"#);
        f.ok(r#"{"type":"screen.update","screen":"Stream","linked":false}"#);
        f.ok(r#"{"type":"scene.create","name":"Sermon"}"#);
        f.ok(r#"{"type":"scene.set_excluded","screen":"Side","scene":"Sermon","excluded":true}"#);
        let [wall, side, stream] = [0, 1, 2].map(|i| f.project.screens[i].id);
        let sermon = f.project.scenes[0].id;

        f.ok(r#"{"type":"scene.cue","scene":"Sermon","screen":"Wall"}"#);
        assert_eq!(f.live.screen(wall).preview, Some(sermon));
        assert_eq!(f.live.screen(side).preview, None, "excluded");
        assert_eq!(f.live.screen(stream).preview, None, "not linked");

        f.ok(r#"{"type":"scene.take"}"#);
        assert_eq!(f.live.screen(wall).program, Some(sermon));
        assert_eq!(f.live.screen(side).program, None);

        f.ok(r#"{"type":"scene.take","scene":"Sermon","screen":"Stream"}"#);
        assert_eq!(f.live.screen(stream).program, Some(sermon));
    }

    #[test]
    fn direct_screens_go_live_on_cue() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"screen.create","name":"Stage"}"#);
        f.run(Command::ScreenUpdate {
            screen: "Stage".into(),
            name: None,
            width: None,
            height: None,
            fps: None,
            linked: None,
            mode: Some(ModeOverride::Direct),
            transition: None,
        })
        .unwrap();
        f.ok(r#"{"type":"scene.create","name":"Prayer"}"#);
        f.ok(r#"{"type":"scene.cue","scene":"Prayer"}"#);
        let [wall, stage] = [0, 1].map(|i| f.project.screens[i].id);
        let prayer = f.project.scenes[0].id;
        assert_eq!(f.live.screen(wall).preview, Some(prayer));
        assert_eq!(f.live.screen(wall).program, None);
        assert_eq!(f.live.screen(stage).program, Some(prayer));

        f.ok(r#"{"type":"transition.all"}"#);
        assert_eq!(f.live.screen(wall).program, Some(prayer));
    }

    #[test]
    fn items_inherit_until_overridden_and_follow_global_changes() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"Worship"}"#);
        f.ok(r#"{"type":"source.create","name":"Lyrics","kind":{"type":"lyrics_current"}}"#);
        let a: ItemId = f
            .ok(r#"{"type":"item.add","screen":"Wall","scene":"Worship","source":"Lyrics"}"#)
            .unwrap()
            .parse()
            .unwrap();
        let b: ItemId = f
            .ok(r#"{"type":"item.add","screen":"Wall","scene":"Worship","source":"Lyrics"}"#)
            .unwrap()
            .parse()
            .unwrap();
        let size = |f: &Fixture, id| {
            let (_, _, item) = f.project.item(id).expect("item");
            f.project
                .effective_props(item)
                .get(keys::FONT_SIZE)
                .cloned()
        };

        f.run(Command::ItemSetOverride {
            item: a,
            key: keys::FONT_SIZE.into(),
            value: PropValue::Number(40.0),
        })
        .unwrap();
        f.ok(r#"{"type":"source.set_prop","source":"Lyrics","key":"font_size","value":{"number":72}}"#);
        assert_eq!(size(&f, a), Some(PropValue::Number(40.0)), "override wins");
        assert_eq!(
            size(&f, b),
            Some(PropValue::Number(72.0)),
            "follows the default"
        );

        f.run(Command::ItemResetOverride {
            item: a,
            key: keys::FONT_SIZE.into(),
        })
        .unwrap();
        assert_eq!(
            size(&f, a),
            Some(PropValue::Number(72.0)),
            "reset to the default"
        );
    }

    #[test]
    fn deleting_a_source_removes_its_items() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"A"}"#);
        f.ok(r##"{"type":"source.create","name":"Bg","kind":{"type":"color"},"props":{"color":{"color":"#102030"}}}"##);
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"A","source":"Bg"}"#);
        let bg = f.project.sources.values().next().expect("source");
        assert_eq!(
            bg.props.get(keys::COLOR),
            Some(&PropValue::Color(Rgba::rgb(16, 32, 48)))
        );
        f.ok(r#"{"type":"source.delete","source":"Bg"}"#);
        let wall = &f.project.screens[0];
        assert!(wall.instances.values().all(|i| i.items.is_empty()));
    }

    #[test]
    fn layers_reorder_and_copy_to_another_screen_scaled() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall","width":3840,"height":1080}"#);
        f.ok(r#"{"type":"screen.create","name":"Side"}"#);
        f.ok(r#"{"type":"scene.create","name":"A"}"#);
        f.ok(
            r#"{"type":"source.create","name":"Logo","kind":{"type":"image","path":"/logo.png"}}"#,
        );
        f.ok(r#"{"type":"source.create","name":"Title","kind":{"type":"text"}}"#);
        let logo: ItemId = f
            .ok(r#"{"type":"item.add","screen":"Wall","scene":"A","source":"Logo"}"#)
            .unwrap()
            .parse()
            .unwrap();
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"A","source":"Title"}"#);
        f.run(Command::ItemMove {
            item: logo,
            index: 99,
        })
        .unwrap();
        let scene = f.project.scenes[0].id;
        let wall_items = f.project.screens[0].instances[&scene].items.clone();
        assert_eq!(
            wall_items.last().map(|i| i.id),
            Some(logo),
            "moved to the top"
        );

        f.ok(r#"{"type":"items.copy_to_screen","scene":"A","from":"Wall","to":"Side"}"#);
        let side_items = &f.project.screens[1].instances[&scene].items;
        assert_eq!(side_items.len(), 2);
        assert_eq!(side_items[0].transform.width, 1920.0);
        assert_ne!(side_items[0].id, wall_items[0].id, "copies get new ids");
    }

    #[test]
    fn scene_colour_can_be_cleared() {
        let mut f = Fixture::new();
        f.ok(r##"{"type":"scene.create","name":"Welcome","color":"#c82828"}"##);
        assert!(f.project.scenes[0].color.is_some());
        f.ok(r#"{"type":"scene.update","scene":"Welcome","name":"Hello"}"#);
        assert!(f.project.scenes[0].color.is_some(), "left out = unchanged");
        f.ok(r#"{"type":"scene.update","scene":"Hello","clear_color":true}"#);
        assert_eq!(f.project.scenes[0].color, None);
    }

    #[test]
    fn duplicate_copies_every_screens_layers() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"screen.create","name":"Side"}"#);
        f.ok(r##"{"type":"scene.create","name":"Intro","color":"#010203"}"##);
        f.ok(r#"{"type":"scene.create","name":"Sermon"}"#);
        f.ok(r#"{"type":"scene.update","scene":"Intro","hotkey":"F1"}"#);
        f.ok(r#"{"type":"source.create","name":"Logo","kind":{"type":"color"}}"#);
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"Intro","source":"Logo"}"#);
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"Intro","source":"Logo"}"#);
        f.ok(r#"{"type":"scene.set_excluded","screen":"Side","scene":"Intro","excluded":true}"#);
        let intro = f.project.scenes[0].id;

        let copy: SceneId = f
            .ok(r#"{"type":"scene.duplicate","scene":"Intro"}"#)
            .and_then(|id| id.parse().ok())
            .expect("created");
        let names: Vec<&str> = f.project.scenes.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Intro", "Intro copy", "Sermon"], "right below");
        let scene = &f.project.scenes[1];
        assert_eq!(scene.color, f.project.scenes[0].color);
        assert_eq!(scene.hotkey, None, "hotkeys stay unique");

        let [wall, side] = [0, 1].map(|i| &f.project.screens[i]);
        let (old, new) = (&wall.instances[&intro].items, &wall.instances[&copy].items);
        assert_eq!(new.len(), 2);
        for (a, b) in old.iter().zip(new) {
            assert_ne!(a.id, b.id, "new placements");
            assert_eq!(a.source, b.source, "same elements");
            assert_eq!(a.transform, b.transform);
        }
        assert!(side.instances[&copy].excluded);

        f.ok(r#"{"type":"scene.duplicate","scene":"Intro"}"#);
        assert_eq!(f.project.scenes[1].name, "Intro copy 2");
    }

    #[test]
    fn bad_input_is_refused() {
        let mut f = Fixture::new();
        assert!(
            f.run(Command::SceneCreate {
                name: "  ".into(),
                color: None
            })
            .is_err()
        );
        assert!(
            f.run(Command::ScreenCreate {
                name: "Wall".into(),
                width: Some(0),
                height: None,
                fps: None
            })
            .is_err()
        );
        assert!(f.run(Command::Undo).is_err());
    }

    #[test]
    fn timers_and_messages_over_json() {
        let mut f = Fixture::new();
        f.ok(
            r#"{"type":"timer.create","name":"Sermon","kind":{"type":"countdown","seconds":1800}}"#,
        )
        .expect("created");
        f.ok(r#"{"type":"timer.create","name":"Doors","kind":{"type":"countdown_to","time":"10:00"}}"#)
            .expect("created");
        assert!(
            f.run(Command::TimerCreate {
                name: "Bad".into(),
                kind: TimerKind::CountdownTo {
                    time: "25:00".into()
                },
                overrun: false,
            })
            .is_err()
        );
        f.ok(r#"{"type":"timer.start","timer":"sermon"}"#);
        f.ok(r#"{"type":"timer.adjust","timer":"Sermon","seconds":60}"#);
        let id = resolve_timer(&f.project, &Ref::from("Sermon")).unwrap();
        let def = &f.project.timers[&id];
        let shown = timers::read(def, &f.live.timer(id), clock::now_ms(), 0).seconds();
        assert!((1859..=1860).contains(&shown), "{shown}");
        assert!(
            f.run(Command::TimerStart {
                timer: Ref::from("Doors")
            })
            .is_err(),
            "a countdown to a time follows the clock"
        );
        // A new duration starts from the top.
        f.ok(
            r#"{"type":"timer.update","timer":"Sermon","kind":{"type":"countdown","seconds":600}}"#,
        );
        assert_eq!(f.live.timer(id), timers::TimerLive::default());
        f.ok(r#"{"type":"timer.delete","timer":"Sermon"}"#);
        assert!(f.project.timers.len() == 1 && f.live.timers.is_empty());

        f.ok(r#"{"type":"message.create","name":"Car","text":"Car AB-12 is blocking the exit"}"#)
            .expect("created");
        f.ok(r#"{"type":"message.show","message":"car"}"#);
        let car = resolve_message(&f.project, &Ref::from("Car")).unwrap();
        assert_eq!(
            f.live.message.current,
            Some(MessageContent::Saved { message: car })
        );
        f.ok(r#"{"type":"message.show_text","text":"5 min"}"#);
        assert_eq!(
            f.live.message.previous,
            Some(MessageContent::Saved { message: car }),
            "one at a time: it replaces the shown one"
        );
        assert!(
            f.run(Command::MessageShowText { text: "  ".into() })
                .is_err()
        );
        f.ok(r#"{"type":"message.show","message":"Car"}"#);
        f.ok(r#"{"type":"message.delete","message":"Car"}"#);
        assert_eq!(
            f.live.message.current, None,
            "a deleted message goes off air"
        );
        f.ok(r#"{"type":"message.hide"}"#);
        assert_eq!(Command::MessageHide.effect(), crate::command::Effect::Live);
    }

    #[test]
    fn deleting_a_scene_clears_it_from_live() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"A"}"#);
        f.ok(r#"{"type":"scene.take","scene":"A"}"#);
        let wall = f.project.screens[0].id;
        assert!(f.live.screen(wall).program.is_some());
        f.ok(r#"{"type":"scene.delete","scene":"A"}"#);
        assert_eq!(f.live.screen(wall).program, None);
    }

    #[test]
    fn slideshows_advance_by_time_and_jump_on_commands() {
        use crate::live::{SlideshowLive, slide_index};
        // Playing from slide 0 at t=0, 5 s per slide, 1 s dissolve.
        let s = SlideshowLive::default();
        let p = s.at(2_000, 5_000, 1_000);
        assert_eq!((p.current, p.previous, p.fade), (0, None, 1.0));
        assert_eq!(p.next_change_ms, 5_000);
        // Half way through the dissolve into slide 1.
        let p = s.at(5_500, 5_000, 1_000);
        assert_eq!((p.current, p.previous, p.fade), (1, Some(0), 0.5));
        assert_eq!(p.next_change_ms, 5_500, "animating");
        let p = s.at(12_000, 5_000, 1_000);
        assert_eq!((p.current, p.previous), (2, None));
        // Slide numbers wrap around the slides there are, both ways.
        assert_eq!(slide_index(7, 3), Some(1));
        assert_eq!(slide_index(-1, 3), Some(2));
        assert_eq!(slide_index(4, 0), None);
        // A jump dissolves from what was shown and restarts the interval.
        let j = s.jump(5, 12_000, 5_000);
        let p = j.at(12_250, 5_000, 1_000);
        assert_eq!((p.current, p.previous, p.fade), (5, Some(2), 0.25));
        assert_eq!(j.at(17_000, 5_000, 1_000).current, 6);
        // Paused: stays.
        let paused = j.set_playing(false, 13_000, 5_000);
        assert_eq!(paused.at(60_000, 5_000, 1_000).current, 5);
        assert_eq!(paused.at(60_000, 5_000, 1_000).next_change_ms, u64::MAX);
        // Never faster than the minimum.
        assert_eq!(s.at(1_000, 10, 0).current, 2);

        // The commands.
        let mut f = Fixture::new();
        let show = f
            .ok(r#"{"type":"source.create","name":"Announcements","kind":{"type":"slideshow","folder":"/tmp/slides","interval_ms":60000}}"#)
            .expect("created");
        f.ok(r#"{"type":"slideshow.next","source":"Announcements"}"#);
        let state = f.live.slideshows.values().next().copied().expect("state");
        assert_eq!((state.slide, state.from, state.playing), (1, Some(0), true));
        f.ok(r#"{"type":"slideshow.pause","source":"Announcements"}"#);
        f.ok(r#"{"type":"slideshow.previous","source":"Announcements"}"#);
        f.ok(r#"{"type":"slideshow.previous","source":"Announcements"}"#);
        let state = f.live.slideshow(show.parse().expect("id"));
        assert_eq!((state.slide, state.playing), (-1, false));
        f.ok(r#"{"type":"slideshow.go_to","source":"Announcements","slide":4}"#);
        f.ok(r#"{"type":"slideshow.play","source":"Announcements"}"#);
        let state = f.live.slideshow(show.parse().expect("id"));
        assert_eq!((state.slide, state.playing, state.from), (4, true, None));
        // Only slideshows.
        f.ok(r#"{"type":"source.create","name":"Red","kind":{"type":"color"}}"#);
        assert!(
            f.run(
                serde_json::from_str(r#"{"type":"slideshow.next","source":"Red"}"#).expect("json")
            )
            .is_err()
        );
        // Deleting the source forgets its position.
        f.ok(r#"{"type":"source.delete","source":"Announcements"}"#);
        f.live.retain_valid(&f.project);
        assert!(f.live.slideshows.is_empty());
    }

    #[test]
    fn videos_start_when_they_go_on_air_and_obey_play_pause_restart() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"Intro"}"#);
        f.ok(r#"{"type":"scene.create","name":"Talk"}"#);
        let clip: SourceId = f
            .ok(r#"{"type":"source.create","name":"Clip","kind":{"type":"video","path":"/clip.mp4","looping":false}}"#)
            .expect("created")
            .parse()
            .expect("id");
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"Intro","source":"Clip"}"#);
        assert!(f.live.media.is_empty(), "not on air: stands on frame 1");
        f.ok(r#"{"type":"scene.take","scene":"Intro","screen":"Wall"}"#);
        let state = f.live.media(clip);
        assert!(state.playing && state.position_ms == 0, "{state:?}");
        f.ok(r#"{"type":"media.pause","source":"Clip"}"#);
        assert!(!f.live.media(clip).playing);
        f.ok(r#"{"type":"media.play","source":"Clip"}"#);
        assert!(f.live.media(clip).playing);
        f.ok(r#"{"type":"media.restart","source":"Clip"}"#);
        assert_eq!(f.live.media(clip).position_ms, 0);
        // Taking another scene: off air once the fade is over (cut here).
        f.ok(r#"{"type":"project.update","transition":{"kind":"cut","duration_ms":0}}"#);
        f.ok(r#"{"type":"scene.take","scene":"Talk","screen":"Wall"}"#);
        assert!(!f.live.media.contains_key(&clip), "{:?}", f.live.media);
        // Paused arithmetic.
        let v = crate::live::MediaLive::started(1_000).set_playing(false, 4_000);
        assert_eq!((v.media_ms(9_000), v.playing), (3_000, false));
        let red = f.ok(r#"{"type":"source.create","name":"Red","kind":{"type":"color"}}"#);
        assert!(red.is_some());
        assert!(
            f.run(serde_json::from_str(r#"{"type":"media.play","source":"Red"}"#).expect("json"))
                .is_err()
        );
    }

    #[test]
    fn takes_start_transitions_and_panic_cuts_to_black_until_restored() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"A"}"#);
        f.ok(r#"{"type":"scene.create","name":"B"}"#);
        f.ok(r##"{"type":"project.update","transition":{"kind":"dip","duration_ms":800,"color":"#102030"}}"##);
        f.ok(r#"{"type":"scene.take","scene":"A"}"#);
        f.ok(r#"{"type":"scene.take","scene":"B"}"#);
        let wall = f.project.screens[0].id;
        let [a, b] = [0, 1].map(|i| f.project.scenes[i].id);
        let live = f.live.screen(wall);
        assert_eq!(live.program, Some(b));
        let transition = live.transition.expect("a transition runs");
        assert_eq!(transition.from, Some(a));
        assert_eq!(transition.spec.kind, crate::model::TransitionKind::Dip);
        assert_eq!(transition.spec.color, Rgba::rgb(0x10, 0x20, 0x30));
        assert_eq!(transition.progress(transition.started_ms + 400), 0.5);
        assert_eq!(transition.progress(transition.started_ms + 5000), 1.0);

        f.ok(r#"{"type":"screen.panic","to":"black"}"#);
        let live = f.live.screen(wall);
        assert_eq!(live.panic, Some(crate::live::Panic::Black));
        assert_eq!(live.program, Some(b), "program is kept");
        f.ok(r#"{"type":"screen.restore","screen":"Wall"}"#);
        let live = f.live.screen(wall);
        assert_eq!(live.panic, None);
        assert_eq!(live.program, Some(b));
        assert_eq!(
            live.transition.map(|t| t.from),
            Some(None),
            "fades in from black"
        );

        f.ok(
            r#"{"type":"source.create","name":"Logo","kind":{"type":"image","path":"/logo.png"}}"#,
        );
        f.ok(r#"{"type":"screen.set_logo","screen":"Wall","source":"Logo"}"#);
        assert!(f.project.screens[0].logo.is_some());
        f.ok(r#"{"type":"screen.panic","screen":"Wall","to":"logo"}"#);
        f.ok(r#"{"type":"scene.take","scene":"A"}"#);
        assert_eq!(f.live.screen(wall).panic, None, "a take ends the panic");
    }
}
