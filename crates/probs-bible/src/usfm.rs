//! USFM import (M5-02): one file per book, as eBible.org and Paratext
//! publish them. Only the verse text is kept: headings, footnotes,
//! cross-references, introductions and word attributes are dropped.

use probs_core::bible::{BookText, VerseText};

use crate::books;

/// Markers whose text runs to the end of the line and is not verse text.
const LINE_MARKERS: &[&str] = &[
    "id", "ide", "h", "h1", "h2", "h3", "toc", "toc1", "toc2", "toc3", "toca1", "toca2", "toca3",
    "mt", "mt1", "mt2", "mt3", "mt4", "mte", "mte1", "mte2", "ms", "ms1", "ms2", "ms3", "mr", "s",
    "s1", "s2", "s3", "s4", "sr", "r", "d", "sp", "cl", "cp", "cd", "rem", "sts", "restore", "imt",
    "imt1", "imt2", "imt3", "is", "is1", "is2", "ip", "ipi", "im", "imi", "ipq", "imq", "ipr",
    "iq", "iq1", "iq2", "ib", "ili", "ili1", "ili2", "iot", "io", "io1", "io2", "ior", "iex",
    "imte", "ie", "periph", "usfm", "va", "vp", "ca",
];

/// Inline character styles: their text is part of the verse, and they do
/// not separate words ("“\\wj Blessed" is "“Blessed").
const CHARACTER_MARKERS: &[&str] = &[
    "w", "wj", "add", "nd", "qs", "qac", "k", "tl", "bk", "sc", "it", "bd", "bdit", "em", "pn",
    "png", "addpn", "ord", "sig", "sls", "dc", "no", "rb", "pro", "wg", "wh", "wa", "jmp", "lit",
    "qt", "ior", "iqt", "rq",
];

/// Markers whose content, up to their closing marker, is not verse text.
const NOTE_MARKERS: &[&str] = &[
    "f", "fe", "ef", "x", "ex", "fig", "rq", "va", "vp", "ca", "cat",
];

/// The book in one USFM file, or `None` for front matter, glossaries and
/// books outside the 66 (`\id FRT`, `\id GLO`, `\id TOB`).
pub fn read_book(source: &str) -> Result<Option<(BookText, String)>, String> {
    let mut book: Option<u8> = None;
    let mut title = String::new();
    let mut chapter: u16 = 0;
    let mut verse: Option<u16> = None;
    let mut text = String::new();
    let mut verses: Vec<VerseText> = Vec::new();
    // Inside a footnote or cross-reference: the marker that ends it.
    let mut note: Option<String> = None;
    // After "|" in a character marker: attributes up to its end.
    let mut attributes = false;

    let flush =
        |verse: &mut Option<u16>, text: &mut String, verses: &mut Vec<VerseText>, chapter| {
            if let Some(v) = verse.take() {
                let clean = tidy(text);
                if !clean.is_empty() {
                    verses.push(VerseText {
                        chapter,
                        verse: v,
                        text: clean,
                    });
                }
            }
            text.clear();
        };

    for line in source.lines() {
        // A line marker's text is skipped until the line ends.
        let mut skip_line = false;
        let mut rest = line;
        while !rest.is_empty() {
            let Some(at) = rest.find('\\') else {
                take(
                    rest,
                    &mut text,
                    note.is_some(),
                    &mut attributes,
                    skip_line,
                    verse.is_some(),
                );
                break;
            };
            take(
                &rest[..at],
                &mut text,
                note.is_some(),
                &mut attributes,
                skip_line,
                verse.is_some(),
            );
            rest = &rest[at + 1..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '+' || c == '-'))
                .unwrap_or(rest.len());
            let marker = rest[..end].trim_start_matches('+').to_owned();
            rest = &rest[end..];
            let closing = rest.starts_with('*');
            if closing {
                rest = &rest[1..];
                attributes = false;
                if note.as_deref() == Some(marker.as_str()) {
                    note = None;
                }
                continue;
            }
            // One space separates a marker from its text.
            rest = rest.strip_prefix(' ').unwrap_or(rest);
            if note.is_some() {
                continue;
            }
            match marker.as_str() {
                "id" => {
                    let code: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
                    book = books::by_code(&code);
                    if book.is_none() {
                        return Ok(None);
                    }
                    title = rest[code.len()..].trim().to_owned();
                    break;
                }
                "c" => {
                    skip_line = false;
                    flush(&mut verse, &mut text, &mut verses, chapter);
                    let (n, after) = number(rest);
                    chapter = n.ok_or_else(|| format!("a chapter without a number: {line}"))?;
                    rest = after;
                }
                "v" => {
                    skip_line = false;
                    flush(&mut verse, &mut text, &mut verses, chapter);
                    let (n, after) = number(rest);
                    verse = Some(n.ok_or_else(|| format!("a verse without a number: {line}"))?);
                    rest = after;
                }
                m if NOTE_MARKERS.contains(&m) => note = Some(m.to_owned()),
                m if LINE_MARKERS.contains(&m) => skip_line = true,
                m if CHARACTER_MARKERS.contains(&m) => {}
                // Paragraphs and poetry lines: a new line of the same verse.
                _ => {
                    skip_line = false;
                    text.push(' ');
                }
            }
        }
        text.push(' ');
    }
    flush(&mut verse, &mut text, &mut verses, chapter);
    let Some(number) = book else {
        return Err("not USFM: no \\id line".into());
    };
    Ok(Some((
        BookText {
            book: number,
            name: String::new(),
            short: String::new(),
            verses,
        },
        title,
    )))
}

/// Adds text outside markers to the verse being read.
fn take(
    chunk: &str,
    text: &mut String,
    in_note: bool,
    attributes: &mut bool,
    skip_line: bool,
    in_verse: bool,
) {
    if in_note || skip_line || !in_verse {
        return;
    }
    if *attributes {
        return;
    }
    match chunk.find('|') {
        Some(bar) => {
            text.push_str(&chunk[..bar]);
            *attributes = true;
        }
        None => text.push_str(chunk),
    }
}

/// A verse or chapter number ("16", or "1-2" for a bridge: 1).
fn number(rest: &str) -> (Option<u16>, &str) {
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let mut after = &rest[digits.len()..];
    // A bridge ("1-2") or a letter ("16a") stays with the number.
    let tail = after.find(char::is_whitespace).unwrap_or(after.len());
    after = &after[tail..];
    (
        digits.parse().ok(),
        after.strip_prefix(' ').unwrap_or(after),
    )
}

/// One line of text: single spaces, no pilcrows (¶), no space before
/// punctuation that a marker left.
pub(crate) fn tidy(text: &str) -> String {
    let joined = text
        .replace('¶', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | '’' | '”' | ')') && out.ends_with(' ')
        {
            out.pop();
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verse_text_without_notes_or_markup() {
        let source = "\\id JHN Sample Bible (SB)\n\\h John\n\\toc1 The Gospel\n\\mt1 John\n\\c 3\n\\s1 A heading\n\\p\n\\v 16 \\w For|strong=\"G1063\"\\w* God so \\add loved\\add* the world,\\f + \\fr 3:16 \\ft A note.\\f* that he gave\n\\q1 his one and only Son.\n\\v 17 ¶ “\\wj Not to judge\\wj* \\x - \\xo 3:17 \\xt Luke 9:56\\x*the world.\n\\d A title that is not a verse\n\\c 4\n\\p\n\\v 1-2 A bridge.\n";
        let (book, title) = read_book(source).unwrap().unwrap();
        assert_eq!(book.book, 43);
        assert_eq!(title, "Sample Bible (SB)");
        let texts: Vec<_> = book
            .verses
            .iter()
            .map(|v| (v.chapter, v.verse, v.text.as_str()))
            .collect();
        assert_eq!(
            texts,
            [
                (
                    3,
                    16,
                    "For God so loved the world, that he gave his one and only Son."
                ),
                (3, 17, "“Not to judge the world."),
                (4, 1, "A bridge."),
            ]
        );
        assert!(
            read_book("\\id FRT front matter\n\\p Hello")
                .unwrap()
                .is_none()
        );
        assert!(read_book("no markers").is_err());
    }
}
