//! Applying a [`Command`] to the project and the live state. Pure and
//! synchronous, so every rule is unit-tested without the engine thread.
//! Undo and redo are the engine's job ([`crate::engine`]).

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::command::{Command, Ref};
use crate::ids::{
    ItemId, MessageId, SceneId, ScreenId, SectionId, SlideId, SourceId, ThemeId, TimerId,
};
use crate::live::{LiveState, Transition};
use crate::model::{
    Mode, Project, SceneAction, SceneDef, SceneInstance, SceneItem, SceneSection, Screen, Size,
    Source, SourceKind, StageMessage, Theme, TimerDef, TimerKind, TimerOp, Transform,
};
use crate::slideshow::{Slide, SlideContent, Slideshow};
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
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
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
    /// A `batch`'s replies, one per command (FB-18).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Reply>,
    /// How many things a command changed (`project.replace_paths`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<usize>,
}

impl Reply {
    pub(crate) fn created(id: impl ToString) -> Self {
        Self {
            created: Some(id.to_string()),
            ..Self::default()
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
    let media_before = crate::live::scene_media_on_air(project, live);
    let reply = match command {
        Command::ProjectReplacePaths {
            from,
            to,
            only_found,
        } => {
            if !from.is_absolute() || !to.is_absolute() {
                return Err(CommandError::invalid(
                    "from and to must be whole paths, starting with /",
                ));
            }
            let changed = project.replace_paths(from, to, |old, new| {
                !*only_found || (!old.exists() && new.exists())
            });
            Reply {
                changed: Some(changed),
                ..Reply::default()
            }
        }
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

        Command::SceneCreate {
            name,
            color,
            after,
            section,
        } => {
            let mut scene = SceneDef::new(non_empty(name)?);
            scene.color = *color;
            // At the end of its section unless right below `after`; the
            // list is put back in section order below.
            let mut index = project.scenes.len();
            if let Some(after) = after {
                let after = resolve_scene(project, after)?;
                let at = scene_index(project, after)?;
                scene.section = project.scenes[at].section;
                index = at + 1;
            } else if let Some(section) = section {
                scene.section = Some(resolve_section(project, section)?);
            } else {
                scene.section = project.sections.last().map(|s| s.id);
            }
            let id = scene.id;
            for screen in &mut project.screens {
                screen.instances.insert(id, SceneInstance::default());
            }
            project.scenes.insert(index, scene);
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
        Command::SceneDuplicate {
            scene,
            name,
            copies,
        } => {
            let id = resolve_scene(project, scene)?;
            // The elements to copy, and their copies (FB-14).
            let mut copied: IndexMap<SourceId, Source> = IndexMap::new();
            for r in copies {
                let source = resolve_source(project, r)?;
                let used = project.screens.iter().any(|screen| {
                    screen
                        .instances
                        .get(&id)
                        .is_some_and(|i| i.items.iter().any(|item| item.source == source))
                });
                let element = &project.sources[&source];
                if !used {
                    return Err(CommandError::invalid(format!(
                        "{:?} is not in the scene",
                        element.name
                    )));
                }
                if element.kind.is_builtin() {
                    return Err(CommandError::invalid(format!(
                        "{:?} is built in and can only be shared",
                        element.name
                    )));
                }
                if copied.contains_key(&source) {
                    continue;
                }
                let name = copy_name(&element.name, |n| {
                    project
                        .sources
                        .values()
                        .chain(copied.values())
                        .any(|s: &Source| s.name.eq_ignore_ascii_case(n))
                });
                let copy = Source {
                    id: SourceId::new(),
                    name,
                    ..element.clone()
                };
                copied.insert(source, copy);
            }
            let index = project
                .scenes
                .iter()
                .position(|s| s.id == id)
                .ok_or_else(|| CommandError::not_found("scene", id))?;
            let original = &project.scenes[index];
            let name = match name {
                Some(name) => non_empty(name)?,
                None => copy_name(&original.name, |n| {
                    project
                        .scenes
                        .iter()
                        .any(|s| s.name.eq_ignore_ascii_case(n))
                }),
            };
            let mut copy = SceneDef::new(name);
            copy.color = original.color;
            copy.section = original.section;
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
                                source: copied.get(&item.source).map_or(item.source, |c| c.id),
                                ..item.clone()
                            })
                            .collect(),
                    })
                    .unwrap_or_default();
                screen.instances.insert(new_id, instance);
            }
            project.scenes.insert(index + 1, copy);
            for element in copied.into_values() {
                project.sources.insert(element.id, element);
            }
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
        Command::SceneMove {
            scene,
            index,
            section,
            no_section,
        } => {
            let id = resolve_scene(project, scene)?;
            let target = if *no_section {
                None
            } else if let Some(section) = section {
                Some(resolve_section(project, section)?)
            } else {
                project.scene(id).and_then(|s| s.section)
            };
            let mut moving = project.scenes.remove(scene_index(project, id)?);
            moving.section = target;
            // Before the `index`th scene of the group, or after its last
            // (or anywhere when the group is empty: sorted below).
            let group: Vec<usize> = (0..project.scenes.len())
                .filter(|&i| project.scenes[i].section == target)
                .collect();
            let at = match (group.get(*index), group.last()) {
                (Some(&i), _) => i,
                (None, Some(&last)) => last + 1,
                (None, None) => project.scenes.len(),
            };
            project.scenes.insert(at, moving);
            Reply::default()
        }

        Command::SectionCreate { name, color, scene } => {
            let mut section = SceneSection::new(non_empty(name)?);
            section.color = *color;
            let id = section.id;
            match scene {
                Some(scene) => {
                    let scene = resolve_scene(project, scene)?;
                    let at = scene_index(project, scene)?;
                    let old = project.scenes[at].section;
                    let index = match old {
                        Some(old) => section_index(project, old)? + 1,
                        None => 0,
                    };
                    project.sections.insert(index, section);
                    for s in project.scenes[at..]
                        .iter_mut()
                        .take_while(|s| s.section == old)
                    {
                        s.section = Some(id);
                    }
                }
                None => project.sections.push(section),
            }
            Reply::created(id)
        }
        Command::SectionUpdate {
            section,
            name,
            color,
            clear_color,
        } => {
            let id = resolve_section(project, section)?;
            let name = name.as_deref().map(non_empty).transpose()?;
            let index = section_index(project, id)?;
            let s = &mut project.sections[index];
            if let Some(name) = name {
                s.name = name;
            }
            if *clear_color {
                s.color = None;
            } else if let Some(color) = color {
                s.color = Some(*color);
            }
            Reply::default()
        }
        Command::SectionDelete { section } => {
            let id = resolve_section(project, section)?;
            let index = section_index(project, id)?;
            let above = index.checked_sub(1).map(|i| project.sections[i].id);
            project.sections.remove(index);
            for scene in project.scenes.iter_mut().filter(|s| s.section == Some(id)) {
                scene.section = above;
            }
            Reply::default()
        }
        Command::SectionMove {
            section,
            index,
            scene: None,
        } => {
            let id = resolve_section(project, section)?;
            move_to(&mut project.sections, |s| s.id == id, *index);
            Reply::default()
        }
        Command::SectionMove {
            section,
            scene: Some(scene),
            ..
        } => {
            let id = resolve_section(project, section)?;
            let scene = resolve_scene(project, scene)?;
            let old = project.scenes[scene_index(project, scene)?].section;
            if old == Some(id) {
                return Err(CommandError::invalid(
                    "a section cannot go above one of its own scenes",
                ));
            }
            // The header goes right after the section the scene is in...
            let header = project.sections.remove(section_index(project, id)?);
            let at = match old {
                Some(old) => section_index(project, old)? + 1,
                None => 0,
            };
            project.sections.insert(at, header);
            // ...its own scenes right above that scene...
            let (own, rest): (Vec<SceneDef>, Vec<SceneDef>) = std::mem::take(&mut project.scenes)
                .into_iter()
                .partition(|s| s.section == Some(id));
            project.scenes = rest;
            let start = scene_index(project, scene)?;
            // ...and that scene and the ones below it in its section join it.
            for s in project.scenes[start..]
                .iter_mut()
                .take_while(|s| s.section == old)
            {
                s.section = Some(id);
            }
            project.scenes.splice(start..start, own);
            Reply::default()
        }
        Command::SectionSetCollapsed { section, collapsed } => {
            let id = resolve_section(project, section)?;
            let index = section_index(project, id)?;
            project.sections[index].collapsed = *collapsed;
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
            let mut went = Vec::new();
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
                    Mode::Direct => {
                        if slot.go_live(Some(scene), project.transition_of(s)) {
                            went.push((id, scene));
                        }
                    }
                }
            }
            on_air(project, live, &went);
            Reply::default()
        }
        Command::SceneTake { scene, screen } => {
            let scene = scene
                .as_ref()
                .map(|r| resolve_scene(project, r))
                .transpose()?;
            let mut went = Vec::new();
            for id in targets(project, screen.as_ref())? {
                let Some(s) = project.screen(id) else {
                    continue;
                };
                let slot = live.screens.entry(id).or_default();
                let changed = match scene {
                    Some(next) if !s.excludes(next) => {
                        slot.go_live(Some(next), project.transition_of(s))
                    }
                    Some(_) => false,
                    None if slot.preview.is_some_and(|p| !s.excludes(p)) => {
                        slot.take_preview(project.transition_of(s))
                    }
                    None => false,
                };
                if let (true, Some(program)) = (changed, slot.program) {
                    went.push((id, program));
                }
            }
            on_air(project, live, &went);
            Reply::default()
        }
        Command::TransitionAll => {
            let mut went = Vec::new();
            for (id, slot) in &mut live.screens {
                let Some(screen) = project.screen(*id) else {
                    continue;
                };
                if slot.take_preview(project.transition_of(screen))
                    && let Some(program) = slot.program
                {
                    went.push((*id, program));
                }
            }
            on_air(project, live, &went);
            Reply::default()
        }

        Command::ThemeCreate { name } => {
            let name = theme_name(project, name, None)?;
            let theme = Theme {
                id: ThemeId::new(),
                name,
            };
            let id = theme.id;
            project.themes.push(theme);
            Reply::created(id)
        }
        Command::ThemeRename { theme, name } => {
            let id = own_theme(project, theme)?;
            let name = theme_name(project, name, Some(id))?;
            if let Some(theme) = project.themes.iter_mut().find(|t| t.id == id) {
                theme.name = name;
            }
            Reply::default()
        }
        Command::ThemeDelete { theme } => {
            let id = own_theme(project, theme)?;
            project.themes.retain(|t| t.id != id);
            for source in project.sources.values_mut() {
                source.theme_files.remove(&id);
                if let Some(themes) = &mut source.themes {
                    themes.remove(&id);
                }
            }
            for scene in &mut project.scenes {
                scene
                    .actions
                    .retain(|a| *a != SceneAction::SetTheme { theme: id });
            }
            if live.theme == id {
                set_theme(project, live, ThemeId::DEFAULT, &[]);
            }
            Reply::default()
        }
        Command::ThemeMove { theme, index } => {
            let id = own_theme(project, theme)?;
            move_to(&mut project.themes, |t| t.id == id, *index);
            Reply::default()
        }
        Command::ThemeSet { theme } => {
            let id = resolve_theme(project, theme)?;
            set_theme(project, live, id, &[]);
            Reply::default()
        }
        Command::SourceSetThemeFile {
            source,
            theme,
            path,
        } => {
            let id = resolve_source(project, source)?;
            let theme = own_theme(project, theme)?;
            let source = project
                .sources
                .get_mut(&id)
                .ok_or_else(|| CommandError::not_found("source", id))?;
            if !source.kind.themeable() {
                return Err(CommandError::invalid(format!(
                    "{} has no file to vary per theme: only image, video and slideshow elements do",
                    source.name
                )));
            }
            match path {
                Some(path) => source.theme_files.insert(theme, path.clone()),
                None => source.theme_files.remove(&theme),
            };
            Reply::default()
        }
        Command::SourceSetThemes { source, themes } => {
            let id = resolve_source(project, source)?;
            let themes = themes
                .as_ref()
                .map(|refs| {
                    refs.iter()
                        .map(|r| resolve_theme(project, r))
                        .collect::<Result<std::collections::BTreeSet<_>, _>>()
                })
                .transpose()?;
            source_mut(project, id)?.themes = themes;
            Reply::default()
        }
        Command::SceneAddAction {
            scene,
            action,
            index,
        } => {
            let id = resolve_scene(project, scene)?;
            check_action(project, action)?;
            let actions = &mut scene_mut(project, id)?.actions;
            let at = index.unwrap_or(actions.len()).min(actions.len());
            actions.insert(at, *action);
            Reply::default()
        }
        Command::SceneUpdateAction {
            scene,
            index,
            action,
        } => {
            let id = resolve_scene(project, scene)?;
            check_action(project, action)?;
            let slot = scene_mut(project, id)?
                .actions
                .get_mut(*index)
                .ok_or_else(|| CommandError::not_found("action", index))?;
            *slot = *action;
            Reply::default()
        }
        Command::SceneRemoveAction { scene, index } => {
            let id = resolve_scene(project, scene)?;
            let actions = &mut scene_mut(project, id)?.actions;
            if *index >= actions.len() {
                return Err(CommandError::not_found("action", index));
            }
            actions.remove(*index);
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
            let steps = slideshow_mut(project, source)?.timeline(live.slide_facts.get(&id));
            let now = clock::now_ms();
            let state = live.slideshow(id);
            let shown = state.at(now, &steps).current;
            let next = match command {
                Command::SlideshowNext { .. } => state.jump(shown + 1, now, &steps),
                Command::SlideshowPrevious { .. } => state.jump(shown - 1, now, &steps),
                Command::SlideshowGoTo { slide, name, .. } => {
                    let slide = match name {
                        Some(name) => {
                            let show = slideshow_mut(project, source)?;
                            show.find(name)
                                .and_then(|i| show.first_step(i, live.slide_facts.get(&id)))
                                .ok_or_else(|| CommandError::not_found("slide", name))?
                        }
                        None => *slide,
                    };
                    // The same round of slides as the one shown, so the
                    // change goes the short way.
                    let target = i64::try_from(slide).unwrap_or(0);
                    let target = match i64::try_from(steps.len()) {
                        Ok(count) if count > 0 => shown.div_euclid(count) * count + target,
                        _ => target,
                    };
                    state.jump(target, now, &steps)
                }
                Command::SlideshowPlay { .. } => state.set_playing(true, now, &steps),
                _ => state.set_playing(false, now, &steps),
            };
            live.slideshows.insert(id, next);
            Reply::default()
        }
        Command::MediaPlay { source }
        | Command::MediaPause { source }
        | Command::MediaRestart { source }
        | Command::MediaSeek { source, .. } => {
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
                Command::MediaSeek { position_ms, .. } => crate::live::MediaLive {
                    position_ms: *position_ms,
                    since_ms: now,
                    playing: state.playing,
                },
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
            let action = match command {
                Command::TimerStart { .. } => TimerAction::Start,
                Command::TimerStop { .. } => TimerAction::Stop,
                Command::TimerReset { .. } => TimerAction::Reset,
                Command::TimerSet { seconds, .. } => TimerAction::Set(*seconds),
                Command::TimerAdjust { seconds, .. } => TimerAction::Adjust(*seconds),
                _ => return Err(CommandError::invalid("not a timer action")),
            };
            act_on_timer(project, live, id, action)?;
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
        Command::TextFeed { source, text } => {
            let id = resolve_source(project, source)?;
            if !matches!(
                project.sources.get(&id).map(|s| &s.kind),
                Some(SourceKind::Text)
            ) {
                return Err(CommandError::invalid(
                    "only a text element takes text from outside",
                ));
            }
            match text {
                Some(text) => live.feeds.insert(id, text.clone()),
                None => live.feeds.remove(&id),
            };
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

        // A built-in element exists once: "creating" one gives the one there
        // is (made now if needed), so older scripts keep working.
        Command::SourceCreate { name, kind, props } if kind.is_builtin() => {
            let name = non_empty(name)?;
            let id = builtin(project, kind, Some(&name));
            // Every project has it from the start (FB-35): one never renamed
            // takes the name, as it would have when made here.
            if let Some(source) = project.sources.get_mut(&id)
                && source.name == kind.label()
            {
                source.name = name;
            }
            Reply::created(id)
        }
        Command::SourceCreate { name, kind, props } => {
            check_kind(project, kind)?;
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
            if let Some(kind) = kind {
                check_kind(project, kind)?;
            }
            if let Some(kind) = kind
                && kind.is_builtin()
                && project.builtin(kind).is_some_and(|other| other != id)
            {
                return Err(CommandError::invalid(format!(
                    "the project already has its {} element",
                    kind.label()
                )));
            }
            let s = source_mut(project, id)?;
            if let Some(name) = name {
                s.name = name;
            }
            if let Some(kind) = kind {
                s.kind = kind.clone();
            }
            Reply::default()
        }
        Command::SourceSetSound {
            source,
            gain_db,
            muted,
            delay_ms,
        } => {
            let id = resolve_source(project, source)?;
            let source = project
                .sources
                .get_mut(&id)
                .ok_or_else(|| CommandError::not_found("element", id))?;
            if !source.kind.plays_sound() {
                return Err(CommandError::invalid(format!(
                    "{} has no sound",
                    source.name
                )));
            }
            if let Some(gain) = gain_db {
                if !gain.is_finite() {
                    return Err(CommandError::invalid("the gain must be a number"));
                }
                source.sound.gain_db = gain.clamp(-96.0, 24.0);
            }
            if let Some(muted) = muted {
                source.sound.muted = *muted;
            }
            if let Some(delay) = delay_ms {
                source.sound.delay_ms = (*delay).min(crate::model::SourceSound::MAX_DELAY_MS);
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
            if project
                .sources
                .get(&id)
                .is_some_and(|s| s.kind.is_builtin())
            {
                return Err(CommandError::invalid(
                    "a built-in element cannot be deleted; remove its layers instead",
                ));
            }
            project.sources.shift_remove(&id);
            for screen in &mut project.screens {
                for instance in screen.instances.values_mut() {
                    instance.items.retain(|i| i.source != id);
                }
            }
            // And its layers on slides (FB-10).
            for element in project.sources.values_mut() {
                if let SourceKind::Slideshow(show) = &mut element.kind {
                    for slide in &mut show.slides {
                        if let SlideContent::Designed { items } = &mut slide.content {
                            items.retain(|i| i.source != id);
                        }
                    }
                }
            }
            Reply::default()
        }
        Command::SourceDuplicate { source, name } => {
            let id = resolve_source(project, source)?;
            let element = project
                .sources
                .get(&id)
                .ok_or_else(|| CommandError::not_found("element", id))?;
            if element.kind.is_builtin() {
                return Err(CommandError::invalid(
                    "a built-in element exists once and cannot be copied",
                ));
            }
            let name = match name {
                Some(name) => non_empty(name)?,
                None => copy_name(&element.name, |n| {
                    project
                        .sources
                        .values()
                        .any(|s| s.name.eq_ignore_ascii_case(n))
                }),
            };
            let copy = Source {
                id: SourceId::new(),
                name,
                ..element.clone()
            };
            let new_id = copy.id;
            // Right after the original in the Elements library.
            let at = project.sources.get_index_of(&id).map_or(0, |i| i + 1);
            project.sources.shift_insert(at, new_id, copy);
            Reply::created(new_id)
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
        Command::ItemCreate {
            screen,
            scene,
            kind,
            name,
            props,
            transform,
        } => {
            let screen = resolve_screen(project, screen)?;
            let scene = resolve_scene(project, scene)?;
            let name = name.as_deref().map(non_empty).transpose()?;
            check_kind(project, kind)?;
            let source = if kind.is_builtin() {
                builtin(project, kind, None)
            } else {
                let mut source = Source::new(
                    name.unwrap_or_else(|| kind.label().to_owned()),
                    kind.clone(),
                );
                if let Some(props) = props {
                    source.props = source.props.merged(props);
                }
                let id = source.id;
                project.sources.insert(id, source);
                id
            };
            let s = screen_mut(project, screen)?;
            let item = SceneItem::new(source, transform.unwrap_or(Transform::fill(s.canvas)));
            let id = item.id;
            s.instances.entry(scene).or_default().items.push(item);
            Reply::created(id)
        }
        Command::ItemCopy {
            item,
            screen,
            scene,
            independent,
        } => {
            let screen = resolve_screen(project, screen)?;
            let scene = resolve_scene(project, scene)?;
            let to = screen_mut(project, screen)?.canvas;
            let copy = copied_item(project, *item, to, *independent)?;
            let id = copy.id;
            let target = screen_mut(project, screen)?;
            target.instances.entry(scene).or_default().items.push(copy);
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
        // A scene's layers on a screen, or a designed slide's (FB-10).
        Command::ItemMove { item, index } => {
            let items = project
                .item_list_mut(*item)
                .ok_or_else(|| CommandError::not_found("item", item))?;
            move_to(items, |i| i.id == *item, *index);
            Reply::default()
        }
        Command::ItemRemove { item } => {
            project
                .item_list_mut(*item)
                .ok_or_else(|| CommandError::not_found("item", item))?
                .retain(|i| i.id != *item);
            Reply::default()
        }
        Command::SlideshowFacts { source, facts } => {
            let id = resolve_source(project, source)?;
            let show = slideshow_mut(project, source)?;
            let old = show.timeline(live.slide_facts.get(&id));
            let new = show.timeline(Some(facts));
            if old != new {
                let rebased = live.slideshow(id).rebase(clock::now_ms(), &old);
                live.slideshows.insert(id, rebased);
            }
            live.slide_facts.insert(id, facts.clone());
            Reply::default()
        }
        Command::SlideshowFolderSync {
            source,
            folder,
            files,
        } => {
            let id = resolve_source(project, source)?;
            let before = slideshow_mut(project, source)?.clone();
            if crate::slideshow::sync_folder(project, id, folder, files) {
                keep_slide_shown(project, live, id, &before);
            }
            Reply::default()
        }
        Command::SlideshowUnfollow { source, folder } => {
            if !crate::slideshow::unfollow(slideshow_mut(project, source)?, folder) {
                return Err(CommandError::invalid(format!(
                    "the slideshow doesn't follow {}",
                    folder.display()
                )));
            }
            Reply::default()
        }
        Command::SlideshowUpdate {
            source,
            size,
            interval_ms,
            transition,
        } => {
            if size.is_some_and(|s| s.width == 0 || s.height == 0) {
                return Err(CommandError::invalid("a slide needs a width and a height"));
            }
            let show = slideshow_mut(project, source)?;
            if let Some(size) = size {
                show.size = *size;
            }
            if let Some(ms) = interval_ms {
                show.interval_ms = (*ms).max(crate::live::MIN_SLIDE_MS);
            }
            if let Some(transition) = transition {
                show.transition = *transition;
            }
            Reply::default()
        }
        Command::SlideshowSlideAdd {
            source,
            content,
            at,
        } => {
            let content = match content {
                Some(content) => fresh_slide_content(project, content)?,
                None => SlideContent::Designed { items: Vec::new() },
            };
            let show = slideshow_mut(project, source)?;
            let slide = Slide::new(content);
            let id = slide.id;
            let at = at.unwrap_or(show.slides.len()).min(show.slides.len());
            show.slides.insert(at, slide);
            Reply::created(id)
        }
        Command::SlideshowSlideUpdate {
            source,
            slide,
            name,
            time,
            transition,
            show_transition,
            content,
        } => {
            let content = content
                .as_ref()
                .map(|c| fresh_slide_content(project, c))
                .transpose()?;
            let s = slide_mut(project, source, *slide)?;
            if let Some(name) = name {
                let name = name.trim();
                s.name = (!name.is_empty()).then(|| name.to_owned());
            }
            if let Some(time) = time {
                s.time = *time;
            }
            if *show_transition {
                s.transition = None;
            } else if let Some(transition) = transition {
                s.transition = Some(*transition);
            }
            if let Some(content) = content {
                s.content = content;
            }
            Reply::default()
        }
        Command::SlideshowSlideMove { source, slide, to } => {
            slide_mut(project, source, *slide)?;
            let show = slideshow_mut(project, source)?;
            move_to(&mut show.slides, |s| s.id == *slide, *to);
            Reply::default()
        }
        Command::SlideshowSlideDuplicate { source, slide } => {
            let original = slide_mut(project, source, *slide)?.clone();
            let mut copy = Slide {
                id: SlideId::new(),
                ..original
            };
            // A copy is the user's own: it doesn't come and go with the
            // folder.
            if let Some(image) = &mut copy.image {
                image.followed = false;
            }
            if let SlideContent::Designed { items } = &mut copy.content {
                for item in items {
                    item.id = ItemId::new();
                }
            }
            let id = copy.id;
            let show = slideshow_mut(project, source)?;
            let at = show
                .slides
                .iter()
                .position(|s| s.id == *slide)
                .map_or(show.slides.len(), |i| i + 1);
            show.slides.insert(at, copy);
            Reply::created(id)
        }
        Command::SlideshowSlideRemove { source, slide } => {
            slide_mut(project, source, *slide)?;
            slideshow_mut(project, source)?
                .slides
                .retain(|s| s.id != *slide);
            Reply::default()
        }
        Command::SlideshowItemAdd {
            source,
            slide,
            element,
            transform,
        } => {
            let element = resolve_source(project, element)?;
            if matches!(
                project.sources.get(&element).map(|s| &s.kind),
                Some(SourceKind::Slideshow(_))
            ) {
                return Err(CommandError::invalid("a slideshow cannot go on a slide"));
            }
            let size = slideshow_mut(project, source)?.size;
            let s = slide_mut(project, source, *slide)?;
            let SlideContent::Designed { items } = &mut s.content else {
                return Err(CommandError::invalid(
                    "only a designed slide has layers; this one shows images",
                ));
            };
            let item = SceneItem::new(element, transform.unwrap_or(Transform::fill(size)));
            let id = item.id;
            items.push(item);
            Reply::created(id)
        }
        Command::SlideshowItemCreate {
            source,
            slide,
            kind,
            name,
            props,
            transform,
        } => {
            if matches!(kind, SourceKind::Slideshow(_)) {
                return Err(CommandError::invalid("a slideshow cannot go on a slide"));
            }
            let name = name.as_deref().map(non_empty).transpose()?;
            check_kind(project, kind)?;
            let size = slideshow_mut(project, source)?.size;
            if !matches!(
                slide_mut(project, source, *slide)?.content,
                SlideContent::Designed { .. }
            ) {
                return Err(CommandError::invalid(
                    "only a designed slide has layers; this one shows images",
                ));
            }
            let element = if kind.is_builtin() {
                builtin(project, kind, None)
            } else {
                let mut element = Source::new(
                    name.unwrap_or_else(|| kind.label().to_owned()),
                    kind.clone(),
                );
                if let Some(props) = props {
                    element.props = element.props.merged(props);
                }
                let id = element.id;
                project.sources.insert(id, element);
                id
            };
            let item = SceneItem::new(element, transform.unwrap_or(Transform::fill(size)));
            let id = item.id;
            if let SlideContent::Designed { items } =
                &mut slide_mut(project, source, *slide)?.content
            {
                items.push(item);
            }
            Reply::created(id)
        }
        Command::SlideshowItemCopy {
            item,
            source,
            slide,
            independent,
        } => {
            let (_, original) = project
                .item_canvas(*item)
                .ok_or_else(|| CommandError::not_found("item", item))?;
            if matches!(
                project.sources.get(&original.source).map(|s| &s.kind),
                Some(SourceKind::Slideshow(_))
            ) {
                return Err(CommandError::invalid("a slideshow cannot go on a slide"));
            }
            let to = slideshow_mut(project, source)?.size;
            if !matches!(
                slide_mut(project, source, *slide)?.content,
                SlideContent::Designed { .. }
            ) {
                return Err(CommandError::invalid(
                    "only a designed slide has layers; this one shows images",
                ));
            }
            let copy = copied_item(project, *item, to, *independent)?;
            let id = copy.id;
            if let SlideContent::Designed { items } =
                &mut slide_mut(project, source, *slide)?.content
            {
                items.push(copy);
            }
            Reply::created(id)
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
        Command::ItemSetHideAfter { item, hide_after } => {
            item_mut(project, *item)?.hide_after = *hide_after;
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
        | Command::OutputUpdate { .. }
        | Command::OutputRemove { .. }
        | Command::OutputEngage { .. }
        | Command::OutputDisengage { .. }
        | Command::StreamStart { .. }
        | Command::StreamStop { .. }
        | Command::StreamReport { .. } => {
            return Err(CommandError::invalid(
                "output commands are applied by the engine",
            ));
        }
        Command::Undo | Command::Redo | Command::Batch { .. } => {
            return Err(CommandError::invalid(
                "undo, redo and batches are handled by the engine",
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
        | Command::BibleDeleteTranslation { .. }
        | Command::PlaylistAddSong { .. }
        | Command::PlaylistAddPassage { .. }
        | Command::PlaylistImport { .. }
        | Command::PlaylistRemove { .. }
        | Command::PlaylistMove { .. }
        | Command::PlaylistSetArrangement { .. }
        | Command::PlaylistSetTranslation { .. }
        | Command::PlaylistSelect { .. }
        | Command::PlaylistNext { .. }
        | Command::PlaylistPrevious { .. } => {
            return Err(CommandError::invalid(
                "song, lyrics, Bible and playlist commands are applied by the engine",
            ));
        }
    };
    project.order_scenes();
    // Folder and images slides become a slide per image (slideshow
    // feedback), and the images of slides that went are dropped.
    crate::slideshow::settle(project);
    crate::slideshow::refresh_slide_images(project);
    crate::slideshow::drop_unused_slide_images(project);
    let media_after = crate::live::scene_media_on_air(project, live);
    if media_after != media_before {
        live.follow_media(&media_before, &media_after);
    }
    Ok(reply)
}

/// Keeps the slide shown by slideshow `id` on screen after its slides
/// changed (from `before`): its playhead moves to where that slide is now.
fn keep_slide_shown(project: &Project, live: &mut LiveState, id: SourceId, before: &Slideshow) {
    let Some(SourceKind::Slideshow(after)) = project.sources.get(&id).map(|s| &s.kind) else {
        return;
    };
    let now = clock::now_ms();
    let facts = live.slide_facts.get(&id);
    let old = before.timeline(facts);
    let state = live.slideshow(id);
    let shown = crate::live::slide_index(state.at(now, &old).current, old.len())
        .map(|i| before.slides[old[i].slide].id);
    let mut rebased = state.rebase(now, &old);
    if let Some(index) = shown.and_then(|s| after.slides.iter().position(|x| x.id == s)) {
        rebased.slide = i64::try_from(index).unwrap_or(0);
    }
    rebased.from = None;
    live.slideshows.insert(id, rebased);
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

pub fn resolve_section(project: &Project, r: &Ref) -> Result<SectionId, CommandError> {
    resolve(
        "section",
        r,
        project.sections.iter().map(|s| (s.id, s.name.clone())),
    )
}

fn scene_index(project: &Project, id: SceneId) -> Result<usize, CommandError> {
    project
        .scenes
        .iter()
        .position(|s| s.id == id)
        .ok_or_else(|| CommandError::not_found("scene", id))
}

fn section_index(project: &Project, id: SectionId) -> Result<usize, CommandError> {
    project
        .sections
        .iter()
        .position(|s| s.id == id)
        .ok_or_else(|| CommandError::not_found("section", id))
}

/// The built-in element of `kind`, made (named `name`, or after its kind)
/// when the project has none yet.
fn builtin(project: &mut Project, kind: &SourceKind, name: Option<&str>) -> SourceId {
    if let Some(id) = project.builtin(kind) {
        return id;
    }
    let source = Source::new(name.unwrap_or(kind.label()), kind.clone());
    let id = source.id;
    project.sources.insert(id, source);
    id
}

pub fn resolve_source(project: &Project, r: &Ref) -> Result<SourceId, CommandError> {
    let wanted = r.0.trim();
    if let Some(source) = project
        .sources
        .values()
        .find(|s| s.id.to_string() == wanted)
    {
        return Ok(source.id);
    }
    // A slide's own images go by id only: they aren't in the library, and
    // their file names would clash with its elements' names.
    resolve(
        "source",
        r,
        project
            .sources
            .values()
            .filter(|s| !s.slide_only)
            .map(|s| (s.id, s.name.clone())),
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

/// The slideshow `r` names (FB-10).
/// A copy of a layer (of a scene or a slide) for a canvas of size `to`,
/// scaled to it. With `independent` it shows a new copy of its element,
/// unless that is a built-in one.
fn copied_item(
    project: &mut Project,
    item: ItemId,
    to: Size,
    independent: bool,
) -> Result<SceneItem, CommandError> {
    let (from, original) = project
        .item_canvas(item)
        .ok_or_else(|| CommandError::not_found("item", item))?;
    let mut copy = SceneItem {
        id: ItemId::new(),
        transform: original.transform.scaled(from, to),
        ..original.clone()
    };
    if independent
        && let Some(element) = project.sources.get(&copy.source)
        && !element.kind.is_builtin()
    {
        let name = copy_name(&element.name, |n| {
            project
                .sources
                .values()
                .any(|s| s.name.eq_ignore_ascii_case(n))
        });
        let element = Source {
            id: SourceId::new(),
            name,
            ..element.clone()
        };
        copy.source = element.id;
        project.sources.insert(element.id, element);
    }
    Ok(copy)
}

fn slideshow_mut<'a>(project: &'a mut Project, r: &Ref) -> Result<&'a mut Slideshow, CommandError> {
    let id = resolve_source(project, r)?;
    let name = project.sources.get(&id).map(|s| s.name.clone());
    match project.sources.get_mut(&id).map(|s| &mut s.kind) {
        Some(SourceKind::Slideshow(show)) => Ok(show),
        _ => Err(CommandError::invalid(format!(
            "{} is not a slideshow",
            name.as_deref().unwrap_or("the element")
        ))),
    }
}

fn slide_mut<'a>(
    project: &'a mut Project,
    r: &Ref,
    slide: SlideId,
) -> Result<&'a mut Slide, CommandError> {
    slideshow_mut(project, r)?
        .slide_mut(slide)
        .ok_or_else(|| CommandError::not_found("slide", slide))
}

/// A slide's content from outside: its layers get new ids and must show
/// elements that exist (and no slideshow).
fn fresh_slide_content(
    project: &Project,
    content: &SlideContent,
) -> Result<SlideContent, CommandError> {
    let mut content = content.clone();
    if let SlideContent::Designed { items } = &mut content {
        for item in items {
            match project.sources.get(&item.source).map(|s| &s.kind) {
                None => return Err(CommandError::not_found("element", item.source)),
                Some(SourceKind::Slideshow(_)) => {
                    return Err(CommandError::invalid("a slideshow cannot go on a slide"));
                }
                Some(_) => item.id = ItemId::new(),
            }
        }
    }
    Ok(content)
}

fn scene_mut(project: &mut Project, id: SceneId) -> Result<&mut SceneDef, CommandError> {
    project
        .scenes
        .iter_mut()
        .find(|s| s.id == id)
        .ok_or_else(|| CommandError::not_found("scene", id))
}

fn act_on_timer(
    project: &Project,
    live: &mut LiveState,
    id: TimerId,
    action: TimerAction,
) -> Result<(), CommandError> {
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
    let next = timers::act(def, &live.timer(id), action, clock::now_ms());
    live.timers.insert(id, next);
    Ok(())
}

/// Runs the actions of the scenes that just went on air (`went`: the
/// screens and their new programs), once per scene, in scene-list order
/// (FB-20). An action that cannot run (a timer counting down to a time of
/// day) is skipped: the take itself stands.
fn on_air(project: &Project, live: &mut LiveState, went: &[(ScreenId, SceneId)]) {
    for scene in project
        .scenes
        .iter()
        .filter(|s| went.iter().any(|(_, w)| *w == s.id))
    {
        for action in &scene.actions {
            match *action {
                SceneAction::SetTheme { theme } => {
                    if theme.is_default() || project.theme(theme).is_some() {
                        set_theme(project, live, theme, went);
                    }
                }
                SceneAction::Timer { timer, op, seconds } => {
                    let action = match op {
                        TimerOp::Start => TimerAction::Start,
                        TimerOp::Stop => TimerAction::Stop,
                        TimerOp::Reset => TimerAction::Reset,
                        TimerOp::Set => TimerAction::Set(seconds),
                    };
                    let _ = act_on_timer(project, live, timer, action);
                }
            }
        }
    }
}

/// Puts `theme` on air. The screens in `went` just started a transition to
/// a new scene: the scene going out keeps the old theme. Every other screen
/// whose program shows an element with another file in the new theme fades
/// to it with its transition.
fn set_theme(
    project: &Project,
    live: &mut LiveState,
    theme: ThemeId,
    went: &[(ScreenId, SceneId)],
) {
    let old = live.theme;
    if old == theme {
        return;
    }
    live.theme = theme;
    let now = clock::now_ms();
    for screen in &project.screens {
        let Some(slot) = live.screens.get_mut(&screen.id) else {
            continue;
        };
        if went.iter().any(|(s, _)| *s == screen.id) {
            if let Some(transition) = &mut slot.transition {
                transition.from_theme = Some(old);
            }
            continue;
        }
        let Some(program) = slot.program.filter(|_| slot.panic.is_none()) else {
            continue;
        };
        let changes = screen.instances.get(&program).is_some_and(|instance| {
            instance.items.iter().filter(|i| i.visible).any(|item| {
                project.sources.get(&item.source).is_some_and(|s| {
                    s.theme_key(old) != s.theme_key(theme) || s.shows_in(old) != s.shows_in(theme)
                })
            })
        });
        if changes {
            slot.transition = Some(Transition {
                from: Some(program),
                spec: project.transition_of(screen),
                started_ms: now,
                from_theme: Some(old),
                from_since_ms: slot.since_ms,
            });
        }
    }
}

/// Refuses an element that points at the wrong thing: a video countdown
/// needs a video element (FB-29).
fn check_kind(project: &Project, kind: &SourceKind) -> Result<(), CommandError> {
    if let SourceKind::VideoCountdown { video: Some(video) } = kind
        && !matches!(
            project.sources.get(video).map(|s| &s.kind),
            Some(SourceKind::Video { .. })
        )
    {
        return Err(CommandError::invalid(
            "a video countdown counts down a video element: choose one",
        ));
    }
    Ok(())
}

/// A theme by "Default", name or id.
pub fn resolve_theme(project: &Project, r: &Ref) -> Result<ThemeId, CommandError> {
    let wanted = r.0.trim();
    if wanted.eq_ignore_ascii_case("default") || wanted == ThemeId::DEFAULT.to_string() {
        return Ok(ThemeId::DEFAULT);
    }
    resolve(
        "theme",
        r,
        project.themes.iter().map(|t| (t.id, t.name.clone())),
    )
}

/// A theme other than the default one.
fn own_theme(project: &Project, r: &Ref) -> Result<ThemeId, CommandError> {
    let id = resolve_theme(project, r)?;
    if id.is_default() {
        return Err(CommandError::invalid(
            "the default theme is the elements' own files: change those instead",
        ));
    }
    Ok(id)
}

/// A free theme name ("Default" is taken by the default theme).
fn theme_name(project: &Project, name: &str, own: Option<ThemeId>) -> Result<String, CommandError> {
    let name = non_empty(name)?;
    let taken = name.eq_ignore_ascii_case("default")
        || project
            .themes
            .iter()
            .any(|t| Some(t.id) != own && t.name.eq_ignore_ascii_case(&name));
    if taken {
        return Err(CommandError::invalid(format!(
            "there is already a theme called {name}"
        )));
    }
    Ok(name)
}

fn check_action(project: &Project, action: &SceneAction) -> Result<(), CommandError> {
    match action {
        SceneAction::SetTheme { theme }
            if !theme.is_default() && project.theme(*theme).is_none() =>
        {
            Err(CommandError::not_found("theme", theme))
        }
        SceneAction::Timer { timer, .. } if !project.timers.contains_key(timer) => {
            Err(CommandError::not_found("timer", timer))
        }
        _ => Ok(()),
    }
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

/// "<name> copy", or "<name> copy 2", 3, … when that name is taken.
fn copy_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let first = format!("{name} copy");
    if !taken(&first) {
        return first;
    }
    (2..)
        .map(|n| format!("{name} copy {n}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or(first)
}

/// Moves the element matching `is` to `index` (clamped to the end).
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

    /// Samuel's case (FB-14): Image2 is Image1 with its own image, on
    /// every screen, and the same background.
    #[test]
    fn an_element_can_be_duplicated_but_not_a_builtin() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"source.create","name":"Logo","kind":{"type":"image","path":"/media/logo.png"}}"#);
        f.ok(r#"{"type":"source.create","name":"Other","kind":{"type":"color"}}"#);
        f.ok(
            r#"{"type":"source.set_prop","source":"Logo","key":"opacity","value":{"number":0.5}}"#,
        );
        let copy: SourceId = f
            .ok(r#"{"type":"source.duplicate","source":"Logo"}"#)
            .and_then(|id| id.parse().ok())
            .expect("created");
        let names: Vec<&str> = f
            .project
            .sources
            .values()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["Logo", "Logo copy", "Other"],
            "right after the original"
        );
        let (logo, new) = (&f.project.sources[0], &f.project.sources[&copy]);
        assert_ne!(logo.id, new.id);
        assert_eq!((&new.kind, &new.props), (&logo.kind, &logo.props));
        f.ok(r#"{"type":"source.duplicate","source":"Logo","name":"Logo 2"}"#);
        assert!(f.project.sources.values().any(|s| s.name == "Logo 2"));
        f.ok(r#"{"type":"source.create","name":"Clock","kind":{"type":"clock"}}"#);
        assert!(
            f.run(serde_json::from_str(r#"{"type":"source.duplicate","source":"Clock"}"#).unwrap())
                .is_err()
        );
    }

    #[test]
    fn a_duplicate_can_copy_chosen_elements() {
        let mut f = Fixture::new();
        for screen in ["LED", "Side", "Stage"] {
            f.ok(&format!(r#"{{"type":"screen.create","name":"{screen}"}}"#));
        }
        f.ok(r#"{"type":"scene.create","name":"Image1"}"#);
        f.ok(r#"{"type":"source.create","name":"Background","kind":{"type":"color"}}"#);
        f.ok(r#"{"type":"source.create","name":"image1","kind":{"type":"image","path":"/media/1.png"}}"#);
        f.ok(r#"{"type":"source.create","name":"Clock","kind":{"type":"clock"}}"#);
        f.ok(r#"{"type":"item.add","screen":"LED","scene":"Image1","source":"Background"}"#);
        for screen in ["LED", "Side", "Stage"] {
            f.ok(&format!(
                r#"{{"type":"item.add","screen":"{screen}","scene":"Image1","source":"image1"}}"#
            ));
        }
        f.ok(r#"{"type":"item.add","screen":"Stage","scene":"Image1","source":"Clock"}"#);
        let image1 = f
            .project
            .sources
            .values()
            .find(|s| s.name == "image1")
            .unwrap()
            .id;
        let background = f
            .project
            .sources
            .values()
            .find(|s| s.name == "Background")
            .unwrap()
            .id;

        let copy: SceneId = f
            .ok(r#"{"type":"scene.duplicate","scene":"Image1","name":"Image2","copies":["image1"]}"#)
            .and_then(|id| id.parse().ok())
            .expect("created");
        let added: Vec<&Source> = f
            .project
            .sources
            .values()
            .filter(|s| s.name == "image1 copy")
            .collect();
        assert_eq!(added.len(), 1, "one new element for all screens");
        let new_image = added[0].id;
        assert_eq!(
            added[0].kind, f.project.sources[&image1].kind,
            "same file to start with"
        );
        let sources = |screen: usize| -> Vec<SourceId> {
            f.project.screens[screen].instances[&copy]
                .items
                .iter()
                .map(|i| i.source)
                .collect()
        };
        assert_eq!(
            sources(0),
            [background, new_image],
            "LED: shared background, new image"
        );
        assert_eq!(sources(1), [new_image]);
        assert_eq!(sources(2)[0], new_image);
        let original = |screen: usize| -> Vec<SourceId> {
            let image1_scene = f.project.scenes[0].id;
            f.project.screens[screen].instances[&image1_scene]
                .items
                .iter()
                .map(|i| i.source)
                .collect()
        };
        assert_eq!(original(1), [image1], "Image1 keeps its image");

        for (copies, why) in [(r#"["Clock"]"#, "built in"), (r#"["Nope"]"#, "unknown")] {
            let json =
                format!(r#"{{"type":"scene.duplicate","scene":"Image1","copies":{copies}}}"#);
            let command: Command = serde_json::from_str(&json).unwrap();
            assert!(f.run(command).is_err(), "{why}");
        }
        f.ok(r#"{"type":"source.create","name":"Elsewhere","kind":{"type":"color"}}"#);
        let command: Command = serde_json::from_str(
            r#"{"type":"scene.duplicate","scene":"Image1","copies":["Elsewhere"]}"#,
        )
        .unwrap();
        assert!(f.run(command).is_err(), "not in the scene");
    }

    /// The scene names, with "# <section>" for each header, as the scene
    /// list shows them.
    #[test]
    fn a_header_dropped_between_scenes_takes_the_scenes_below_it() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        for name in ["Walk-in", "Welcome", "Song 1", "Song 2", "Sermon", "Prayer"] {
            f.run(Command::SceneCreate {
                name: name.into(),
                color: None,
                after: None,
                section: None,
            })
            .unwrap();
        }
        f.ok(r#"{"type":"section.create","name":"Worship","scene":"Song 1"}"#);
        f.ok(r#"{"type":"section.create","name":"Word","scene":"Sermon"}"#);
        // Above a scene without a section: it joins; the ones above stay.
        f.ok(r#"{"type":"section.move","section":"Word","scene":"Welcome"}"#);
        assert_eq!(
            scene_rows(&f.project),
            [
                "Walk-in",
                "# Word",
                "Sermon",
                "Prayer",
                "Welcome",
                "# Worship",
                "Song 1",
                "Song 2"
            ]
        );
        // Inside another section: the scenes below the drop point join it.
        f.ok(r#"{"type":"section.move","section":"Word","scene":"Song 2"}"#);
        assert_eq!(
            scene_rows(&f.project),
            [
                "Walk-in",
                "# Worship",
                "Song 1",
                "# Word",
                "Sermon",
                "Prayer",
                "Welcome",
                "Song 2"
            ]
        );
        // Not above one of its own scenes.
        let own =
            serde_json::from_str(r#"{"type":"section.move","section":"Word","scene":"Prayer"}"#)
                .unwrap();
        assert!(f.run(own).is_err());
    }

    fn scene_rows(project: &Project) -> Vec<String> {
        let mut rows: Vec<String> = project.scenes_in(None).map(|s| s.name.clone()).collect();
        for section in &project.sections {
            rows.push(format!("# {}", section.name));
            rows.extend(project.scenes_in(Some(section.id)).map(|s| s.name.clone()));
        }
        // The stored order matches the rows (headers aside).
        let stored: Vec<&String> = project.scenes.iter().map(|s| &s.name).collect();
        let shown: Vec<&String> = rows.iter().filter(|r| !r.starts_with('#')).collect();
        assert_eq!(stored, shown, "scenes are kept in section order");
        rows
    }

    #[test]
    fn sections_group_scenes_like_header_rows() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        for name in ["Walk-in", "Welcome", "Song 1", "Song 2", "Sermon"] {
            f.run(Command::SceneCreate {
                name: name.into(),
                color: None,
                after: None,
                section: None,
            })
            .unwrap();
        }
        // A header above "Song 1" takes it and the scenes below it.
        f.ok(r#"{"type":"section.create","name":"Worship","scene":"Song 1"}"#);
        // A header above "Sermon" splits it off again.
        f.ok(r##"{"type":"section.create","name":"Word","color":"#8ab4f8","scene":"Sermon"}"##);
        assert_eq!(
            scene_rows(&f.project),
            [
                "Walk-in",
                "Welcome",
                "# Worship",
                "Song 1",
                "Song 2",
                "# Word",
                "Sermon"
            ]
        );
        // A new scene lands in the last section; after a scene, right below it.
        f.ok(r#"{"type":"scene.create","name":"Prayer"}"#);
        f.ok(r#"{"type":"scene.create","name":"Song 3","after":"Song 1"}"#);
        f.ok(r#"{"type":"scene.create","name":"Offering","section":"Worship"}"#);
        assert_eq!(
            scene_rows(&f.project),
            [
                "Walk-in",
                "Welcome",
                "# Worship",
                "Song 1",
                "Song 3",
                "Song 2",
                "Offering",
                "# Word",
                "Sermon",
                "Prayer"
            ]
        );
        // Moving: within the section, into another, and out of every section.
        f.ok(r#"{"type":"scene.move","scene":"Offering","index":0}"#);
        f.ok(r#"{"type":"scene.move","scene":"Prayer","index":0,"section":"Worship"}"#);
        f.ok(r#"{"type":"scene.move","scene":"Sermon","index":99,"no_section":true}"#);
        assert_eq!(
            scene_rows(&f.project),
            [
                "Walk-in",
                "Welcome",
                "Sermon",
                "# Worship",
                "Prayer",
                "Offering",
                "Song 1",
                "Song 3",
                "Song 2",
                "# Word"
            ]
        );
        // Sections move with their scenes; collapsing and colours are saved.
        f.ok(r#"{"type":"section.move","section":"Word","index":0}"#);
        f.ok(r#"{"type":"scene.move","scene":"Sermon","index":0,"section":"Word"}"#);
        f.ok(r#"{"type":"section.set_collapsed","section":"Worship","collapsed":true}"#);
        f.ok(
            r#"{"type":"section.update","section":"Word","name":"Sermon part","clear_color":true}"#,
        );
        assert_eq!(
            scene_rows(&f.project),
            [
                "Walk-in",
                "Welcome",
                "# Sermon part",
                "Sermon",
                "# Worship",
                "Prayer",
                "Offering",
                "Song 1",
                "Song 3",
                "Song 2"
            ]
        );
        assert!(f.project.sections[1].collapsed);
        assert_eq!(f.project.sections[0].color, None);
        // Deleting a header: its scenes join the section above.
        f.ok(r#"{"type":"section.delete","section":"Worship"}"#);
        assert_eq!(
            scene_rows(&f.project),
            [
                "Walk-in",
                "Welcome",
                "# Sermon part",
                "Sermon",
                "Prayer",
                "Offering",
                "Song 1",
                "Song 3",
                "Song 2"
            ]
        );
        // A duplicate stays in the original's section.
        f.ok(r#"{"type":"scene.duplicate","scene":"Walk-in"}"#);
        assert_eq!(scene_rows(&f.project)[1], "Walk-in copy");
        let json = serde_json::to_string(&f.project).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(back, f.project);
    }

    #[test]
    fn built_in_elements_exist_once() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall","width":3840,"height":1080}"#);
        f.ok(r#"{"type":"screen.create","name":"Stage"}"#);
        f.ok(r#"{"type":"scene.create","name":"Worship"}"#);
        let first = f
            .ok(r#"{"type":"item.create","screen":"Wall","scene":"Worship","kind":{"type":"lyrics_current"}}"#)
            .unwrap();
        let second = f
            .ok(r#"{"type":"item.create","screen":"Stage","scene":"Worship","kind":{"type":"lyrics_current"}}"#)
            .unwrap();
        let source_of = |f: &Fixture, id: &str| {
            let id: ItemId = id.parse().unwrap();
            f.project.item(id).unwrap().2.source
        };
        assert_eq!(source_of(&f, &first), source_of(&f, &second));
        assert_eq!(f.project.sources.len(), 1);
        // source.create gives the one there is; it cannot be deleted, and
        // no other element can become a second one.
        let made = f
            .ok(r#"{"type":"source.create","name":"Lyrics 2","kind":{"type":"lyrics_current"}}"#)
            .unwrap();
        assert_eq!(made, source_of(&f, &first).to_string());
        assert!(
            f.run(Command::SourceDelete {
                source: Ref(made.clone())
            })
            .is_err()
        );
        f.ok(r#"{"type":"source.create","name":"Words","kind":{"type":"text"}}"#);
        let to_lyrics: Command = serde_json::from_str(
            r#"{"type":"source.update","source":"Words","kind":{"type":"lyrics_current"}}"#,
        )
        .unwrap();
        assert!(f.run(to_lyrics).is_err());
        f.ok(r#"{"type":"source.delete","source":"Words"}"#);
        // Other kinds make a new element each time, named after the kind.
        f.ok(r#"{"type":"item.create","screen":"Wall","scene":"Worship","kind":{"type":"text"}}"#);
        f.ok(r#"{"type":"item.create","screen":"Wall","scene":"Worship","kind":{"type":"text"},"name":"Title"}"#);
        let names: Vec<&str> = f
            .project
            .sources
            .values()
            .map(|s| s.name.as_str())
            .collect();
        // Never renamed, it took the name source.create gave (FB-35).
        assert_eq!(names, ["Lyrics 2", "Text", "Title"]);
    }

    #[test]
    fn live_video_switches_its_input_in_place() {
        // FB-21: an element without its input yet, placed in a scene, then
        // pointed at an NDI source and a display: the same element, still
        // in the scene, keeping its name and "Play its sound".
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"Worship"}"#);
        let item = f
            .ok(r#"{"type":"item.create","screen":"Wall","scene":"Worship","kind":{"type":"no_input","sound":true},"name":"Pulpit"}"#)
            .unwrap();
        let item: ItemId = item.parse().unwrap();
        let source = f.project.item(item).unwrap().2.source;
        assert!(f.project.sources[&source].kind.is_live_video());
        f.ok(r#"{"type":"source.update","source":"Pulpit","kind":{"type":"ndi_in","name":"STUDIO (Cam 1)","sound":true}}"#);
        f.ok(r#"{"type":"source.update","source":"Pulpit","kind":{"type":"screen_capture","display_uuid":"D1","sound":true}}"#);
        let (_, _, placed) = f.project.item(item).unwrap();
        assert_eq!(placed.source, source);
        let element = &f.project.sources[&source];
        assert_eq!(element.name, "Pulpit");
        assert!(element.kind.plays_sound());
        assert!(matches!(element.kind, SourceKind::ScreenCapture { .. }));
        assert_eq!(f.project.sources.len(), 1);
    }

    #[test]
    fn duplicate_built_ins_merge_keeping_their_look() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"Worship"}"#);
        // Two Bible verse elements, as an older version allowed.
        let mut first = Source::new("Verse", SourceKind::BibleVerse);
        let mut second = Source::new("Verse stage", SourceKind::BibleVerse);
        first.props.set(keys::FONT_SIZE, PropValue::Number(80.0));
        second.props.set(keys::FONT_SIZE, PropValue::Number(40.0));
        let (keep, gone) = (first.id, second.id);
        f.project.sources.insert(keep, first);
        f.project.sources.insert(gone, second);
        let id = f
            .ok(&format!(
                r#"{{"type":"item.add","screen":"Wall","scene":"Worship","source":"{gone}"}}"#
            ))
            .unwrap();
        f.project.tidy();
        let lyrics = f
            .project
            .sources
            .values()
            .filter(|s| matches!(s.kind, SourceKind::LyricsCurrent));
        assert_eq!(lyrics.count(), 1);
        // Every built-in is there after tidying (FB-35).
        assert_eq!(f.project.sources.len(), SourceKind::builtins().len());
        let item = f.project.item(id.parse().unwrap()).unwrap().2;
        assert_eq!(item.source, keep);
        // It still shows at 40, now as its own override.
        assert_eq!(
            f.project.effective_props(item).get(keys::FONT_SIZE),
            Some(&PropValue::Number(40.0))
        );
    }

    #[test]
    fn layers_copy_as_the_same_element_or_an_independent_one() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall","width":3840,"height":1080}"#);
        f.ok(r#"{"type":"screen.create","name":"Stage"}"#);
        f.ok(r#"{"type":"scene.create","name":"Welcome"}"#);
        f.ok(r#"{"type":"scene.create","name":"Sermon"}"#);
        f.ok(r#"{"type":"source.create","name":"Title","kind":{"type":"text"}}"#);
        let item: ItemId = f
            .ok(r#"{"type":"item.add","screen":"Wall","scene":"Welcome","source":"Title","transform":{"x":1920,"y":100,"width":1920,"height":200}}"#)
            .unwrap()
            .parse()
            .unwrap();
        f.run(Command::ItemSetOverride {
            item,
            key: keys::FONT_SIZE.into(),
            value: PropValue::Number(90.0),
        })
        .unwrap();
        // Same element, onto another screen (half as wide): scaled.
        let pasted: ItemId = f
            .run(Command::ItemCopy {
                item,
                screen: "Stage".into(),
                scene: "Sermon".into(),
                independent: false,
            })
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        let (screen, scene, copy) = f.project.item(pasted).unwrap();
        let original = f.project.item(item).unwrap().2.clone();
        assert_eq!(f.project.screen(screen).unwrap().name, "Stage");
        assert_eq!(f.project.scene(scene).unwrap().name, "Sermon");
        assert_eq!(copy.source, original.source);
        assert_eq!((copy.transform.x, copy.transform.width), (960.0, 960.0));
        assert_eq!(copy.overrides, original.overrides);
        // Independent: a new element, "Title copy".
        let pasted: ItemId = f
            .run(Command::ItemCopy {
                item,
                screen: "Wall".into(),
                scene: "Welcome".into(),
                independent: true,
            })
            .unwrap()
            .created
            .unwrap()
            .parse()
            .unwrap();
        let copy = f.project.item(pasted).unwrap().2;
        assert_ne!(copy.source, original.source);
        assert_eq!(f.project.sources[&copy.source].name, "Title copy");
        assert_eq!(copy.transform, original.transform);
    }

    #[test]
    fn bad_input_is_refused() {
        let mut f = Fixture::new();
        assert!(
            f.run(Command::SceneCreate {
                name: "  ".into(),
                color: None,
                after: None,
                section: None,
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
        use crate::live::{SlideStep, SlideshowLive, slide_index};
        let steps = |times: &[(u64, u64)]| -> Vec<SlideStep> {
            times
                .iter()
                .enumerate()
                .map(|(slide, &(time_ms, fade_ms))| SlideStep {
                    slide,
                    time_ms,
                    fade_ms,
                })
                .collect()
        };
        // Playing from slide 0 at t=0, 5 s per slide, 1 s dissolve.
        let even = steps(&[(5_000, 1_000); 3]);
        let s = SlideshowLive::default();
        let p = s.at(2_000, &even);
        assert_eq!((p.current, p.previous, p.fade), (0, None, 1.0));
        assert_eq!(p.next_change_ms, 5_000);
        // Half way through the dissolve into slide 1.
        let p = s.at(5_500, &even);
        assert_eq!((p.current, p.previous, p.fade), (1, Some(0), 0.5));
        assert_eq!(p.next_change_ms, 5_500, "animating");
        let p = s.at(12_000, &even);
        assert_eq!((p.current, p.previous, p.since_ms), (2, None, 10_000));
        // Slide numbers wrap around the slides there are, both ways.
        assert_eq!(slide_index(7, 3), Some(1));
        assert_eq!(slide_index(-1, 3), Some(2));
        assert_eq!(slide_index(4, 0), None);
        // A jump dissolves from what was shown and restarts the slide's time.
        let j = s.jump(5, 12_000, &even);
        let p = j.at(12_250, &even);
        assert_eq!((p.current, p.previous, p.fade), (5, Some(2), 0.25));
        assert_eq!(j.at(17_000, &even).current, 6);
        // Paused: stays.
        let paused = j.set_playing(false, 13_000, &even);
        assert_eq!(paused.at(60_000, &even).current, 5);
        assert_eq!(paused.at(60_000, &even).next_change_ms, u64::MAX);
        // Never faster than the minimum.
        assert_eq!(s.at(1_000, &steps(&[(10, 0); 3])).current, 2);
        // Each slide its own time and change (FB-10): 8 s, then a cut to
        // 5 s, then a 600 ms change into 3 s; 16 s a round.
        let mixed = steps(&[(8_000, 1_000), (5_000, 0), (3_000, 600)]);
        assert_eq!(s.at(7_999, &mixed).current, 0);
        let p = s.at(8_000, &mixed);
        assert_eq!((p.current, p.previous, p.fade), (1, None, 1.0), "a cut");
        let p = s.at(13_300, &mixed);
        assert_eq!((p.current, p.previous, p.fade), (2, Some(1), 0.5));
        // Ten rounds on, slide 30 (the first again) comes in with its own
        // 1 s change from slide 29, then stays its 8 s.
        let p = s.at(160_100, &mixed);
        assert_eq!(
            (p.current, p.previous, p.next_change_ms),
            (30, Some(29), 160_100)
        );
        let p = s.at(161_500, &mixed);
        assert_eq!(
            (p.current, p.since_ms, p.next_change_ms),
            (30, 160_000, 160_000 + 8_000)
        );
        // New steps (a folder gained images): the slide shown stays, with
        // its time so far.
        let rebased = s.rebase(10_000, &mixed);
        assert_eq!((rebased.slide, rebased.since_ms), (1, 8_000));
        assert_eq!(rebased.at(10_000, &steps(&[(20_000, 0); 4])).current, 1);
        // Nothing to show: stays put.
        assert_eq!(s.at(99_000, &[]).next_change_ms, u64::MAX);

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

    /// FB-10: slides with their own layers, times and transitions, all by
    /// command (so undoable and in the API).
    /// FB-41: a Live sound element plays the channels it names, with its
    /// own level, mute and delay, on the screens where it is on air.
    #[test]
    fn live_sound_has_channels_a_level_and_a_delay() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Stream"}"#);
        f.ok(r#"{"type":"scene.create","name":"Service"}"#);
        f.ok(r#"{"type":"scene.create","name":"Break"}"#);
        let dante: SourceId = f
            .ok(r#"{"type":"source.create","name":"Dante","kind":{"type":"live_sound","input":"dvs","name":"Dante Virtual Soundcard","channels":[2,3]}}"#)
            .expect("created")
            .parse()
            .expect("id");
        let empty: SourceId = f
            .ok(r#"{"type":"source.create","name":"Mic","kind":{"type":"live_sound"}}"#)
            .expect("created")
            .parse()
            .expect("id");
        assert!(matches!(
            &f.project.sources[&empty].kind,
            SourceKind::LiveSound { input, channels: [0, 1], .. } if input.is_empty()
        ));
        f.ok(r#"{"type":"source.set_sound","source":"Dante","gain_db":-6,"delay_ms":120}"#);
        f.ok(r#"{"type":"source.set_sound","source":"Dante","muted":true,"delay_ms":5000}"#);
        let sound = f.project.sources[&dante].sound;
        assert_eq!(
            (sound.gain_db, sound.muted, sound.delay_ms),
            (-6.0, true, 1000)
        );
        assert!((sound.level() - 0.501).abs() < 0.01, "{}", sound.level());
        f.ok(r#"{"type":"source.create","name":"Red","kind":{"type":"color"}}"#);
        assert!(
            f.run(
                serde_json::from_str(r#"{"type":"source.set_sound","source":"Red","gain_db":-6}"#)
                    .expect("json")
            )
            .is_err(),
            "a colour has no sound"
        );
        // Written out only when set.
        let json = serde_json::to_string(&f.project.sources[&empty]).expect("json");
        assert!(!json.contains("\"sound\""), "{json}");
        // On air with its scene only.
        f.ok(r#"{"type":"item.add","screen":"Stream","scene":"Service","source":"Dante"}"#);
        f.ok(r#"{"type":"scene.take","scene":"Service"}"#);
        let stream = f.project.screens[0].id;
        let on_air = crate::live::sound_on_air_by_screen(&f.project, &f.live);
        assert!(on_air[&stream].contains(&dante));
        f.ok(r#"{"type":"scene.take","scene":"Break"}"#);
        if let Some(slot) = f.live.screens.get_mut(&stream) {
            slot.transition = None;
        }
        let on_air = crate::live::sound_on_air_by_screen(&f.project, &f.live);
        assert!(!on_air.get(&stream).is_some_and(|s| s.contains(&dante)));
    }

    #[test]
    fn slides_are_built_by_commands() {
        use crate::slideshow::SlideTime;
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall","width":3840,"height":2160}"#);
        f.ok(r#"{"type":"scene.create","name":"A"}"#);
        let show: SourceId = f
            .ok(r#"{"type":"source.create","name":"Show","kind":{"type":"slideshow"}}"#)
            .expect("created")
            .parse()
            .expect("id");
        f.ok(r#"{"type":"source.create","name":"Red","kind":{"type":"color"}}"#);
        f.ok(
            r#"{"type":"source.create","name":"Clip","kind":{"type":"video","path":"/clip.mp4"}}"#,
        );
        let slideshow = |f: &Fixture| match &f.project.sources[&show].kind {
            SourceKind::Slideshow(s) => s.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(slideshow(&f).slides.len(), 0, "a new slideshow is empty");
        let a = f
            .ok(r#"{"type":"slideshow.slide_add","source":"Show"}"#)
            .expect("a");
        let b = f
            .ok(r#"{"type":"slideshow.slide_add","source":"Show","content":{"type":"images","files":["/1.png","/2.png"]}}"#)
            .expect("b");
        let c = f
            .ok(r#"{"type":"slideshow.slide_add","source":"Show","at":0}"#)
            .expect("c");
        let order = |f: &Fixture| -> Vec<String> {
            slideshow(f)
                .slides
                .iter()
                .map(|s| s.id.to_string())
                .collect()
        };
        // Two images: a slide each, the first with the reply's id.
        let b2 = order(&f)[3].clone();
        assert_eq!(order(&f), [c.clone(), a.clone(), b.clone(), b2.clone()]);
        let image = &slideshow(&f).slides[2];
        assert_eq!(image.label(2), "1");
        // Its image element goes by id only: the name "1" is free.
        f.ok(r#"{"type":"source.create","name":"1","kind":{"type":"color"}}"#);
        f.ok(r#"{"type":"source.update","source":"1","name":"One"}"#);
        assert!(
            image
                .items()
                .iter()
                .all(|i| f.project.sources[&i.source].slide_only)
        );

        // Layers: they fill the slide, and the item commands work on them.
        let red: ItemId = f
            .ok(&format!(
                r#"{{"type":"slideshow.item_add","source":"Show","slide":"{a}","element":"Red"}}"#
            ))
            .expect("layer")
            .parse()
            .expect("id");
        let clip: ItemId = f
            .ok(&format!(
                r#"{{"type":"slideshow.item_add","source":"Show","slide":"{a}","element":"Clip"}}"#
            ))
            .expect("layer")
            .parse()
            .expect("id");
        // A new element made on the slide (one step).
        let text: ItemId = f
            .ok(&format!(r#"{{"type":"slideshow.item_create","source":"Show","slide":"{a}","kind":{{"type":"text"}},"name":"Caption"}}"#))
            .expect("made")
            .parse()
            .expect("id");
        let caption = f.project.slide_item(text).expect("on the slide").2.source;
        assert_eq!(f.project.sources[&caption].name, "Caption");
        f.ok(&format!(r#"{{"type":"item.remove","item":"{text}"}}"#));
        assert!(
            f.project.slide_item(text).is_none(),
            "item commands remove slide layers"
        );
        let (_, slide, layer) = f.project.slide_item(red).expect("on the slide");
        assert_eq!(slide.to_string(), a);
        assert_eq!(
            (layer.transform.width, layer.transform.height),
            (1920.0, 1080.0)
        );
        f.ok(&format!(
            r#"{{"type":"item.update","item":"{red}","opacity":0.5}}"#
        ));
        f.ok(&format!(
            r#"{{"type":"item.move","item":"{red}","index":9}}"#
        ));
        let items = slideshow(&f).slides[1].items().to_vec();
        assert_eq!(
            (items[1].id, items[1].opacity),
            (red, 0.5),
            "moved to the top"
        );
        for (bad, why) in [
            (
                format!(
                    r#"{{"type":"slideshow.item_add","source":"Show","slide":"{a}","element":"Show"}}"#
                ),
                "a slideshow on a slide",
            ),
            (
                r#"{"type":"slideshow.slide_add","source":"Red"}"#.to_owned(),
                "slides on a colour",
            ),
        ] {
            let command: Command = serde_json::from_str(&bad).expect("json");
            assert!(f.run(command).is_err(), "{why}");
        }

        // Times, transitions and names; the slideshow's defaults.
        f.ok(&format!(r#"{{"type":"slideshow.slide_update","source":"Show","slide":"{a}","name":" Welcome ","time":{{"ms":8000}},"transition":{{"kind":"dip","duration_ms":600}}}}"#));
        let welcome = slideshow(&f).slides[1].clone();
        assert_eq!(welcome.name.as_deref(), Some("Welcome"));
        assert_eq!(welcome.time, SlideTime::Ms(8000));
        assert_eq!(welcome.transition.map(|t| t.duration_ms), Some(600));
        f.ok(&format!(r#"{{"type":"slideshow.slide_update","source":"Show","slide":"{a}","name":"","show_transition":true,"time":"until_video_ends"}}"#));
        let welcome = slideshow(&f).slides[1].clone();
        assert_eq!(
            (welcome.name, welcome.transition, welcome.time),
            (None, None, SlideTime::UntilVideoEnds)
        );
        f.ok(r#"{"type":"slideshow.update","source":"Show","size":{"width":1280,"height":720},"interval_ms":100,"transition":{"kind":"cut","duration_ms":0}}"#);
        let s = slideshow(&f);
        assert_eq!(
            (s.size.width, s.interval_ms, s.transition.kind),
            (1280, 500, crate::model::TransitionKind::Cut)
        );

        // Move, duplicate (new layers, same elements), remove.
        f.ok(&format!(
            r#"{{"type":"slideshow.slide_move","source":"Show","slide":"{a}","to":0}}"#
        ));
        assert_eq!(order(&f), [a.clone(), c.clone(), b.clone(), b2.clone()]);
        let d = f
            .ok(&format!(
                r#"{{"type":"slideshow.slide_duplicate","source":"Show","slide":"{a}"}}"#
            ))
            .expect("copy");
        assert_eq!(
            order(&f),
            [a.clone(), d.clone(), c.clone(), b.clone(), b2.clone()]
        );
        let copy = slideshow(&f).slides[1].items().to_vec();
        assert_eq!(copy.len(), 2);
        assert!(copy.iter().all(|i| i.id != red && i.id != clip));
        assert_eq!(copy[1].source, items[1].source);
        f.ok(&format!(
            r#"{{"type":"slideshow.slide_remove","source":"Show","slide":"{c}"}}"#
        ));
        assert_eq!(order(&f), [a.clone(), d.clone(), b.clone(), b2.clone()]);

        // A slide layer pasted into a scene, scaled from the slide's size.
        // Like a screen's canvas, a new slide size leaves the layers as they
        // are: Red is still 1920 wide on the 1280×720 slide, so on the
        // 3840-wide Wall it becomes three times that.
        let pasted: ItemId = f
            .ok(&format!(
                r#"{{"type":"item.copy","item":"{red}","screen":"Wall","scene":"A"}}"#
            ))
            .expect("pasted")
            .parse()
            .expect("id");
        assert_eq!(
            f.project
                .item(pasted)
                .expect("in the scene")
                .2
                .transform
                .width,
            1920.0 * 3840.0 / 1280.0
        );

        // And back onto a slide (FB-62): the same element, scaled again; as
        // an independent copy, a new element. The slideshow itself can't.
        let slide = slideshow(&f).slides[2].id;
        let onto = |item: ItemId, independent: bool| {
            format!(
                r#"{{"type":"slideshow.item_copy","item":"{item}","source":"Show","slide":"{slide}","independent":{independent}}}"#
            )
        };
        f.ok(&onto(pasted, false)).expect("on the slide");
        f.ok(&onto(pasted, true)).expect("on the slide");
        let on_slide = slideshow(&f).slides[2].items().to_vec();
        let [.., same, new] = on_slide.as_slice() else {
            panic!("{on_slide:?}");
        };
        assert_eq!(same.source, items[1].source);
        assert_eq!(same.transform.width, 1920.0);
        assert_ne!(new.source, same.source);
        assert_eq!(f.project.sources[&new.source].name, "Red copy");
        for item in [same.id, new.id] {
            f.run(Command::ItemRemove { item }).expect("removed");
        }
        f.ok(r#"{"type":"source.delete","source":"Red copy"}"#);
        let show_layer: ItemId = f
            .ok(r#"{"type":"item.add","screen":"Wall","scene":"A","source":"Show"}"#)
            .expect("placed")
            .parse()
            .expect("id");
        let command: Command = serde_json::from_str(&onto(show_layer, false)).expect("json");
        assert!(f.run(command).is_err(), "a slideshow on a slide");
        f.run(Command::ItemRemove { item: show_layer })
            .expect("removed");

        // The show on air: the layers of the slide shown are on air too.
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"A","source":"Show"}"#);
        f.ok(r#"{"type":"scene.take","scene":"A","screen":"Wall"}"#);
        let clip_id = f
            .project
            .sources
            .values()
            .find(|s| s.name == "Clip")
            .expect("clip")
            .id;
        assert!(crate::live::media_on_air(&f.project, &f.live).contains(&clip_id));
        f.ok(r#"{"type":"slideshow.next","source":"Show"}"#);
        f.ok(r#"{"type":"slideshow.next","source":"Show"}"#);
        assert!(
            !crate::live::media_on_air(&f.project, &f.live).contains(&clip_id),
            "the images slide is shown (a cut)"
        );

        // An element deleted leaves the slides; undo brings it back.
        f.ok(r#"{"type":"source.delete","source":"Red"}"#);
        assert_eq!(slideshow(&f).slides[0].items().len(), 1);
    }

    /// Slideshow feedback: a followed folder's images are a slide each;
    /// what the app lists there joins or leaves, and the slide shown stays
    /// on screen when slides join before it.
    #[test]
    fn a_followed_folders_images_are_slides() {
        let mut f = Fixture::new();
        let show: SourceId = f
            .ok(r#"{"type":"source.create","name":"Photos","kind":{"type":"slideshow","folder":"/Photos","interval_ms":60000}}"#)
            .expect("created")
            .parse()
            .expect("id");
        let labels = |f: &Fixture| match &f.project.sources[&show].kind {
            SourceKind::Slideshow(s) => s
                .slides
                .iter()
                .enumerate()
                .map(|(i, slide)| slide.label(i))
                .collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert!(labels(&f).is_empty(), "nothing listed yet");
        f.ok(r#"{"type":"slideshow.folder_sync","source":"Photos","folder":"/Photos","files":["1.jpg","2.jpg","3.jpg"]}"#);
        assert_eq!(labels(&f), ["1", "2", "3"]);
        f.ok(r#"{"type":"slideshow.go_to","source":"Photos","slide":2}"#);
        f.ok(r#"{"type":"slideshow.next","source":"Photos"}"#);
        let state = f.live.slideshow(show);
        assert_eq!(crate::live::slide_index(state.slide, 3), Some(0), "wrapped");

        // A designed slide after the folder's, on air; an image joins
        // before it: it stays on screen.
        let welcome = f
            .ok(r#"{"type":"slideshow.slide_add","source":"Photos"}"#)
            .expect("added");
        f.ok(&format!(
            r#"{{"type":"slideshow.slide_update","source":"Photos","slide":"{welcome}","name":"Welcome"}}"#
        ));
        f.ok(r#"{"type":"slideshow.go_to","source":"Photos","name":" welcome "}"#);
        assert_eq!(
            crate::live::slide_index(f.live.slideshow(show).slide, 4),
            Some(3)
        );
        f.ok(r#"{"type":"slideshow.folder_sync","source":"Photos","folder":"/Photos","files":["1.jpg","2.jpg","3.jpg","4.jpg"]}"#);
        assert_eq!(labels(&f), ["1", "2", "3", "4", "Welcome"]);
        assert_eq!(
            crate::live::slide_index(f.live.slideshow(show).slide, 5),
            Some(4),
            "Welcome stays on screen"
        );
        f.ok(r#"{"type":"slideshow.go_to","source":"Photos","name":"2"}"#);
        assert_eq!(
            crate::live::slide_index(f.live.slideshow(show).slide, 5),
            Some(1)
        );
        let missing: Command =
            serde_json::from_str(r#"{"type":"slideshow.go_to","source":"Photos","name":"Coffee"}"#)
                .expect("valid");
        assert!(f.run(missing).is_err());

        // The image elements stay out of the way, and go with their slides.
        let images = |f: &Fixture| f.project.sources.values().filter(|s| s.slide_only).count();
        assert_eq!(images(&f), 4);
        f.ok(r#"{"type":"slideshow.folder_sync","source":"Photos","folder":"/Photos","files":["4.jpg"]}"#);
        assert_eq!(labels(&f), ["4", "Welcome"]);
        assert_eq!(images(&f), 1);

        // Unfollowed: nothing changes any more.
        f.ok(r#"{"type":"slideshow.unfollow","source":"Photos","folder":"/Photos"}"#);
        f.ok(r#"{"type":"slideshow.folder_sync","source":"Photos","folder":"/Photos","files":[]}"#);
        assert_eq!(labels(&f), ["4", "Welcome"]);
        let again: Command = serde_json::from_str(
            r#"{"type":"slideshow.unfollow","source":"Photos","folder":"/Photos"}"#,
        )
        .expect("valid");
        assert!(f.run(again).is_err());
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

    /// FB-36: a layer that hides after a while; the times a scene went on
    /// air.
    #[test]
    fn layers_hide_after_a_while() {
        use crate::model::HideAfter;
        let hide = HideAfter {
            after_ms: 30_000,
            fade_ms: 1000,
        };
        assert!((hide.level(29_999) - 1.0).abs() < 1e-6);
        assert!((hide.level(30_500) - 0.5).abs() < 1e-6);
        assert!(hide.level(31_000).abs() < 1e-6);
        assert_eq!(hide.gone_ms(), 31_000);
        let cut = HideAfter {
            after_ms: 10,
            fade_ms: 0,
        };
        assert!(cut.level(10).abs() < 1e-6);
        let read: HideAfter = serde_json::from_str(r#"{"after_ms":5000}"#).expect("json");
        assert_eq!(read.fade_ms, 1000, "a second's fade by default");

        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"Worship"}"#);
        let item: ItemId = f
            .ok(r#"{"type":"item.create","screen":"Wall","scene":"Worship","kind":{"type":"text"},"name":"Banner"}"#)
            .unwrap()
            .parse()
            .unwrap();
        f.ok(&format!(
            r#"{{"type":"item.set_hide_after","item":"{item}","hide_after":{{"after_ms":30000}}}}"#
        ));
        assert_eq!(f.project.item(item).unwrap().2.hide_after, Some(hide));
        f.ok(&format!(
            r#"{{"type":"item.set_hide_after","item":"{item}"}}"#
        ));
        assert_eq!(f.project.item(item).unwrap().2.hide_after, None);

        let mut screen = crate::live::ScreenLive::default();
        let (a, b) = (SceneId::new(), SceneId::new());
        screen.go_live(Some(a), crate::model::TransitionSpec::default());
        let first = screen.since_ms;
        std::thread::sleep(std::time::Duration::from_millis(2));
        screen.go_live(Some(b), crate::model::TransitionSpec::default());
        assert!(screen.since_ms > first);
        assert_eq!(screen.transition.map(|t| t.from_since_ms), Some(first));
    }

    /// FB-29: trim points, the time left and the end fade's level; seeking;
    /// a video countdown needs a video.
    #[test]
    fn videos_trim_fade_out_and_seek() {
        use crate::model::{Playback, VideoEnd};
        let p = Playback {
            in_ms: 2_000,
            out_ms: Some(8_000),
            end: VideoEnd::FadeBlack,
            end_fade_ms: 1_000,
        };
        assert_eq!(p.span(10_000), (2_000, 8_000));
        assert_eq!(p.span(5_000), (2_000, 5_000), "a cut-off past the end");
        assert_eq!(p.length(10_000), 6_000);
        assert_eq!(p.left(10_000, 1_500, false), 4_500);
        assert_eq!(p.left(10_000, 9_000, false), 0);
        assert_eq!(p.left(10_000, 7_000, true), 5_000, "looping starts over");
        assert!((p.end_level(10_000, 4_000, false) - 1.0).abs() < 1e-6);
        assert!((p.end_level(10_000, 5_500, false) - 0.5).abs() < 1e-6);
        assert!(p.end_level(10_000, 6_000, false).abs() < 1e-6);
        assert!(
            (p.end_level(10_000, 5_500, true) - 1.0).abs() < 1e-6,
            "loops: no fade"
        );
        let hold = Playback::default();
        assert!((hold.end_level(10_000, 10_000, false) - 1.0).abs() < 1e-6);
        assert!(hold.is_default());

        let mut f = Fixture::new();
        f.ok(r#"{"type":"source.create","name":"Clip","kind":{"type":"video","path":"/clip.mp4","playback":{"in_ms":2000,"end":"fade_clear"}}}"#);
        let clip = *f.project.sources.keys().next().expect("clip");
        match &f.project.sources[&clip].kind {
            SourceKind::Video { playback, .. } => {
                assert_eq!(
                    (playback.in_ms, playback.end, playback.end_fade_ms),
                    (2000, VideoEnd::FadeClear, 1000)
                );
            }
            other => panic!("{other:?}"),
        }
        f.ok(r#"{"type":"media.seek","source":"Clip","position_ms":1500}"#);
        let state = f.live.media(clip);
        assert_eq!(
            (state.position_ms, state.playing),
            (1500, false),
            "paused where it was"
        );
        assert!(f.run(serde_json::from_str(r#"{"type":"source.create","name":"Bad","kind":{"type":"video_countdown","video":"00000000-0000-0000-0000-000000000000"}}"#).expect("json")).is_err());
        f.ok(&format!(r#"{{"type":"source.create","name":"Left","kind":{{"type":"video_countdown","video":"{clip}"}}}}"#));
        // An old project's video without playback still reads.
        let old: SourceKind =
            serde_json::from_str(r#"{"type":"video","path":"/a.mp4","looping":true}"#)
                .expect("json");
        assert!(matches!(old, SourceKind::Video { playback, .. } if playback.is_default()));
    }

    /// FB-38: text from outside shows instead of the element's own, only
    /// for text elements, and goes away again without text.
    #[test]
    fn text_elements_take_text_from_outside() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"source.create","name":"Nursery","kind":{"type":"text"}}"#);
        f.ok(r#"{"type":"source.create","name":"Clock","kind":{"type":"clock"}}"#);
        let nursery = f
            .project
            .sources
            .values()
            .find(|s| s.name == "Nursery")
            .expect("element")
            .id;
        f.ok(r#"{"type":"text.feed","source":"Nursery","text":"12"}"#);
        assert_eq!(f.live.feeds.get(&nursery).map(String::as_str), Some("12"));
        assert!(
            f.run(
                serde_json::from_str(r#"{"type":"text.feed","source":"Clock","text":"1"}"#)
                    .expect("json")
            )
            .is_err()
        );
        f.ok(r#"{"type":"text.feed","source":"Nursery"}"#);
        assert!(f.live.feeds.is_empty());
        assert_eq!(
            serde_json::from_str::<Command>(r#"{"type":"text.feed","source":"x","text":""}"#)
                .expect("json")
                .effect(),
            crate::command::Effect::Live
        );
    }

    /// FB-29: a video countdown for "any video on air" counts down every
    /// video on air (the renderer shows the one with the most time left);
    /// one for a video only that video, and only while it is on air.
    #[test]
    fn countdowns_follow_any_video_on_air() {
        use crate::live::countdown_videos;
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"screen.create","name":"Side"}"#);
        f.ok(r#"{"type":"scene.create","name":"Film"}"#);
        for (name, kind) in [
            ("Intro", r#"{"type":"video","path":"/intro.mp4"}"#),
            ("Outro", r#"{"type":"video","path":"/outro.mp4"}"#),
            ("Song", r#"{"type":"audio","path":"/song.mp3"}"#),
        ] {
            f.ok(&format!(
                r#"{{"type":"source.create","name":"{name}","kind":{kind}}}"#
            ));
        }
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"Film","source":"Intro"}"#);
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"Film","source":"Song"}"#);
        let id = |f: &Fixture, name: &str| {
            f.project
                .sources
                .values()
                .find(|s| s.name == name)
                .expect("element")
                .id
        };
        let (intro, outro) = (id(&f, "Intro"), id(&f, "Outro"));
        let any: SourceKind = serde_json::from_str(r#"{"type":"video_countdown"}"#).expect("json");
        assert_eq!(any, SourceKind::VideoCountdown { video: None });
        f.ok(r#"{"type":"source.create","name":"Left","kind":{"type":"video_countdown","video":null}}"#);
        assert!(
            countdown_videos(&f.project, &f.live, None).is_empty(),
            "off air"
        );
        f.ok(r#"{"type":"scene.take","scene":"Film","screen":"Wall"}"#);
        assert_eq!(countdown_videos(&f.project, &f.live, None), vec![intro]);
        assert!(countdown_videos(&f.project, &f.live, Some(outro)).is_empty());
        f.ok(r#"{"type":"item.add","screen":"Side","scene":"Film","source":"Outro"}"#);
        f.ok(r#"{"type":"scene.take","scene":"Film","screen":"Side"}"#);
        let mut both = vec![intro, outro];
        both.sort();
        assert_eq!(
            countdown_videos(&f.project, &f.live, None),
            both,
            "no audio"
        );
        assert_eq!(
            countdown_videos(&f.project, &f.live, Some(outro)),
            vec![outro]
        );
    }

    /// Samuel's case (FB-25): the sermon title shows on Clean only while
    /// Sermon is on air; switching themes crossfades it; deleting the theme
    /// leaves it on no theme; and a video hidden by the theme is not on air.
    #[test]
    fn elements_show_on_the_themes_they_are_set_to() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"Clean"}"#);
        f.ok(r#"{"type":"theme.create","name":"Sermon"}"#);
        f.ok(r#"{"type":"theme.create","name":"Worship"}"#);
        f.ok(r#"{"type":"item.create","screen":"Wall","scene":"Clean","kind":{"type":"text"},"name":"Title"}"#);
        f.ok(
            r#"{"type":"source.create","name":"Clip","kind":{"type":"video","path":"/clip.mp4"}}"#,
        );
        f.ok(r#"{"type":"item.add","screen":"Wall","scene":"Clean","source":"Clip"}"#);
        let source = |f: &Fixture, name: &str| {
            f.project
                .sources
                .values()
                .find(|s| s.name == name)
                .expect("element")
                .clone()
        };
        let title = source(&f, "Title");
        let clip = source(&f, "Clip").id;
        assert_eq!(title.themes, None, "all themes by default");
        f.ok(r#"{"type":"source.set_themes","source":"Title","themes":["Sermon"]}"#);
        f.ok(r#"{"type":"source.set_themes","source":"Clip","themes":["default","Worship"]}"#);
        let sermon = f.project.themes[0].id;
        let worship = f.project.themes[1].id;
        let title = source(&f, "Title");
        assert!(
            !title.shows_in(ThemeId::DEFAULT) && title.shows_in(sermon) && !title.shows_in(worship)
        );
        assert!(
            f.run(
                serde_json::from_str(
                    r#"{"type":"source.set_themes","source":"Title","themes":["Nope"]}"#
                )
                .expect("json")
            )
            .is_err()
        );

        f.ok(r#"{"type":"scene.take","scene":"Clean"}"#);
        let wall = f.project.screens[0].id;
        assert!(f.live.media(clip).playing, "the clip shows on Default");
        f.ok(r#"{"type":"theme.set","theme":"Sermon"}"#);
        let t = f.live.screen(wall).transition.expect("the title fades in");
        assert_eq!(t.from_theme, Some(ThemeId::DEFAULT));
        assert!(
            crate::live::media_on_air(&f.project, &f.live).contains(&clip),
            "still on air while it fades out in the old theme"
        );
        f.ok(r#"{"type":"project.update","transition":{"kind":"cut","duration_ms":0}}"#);
        f.ok(r#"{"type":"theme.set","theme":"Worship"}"#);
        assert!(
            f.live.screen(wall).transition.is_some(),
            "a theme change that shows or hides an element is a take"
        );
        f.ok(r#"{"type":"theme.set","theme":"Sermon"}"#);
        assert!(!crate::live::media_on_air(&f.project, &f.live).contains(&clip));
        assert!(!f.live.media.contains_key(&clip), "off air: stopped");

        f.ok(r#"{"type":"theme.delete","theme":"Sermon"}"#);
        let title = source(&f, "Title");
        assert_eq!(title.themes, Some(Default::default()), "on no theme now");
        f.ok(r#"{"type":"source.set_themes","source":"Title"}"#);
        assert_eq!(source(&f, "Title").themes, None, "back to all themes");
    }

    /// Samuel's case (FB-20): one background element on every scene, with a
    /// Sermon file; the Sermon scene puts the theme on air and starts the
    /// countdown, and the scenes taken after it keep the Sermon background.
    #[test]
    fn themes_switch_files_and_scene_actions_run_on_take() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"screen.create","name":"Side"}"#);
        for scene in ["Welcome", "Sermon", "Image 2"] {
            f.ok(&format!(r#"{{"type":"scene.create","name":"{scene}"}}"#));
        }
        f.ok(r#"{"type":"source.create","name":"Bg","kind":{"type":"image","path":"/bg.png"}}"#);
        for scene in ["Welcome", "Sermon", "Image 2"] {
            for screen in ["Wall", "Side"] {
                f.ok(&format!(
                    r#"{{"type":"item.add","screen":"{screen}","scene":"{scene}","source":"Bg"}}"#
                ));
            }
        }
        let sermon = f
            .ok(r#"{"type":"theme.create","name":"Sermon"}"#)
            .expect("theme id");
        f.ok(r#"{"type":"source.set_theme_file","source":"Bg","theme":"Sermon","path":"/sermon.png"}"#);
        let countdown = f
            .ok(r#"{"type":"timer.create","name":"Countdown","kind":{"type":"countdown","seconds":1800}}"#)
            .expect("timer id");
        f.ok(&format!(
            r#"{{"type":"scene.add_action","scene":"Sermon","action":{{"type":"set_theme","theme":"{sermon}"}}}}"#
        ));
        f.ok(&format!(
            r#"{{"type":"scene.add_action","scene":"Sermon","action":{{"type":"timer","timer":"{countdown}","op":"start"}}}}"#
        ));
        let sermon: ThemeId = sermon.parse().expect("uuid");
        let countdown: TimerId = countdown.parse().expect("uuid");
        let [welcome, sermon_scene, image] = [0, 1, 2].map(|i| f.project.scenes[i].id);
        let wall = f.project.screens[0].id;
        let bg = |f: &Fixture| {
            let source = f.project.sources.values().next().expect("Bg");
            match source.kind_in(f.live.theme).into_owned() {
                SourceKind::Image { path } => path,
                other => panic!("an image, not {other:?}"),
            }
        };

        f.ok(r#"{"type":"scene.take","scene":"Welcome"}"#);
        assert_eq!(f.live.theme, ThemeId::DEFAULT);
        assert_eq!(bg(&f), std::path::Path::new("/bg.png"));
        assert_eq!(
            f.project.theme_of(Some(sermon_scene), f.live.theme),
            sermon,
            "Preview shows it"
        );

        f.ok(r#"{"type":"scene.cue","scene":"Sermon"}"#);
        assert_eq!(f.live.theme, ThemeId::DEFAULT, "cueing runs nothing");
        f.ok(r#"{"type":"scene.take"}"#);
        assert_eq!(f.live.theme, sermon);
        assert_eq!(bg(&f), std::path::Path::new("/sermon.png"));
        assert!(f.live.timer(countdown).running, "the countdown started");
        let t = f.live.screen(wall).transition.expect("a take");
        assert_eq!(
            (t.from, t.from_theme),
            (Some(welcome), Some(ThemeId::DEFAULT))
        );

        f.ok(r#"{"type":"scene.take","scene":"Image 2"}"#);
        assert_eq!(f.live.theme, sermon, "the theme stays");
        let t = f.live.screen(wall).transition.expect("a take");
        assert_eq!((t.from, t.from_theme), (Some(sermon_scene), None));

        f.ok(r#"{"type":"theme.set","theme":"default"}"#);
        assert_eq!(bg(&f), std::path::Path::new("/bg.png"));
        let t = f
            .live
            .screen(wall)
            .transition
            .expect("a fade to the old file");
        assert_eq!((t.from, t.from_theme), (Some(image), Some(sermon)));

        f.ok(r#"{"type":"theme.delete","theme":"Sermon"}"#);
        assert!(f.project.themes.is_empty());
        assert!(
            f.project
                .scene(sermon_scene)
                .expect("scene")
                .sets_theme()
                .is_none()
        );
        assert!(f.project.sources.values().all(|s| s.theme_files.is_empty()));
        let taken: Command =
            serde_json::from_str(r#"{"type":"theme.create","name":"default"}"#).expect("json");
        assert!(f.run(taken).is_err(), "Default is the built-in theme");
    }

    #[test]
    fn taking_the_preview_swaps_it_with_program() {
        let mut f = Fixture::new();
        f.ok(r#"{"type":"screen.create","name":"Wall"}"#);
        f.ok(r#"{"type":"scene.create","name":"A"}"#);
        f.ok(r#"{"type":"scene.create","name":"B"}"#);
        f.ok(r#"{"type":"scene.create","name":"C"}"#);
        let wall = f.project.screens[0].id;
        let [a, b, c] = [0, 1, 2].map(|i| f.project.scenes[i].id);
        let on = |f: &Fixture| {
            let live = f.live.screen(wall);
            (live.program, live.preview)
        };

        f.ok(r#"{"type":"scene.take","scene":"A"}"#);
        f.ok(r#"{"type":"scene.cue","scene":"B"}"#);
        assert_eq!(on(&f), (Some(a), Some(b)));
        f.ok(r#"{"type":"scene.take"}"#);
        assert_eq!(on(&f), (Some(b), Some(a)), "A waits in Preview");
        f.ok(r#"{"type":"transition.all"}"#);
        assert_eq!(on(&f), (Some(a), Some(b)), "a second take goes back");

        f.ok(r#"{"type":"scene.take","scene":"C"}"#);
        assert_eq!(on(&f), (Some(c), Some(b)), "a named take leaves Preview");

        f.ok(r#"{"type":"screen.clear"}"#);
        f.ok(r#"{"type":"scene.cue","scene":"A"}"#);
        f.ok(r#"{"type":"scene.take"}"#);
        assert_eq!(on(&f), (Some(a), None), "nothing was on air");
        f.ok(r#"{"type":"scene.take"}"#);
        assert_eq!(on(&f), (Some(a), None), "no preview: nothing happens");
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
