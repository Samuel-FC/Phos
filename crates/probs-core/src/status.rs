//! A compact view of the state for remotes (M6): the web remote and the
//! Companion module read this instead of the whole [`Snapshot`], so the
//! slide order, Bible references and timer texts are worked out in one
//! place, here. The API serves it at `GET /api/v1/status` and pushes it to
//! WebSocket clients that ask for it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::bible::RefStyle;
use crate::command::Presenting;
use crate::engine::Snapshot;
use crate::ids::{
    EntryId, MessageId, OutputId, SceneId, ScreenId, SectionId, SlideId, SongId, SourceId, ThemeId,
    TimerId,
};
use crate::live::Panic;
use crate::model::{Mode, Project, SceneSection, SourceKind, Theme, TimerKind};
use crate::props::Rgba;
use crate::timers::{self, TimeFormat};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// The snapshot revision this was made from.
    pub revision: u64,
    /// Screens in column order, with what is live and cued on each.
    pub screens: Vec<ScreenStatus>,
    /// Scenes in list order (grouped by section).
    pub scenes: Vec<SceneStatus>,
    pub sections: Vec<SceneSection>,
    pub lyrics: LyricsStatus,
    pub bible: BibleStatus,
    pub timers: Vec<TimerStatus>,
    pub messages: Vec<MessageStatus>,
    /// The stage message on air, as written (timer names not filled in).
    pub message: Option<String>,
    /// What the arrow keys (and "next"/"previous" in remotes) step through.
    pub presenting: Presenting,
    /// Whether any output of this Mac is on air.
    pub outputs_engaged: bool,
    /// The themes in menu order, the default one first, named "Default"
    /// (FB-20).
    #[serde(default)]
    pub themes: Vec<Theme>,
    /// The theme on air.
    #[serde(default)]
    pub theme: ThemeId,
    /// The slideshows, by name (FB-10).
    #[serde(default)]
    pub slideshows: Vec<SlideshowStatus>,
    /// This Mac's livestreams (L-03), in output order.
    #[serde(default)]
    pub streams: Vec<StreamStatus>,
}

/// A livestream: whether it runs and how it is doing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StreamStatus {
    pub id: OutputId,
    pub name: String,
    pub screen: ScreenId,
    /// Started (`stream.start`) and not stopped.
    pub streaming: bool,
    /// How it is doing while it runs (connecting, live since, reconnecting
    /// and why).
    #[serde(default)]
    pub report: Option<crate::outputs::StreamReport>,
}

/// A slideshow: its slides by name, the one shown and whether it plays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlideshowStatus {
    pub id: SourceId,
    pub name: String,
    /// In the slideshow's order.
    pub slides: Vec<SlideshowSlideStatus>,
    /// The slide shown (in `slides`); `None` when it shows nothing.
    pub slide: Option<usize>,
    /// Moves on by itself.
    pub playing: bool,
    /// In a scene on some screen's program.
    pub on_air: bool,
    /// Its place among the slideshows used in scenes (FB-47): by scene,
    /// then screen, then layer from the top; each slideshow once. `None`:
    /// in no scene.
    #[serde(default)]
    pub order: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlideshowSlideStatus {
    pub id: SlideId,
    /// Its own name, else its folder's, its image's or "Slide n".
    pub name: String,
    /// Changes when the slide or one of its elements changes, so a remote
    /// knows to fetch its thumbnail again (FB-47).
    #[serde(default)]
    pub rev: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenStatus {
    pub id: ScreenId,
    pub name: String,
    pub linked: bool,
    pub mode: Mode,
    pub program: Option<SceneId>,
    pub preview: Option<SceneId>,
    /// A panic button is active (black or logo instead of the program).
    pub panic: Option<Panic>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneStatus {
    pub id: SceneId,
    pub name: String,
    pub color: Option<Rgba>,
    pub section: Option<SectionId>,
    pub hotkey: Option<String>,
}

/// The song the operator works with, its slides in the order they are
/// shown, and where it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LyricsStatus {
    pub song: Option<SongSummary>,
    pub arrangement: Option<String>,
    /// Labelled with their section ("Chorus").
    pub slides: Vec<SlideStatus>,
    /// The slide of this song shown last (`None`: not started).
    pub position: Option<usize>,
    /// Lyrics are on screen.
    pub on_air: bool,
    /// What the Current and Next lyrics elements show now.
    pub current: Option<String>,
    pub next: Option<String>,
    /// The project's song playlist, in order (FB-13).
    #[serde(default)]
    pub playlist: Vec<EntryStatus>,
    /// The playlist entry selected; Next Song goes on from it.
    #[serde(default)]
    pub entry: Option<EntryId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SongSummary {
    pub id: SongId,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlideStatus {
    /// The section ("Verse 1") or the verses' reference ("Johannes 3:16").
    pub label: String,
    pub text: String,
    /// A song section's colour in the slide grid ("#3b82f6"); none for
    /// Bible slides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgba>,
}

/// The passage the operator works with, its slides, and where it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BibleStatus {
    /// "Johannes 3:16-18".
    pub passage: Option<String>,
    /// Its translation's abbreviation.
    pub translation: Option<String>,
    pub slides: Vec<SlideStatus>,
    pub position: Option<usize>,
    pub on_air: bool,
    /// The verse text and reference on screen now.
    pub current: Option<String>,
    pub reference: Option<String>,
    /// The project's Bible playlist, in order (FB-13).
    #[serde(default)]
    pub playlist: Vec<EntryStatus>,
    /// The playlist entry selected.
    #[serde(default)]
    pub entry: Option<EntryId>,
}

/// A playlist entry (FB-13): a song or a passage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EntryStatus {
    pub id: EntryId,
    /// The song's title, or the passage ("Johannes 3:16-20").
    pub title: String,
    /// A passage's own translation (abbreviation), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimerStatus {
    pub id: TimerId,
    pub name: String,
    /// As a timer element shows it by default ("4:59", "-0:12").
    pub text: String,
    pub running: bool,
    /// A countdown at or past zero.
    pub ended: bool,
    /// "countdown", "countdown_to" or "stopwatch".
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MessageStatus {
    pub id: MessageId,
    pub name: String,
    pub text: String,
    pub on_air: bool,
}

/// The status at `now_ms` ([`crate::clock::now_ms`]), `wall_ms` being the
/// local time of day.
pub fn status(snapshot: &Snapshot, now_ms: u64, wall_ms: u64) -> Status {
    let project = &snapshot.project;
    let live = &snapshot.live;
    let screens = project
        .screens
        .iter()
        .map(|screen| {
            let state = live.screen(screen.id);
            ScreenStatus {
                id: screen.id,
                name: screen.name.clone(),
                linked: screen.linked,
                mode: project.mode_of(screen),
                program: state.program,
                preview: state.preview,
                panic: state.panic,
            }
        })
        .collect();
    let scenes = project
        .scenes
        .iter()
        .map(|scene| SceneStatus {
            id: scene.id,
            name: scene.name.clone(),
            color: scene.color,
            section: scene.section,
            hotkey: scene.hotkey.clone(),
        })
        .collect();
    let timers = project
        .timers
        .values()
        .map(|timer| {
            let state = live.timers.get(&timer.id).copied().unwrap_or_default();
            let reading = timers::read(timer, &state, now_ms, wall_ms);
            TimerStatus {
                id: timer.id,
                name: timer.name.clone(),
                text: TimeFormat::Auto.duration(reading.seconds()),
                running: reading.running,
                ended: reading.ended,
                kind: match timer.kind {
                    TimerKind::Countdown { .. } => "countdown",
                    TimerKind::CountdownTo { .. } => "countdown_to",
                    TimerKind::Stopwatch => "stopwatch",
                }
                .into(),
            }
        })
        .collect();
    let current_message = live.message.current.as_ref();
    let messages = project
        .messages
        .values()
        .map(|message| MessageStatus {
            id: message.id,
            name: message.name.clone(),
            text: message.text.clone(),
            on_air: matches!(
                current_message,
                Some(timers::MessageContent::Saved { message: id }) if *id == message.id
            ),
        })
        .collect();
    Status {
        revision: snapshot.revision,
        screens,
        scenes,
        sections: project.sections.clone(),
        lyrics: lyrics(snapshot),
        bible: bible(snapshot),
        timers,
        messages,
        message: current_message
            .and_then(|m| m.text(project))
            .map(str::to_owned),
        presenting: live.presenting,
        outputs_engaged: snapshot.outputs.any_engaged(project, live),
        themes: std::iter::once(Theme {
            id: ThemeId::DEFAULT,
            name: "Default".into(),
        })
        .chain(project.themes.iter().cloned())
        .collect(),
        theme: live.theme,
        slideshows: slideshows(snapshot, now_ms),
        streams: snapshot
            .outputs
            .bindings
            .iter()
            .filter(|b| matches!(b.target, crate::outputs::OutputTarget::Stream { .. }))
            .filter(|b| project.screen(b.screen).is_some())
            .map(|b| StreamStatus {
                id: b.id,
                name: b.target.name().to_owned(),
                screen: b.screen,
                streaming: live.streaming.contains(&b.id),
                report: live.stream_states.get(&b.id).cloned(),
            })
            .collect(),
    }
}

fn slideshows(snapshot: &Snapshot, now_ms: u64) -> Vec<SlideshowStatus> {
    let project = &snapshot.project;
    let live = &snapshot.live;
    let order = slideshow_order(project);
    let mut shows: Vec<SlideshowStatus> = project
        .sources
        .values()
        .filter_map(|source| {
            let SourceKind::Slideshow(show) = &source.kind else {
                return None;
            };
            let steps = show.timeline(live.slide_facts.get(&source.id));
            let state = live.slideshow(source.id);
            let pos = state.at(now_ms, &steps);
            let on_air = project.screens.iter().any(|screen| {
                live.screen(screen.id)
                    .program
                    .and_then(|scene| screen.instances.get(&scene))
                    .is_some_and(|i| i.items.iter().any(|i| i.visible && i.source == source.id))
            });
            Some(SlideshowStatus {
                id: source.id,
                name: source.name.clone(),
                slides: show
                    .slides
                    .iter()
                    .enumerate()
                    .map(|(i, slide)| SlideshowSlideStatus {
                        id: slide.id,
                        name: slide.label(i),
                        rev: slide_rev(project, slide),
                    })
                    .collect(),
                slide: crate::live::slide_index(pos.current, steps.len()).map(|i| steps[i].slide),
                playing: state.playing,
                on_air,
                order: order.iter().position(|id| *id == source.id),
            })
        })
        .collect();
    shows.sort_by_key(|s| s.name.to_lowercase());
    shows
}

/// The slideshows used in scenes, in the order the remote lists them
/// (FB-47): scene by scene, each screen from the left, each scene's layers
/// from the top.
fn slideshow_order(project: &Project) -> Vec<SourceId> {
    let mut order = Vec::new();
    for scene in &project.scenes {
        for screen in &project.screens {
            let Some(instance) = screen.instances.get(&scene.id) else {
                continue;
            };
            for item in instance.items.iter().rev() {
                let slideshow = matches!(
                    project.sources.get(&item.source).map(|s| &s.kind),
                    Some(SourceKind::Slideshow(_))
                );
                if slideshow && !order.contains(&item.source) {
                    order.push(item.source);
                }
            }
        }
    }
    order
}

/// A slide's revision: a hash of the slide and of the elements its layers
/// show. Stable while nothing about the slide changes.
pub fn slide_rev(project: &Project, slide: &crate::slideshow::Slide) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(slide)
        .unwrap_or_default()
        .hash(&mut hasher);
    for item in slide.items() {
        if let Some(source) = project.sources.get(&item.source) {
            serde_json::to_string(source)
                .unwrap_or_default()
                .hash(&mut hasher);
        }
    }
    format!("{:016x}", hasher.finish())
}

fn lyrics(snapshot: &Snapshot) -> LyricsStatus {
    let lyrics = &snapshot.live.lyrics;
    let text = lyrics.text();
    let mut status = LyricsStatus {
        on_air: lyrics.on_air,
        current: text.current,
        next: text.next,
        playlist: snapshot
            .project
            .playlists
            .songs
            .iter()
            .map(|e| EntryStatus {
                id: e.id,
                title: e.title.clone(),
                translation: None,
            })
            .collect(),
        entry: lyrics.entry,
        ..LyricsStatus::default()
    };
    if let Some((deck, position)) = lyrics.deck() {
        status.slides = deck
            .order()
            .into_iter()
            .map(|at| {
                let section = deck.song.sections.get(at.section);
                SlideStatus {
                    label: section.map(|s| s.label.clone()).unwrap_or_default(),
                    text: deck.song.slide(at).to_owned(),
                    color: section.map(crate::songs::Section::grid_color),
                }
            })
            .collect();
        status.song = Some(SongSummary {
            id: deck.song.id,
            title: deck.song.title.clone(),
        });
        status.arrangement = deck.arrangement;
        status.position = position;
        status.on_air = lyrics.on_air && position.is_some();
    }
    status
}

fn bible(snapshot: &Snapshot) -> BibleStatus {
    let bible = &snapshot.live.bible;
    let on_screen = bible.on_screen();
    let mut status = BibleStatus {
        on_air: on_screen.is_some(),
        current: on_screen.as_ref().map(|s| s.text()),
        reference: on_screen.as_ref().map(|s| s.reference(RefStyle::default())),
        playlist: snapshot
            .project
            .playlists
            .passages
            .iter()
            .map(|e| EntryStatus {
                id: e.id,
                title: e.title.clone(),
                translation: e.translation.clone(),
            })
            .collect(),
        entry: bible.entry,
        ..BibleStatus::default()
    };
    if let Some((passage, position)) = bible.deck() {
        status.slides = passage
            .slides(bible.split)
            .into_iter()
            .map(|verses| SlideStatus {
                label: passage.reference(verses, RefStyle::default()),
                text: passage.text(verses),
                color: None,
            })
            .collect();
        status.passage = Some(passage.title());
        status.translation = Some(passage.translation.abbrev.clone());
        status.position = position;
        status.on_air = bible.on_air && position.is_some();
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Origin};
    use crate::engine::{Engine, EngineConfig};
    use crate::model::Project;

    #[test]
    fn the_status_names_what_is_on_air_and_what_comes() {
        let engine = Engine::start(Project::default(), None, EngineConfig::default());
        let handle = engine.handle();
        for json in [
            r#"{"type":"screen.create","name":"Wall"}"#,
            r#"{"type":"scene.create","name":"Welcome"}"#,
            r#"{"type":"scene.create","name":"Worship"}"#,
            r#"{"type":"section.create","name":"Songs","scene":"Worship"}"#,
            r#"{"type":"scene.take","scene":"Welcome"}"#,
            r#"{"type":"scene.cue","scene":"Worship"}"#,
            r#"{"type":"timer.create","name":"Walk-in","kind":{"type":"countdown","seconds":300}}"#,
            r#"{"type":"message.create","name":"Car","text":"Car AB-12"}"#,
            r#"{"type":"message.show","message":"Car"}"#,
            r#"{"type":"song.create","song":{"title":"Morning Light","sections":[
                {"label":"Verse 1","slides":["One","Two"]},{"label":"Chorus","slides":["Sing"]}],
                "arrangements":[{"name":"Default","sections":["Verse 1","Chorus","Verse 1"]}],
                "arrangement":"Default"}}"#,
            r#"{"type":"lyrics.select_song","song":"Morning Light"}"#,
            r#"{"type":"lyrics.show_slide","position":2}"#,
        ] {
            let command: Command = serde_json::from_str(json).unwrap();
            handle.execute(command, Origin::Api).unwrap();
        }
        let snapshot = handle.snapshot();
        let status = status(&snapshot, 0, 0);
        let wall = &status.screens[0];
        let name = |id: Option<SceneId>| {
            status
                .scenes
                .iter()
                .find(|s| Some(s.id) == id)
                .map(|s| s.name.clone())
        };
        assert_eq!(name(wall.program).as_deref(), Some("Welcome"));
        assert_eq!(name(wall.preview).as_deref(), Some("Worship"));
        assert_eq!(status.scenes[1].section, Some(status.sections[0].id));
        assert_eq!(status.timers[0].text, "5:00");
        assert_eq!(status.message.as_deref(), Some("Car AB-12"));
        assert!(status.messages[0].on_air);
        // The arrangement's order, with repeats, labelled by section.
        let labels: Vec<&str> = status
            .lyrics
            .slides
            .iter()
            .map(|s| s.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["Verse 1", "Verse 1", "Chorus", "Verse 1", "Verse 1"]
        );
        assert_eq!(status.lyrics.position, Some(2));
        assert!(status.lyrics.on_air);
        assert_eq!(status.lyrics.current.as_deref(), Some("Sing"));
        assert_eq!(status.lyrics.next.as_deref(), Some("One"));
        assert_eq!(status.bible, BibleStatus::default());
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["lyrics"]["song"]["title"], "Morning Light");
    }

    #[test]
    fn slideshows_list_their_slides_by_name() {
        let mut project = crate::model::Project::default();
        let show = crate::slideshow::Slideshow::new(vec![
            crate::slideshow::Slide::new(crate::slideshow::SlideContent::Designed {
                items: Vec::new(),
            }),
            crate::slideshow::Slide {
                image: Some(crate::slideshow::SlideImage {
                    file: "/Media/Photos/Welcome.jpg".into(),
                    followed: true,
                }),
                ..crate::slideshow::Slide::new(crate::slideshow::SlideContent::Designed {
                    items: Vec::new(),
                })
            },
        ]);
        let source = crate::model::Source::new("Announcements", SourceKind::Slideshow(show));
        let id = source.id;
        project.sources.insert(id, source);
        let snapshot = Snapshot {
            project,
            ..Snapshot::default()
        };
        let status = status(&snapshot, 1_000, 0);
        let show = &status.slideshows[0];
        assert_eq!(show.id, id);
        let names: Vec<&str> = show.slides.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Slide 1", "Welcome"], "an image slide by its file");
        assert_eq!(show.slide, Some(0));
        assert!(show.playing && !show.on_air);
    }

    /// FB-47: the remote lists the slideshows used in scenes by scene, then
    /// screen, then layer from the top, each once; a slide's revision
    /// changes with the slide.
    #[test]
    fn slideshows_are_ordered_as_the_scenes_use_them() {
        use crate::slideshow::{Slide, SlideContent, Slideshow};
        let mut project = crate::model::Project::default();
        let mut live = crate::live::LiveState::default();
        for name in ["A", "B", "C", "Unused"] {
            let slides = vec![Slide::new(SlideContent::Designed { items: Vec::new() })];
            let source =
                crate::model::Source::new(name, SourceKind::Slideshow(Slideshow::new(slides)));
            project.sources.insert(source.id, source);
        }
        for json in [
            r#"{"type":"screen.create","name":"Left"}"#,
            r#"{"type":"screen.create","name":"Right"}"#,
            r#"{"type":"scene.create","name":"One"}"#,
            r#"{"type":"scene.create","name":"Two"}"#,
            r#"{"type":"item.add","screen":"Right","scene":"One","source":"C"}"#,
            r#"{"type":"item.add","screen":"Left","scene":"Two","source":"A"}"#,
            r#"{"type":"item.add","screen":"Left","scene":"One","source":"B"}"#,
            r#"{"type":"item.add","screen":"Left","scene":"One","source":"A"}"#,
        ] {
            let command: crate::command::Command = serde_json::from_str(json).unwrap();
            crate::apply::apply(&mut project, &mut live, &command).unwrap();
        }
        let status_of = |project: &crate::model::Project| {
            let snapshot = Snapshot {
                project: project.clone(),
                ..Snapshot::default()
            };
            status(&snapshot, 0, 0).slideshows
        };
        let shows = status_of(&project);
        let order: std::collections::BTreeMap<&str, Option<usize>> =
            shows.iter().map(|s| (s.name.as_str(), s.order)).collect();
        assert_eq!(
            order,
            std::collections::BTreeMap::from([
                ("A", Some(0)),
                ("B", Some(1)),
                ("C", Some(2)),
                ("Unused", None)
            ])
        );

        let a = shows.iter().find(|s| s.name == "A").unwrap();
        let rev = a.slides[0].rev.clone();
        assert_eq!(rev.len(), 16);
        assert_eq!(
            status_of(&project)[0].slides[0].rev,
            shows[0].slides[0].rev,
            "stable"
        );
        if let Some(SourceKind::Slideshow(show)) =
            project.sources.get_mut(&a.id).map(|s| &mut s.kind)
        {
            show.slides[0].name = Some("Renamed".into());
        }
        let renamed = status_of(&project);
        let a = renamed.iter().find(|s| s.name == "A").unwrap();
        assert_ne!(a.slides[0].rev, rev);
    }
}
