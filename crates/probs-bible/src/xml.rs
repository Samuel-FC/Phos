//! Zefania XML (M5-01), OSIS (M5-02) and Beblia XML (FB-26) import. Only verse text is kept:
//! notes, headings and cross-references are dropped; word markup (Strong's
//! numbers, added words, the divine name) keeps its words.

use std::collections::BTreeMap;

use probs_core::bible::{BibleText, BookText, Translation, VerseText};
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::books;
use crate::usfm::tidy;

fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.try_get_attribute(key).ok().flatten().and_then(|a| {
        a.normalized_value(XmlVersion::Implicit1_0)
            .ok()
            .map(|v| v.trim().to_owned())
    })
}

/// An entity or character reference as text.
fn entity(r: &quick_xml::events::BytesRef<'_>) -> String {
    match r.resolve_char_ref() {
        Ok(Some(c)) => c.to_string(),
        _ => match r.xml10_content().as_ref() {
            "amp" => "&".into(),
            "lt" => "<".into(),
            "gt" => ">".into(),
            "quot" => "\"".into(),
            "apos" => "'".into(),
            _ => String::new(),
        },
    }
}

/// "NL", "nld", "dut", "Dutch" → "nl"; "ENG" → "en".
pub(crate) fn language_code(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    let lower = lower.split(['-', '_']).next().unwrap_or_default();
    match lower {
        "nl" | "nld" | "dut" | "dutch" | "nederlands" => "nl".into(),
        "en" | "eng" | "english" => "en".into(),
        "de" | "deu" | "ger" | "german" | "deutsch" => "de".into(),
        "fr" | "fra" | "fre" | "french" => "fr".into(),
        other => other.chars().take(2).collect(),
    }
}

/// A language's English (or own) name, as Beblia's titles start with it.
fn language_name(word: &str) -> Option<&'static str> {
    Some(match word.to_lowercase().as_str() {
        "english" => "en",
        "dutch" | "nederlands" => "nl",
        "german" | "deutsch" => "de",
        "french" | "français" | "francais" => "fr",
        "spanish" | "español" | "espanol" => "es",
        "portuguese" | "português" | "portugues" => "pt",
        "italian" | "italiano" => "it",
        "afrikaans" => "af",
        "frisian" | "frysk" => "fy",
        _ => return None,
    })
}

/// Collects verses per book, in canon order.
#[derive(Default)]
struct Books(BTreeMap<u8, BookText>);

impl Books {
    fn add(&mut self, book: u8, chapter: u16, verse: u16, text: &str, name: Option<&str>) {
        let clean = tidy(text);
        let entry = self.0.entry(book).or_insert_with(|| BookText {
            book,
            ..BookText::default()
        });
        if let Some(name) = name.filter(|_| entry.name.is_empty()) {
            name.clone_into(&mut entry.name);
        }
        if !clean.is_empty() {
            entry.verses.push(VerseText {
                chapter,
                verse,
                text: clean,
            });
        }
    }

    fn done(self) -> Vec<BookText> {
        self.0
            .into_values()
            .filter(|b| !b.verses.is_empty())
            .collect()
    }
}

/// A Zefania XML Bible (`<XMLBIBLE>`).
pub fn read_zefania(xml: &str) -> Result<BibleText, String> {
    let mut reader = Reader::from_str(xml);
    let mut translation = Translation::default();
    let mut books = Books::default();
    let mut book: Option<(u8, String, String)> = None;
    let mut chapter: u16 = 0;
    let mut verse: Option<u16> = None;
    let mut text = String::new();
    let mut info = String::new();
    let mut path: Vec<String> = Vec::new();
    // Depth inside elements whose text is not verse text (notes, headings).
    let mut skip = 0usize;
    let mut is_zefania = false;
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("not Zefania XML: {e}"))?;
        match event {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_ascii_uppercase();
                match name.as_str() {
                    "XMLBIBLE" => {
                        is_zefania = true;
                        if let Some(n) = attr(&e, "biblename") {
                            translation.name = n;
                        }
                    }
                    "BIBLEBOOK" => {
                        let number = attr(&e, "bnumber")
                            .and_then(|n| n.parse::<u8>().ok())
                            .filter(|n| (1..=66).contains(n));
                        book = number.map(|n| {
                            (
                                n,
                                attr(&e, "bname").unwrap_or_default(),
                                attr(&e, "bsname").unwrap_or_default(),
                            )
                        });
                    }
                    "CHAPTER" => {
                        chapter = attr(&e, "cnumber")
                            .and_then(|n| n.parse().ok())
                            .unwrap_or(0);
                    }
                    "VERS" => {
                        verse = attr(&e, "vnumber")
                            .and_then(|n| n.split(['-', ' ']).next().and_then(|n| n.parse().ok()));
                        text.clear();
                    }
                    "NOTE" | "CAPTION" | "REMARK" | "XREF" | "PROLOG" | "MEDIA" => skip += 1,
                    _ => {}
                }
                info.clear();
                path.push(name);
            }
            Event::Empty(e) => {
                if e.local_name().as_ref().eq_ignore_ascii_case("br") && verse.is_some() {
                    text.push(' ');
                }
            }
            Event::Text(t) => {
                let content = t.xml10_content();
                if verse.is_some() && skip == 0 {
                    text.push_str(&content);
                } else {
                    info.push_str(&content);
                }
            }
            Event::GeneralRef(r) => {
                let resolved = entity(&r);
                if verse.is_some() && skip == 0 {
                    text.push_str(&resolved);
                } else {
                    info.push_str(&resolved);
                }
            }
            Event::CData(c) => {
                if verse.is_some() && skip == 0 {
                    text.push_str(&c);
                }
            }
            Event::End(_) => {
                let Some(name) = path.pop() else { continue };
                let inside_info = path.iter().any(|p| p == "INFORMATION");
                match name.as_str() {
                    "VERS" => {
                        if let (Some((n, bname, _)), Some(v)) = (&book, verse.take()) {
                            books.add(*n, chapter, v, &text, Some(bname));
                        }
                    }
                    "NOTE" | "CAPTION" | "REMARK" | "XREF" | "PROLOG" | "MEDIA" => {
                        skip = skip.saturating_sub(1);
                    }
                    "TITLE" if inside_info && !info.trim().is_empty() => {
                        translation.name = info.trim().to_owned();
                    }
                    "IDENTIFIER" if inside_info => translation.abbrev = info.trim().to_owned(),
                    "LANGUAGE" if inside_info => translation.language = language_code(&info),
                    "RIGHTS" if inside_info => translation.rights = tidy(&info),
                    "BIBLEBOOK" => {
                        if let Some((n, _, short)) = book.take()
                            && let Some(b) = books.0.get_mut(&n)
                        {
                            b.short = short;
                        }
                    }
                    _ => {}
                }
                info.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !is_zefania {
        return Err("not Zefania XML: no <XMLBIBLE>".into());
    }
    Ok(BibleText {
        translation,
        books: books.done(),
    })
}

/// An OSIS Bible (`<osis>`), with verses as containers or milestones.
pub fn read_osis(xml: &str) -> Result<BibleText, String> {
    let mut reader = Reader::from_str(xml);
    let mut translation = Translation::default();
    let mut books = Books::default();
    // The verse being read: book, chapter, verse.
    let mut current: Option<(u8, u16, u16)> = None;
    let mut text = String::new();
    let mut info = String::new();
    // Open elements, and whether each started a part that is not verse
    // text (a note, a heading).
    let mut path: Vec<(String, bool)> = Vec::new();
    let mut skip = 0usize;
    let mut is_osis = false;

    // "Gen.1.1" (or "Gen.1.1 Gen.1.2": the first) → book, chapter, verse.
    let osis_id = |id: &str| {
        let first = id.split_whitespace().next()?;
        let mut parts = first.split('.');
        let book = books::by_code(parts.next()?)?;
        let chapter = parts.next()?.parse().ok()?;
        let verse = parts.next()?.parse().ok()?;
        Some((book, chapter, verse))
    };
    let mut finish = |current: &mut Option<(u8, u16, u16)>, text: &mut String| {
        if let Some((b, c, v)) = current.take() {
            books.add(b, c, v, text, None);
        }
        text.clear();
    };
    // Headings and psalm titles are not part of a verse.
    let skipped = |name: &str, e: &BytesStart<'_>| {
        matches!(name, "note" | "reference")
            || (name == "title"
                && (attr(e, "canonical").as_deref() != Some("true")
                    || attr(e, "type").as_deref() == Some("psalm")))
    };
    loop {
        let event = reader.read_event().map_err(|e| format!("not OSIS: {e}"))?;
        match event {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_owned();
                match name.as_str() {
                    "osis" => is_osis = true,
                    "osisText" => {
                        if let Some(work) = attr(&e, "osisIDWork") {
                            translation.abbrev = work;
                        }
                        if let Some(lang) = attr(&e, "xml:lang") {
                            translation.language = language_code(&lang);
                        }
                    }
                    "verse" => {
                        // A container verse: its text is inside.
                        finish(&mut current, &mut text);
                        current = attr(&e, "osisID").as_deref().and_then(osis_id);
                    }
                    _ => {}
                }
                let skipping = skipped(&name, &e);
                if skipping {
                    skip += 1;
                }
                info.clear();
                path.push((name, skipping));
            }
            Event::Empty(e) => {
                let name = e.local_name().as_ref().to_owned();
                if name == "verse" {
                    if let Some(start) = attr(&e, "sID") {
                        finish(&mut current, &mut text);
                        current = attr(&e, "osisID")
                            .as_deref()
                            .and_then(osis_id)
                            .or_else(|| osis_id(&start));
                    } else if attr(&e, "eID").is_some() {
                        finish(&mut current, &mut text);
                    }
                } else if name == "lb" && current.is_some() {
                    text.push(' ');
                }
            }
            Event::Text(t) => {
                let content = t.xml10_content();
                if current.is_some() && skip == 0 {
                    text.push_str(&content);
                } else {
                    info.push_str(&content);
                }
            }
            Event::GeneralRef(r) => {
                let resolved = entity(&r);
                if current.is_some() && skip == 0 {
                    text.push_str(&resolved);
                } else {
                    info.push_str(&resolved);
                }
            }
            Event::End(_) => {
                let Some((name, skipping)) = path.pop() else {
                    continue;
                };
                if skipping {
                    skip = skip.saturating_sub(1);
                }
                let in_work = path.iter().any(|(p, _)| p == "work");
                match name.as_str() {
                    "verse" => finish(&mut current, &mut text),
                    "title" if in_work && translation.name.is_empty() => {
                        translation.name = info.trim().to_owned();
                    }
                    "language" if in_work && translation.language.is_empty() => {
                        translation.language = language_code(&info);
                    }
                    "rights" if in_work => translation.rights = tidy(&info),
                    "l" | "p" | "lg" if current.is_some() => text.push(' '),
                    _ => {}
                }
                info.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    finish(&mut current, &mut text);
    if !is_osis {
        return Err("not OSIS: no <osis>".into());
    }
    Ok(BibleText {
        translation,
        books: books.done(),
    })
}

/// A Beblia "Holy-Bible-XML-Format" Bible (FB-26): `<bible translation=…>`
/// with `<testament>`, `<book number>`, `<chapter number>` and
/// `<verse number>`. Books 1–66 are kept (the Protestant canon order).
pub fn read_beblia(xml: &str) -> Result<BibleText, String> {
    let mut reader = Reader::from_str(xml);
    let mut translation = Translation::default();
    let mut books = Books::default();
    let mut book: Option<(u8, Option<String>)> = None;
    let mut chapter: u16 = 0;
    let mut verse: Option<u16> = None;
    let mut text = String::new();
    let mut is_beblia = false;
    let number = |e: &BytesStart<'_>| {
        attr(e, "number").and_then(|n| n.split(['-', ' ']).next()?.parse::<u16>().ok())
    };
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("not a Beblia XML Bible: {e}"))?;
        match event {
            Event::Start(e) => match e.local_name().as_ref().to_ascii_lowercase().as_str() {
                "bible" => {
                    is_beblia = true;
                    if let Some(name) = attr(&e, "translation") {
                        translation = beblia_translation(&name);
                    }
                    if let Some(status) = attr(&e, "status") {
                        translation.rights = status;
                    }
                }
                "book" => {
                    book = number(&e)
                        .and_then(|n| u8::try_from(n).ok())
                        .filter(|n| (1..=66).contains(n))
                        .map(|n| (n, attr(&e, "name")));
                }
                "chapter" => chapter = number(&e).unwrap_or(0),
                "verse" => {
                    verse = number(&e);
                    text.clear();
                }
                _ => {}
            },
            Event::Text(t) => {
                if verse.is_some() {
                    text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if verse.is_some() {
                    text.push_str(&entity(&r));
                }
            }
            Event::CData(c) => {
                if verse.is_some() {
                    text.push_str(&c);
                }
            }
            Event::End(e) => match e.local_name().as_ref().to_ascii_lowercase().as_str() {
                "verse" => {
                    if let (Some((n, name)), Some(v)) = (&book, verse.take()) {
                        books.add(*n, chapter, v, &text, name.as_deref());
                    }
                }
                "book" => book = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if !is_beblia {
        return Err("not a Beblia XML Bible: no <bible>".into());
    }
    let books = books.done();
    if books.is_empty() {
        return Err("no verses found in the Beblia XML Bible".into());
    }
    Ok(BibleText { translation, books })
}

/// "English KJV" → language "en", name and abbreviation "KJV"; "Dutch
/// Herziene Statenvertaling" → "nl" and that name (the importer asks for
/// the abbreviation).
fn beblia_translation(raw: &str) -> Translation {
    let raw = raw.trim();
    let mut translation = Translation {
        name: raw.to_owned(),
        ..Translation::default()
    };
    if let Some((first, rest)) = raw.split_once(' ')
        && let Some(language) = language_name(first)
        && !rest.trim().is_empty()
    {
        language.clone_into(&mut translation.language);
        rest.trim().clone_into(&mut translation.name);
    }
    let name = translation.name.as_str();
    if !name.contains(' ')
        && name.chars().count() <= 8
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        translation.abbrev = name.to_owned();
    }
    translation
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zefania_verses_names_and_information() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<XMLBIBLE biblename="Sample Bible">
  <INFORMATION><title>Sample Bible</title><identifier>SMP</identifier><language>NLD</language><rights>Public domain.</rights></INFORMATION>
  <BIBLEBOOK bnumber="43" bname="Johannes" bsname="Joh">
    <CHAPTER cnumber="3">
      <CAPTION>A heading</CAPTION>
      <VERS vnumber="16">Want <STYLE css="x">alzo</STYLE> lief &amp; goed<NOTE>a note</NOTE>.</VERS>
      <VERS vnumber="17">Second<BR/>line.</VERS>
    </CHAPTER>
  </BIBLEBOOK>
  <BIBLEBOOK bnumber="70" bname="Tobit"><CHAPTER cnumber="1"><VERS vnumber="1">skipped</VERS></CHAPTER></BIBLEBOOK>
</XMLBIBLE>"#;
        let bible = read_zefania(xml).unwrap();
        assert_eq!(bible.translation.name, "Sample Bible");
        assert_eq!(bible.translation.abbrev, "SMP");
        assert_eq!(bible.translation.language, "nl");
        assert_eq!(bible.translation.rights, "Public domain.");
        assert_eq!(bible.books.len(), 1);
        let john = &bible.books[0];
        assert_eq!(
            (john.book, john.name.as_str(), john.short.as_str()),
            (43, "Johannes", "Joh")
        );
        assert_eq!(john.verses[0].text, "Want alzo lief & goed.");
        assert_eq!(john.verses[1].text, "Second line.");
        assert!(read_zefania("<osis/>").is_err());
    }

    #[test]
    fn osis_containers_and_milestones() {
        let xml = r#"<?xml version="1.0"?>
<osis><osisText osisIDWork="SMP" xml:lang="en">
<header><work osisWork="SMP"><title>Sample Bible</title><language>en</language><rights>Public domain</rights></work></header>
<div type="book" osisID="John"><title type="main">John</title>
<chapter osisID="John.3"><title>A heading</title>
<verse osisID="John.3.16">For <w lemma="strong:G2316">God</w> so <transChange type="added">loved</transChange><note>a note</note> the world.</verse>
<verse sID="John.3.17" osisID="John.3.17"/>Not to <divineName>judge</divineName>,<lb/>but to save.<verse eID="John.3.17"/>
</chapter></div>
<div type="book" osisID="Ps"><chapter osisID="Ps.23"><title type="psalm" canonical="true">A Psalm of David.</title>
<verse osisID="Ps.23.1"><l>The LORD is my shepherd;</l><l>I shall not want.</l></verse></chapter></div>
</osisText></osis>"#;
        let bible = read_osis(xml).unwrap();
        assert_eq!(bible.translation.abbrev, "SMP");
        assert_eq!(bible.translation.name, "Sample Bible");
        assert_eq!(bible.translation.language, "en");
        let texts: Vec<_> = bible
            .books
            .iter()
            .flat_map(|b| {
                b.verses
                    .iter()
                    .map(move |v| (b.book, v.chapter, v.verse, v.text.clone()))
            })
            .collect();
        assert_eq!(
            texts,
            [
                (
                    19,
                    23,
                    1,
                    "The LORD is my shepherd; I shall not want.".to_owned()
                ),
                (43, 3, 16, "For God so loved the world.".to_owned()),
                (43, 3, 17, "Not to judge, but to save.".to_owned()),
            ]
        );
        assert!(read_osis("<XMLBIBLE/>").is_err());
    }

    /// FB-26: a made-up Beblia sample (no real translation's text).
    #[test]
    fn beblia_books_chapters_and_verses() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<bible translation="Dutch SMP" status="Sample only">
  <testament name="Old">
    <book number="19">
      <chapter number="23">
        <verse number="1">Een voorbeeld &amp; nog een.</verse>
        <verse number="2">  Tweede
          regel.  </verse>
      </chapter>
    </book>
  </testament>
  <testament name="New">
    <book number="43">
      <chapter number="3">
        <verse number="16">Derde vers.</verse>
        <verse number="17"></verse>
      </chapter>
    </book>
    <book number="70"><chapter number="1"><verse number="1">Not in the canon.</verse></chapter></book>
  </testament>
</bible>"#;
        let bible = read_beblia(xml).unwrap();
        let t = &bible.translation;
        assert_eq!(
            (t.name.as_str(), t.abbrev.as_str(), t.language.as_str()),
            ("SMP", "SMP", "nl")
        );
        assert_eq!(t.rights, "Sample only");
        let books: Vec<u8> = bible.books.iter().map(|b| b.book).collect();
        assert_eq!(books, [19, 43], "book 70 is not one of the 66");
        let psalm = &bible.books[0].verses;
        assert_eq!(
            psalm
                .iter()
                .map(|v| (v.chapter, v.verse, v.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (23, 1, "Een voorbeeld & nog een."),
                (23, 2, "Tweede regel.")
            ]
        );
        assert_eq!(
            bible.books[1].verses.len(),
            1,
            "the empty verse is left out"
        );
    }

    #[test]
    fn beblia_titles_and_bad_files() {
        let t = beblia_translation("English KJV");
        assert_eq!(
            (t.name.as_str(), t.abbrev.as_str(), t.language.as_str()),
            ("KJV", "KJV", "en")
        );
        let t = beblia_translation("Dutch Herziene Voorbeeldvertaling");
        assert_eq!(
            (t.name.as_str(), t.abbrev.as_str(), t.language.as_str()),
            ("Herziene Voorbeeldvertaling", "", "nl")
        );
        let t = beblia_translation("Sample Bible");
        assert_eq!((t.name.as_str(), t.language.as_str()), ("Sample Bible", ""));
        let broken = read_beblia(
            r#"<bible translation="X"><book number="1"><chapter number="1"><verse number="1">a</chapter>"#,
        );
        assert!(broken.unwrap_err().starts_with("not a Beblia XML Bible"));
        assert!(
            read_beblia(r#"<bible translation="X"></bible>"#)
                .unwrap_err()
                .starts_with("no verses")
        );
        assert!(read_beblia("<XMLBIBLE/>").is_err());
    }
}
