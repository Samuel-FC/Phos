//! Songs and lyrics (M4, ARCHITECTURE §10): the song model, what the lyrics
//! show on air, the song and lyrics commands, and the song library the engine
//! writes to.
//!
//! Songs live in this Mac's song library (SQLite, `probs-lyrics`), not in
//! the project. The engine reaches it through [`SongLibrary`]. The live state
//! holds the songs it works with, so the render thread never reads the
//! library, and a song shows the same way on every screen.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::apply::{CommandError, Reply};
use crate::command::{Command, Ref};
use crate::ids::{EntryId, SongId};
use crate::props::Rgba;

/// A song: sections of slides, the orders they are sung in, and credits.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Song {
    #[serde(default)]
    pub id: SongId,
    pub title: String,
    /// Writers, as one line ("Jane Doe, John Doe").
    #[serde(default)]
    pub authors: String,
    #[serde(default)]
    pub copyright: String,
    /// The CCLI song number.
    #[serde(default)]
    pub ccli: String,
    #[serde(default)]
    pub sections: Vec<Section>,
    /// Orders of sections ("Verse 1, Chorus, Verse 2, Chorus").
    #[serde(default)]
    pub arrangements: Vec<Arrangement>,
    /// The arrangement a song starts with; `None`: each section once.
    #[serde(default)]
    pub arrangement: Option<String>,
}

/// A group of slides ("Verse 1", "Chorus"), unique by label within a song.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Section {
    pub label: String,
    /// A colour of its own for the slide grid (e.g. from ProPresenter);
    /// `None`: the colour of its kind.
    #[serde(default)]
    pub color: Option<Rgba>,
    /// The text of each slide, lines separated by `\n`.
    pub slides: Vec<String>,
}

/// An order of sections by label; a section may come back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Arrangement {
    pub name: String,
    pub sections: Vec<String>,
}

/// A slide in a song: the section and the slide within it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct SlideRef {
    pub section: usize,
    pub slide: usize,
}

/// What a section label says it is, for its colour in the slide grid.
/// English and Dutch names are recognised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Verse,
    PreChorus,
    Chorus,
    Bridge,
    Intro,
    Ending,
    Tag,
    Other,
}

impl SectionKind {
    /// The kind of a label like "Verse 2", "Refrein" or "Pre-Chorus".
    pub fn of(label: &str) -> Self {
        let name: String = label
            .trim()
            .trim_end_matches(|c: char| {
                c.is_ascii_digit() || c.is_whitespace() || matches!(c, ':' | '(' | ')' | '.')
            })
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match name.as_str() {
            "verse" | "vers" | "couplet" | "strofe" | "v" => Self::Verse,
            "prechorus" | "voorrefrein" | "prerefrein" | "pc" => Self::PreChorus,
            "chorus" | "refrein" | "refrain" | "c" => Self::Chorus,
            "bridge" | "brug" | "b" => Self::Bridge,
            "intro" => Self::Intro,
            "outro" | "ending" | "end" | "slot" | "einde" => Self::Ending,
            "tag" | "coda" => Self::Tag,
            _ => Self::Other,
        }
    }

    /// Its colour in the slide grid.
    pub fn color(self) -> Rgba {
        match self {
            Self::Verse => Rgba::rgb(0x3b, 0x82, 0xf6),
            Self::PreChorus => Rgba::rgb(0xf5, 0x9e, 0x0b),
            Self::Chorus => Rgba::rgb(0xe5, 0x48, 0x4d),
            Self::Bridge => Rgba::rgb(0x8b, 0x5c, 0xf6),
            Self::Intro => Rgba::rgb(0x10, 0xb9, 0x81),
            Self::Ending => Rgba::rgb(0x6b, 0x72, 0x80),
            Self::Tag => Rgba::rgb(0x14, 0xb8, 0xa6),
            Self::Other => Rgba::rgb(0x64, 0x74, 0x8b),
        }
    }
}

impl Section {
    /// The colour of this section in the slide grid.
    pub fn grid_color(&self) -> Rgba {
        self.color
            .unwrap_or_else(|| SectionKind::of(&self.label).color())
    }
}

impl Song {
    /// The section with this label (ignoring case).
    pub fn section_index(&self, label: &str) -> Option<usize> {
        let label = label.trim();
        self.sections
            .iter()
            .position(|s| s.label.trim().eq_ignore_ascii_case(label))
    }

    pub fn arrangement_named(&self, name: &str) -> Option<&Arrangement> {
        let name = name.trim();
        self.arrangements
            .iter()
            .find(|a| a.name.trim().eq_ignore_ascii_case(name))
    }

    /// The slides in the order they are shown: through `arrangement`, or
    /// each section once when it is `None` or unknown. Labels the song does
    /// not have are skipped.
    pub fn order(&self, arrangement: Option<&str>) -> Vec<SlideRef> {
        let sections: Vec<usize> = match arrangement.and_then(|a| self.arrangement_named(a)) {
            Some(arrangement) => arrangement
                .sections
                .iter()
                .filter_map(|label| self.section_index(label))
                .collect(),
            None => (0..self.sections.len()).collect(),
        };
        sections
            .into_iter()
            .flat_map(|section| {
                let slides = self.sections.get(section).map_or(0, |s| s.slides.len());
                (0..slides).map(move |slide| SlideRef { section, slide })
            })
            .collect()
    }

    /// The text of a slide ("" when there is no such slide).
    pub fn slide(&self, at: SlideRef) -> &str {
        self.sections
            .get(at.section)
            .and_then(|s| s.slides.get(at.slide))
            .map_or("", String::as_str)
    }

    /// Every slide's text, for search.
    pub fn lyrics(&self) -> String {
        let mut out = String::new();
        for slide in self.sections.iter().flat_map(|s| &s.slides) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(slide);
        }
        out
    }

    /// Checks the rules a stored song keeps: a title, unique non-empty
    /// section labels, and arrangements of known sections.
    pub fn check(&self) -> Result<(), String> {
        if self.title.trim().is_empty() {
            return Err("a song needs a title".into());
        }
        for (i, section) in self.sections.iter().enumerate() {
            if section.label.trim().is_empty() {
                return Err(format!("section {} has no label", i + 1));
            }
            if self.section_index(&section.label) != Some(i) {
                return Err(format!(
                    "two sections are called {:?}; give each its own label",
                    section.label
                ));
            }
        }
        for (i, arrangement) in self.arrangements.iter().enumerate() {
            if arrangement.name.trim().is_empty() {
                return Err(format!("arrangement {} has no name", i + 1));
            }
            if !std::ptr::eq(
                self.arrangement_named(&arrangement.name)
                    .unwrap_or(arrangement),
                arrangement,
            ) {
                return Err(format!(
                    "two arrangements are called {:?}",
                    arrangement.name
                ));
            }
            if let Some(label) = arrangement
                .sections
                .iter()
                .find(|l| self.section_index(l).is_none())
            {
                return Err(format!(
                    "arrangement {:?} names {label:?}, which the song does not have",
                    arrangement.name
                ));
            }
        }
        if let Some(name) = &self.arrangement
            && self.arrangement_named(name).is_none()
        {
            return Err(format!("the song has no arrangement {name:?}"));
        }
        Ok(())
    }
}

// ── On air ─────────────────────────────────────────────────────────────

/// The lyrics on air (M4-07/08). One song at a time, the same everywhere:
/// every Current and Next lyrics element shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LyricsLive {
    /// The song the operator works with: the dock shows it, and
    /// `lyrics.next` starts it when another song was on air.
    #[serde(default)]
    pub selected: Option<SongInUse>,
    /// The slide shown last. It is kept while the lyrics are cleared, so
    /// `lyrics.next` goes on from it.
    #[serde(default)]
    pub shown: Option<ShownSlide>,
    /// Whether `shown` is on screen; `false`: cleared.
    #[serde(default)]
    pub on_air: bool,
    /// The playlist entry `selected` came from (FB-13): Next Song goes on
    /// from it.
    #[serde(default)]
    pub entry: Option<EntryId>,
    /// What was on screen before the last change, for the crossfade.
    #[serde(default)]
    pub previous: LyricsText,
    #[serde(default)]
    pub since_ms: u64,
}

/// A song with the arrangement it is shown in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SongInUse {
    pub song: Arc<Song>,
    #[serde(default)]
    pub arrangement: Option<String>,
}

/// A slide of a song: its position in the song's order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShownSlide {
    pub song: Arc<Song>,
    #[serde(default)]
    pub arrangement: Option<String>,
    pub position: usize,
}

/// The text of the Current and Next lyrics elements; `None`: nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LyricsText {
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
}

impl SongInUse {
    pub fn order(&self) -> Vec<SlideRef> {
        self.song.order(self.arrangement.as_deref())
    }
}

impl ShownSlide {
    pub fn order(&self) -> Vec<SlideRef> {
        self.song.order(self.arrangement.as_deref())
    }

    /// The slide and the one after it.
    pub fn text(&self) -> LyricsText {
        let order = self.order();
        let at = |i: usize| order.get(i).map(|r| self.song.slide(*r).to_owned());
        LyricsText {
            current: at(self.position),
            next: at(self.position + 1),
        }
    }
}

impl LyricsLive {
    /// What the Current and Next lyrics show now.
    pub fn text(&self) -> LyricsText {
        match &self.shown {
            Some(shown) if self.on_air => shown.text(),
            _ => LyricsText::default(),
        }
    }

    /// Changes what is shown at `now_ms`, crossfading if the text changes.
    fn change(&mut self, now_ms: u64, f: impl FnOnce(&mut Self)) {
        let before = self.text();
        f(self);
        let after = self.text();
        if after != before {
            self.previous = before;
            self.since_ms = now_ms;
        }
    }

    /// Shows the slide at `position` of `song`.
    fn show(&mut self, song: &SongInUse, position: usize, now_ms: u64) {
        self.change(now_ms, |l| {
            l.shown = Some(ShownSlide {
                song: Arc::clone(&song.song),
                arrangement: song.arrangement.clone(),
                position,
            });
            l.on_air = true;
        });
    }

    /// The song `next`/`previous` work on, and where it is now (`None`:
    /// not started).
    pub(crate) fn deck(&self) -> Option<(SongInUse, Option<usize>)> {
        let shown = self.shown.as_ref().map(|s| {
            (
                SongInUse {
                    song: Arc::clone(&s.song),
                    arrangement: s.arrangement.clone(),
                },
                s.position,
            )
        });
        match (&self.selected, shown) {
            (Some(selected), Some((song, at))) if song.song.id == selected.song.id => {
                Some((selected.clone(), Some(at)))
            }
            (Some(selected), _) => Some((selected.clone(), None)),
            (None, Some((song, at))) => Some((song, Some(at))),
            (None, None) => None,
        }
    }

    /// Puts a changed song in place wherever it is used. A shown slide past
    /// the song's new end moves to its last slide.
    pub fn song_changed(&mut self, song: &Song, now_ms: u64) {
        let song = Arc::new(song.clone());
        let keep = |arrangement: &Option<String>| {
            arrangement
                .clone()
                .filter(|a| song.arrangement_named(a).is_some())
        };
        if let Some(selected) = &mut self.selected
            && selected.song.id == song.id
        {
            selected.arrangement = keep(&selected.arrangement);
            selected.song = Arc::clone(&song);
        }
        self.change(now_ms, |l| {
            if let Some(shown) = &mut l.shown
                && shown.song.id == song.id
            {
                shown.arrangement = keep(&shown.arrangement);
                shown.song = Arc::clone(&song);
                let len = shown.order().len();
                shown.position = shown.position.min(len.saturating_sub(1));
            }
        });
    }
}

// ── The library ────────────────────────────────────────────────────────

/// Where songs are stored: this Mac's song library. The engine writes
/// through it; the UI may read it directly (search) and follows
/// [`crate::Snapshot::library_revision`] to know when it changed.
pub trait SongLibrary: Send + Sync + fmt::Debug {
    fn get(&self, id: SongId) -> Result<Option<Song>, String>;
    /// The songs with this title, ignoring case.
    fn titled(&self, title: &str) -> Result<Vec<SongId>, String>;
    /// Adds or replaces the song with this id.
    fn put(&self, song: &Song) -> Result<(), String>;
    /// Whether there was a song to delete.
    fn delete(&self, id: SongId) -> Result<bool, String>;
}

/// A song library in memory (tests, and an engine without a library file).
#[derive(Debug, Default)]
pub struct MemoryLibrary {
    songs: Mutex<BTreeMap<SongId, Song>>,
}

impl MemoryLibrary {
    fn songs(&self) -> std::sync::MutexGuard<'_, BTreeMap<SongId, Song>> {
        self.songs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SongLibrary for MemoryLibrary {
    fn get(&self, id: SongId) -> Result<Option<Song>, String> {
        Ok(self.songs().get(&id).cloned())
    }

    fn titled(&self, title: &str) -> Result<Vec<SongId>, String> {
        let title = title.trim();
        Ok(self
            .songs()
            .values()
            .filter(|s| s.title.trim().eq_ignore_ascii_case(title))
            .map(|s| s.id)
            .collect())
    }

    fn put(&self, song: &Song) -> Result<(), String> {
        self.songs().insert(song.id, song.clone());
        Ok(())
    }

    fn delete(&self, id: SongId) -> Result<bool, String> {
        Ok(self.songs().remove(&id).is_some())
    }
}

/// A song by id or by its title (ignoring case).
pub fn resolve_song(library: &dyn SongLibrary, r: &Ref) -> Result<Song, CommandError> {
    let wanted = r.0.trim();
    let failed = |e: String| CommandError::Invalid {
        message: format!("the song library: {e}"),
    };
    if let Ok(id) = wanted.parse::<SongId>()
        && let Some(song) = library.get(id).map_err(failed)?
    {
        return Ok(song);
    }
    let ids = library.titled(wanted).map_err(failed)?;
    match ids.as_slice() {
        [id] => library
            .get(*id)
            .map_err(failed)?
            .ok_or_else(|| not_found(wanted)),
        [] => Err(not_found(wanted)),
        _ => Err(CommandError::Ambiguous {
            kind: "song".into(),
            reference: wanted.into(),
        }),
    }
}

fn not_found(wanted: &str) -> CommandError {
    CommandError::NotFound {
        kind: "song".into(),
        reference: wanted.into(),
    }
}

fn invalid(message: impl Into<String>) -> CommandError {
    CommandError::Invalid {
        message: message.into(),
    }
}

/// Applies a `song.*` or `lyrics.*` command. The live state changes only
/// when the command succeeds.
pub fn apply_songs(
    library: &dyn SongLibrary,
    live: &mut LyricsLive,
    command: &Command,
    now_ms: u64,
) -> Result<Reply, CommandError> {
    let failed = |e: String| invalid(format!("the song library: {e}"));
    match command {
        Command::SongCreate { song } => {
            song.check().map_err(invalid)?;
            if library.get(song.id).map_err(failed)?.is_some() {
                return Err(invalid(format!("a song with id {} exists", song.id)));
            }
            library.put(song).map_err(failed)?;
            Ok(Reply {
                created: Some(song.id.to_string()),
            })
        }
        Command::SongUpdate { song } => {
            song.check().map_err(invalid)?;
            if library.get(song.id).map_err(failed)?.is_none() {
                return Err(not_found(&song.id.to_string()));
            }
            library.put(song).map_err(failed)?;
            live.song_changed(song, now_ms);
            Ok(Reply::default())
        }
        Command::SongDelete { song } => {
            let song = resolve_song(library, song)?;
            library.delete(song.id).map_err(failed)?;
            if live.selected.as_ref().is_some_and(|s| s.song.id == song.id) {
                live.selected = None;
            }
            Ok(Reply::default())
        }
        Command::LyricsSelectSong { song } => {
            let song = resolve_song(library, song)?;
            let arrangement = song.arrangement.clone();
            live.selected = Some(SongInUse {
                song: Arc::new(song),
                arrangement,
            });
            live.entry = None;
            Ok(Reply::default())
        }
        Command::LyricsSetArrangement { arrangement } => {
            let selected = live
                .selected
                .as_mut()
                .ok_or_else(|| invalid("select a song first"))?;
            if let Some(name) = arrangement
                && selected.song.arrangement_named(name).is_none()
            {
                return Err(invalid(format!("the song has no arrangement {name:?}")));
            }
            let old = selected.order();
            selected.arrangement = arrangement.clone();
            let new = selected.order();
            let selected = selected.clone();
            // A slide of this song on air keeps its place in the new order.
            live.change(now_ms, |l| {
                if let Some(shown) = &mut l.shown
                    && shown.song.id == selected.song.id
                {
                    let at = old.get(shown.position).copied();
                    shown.arrangement = selected.arrangement.clone();
                    shown.position = at
                        .and_then(|r| new.iter().position(|n| *n == r))
                        .unwrap_or(0)
                        .min(new.len().saturating_sub(1));
                }
            });
            Ok(Reply::default())
        }
        Command::LyricsShowSlide { song, position } => {
            let song = match song {
                Some(r) => {
                    let song = resolve_song(library, r)?;
                    match &live.selected {
                        Some(selected) if selected.song.id == song.id => SongInUse {
                            song: Arc::new(song),
                            arrangement: selected.arrangement.clone(),
                        },
                        _ => {
                            let arrangement = song.arrangement.clone();
                            SongInUse {
                                song: Arc::new(song),
                                arrangement,
                            }
                        }
                    }
                }
                None => live
                    .deck()
                    .map(|(song, _)| song)
                    .ok_or_else(|| invalid("select a song first"))?,
            };
            let len = song.order().len();
            if *position >= len {
                return Err(invalid(format!(
                    "the song has {len} slides; positions count from 0"
                )));
            }
            live.selected = Some(song.clone());
            live.show(&song, *position, now_ms);
            Ok(Reply::default())
        }
        Command::LyricsShowSection { section } => {
            let (song, at) = live.deck().ok_or_else(|| invalid("select a song first"))?;
            let index = song
                .song
                .section_index(section)
                .ok_or_else(|| invalid(format!("the song has no section {section:?}")))?;
            let order = song.order();
            let from = at.map_or(0, |a| a + 1);
            let position = order
                .iter()
                .skip(from)
                .position(|r| r.section == index && r.slide == 0)
                .map(|p| p + from)
                .or_else(|| {
                    order
                        .iter()
                        .position(|r| r.section == index && r.slide == 0)
                })
                .ok_or_else(|| invalid(format!("{section:?} is not in this arrangement")))?;
            live.show(&song, position, now_ms);
            Ok(Reply::default())
        }
        Command::LyricsNext | Command::LyricsPrevious => {
            let Some((song, at)) = live.deck() else {
                return Err(invalid("select a song first"));
            };
            let len = song.order().len();
            if len == 0 {
                return Ok(Reply::default());
            }
            let next = matches!(command, Command::LyricsNext);
            let position = match at {
                None => 0,
                // After a clear, "next" shows the slide after the last one.
                Some(at) if !live.on_air && next => (at + 1).min(len - 1),
                Some(at) if !live.on_air => at,
                Some(at) if next => (at + 1).min(len - 1),
                Some(at) => at.saturating_sub(1),
            };
            live.show(&song, position, now_ms);
            Ok(Reply::default())
        }
        Command::LyricsClear => {
            live.change(now_ms, |l| l.on_air = false);
            Ok(Reply::default())
        }
        _ => Err(invalid(format!(
            "{} is not a song or lyrics command",
            command.name()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str) -> Song {
        Song {
            title: title.into(),
            sections: vec![
                Section {
                    label: "Verse 1".into(),
                    color: None,
                    slides: vec!["v1a".into(), "v1b".into()],
                },
                Section {
                    label: "Chorus".into(),
                    color: None,
                    slides: vec!["c".into()],
                },
                Section {
                    label: "Verse 2".into(),
                    color: None,
                    slides: vec!["v2".into()],
                },
            ],
            arrangements: vec![Arrangement {
                name: "Normal".into(),
                sections: vec![
                    "Verse 1".into(),
                    "Chorus".into(),
                    "Verse 2".into(),
                    "Chorus".into(),
                ],
            }],
            arrangement: Some("Normal".into()),
            ..Song::default()
        }
    }

    fn texts<'a>(song: &'a Song, arrangement: Option<&str>) -> Vec<&'a str> {
        song.order(arrangement)
            .into_iter()
            .map(|r| song.slide(r))
            .collect()
    }

    #[test]
    fn arrangements_order_slides_and_repeat_sections() {
        let s = song("Amazing");
        assert_eq!(texts(&s, Some("normal")), ["v1a", "v1b", "c", "v2", "c"]);
        assert_eq!(texts(&s, None), ["v1a", "v1b", "c", "v2"]);
        assert_eq!(texts(&s, Some("unknown")), ["v1a", "v1b", "c", "v2"]);
        assert!(s.check().is_ok());
        let mut twice = s.clone();
        twice.sections[2].label = "chorus".into();
        assert!(twice.check().is_err(), "labels are unique, ignoring case");
        let mut missing = s.clone();
        missing.arrangements[0].sections.push("Bridge".into());
        assert!(missing.check().is_err());
        assert_eq!(SectionKind::of("Refrein"), SectionKind::Chorus);
        assert_eq!(SectionKind::of("Verse 2:"), SectionKind::Verse);
        assert_eq!(SectionKind::of("Pre-Chorus"), SectionKind::PreChorus);
        assert_eq!(SectionKind::of("Brug"), SectionKind::Bridge);
        assert_eq!(SectionKind::of("Notes"), SectionKind::Other);
    }

    fn run(library: &MemoryLibrary, live: &mut LyricsLive, json: &str, now: u64) -> Reply {
        let command: Command = serde_json::from_str(json).unwrap();
        apply_songs(library, live, &command, now).unwrap()
    }

    #[test]
    fn lyrics_follow_the_arrangement_clear_and_go_on() {
        let library = MemoryLibrary::default();
        let mut live = LyricsLive::default();
        let s = song("Amazing");
        let json = serde_json::to_string(&s).unwrap();
        run(
            &library,
            &mut live,
            &format!(r#"{{"type":"song.create","song":{json}}}"#),
            0,
        );
        assert!(
            apply_songs(&library, &mut live, &Command::LyricsNext, 0).is_err(),
            "nothing selected"
        );
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.select_song","song":"amazing"}"#,
            0,
        );
        assert_eq!(
            live.text(),
            LyricsText::default(),
            "selecting shows nothing"
        );

        let next = |live: &mut LyricsLive, now| {
            apply_songs(&library, live, &Command::LyricsNext, now).unwrap();
            live.text()
        };
        let t = next(&mut live, 10);
        assert_eq!(t.current.as_deref(), Some("v1a"));
        assert_eq!(t.next.as_deref(), Some("v1b"));
        assert_eq!(live.previous, LyricsText::default());
        assert_eq!(live.since_ms, 10);
        next(&mut live, 20);
        next(&mut live, 30);
        let t = next(&mut live, 40);
        assert_eq!(t.current.as_deref(), Some("v2"));
        assert_eq!(t.next.as_deref(), Some("c"), "the chorus comes back");
        assert_eq!(live.previous.current.as_deref(), Some("c"));

        // Clear hides both; next goes on after the last slide shown.
        run(&library, &mut live, r#"{"type":"lyrics.clear"}"#, 50);
        assert_eq!(live.text(), LyricsText::default());
        assert_eq!(live.previous.current.as_deref(), Some("v2"));
        let t = next(&mut live, 60);
        assert_eq!(t.current.as_deref(), Some("c"));
        assert_eq!(t.next, None, "the last slide");
        let t = next(&mut live, 70);
        assert_eq!(t.current.as_deref(), Some("c"), "stays on the last slide");
        assert_eq!(live.since_ms, 60, "no change, no crossfade");

        // Jump to a section: the next chorus after the current slide.
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.show_slide","position":0}"#,
            80,
        );
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.show_section","section":"chorus"}"#,
            90,
        );
        assert_eq!(live.shown.as_ref().map(|s| s.position), Some(2));
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.show_section","section":"Chorus"}"#,
            95,
        );
        assert_eq!(live.shown.as_ref().map(|s| s.position), Some(4));

        // Without the arrangement, the slide on air keeps its place.
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.show_slide","position":3}"#,
            100,
        );
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.set_arrangement"}"#,
            110,
        );
        assert_eq!(live.shown.as_ref().map(|s| s.position), Some(3));
        assert_eq!(live.text().current.as_deref(), Some("v2"));
        assert_eq!(live.text().next, None);
    }

    #[test]
    fn edits_reach_the_screens_and_another_song_starts_from_its_top() {
        let library = MemoryLibrary::default();
        let mut live = LyricsLive::default();
        let mut a = song("A");
        let b = song("B");
        for s in [&a, &b] {
            let json = serde_json::to_string(s).unwrap();
            run(
                &library,
                &mut live,
                &format!(r#"{{"type":"song.create","song":{json}}}"#),
                0,
            );
        }
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.select_song","song":"A"}"#,
            0,
        );
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.show_slide","position":4}"#,
            0,
        );

        // Editing the song on air changes the screens, and a slide past
        // the new end moves to the last one.
        a.sections[1].slides = vec!["new chorus".into()];
        a.arrangements.clear();
        a.arrangement = None;
        let json = serde_json::to_string(&a).unwrap();
        run(
            &library,
            &mut live,
            &format!(r#"{{"type":"song.update","song":{json}}}"#),
            10,
        );
        assert_eq!(live.shown.as_ref().map(|s| s.position), Some(3));
        assert_eq!(live.text().current.as_deref(), Some("v2"));
        assert_eq!(live.since_ms, 10);

        // Selecting B keeps A on screen; "next" then starts B.
        run(
            &library,
            &mut live,
            r#"{"type":"lyrics.select_song","song":"B"}"#,
            20,
        );
        assert_eq!(live.text().current.as_deref(), Some("v2"));
        apply_songs(&library, &mut live, &Command::LyricsNext, 30).unwrap();
        assert_eq!(live.text().current.as_deref(), Some("v1a"));
        assert_eq!(
            live.shown.as_ref().map(|s| s.song.title.as_str()),
            Some("B")
        );

        // Errors change nothing.
        let before = live.clone();
        let bad = |json: &str| {
            let command: Command = serde_json::from_str(json).unwrap();
            apply_songs(&library, &mut live.clone(), &command, 40).unwrap_err()
        };
        bad(r#"{"type":"lyrics.show_slide","position":99}"#);
        bad(r#"{"type":"lyrics.select_song","song":"C"}"#);
        bad(r#"{"type":"lyrics.set_arrangement","arrangement":"Nope"}"#);
        bad(r#"{"type":"song.create","song":{"title":" "}}"#);
        assert_eq!(live, before);

        run(
            &library,
            &mut live,
            r#"{"type":"song.delete","song":"B"}"#,
            50,
        );
        assert!(live.selected.is_none());
        assert_eq!(
            live.text().current.as_deref(),
            Some("v1a"),
            "still on screen"
        );
        assert!(library.titled("b").unwrap().is_empty());
    }
}
