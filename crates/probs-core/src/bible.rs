//! Bible passages (M5, ARCHITECTURE §10): translations, passages split into
//! slides, what the Verse and Reference elements show, the Bible commands,
//! and the Bible library the engine reads from.
//!
//! Translations live in this Mac's Bible library (SQLite, `probs-bible`),
//! which also parses references. The live state holds the passages it works
//! with, so the render thread never reads the library.

use std::fmt;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::apply::{CommandError, Reply};
use crate::command::Command;
use crate::ids::EntryId;

/// A translation in the library.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Translation {
    /// Short name, unique in the library: "SV", "KJV", "HSV".
    pub abbrev: String,
    pub name: String,
    /// ISO 639-1 code, e.g. "nl" or "en": the language of its book names.
    pub language: String,
    /// Shipped with ProBS: public domain, and reinstalled when missing.
    #[serde(default)]
    pub bundled: bool,
    /// Where the text comes from and under which terms.
    #[serde(default)]
    pub rights: String,
}

/// A whole translation, to add to the library.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BibleText {
    pub translation: Translation,
    pub books: Vec<BookText>,
}

/// One book of a translation, its verses in order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BookText {
    /// 1 (Genesis) to 66 (Revelation), the Protestant canon order.
    pub book: u8,
    /// The book's name in this translation ("Johannes"); empty: the usual
    /// name in the translation's language.
    #[serde(default)]
    pub name: String,
    /// The short name ("Joh"); empty: the usual one.
    #[serde(default)]
    pub short: String,
    pub verses: Vec<VerseText>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerseText {
    pub chapter: u16,
    pub verse: u16,
    pub text: String,
}

/// Verses of one book in one translation, as a reference asked for them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Passage {
    pub translation: Translation,
    pub book: u8,
    /// The book's name in the translation ("Johannes", "John").
    pub book_name: String,
    pub book_short: String,
    /// The reference in a language-neutral form the parser reads back
    /// ("JHN 3:16-18"), to show the passage in another translation.
    pub spec: String,
    pub verses: Vec<VerseText>,
}

/// How a passage is split into slides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Split {
    /// Each verse its own slide (the default, Samuel 2026-12-13).
    #[default]
    Verse,
    /// Verses that follow each other share a slide up to `chars` characters;
    /// a longer verse has a slide of its own.
    Combine { chars: u32 },
}

/// How a reference is written (the Reference element's options).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefStyle {
    /// "Joh 3:16" instead of "Johannes 3:16".
    pub short: bool,
    /// Adds the translation: "Johannes 3:16 (SV)".
    pub translation: bool,
}

/// A run of verses of a passage, `first..=last` (indexes into its verses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Verses {
    pub first: usize,
    pub last: usize,
}

impl Passage {
    /// The slides in order.
    pub fn slides(&self, split: Split) -> Vec<Verses> {
        let mut slides: Vec<Verses> = Vec::new();
        let mut chars = 0usize;
        for (i, verse) in self.verses.iter().enumerate() {
            let len = verse.text.chars().count();
            if let (Split::Combine { chars: limit }, Some(last)) = (split, slides.last_mut())
                && self.follows(last.last, i)
                && chars + 1 + len <= limit as usize
            {
                last.last = i;
                chars += 1 + len;
                continue;
            }
            slides.push(Verses { first: i, last: i });
            chars = len;
        }
        slides
    }

    /// Whether verse `next` comes right after verse `prev` in the Bible.
    fn follows(&self, prev: usize, next: usize) -> bool {
        match (self.verses.get(prev), self.verses.get(next)) {
            (Some(a), Some(b)) => {
                (b.chapter == a.chapter && b.verse == a.verse + 1)
                    || (b.chapter == a.chapter + 1 && b.verse == 1)
            }
            _ => false,
        }
    }

    /// The text of a slide; with more than one verse, each starts with its
    /// number.
    pub fn text(&self, verses: Verses) -> String {
        let run = self.verses.get(verses.first..=verses.last).unwrap_or(&[]);
        if run.len() == 1 {
            return run[0].text.clone();
        }
        run.iter()
            .map(|v| format!("{} {}", v.verse, v.text))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// "Johannes 3:16", "Johannes 3:16-18" or "Genesis 1:31-2:3".
    pub fn reference(&self, verses: Verses, style: RefStyle) -> String {
        let (Some(a), Some(b)) = (self.verses.get(verses.first), self.verses.get(verses.last))
        else {
            return String::new();
        };
        let book = if style.short && !self.book_short.is_empty() {
            &self.book_short
        } else {
            &self.book_name
        };
        let mut out = format!("{book} {}:{}", a.chapter, a.verse);
        if b.chapter != a.chapter {
            out.push_str(&format!("-{}:{}", b.chapter, b.verse));
        } else if b.verse != a.verse {
            out.push_str(&format!("-{}", b.verse));
        }
        if style.translation && !self.translation.abbrev.is_empty() {
            out.push_str(&format!(" ({})", self.translation.abbrev));
        }
        out
    }

    /// The whole passage's reference, for the Bible tab ("Johannes 3:16-18").
    pub fn title(&self) -> String {
        let all = Verses {
            first: 0,
            last: self.verses.len().saturating_sub(1),
        };
        self.reference(all, RefStyle::default())
    }
}

// ── On air ─────────────────────────────────────────────────────────────

/// The Bible passage on air (M5-06): every Verse and Reference element shows
/// the same slide.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BibleLive {
    /// The translation used last (its abbreviation), for references that
    /// name none.
    #[serde(default)]
    pub translation: Option<String>,
    /// The passage the operator works with; the Bible tab shows its slides.
    #[serde(default)]
    pub selected: Option<Arc<Passage>>,
    #[serde(default)]
    pub split: Split,
    /// The slide shown last, kept while cleared so `bible.next` goes on.
    #[serde(default)]
    pub shown: Option<ShownVerses>,
    #[serde(default)]
    pub on_air: bool,
    /// The playlist entry `selected` came from (FB-13).
    #[serde(default)]
    pub entry: Option<EntryId>,
    /// `selected` is in its entry's own translation, which
    /// `bible.set_translation` leaves alone.
    #[serde(default)]
    pub own: bool,
    /// What was on screen before the last change, for the crossfade.
    #[serde(default)]
    pub previous: Option<OnScreen>,
    #[serde(default)]
    pub since_ms: u64,
}

/// A slide of a passage: its position among the passage's slides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShownVerses {
    pub passage: Arc<Passage>,
    pub split: Split,
    pub position: usize,
    /// In its playlist entry's own translation (see [`BibleLive::own`]).
    #[serde(default)]
    pub own: bool,
}

/// Verses on screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OnScreen {
    pub passage: Arc<Passage>,
    pub verses: Verses,
}

impl OnScreen {
    pub fn text(&self) -> String {
        self.passage.text(self.verses)
    }

    pub fn reference(&self, style: RefStyle) -> String {
        self.passage.reference(self.verses, style)
    }
}

impl ShownVerses {
    fn at(&self, position: usize) -> Option<OnScreen> {
        self.passage
            .slides(self.split)
            .get(position)
            .map(|v| OnScreen {
                passage: Arc::clone(&self.passage),
                verses: *v,
            })
    }
}

impl BibleLive {
    /// What the Verse and Reference elements show now.
    pub fn on_screen(&self) -> Option<OnScreen> {
        self.shown
            .as_ref()
            .filter(|_| self.on_air)
            .and_then(|s| s.at(s.position))
    }

    /// The slide after the one on screen (for the Bible tab's NEXT).
    pub fn next_up(&self) -> Option<OnScreen> {
        match self.deck() {
            Some((passage, Some(at))) => ShownVerses {
                passage,
                split: self.split,
                position: at + 1,
                own: false,
            }
            .at(at + 1),
            Some((passage, None)) => ShownVerses {
                passage,
                split: self.split,
                position: 0,
                own: false,
            }
            .at(0),
            None => None,
        }
    }

    fn change(&mut self, now_ms: u64, f: impl FnOnce(&mut Self)) {
        let before = self.on_screen();
        f(self);
        if self.on_screen() != before {
            self.previous = before;
            self.since_ms = now_ms;
        }
    }

    fn show(&mut self, passage: &Arc<Passage>, position: usize, now_ms: u64) {
        let split = self.split;
        // Verses keep the "own translation" mark of where they came from.
        let own = if self.selected.as_ref() == Some(passage) {
            self.own
        } else {
            self.shown
                .as_ref()
                .is_some_and(|s| s.passage == *passage && s.own)
        };
        self.change(now_ms, |b| {
            b.shown = Some(ShownVerses {
                passage: Arc::clone(passage),
                split,
                position,
                own,
            });
            b.on_air = true;
        });
    }

    /// Selects a passage in its playlist entry's own translation: the
    /// translation in Bible Settings stays as it is (FB-13).
    pub(crate) fn select_own(
        &mut self,
        library: &dyn BibleLibrary,
        reference: &str,
        translation: &str,
    ) -> Result<(), CommandError> {
        let found = library.passage(translation, reference).map_err(invalid)?;
        self.selected = Some(Arc::new(found));
        self.own = true;
        Ok(())
    }

    /// Puts `passage` in place of the selected passage (the same verses
    /// in another translation), and of the verses on screen when they are
    /// the selected passage's.
    pub(crate) fn replace_selected(&mut self, passage: Passage, own: bool, now_ms: u64) {
        let passage = Arc::new(passage);
        let old = self.selected.replace(Arc::clone(&passage));
        self.own = own;
        let Some(old) = old else {
            return;
        };
        self.change(now_ms, |b| {
            if let Some(s) = &mut b.shown
                && s.passage == old
            {
                s.passage = passage;
                s.own = own;
            }
        });
    }

    /// The passage `next`/`previous` step through, and where it is.
    pub(crate) fn deck(&self) -> Option<(Arc<Passage>, Option<usize>)> {
        let shown = self
            .shown
            .as_ref()
            .filter(|s| s.split == self.split)
            .map(|s| (Arc::clone(&s.passage), s.position));
        match (&self.selected, shown) {
            (Some(selected), Some((passage, at))) if passage == *selected => {
                Some((passage, Some(at)))
            }
            (Some(selected), _) => Some((Arc::clone(selected), None)),
            (None, Some((passage, at))) => Some((passage, Some(at))),
            (None, None) => None,
        }
    }
}

// ── The library ────────────────────────────────────────────────────────

/// This Mac's Bible translations. The engine reads passages through it and
/// adds or deletes translations; the UI may read it directly (search) and
/// follows [`crate::Snapshot::library_revision`].
pub trait BibleLibrary: Send + Sync + fmt::Debug {
    /// The translations, bundled ones first.
    fn translations(&self) -> Result<Vec<Translation>, String>;
    /// The verses `reference` names ("Joh 3:16-18", "1 Kor 13") in the
    /// translation with this abbreviation.
    fn passage(&self, translation: &str, reference: &str) -> Result<Passage, String>;
    /// Adds a translation, replacing one with the same abbreviation.
    fn add(&self, bible: &BibleText) -> Result<(), String>;
    fn delete(&self, translation: &str) -> Result<(), String>;
}

/// A library without translations (when none could be opened).
#[derive(Debug, Default)]
pub struct NoBibles;

impl BibleLibrary for NoBibles {
    fn translations(&self) -> Result<Vec<Translation>, String> {
        Ok(Vec::new())
    }

    fn passage(&self, _: &str, _: &str) -> Result<Passage, String> {
        Err("no Bible translations are installed".into())
    }

    fn add(&self, _: &BibleText) -> Result<(), String> {
        Err("the Bible library could not be opened".into())
    }

    fn delete(&self, _: &str) -> Result<(), String> {
        Err("the Bible library could not be opened".into())
    }
}

fn invalid(message: impl Into<String>) -> CommandError {
    CommandError::Invalid {
        message: message.into(),
    }
}

/// The translation a command means: the one named, else the one used last,
/// else the library's first.
pub(crate) fn pick_translation(
    library: &dyn BibleLibrary,
    live: &BibleLive,
    named: Option<&str>,
) -> Result<String, CommandError> {
    if let Some(name) = named.map(str::trim).filter(|n| !n.is_empty()) {
        return Ok(name.to_owned());
    }
    if let Some(last) = &live.translation {
        return Ok(last.clone());
    }
    library
        .translations()
        .map_err(invalid)?
        .into_iter()
        .next()
        .map(|t| t.abbrev)
        .ok_or_else(|| invalid("no Bible translations are installed"))
}

/// Applies a `bible.*` command.
pub fn apply_bible(
    library: &dyn BibleLibrary,
    live: &mut BibleLive,
    command: &Command,
    now_ms: u64,
) -> Result<Reply, CommandError> {
    let passage = |translation: &str, reference: &str| {
        library
            .passage(translation, reference)
            .map(Arc::new)
            .map_err(invalid)
    };
    match command {
        Command::BibleSelect {
            reference,
            translation,
        }
        | Command::BibleShow {
            reference,
            translation,
        } => {
            let abbrev = pick_translation(library, live, translation.as_deref())?;
            let found = passage(&abbrev, reference)?;
            live.translation = Some(found.translation.abbrev.clone());
            live.selected = Some(Arc::clone(&found));
            live.entry = None;
            live.own = false;
            if matches!(command, Command::BibleShow { .. }) {
                live.show(&found, 0, now_ms);
            }
        }
        Command::BibleSetTranslation { translation } => {
            // A passage in its entry's own translation keeps it (FB-13).
            let swap = |p: &Arc<Passage>| passage(translation, &p.spec);
            let selected = match &live.selected {
                Some(p) if !live.own => Some(swap(p)?),
                other => other.clone(),
            };
            let shown = live
                .shown
                .as_ref()
                .filter(|s| !s.own)
                .map(|s| swap(&s.passage).map(|p| (p, s.position)))
                .transpose()?;
            if !library
                .translations()
                .map_err(invalid)?
                .iter()
                .any(|t| t.abbrev == *translation)
            {
                return Err(invalid(format!("no translation “{translation}”")));
            }
            live.translation = Some(translation.clone());
            live.selected = selected;
            if let Some((passage, position)) = shown {
                // The same verses, now in the other translation.
                live.change(now_ms, |b| {
                    if let Some(s) = &mut b.shown {
                        s.passage = passage;
                        s.position = position;
                    }
                });
            }
        }
        Command::BibleSetSplit { split } => {
            if let Split::Combine { chars } = split
                && *chars < 20
            {
                return Err(invalid("combine verses up to at least 20 characters"));
            }
            live.split = *split;
            // A slide on air keeps its first verse in view.
            live.change(now_ms, |b| {
                if let Some(s) = &mut b.shown {
                    let first = s
                        .passage
                        .slides(s.split)
                        .get(s.position)
                        .map_or(0, |v| v.first);
                    s.split = *split;
                    s.position = s
                        .passage
                        .slides(*split)
                        .iter()
                        .position(|v| v.first <= first && first <= v.last)
                        .unwrap_or(0);
                }
            });
        }
        Command::BibleShowSlide { position } => {
            let selected = live
                .selected
                .clone()
                .ok_or_else(|| invalid("no Bible passage is selected"))?;
            let count = selected.slides(live.split).len();
            if *position >= count {
                return Err(invalid(format!(
                    "slide {position} is past the end ({count} slides)"
                )));
            }
            live.show(&selected, *position, now_ms);
        }
        Command::BibleNext | Command::BiblePrevious => {
            let forward = matches!(command, Command::BibleNext);
            let (passage, at) = live
                .deck()
                .ok_or_else(|| invalid("no Bible passage is selected"))?;
            let count = passage.slides(live.split).len();
            if count == 0 {
                return Ok(Reply::default());
            }
            // As with lyrics: after a clear, Next shows the slide after the
            // cleared one and Previous brings the cleared one back.
            let position = match at {
                None => 0,
                Some(at) if forward => (at + 1).min(count - 1),
                Some(at) if !live.on_air => at,
                Some(at) => at.saturating_sub(1),
            };
            live.show(&passage, position, now_ms);
        }
        Command::BibleClear => live.change(now_ms, |b| b.on_air = false),
        Command::BibleAddTranslation { bible } => {
            let t = &bible.translation;
            if t.abbrev.trim().is_empty() || t.name.trim().is_empty() {
                return Err(invalid("a translation needs a name and an abbreviation"));
            }
            if bible.books.iter().all(|b| b.verses.is_empty()) {
                return Err(invalid("the translation has no verses"));
            }
            library.add(bible).map_err(invalid)?;
        }
        Command::BibleDeleteTranslation { translation } => {
            library.delete(translation).map_err(invalid)?;
            if live.translation.as_deref() == Some(translation.as_str()) {
                live.translation = None;
            }
            if live
                .selected
                .as_ref()
                .is_some_and(|p| p.translation.abbrev == *translation)
            {
                live.selected = None;
            }
        }
        _ => return Err(invalid("not a Bible command")),
    }
    Ok(Reply::default())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// A library that knows John 3:15-18 and Genesis 1:31-2:2, and reads
    /// references as "BOOK C:V-V" or "BOOK C:V-C:V".
    #[derive(Debug, Default)]
    struct Fake {
        deleted: Mutex<Vec<String>>,
    }

    fn verse(chapter: u16, verse: u16, text: &str) -> VerseText {
        VerseText {
            chapter,
            verse,
            text: text.into(),
        }
    }

    impl BibleLibrary for Fake {
        fn translations(&self) -> Result<Vec<Translation>, String> {
            Ok(["SV", "KJV"]
                .iter()
                .map(|a| Translation {
                    abbrev: (*a).into(),
                    name: (*a).into(),
                    ..Translation::default()
                })
                .collect())
        }

        fn passage(&self, translation: &str, reference: &str) -> Result<Passage, String> {
            let dutch = translation == "SV";
            let (book, name, verses) = match reference {
                "JHN 3:15-18" | "Joh 3:15-18" => (
                    43,
                    if dutch { "Johannes" } else { "John" },
                    vec![
                        verse(3, 15, &format!("{translation} fifteen")),
                        verse(3, 16, &format!("{translation} sixteen")),
                        verse(3, 17, "seventeen"),
                        verse(3, 18, "eighteen"),
                    ],
                ),
                "GEN 1:31-2:2" => (
                    1,
                    "Genesis",
                    vec![verse(1, 31, "a"), verse(2, 1, "b"), verse(2, 2, "c")],
                ),
                _ => return Err(format!("unknown {reference}")),
            };
            Ok(Passage {
                translation: Translation {
                    abbrev: translation.into(),
                    name: translation.into(),
                    ..Translation::default()
                },
                book,
                book_name: name.into(),
                book_short: name[..3].into(),
                spec: if book == 1 {
                    "GEN 1:31-2:2"
                } else {
                    "JHN 3:15-18"
                }
                .into(),
                verses,
            })
        }

        fn add(&self, _: &BibleText) -> Result<(), String> {
            Ok(())
        }

        fn delete(&self, translation: &str) -> Result<(), String> {
            self.deleted
                .lock()
                .map_err(|e| e.to_string())?
                .push(translation.into());
            Ok(())
        }
    }

    fn run(live: &mut BibleLive, json: &str, now: u64) -> Result<Reply, CommandError> {
        let command: Command = serde_json::from_str(json).unwrap();
        apply_bible(&Fake::default(), live, &command, now)
    }

    fn shown(live: &BibleLive) -> Option<(String, String)> {
        live.on_screen().map(|s| {
            (
                s.text(),
                s.reference(RefStyle {
                    short: false,
                    translation: true,
                }),
            )
        })
    }

    #[test]
    fn slides_references_and_split() {
        let p = Fake::default().passage("SV", "GEN 1:31-2:2").unwrap();
        assert_eq!(p.slides(Split::Verse).len(), 3);
        let combined = p.slides(Split::Combine { chars: 100 });
        assert_eq!(combined, vec![Verses { first: 0, last: 2 }]);
        assert_eq!(p.text(combined[0]), "31 a 1 b 2 c");
        assert_eq!(
            p.reference(combined[0], RefStyle::default()),
            "Genesis 1:31-2:2"
        );
        assert_eq!(p.title(), "Genesis 1:31-2:2");
        let style = RefStyle {
            short: true,
            translation: true,
        };
        assert_eq!(
            p.reference(Verses { first: 1, last: 1 }, style),
            "Gen 2:1 (SV)"
        );
        // A limit too small for two verses keeps one per slide.
        assert_eq!(p.slides(Split::Combine { chars: 2 }).len(), 3);
    }

    #[test]
    fn select_show_step_clear_and_translate() {
        let mut live = BibleLive::default();
        run(
            &mut live,
            r#"{"type":"bible.select","reference":"Joh 3:15-18"}"#,
            0,
        )
        .unwrap();
        assert_eq!(live.translation.as_deref(), Some("SV"), "the first one");
        assert!(live.on_screen().is_none(), "selecting shows nothing");
        run(&mut live, r#"{"type":"bible.next"}"#, 10).unwrap();
        assert_eq!(
            shown(&live),
            Some(("SV fifteen".into(), "Johannes 3:15 (SV)".into()))
        );
        run(&mut live, r#"{"type":"bible.show_slide","position":1}"#, 20).unwrap();
        assert_eq!(live.since_ms, 20);
        assert_eq!(live.previous.as_ref().unwrap().text(), "SV fifteen");
        // The same verse in another translation.
        run(
            &mut live,
            r#"{"type":"bible.set_translation","translation":"KJV"}"#,
            30,
        )
        .unwrap();
        assert_eq!(
            shown(&live),
            Some(("KJV sixteen".into(), "John 3:16 (KJV)".into()))
        );
        // Combining keeps verse 16 on screen.
        run(
            &mut live,
            r#"{"type":"bible.set_split","split":{"type":"combine","chars":200}}"#,
            40,
        )
        .unwrap();
        assert_eq!(
            live.on_screen().unwrap().verses,
            Verses { first: 0, last: 3 }
        );
        run(
            &mut live,
            r#"{"type":"bible.set_split","split":{"type":"verse"}}"#,
            45,
        )
        .unwrap();
        assert_eq!(live.on_screen().unwrap().verses.first, 0);
        run(&mut live, r#"{"type":"bible.next"}"#, 50).unwrap();
        run(&mut live, r#"{"type":"bible.clear"}"#, 60).unwrap();
        assert!(live.on_screen().is_none());
        assert_eq!(live.next_up().unwrap().text(), "seventeen");
        run(&mut live, r#"{"type":"bible.next"}"#, 70).unwrap();
        assert_eq!(live.on_screen().unwrap().text(), "seventeen");
        run(&mut live, r#"{"type":"bible.next"}"#, 80).unwrap();
        run(&mut live, r#"{"type":"bible.next"}"#, 90).unwrap();
        assert_eq!(
            live.on_screen().unwrap().text(),
            "eighteen",
            "stops at the end"
        );
        assert!(run(&mut live, r#"{"type":"bible.show_slide","position":9}"#, 95).is_err());
        // Showing another passage starts it; the old one is the fade's start.
        run(
            &mut live,
            r#"{"type":"bible.show","reference":"GEN 1:31-2:2","translation":"SV"}"#,
            100,
        )
        .unwrap();
        assert_eq!(live.on_screen().unwrap().text(), "a");
        assert_eq!(live.previous.as_ref().unwrap().text(), "eighteen");
        assert!(
            run(
                &mut live,
                r#"{"type":"bible.select","reference":"Ps 999"}"#,
                110
            )
            .is_err()
        );
        let library = Fake::default();
        let delete: Command =
            serde_json::from_str(r#"{"type":"bible.delete_translation","translation":"SV"}"#)
                .unwrap();
        apply_bible(&library, &mut live, &delete, 120).unwrap();
        assert!(live.selected.is_none() && live.translation.is_none());
        assert_eq!(library.deleted.lock().unwrap().as_slice(), ["SV"]);
        assert_eq!(
            live.on_screen().unwrap().text(),
            "a",
            "what is on air stays"
        );
    }
}
