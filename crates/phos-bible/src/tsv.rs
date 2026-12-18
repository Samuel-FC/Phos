//! The text format of the bundled translations (`bibles/*.tsv`): a header of
//! `#key<TAB>value` lines, then one verse per line as
//! `book<TAB>chapter<TAB>verse<TAB>text`. Plain text, so changes are easy to
//! review.

use std::fmt::Write as _;

use phos_core::bible::{BibleText, BookText, Translation, VerseText};

const MAGIC: &str = "#phos-bible\t1";
/// The first line while the app was called ProBS (FB-59).
const LEGACY_MAGIC: &str = "#probs-bible\t1";

/// The header fields: translation details and the bundle's version.
pub fn header(source: &str) -> Result<(Translation, String), String> {
    let mut lines = source.lines();
    if !matches!(lines.next(), Some(MAGIC | LEGACY_MAGIC)) {
        return Err("not a Phos Bible file".into());
    }
    let mut t = Translation::default();
    let mut version = String::new();
    for line in lines.take_while(|l| l.starts_with('#')) {
        let (key, value) = line[1..].split_once('\t').unwrap_or((&line[1..], ""));
        match key {
            "abbrev" => t.abbrev = value.into(),
            "name" => t.name = value.into(),
            "language" => t.language = value.into(),
            "rights" => t.rights = value.into(),
            "version" => version = value.into(),
            _ => {}
        }
    }
    Ok((t, version))
}

pub fn read(source: &str) -> Result<BibleText, String> {
    let (translation, _) = header(source)?;
    let mut books: Vec<BookText> = Vec::new();
    for (i, line) in source
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.starts_with('#'))
    {
        if line.is_empty() {
            continue;
        }
        let mut f = line.splitn(4, '\t');
        let bad = || format!("line {}: not book, chapter, verse and text", i + 1);
        let book: u8 = f.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
        let chapter = f.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
        let verse = f.next().and_then(|v| v.parse().ok()).ok_or_else(bad)?;
        let text = f.next().ok_or_else(bad)?.to_owned();
        if books.last().is_none_or(|b| b.book != book) {
            books.push(BookText {
                book,
                ..BookText::default()
            });
        }
        if let Some(b) = books.last_mut() {
            b.verses.push(VerseText {
                chapter,
                verse,
                text,
            });
        }
    }
    Ok(BibleText { translation, books })
}

pub fn write(bible: &BibleText, version: &str) -> String {
    let t = &bible.translation;
    let mut out = String::new();
    let field = |v: &str| v.replace(['\t', '\n', '\r'], " ");
    let _ = writeln!(out, "{MAGIC}");
    let _ = writeln!(out, "#abbrev\t{}", field(&t.abbrev));
    let _ = writeln!(out, "#name\t{}", field(&t.name));
    let _ = writeln!(out, "#language\t{}", field(&t.language));
    let _ = writeln!(out, "#rights\t{}", field(&t.rights));
    let _ = writeln!(out, "#version\t{}", field(version));
    for book in &bible.books {
        for v in &book.verses {
            let _ = writeln!(
                out,
                "{}\t{}\t{}\t{}",
                book.book,
                v.chapter,
                v.verse,
                field(&v.text)
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let bible = BibleText {
            translation: Translation {
                abbrev: "SMP".into(),
                name: "Sample".into(),
                language: "en".into(),
                bundled: false,
                rights: "Public domain".into(),
            },
            books: vec![BookText {
                book: 43,
                name: String::new(),
                short: String::new(),
                verses: vec![VerseText {
                    chapter: 3,
                    verse: 16,
                    text: "For God so loved".into(),
                }],
            }],
        };
        let text = write(&bible, "7");
        assert_eq!(read(&text).unwrap(), bible);
        assert_eq!(header(&text).unwrap().1, "7");
        assert!(read("hello").is_err());
    }
}
