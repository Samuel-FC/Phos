//! The reference parser (M5-04): Dutch and English references such as
//! "Joh 3:16-18", "Johannes 3 vers 16", "1 Kor 13", "Ps. 23:1-3",
//! "Gen 1:1-2:3" and "Joh 3:16, 18".

use crate::books;

/// A parsed reference: one book, and runs of chapters and verses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// 1 (Genesis) to 66 (Revelation).
    pub book: u8,
    pub spans: Vec<Span>,
}

/// Verses from `from` to `to`, both included. A verse of `None` is the
/// start of the chapter (in `from`) or its end (in `to`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub from: (u16, Option<u16>),
    pub to: (u16, Option<u16>),
}

impl Reference {
    /// A language-neutral form that [`parse`] reads back: "JHN 3:16-3:18".
    pub fn spec(&self) -> String {
        let code = books::book(self.book).map_or("", |b| b.usfm);
        let point = |(c, v): (u16, Option<u16>)| match v {
            Some(v) => format!("{c}:{v}"),
            None => c.to_string(),
        };
        let spans = self
            .spans
            .iter()
            .map(|s| {
                if s.from == s.to {
                    point(s.from)
                } else {
                    format!("{}-{}", point(s.from), point(s.to))
                }
            })
            .collect::<Vec<_>>()
            .join(";");
        format!("{code} {spans}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Number(u16),
    /// Between chapter and verse: ":" or "." or "vers".
    Colon,
    Dash,
    Comma,
    Semicolon,
}

/// Reads a reference. Errors are short sentences for the Bible tab.
pub fn parse(input: &str) -> Result<Reference, String> {
    let input = input.trim();
    // The book runs up to the first digit after a letter ("1 Kor 13").
    let mut seen_letter = false;
    let split = input
        .char_indices()
        .find(|(_, c)| {
            if c.is_alphabetic() {
                seen_letter = true;
            }
            seen_letter && c.is_ascii_digit()
        })
        .map_or(input.len(), |(i, _)| i);
    let (book, numbers) = input.split_at(split);
    if !seen_letter {
        return Err("start with a book, e.g. “Joh 3:16”".into());
    }
    let book = books::find(&ordinal(book))?;
    if numbers.trim().is_empty() {
        return Err("add a chapter, e.g. “Joh 3” or “Joh 3:16”".into());
    }
    let spans = spans(&tokens(numbers)?)?;
    Ok(Reference { book, spans })
}

/// "I Kor", "1e Kor", "Eerste Korinthe" → "1 Kor".
fn ordinal(book: &str) -> String {
    let trimmed = book.trim();
    let lower = trimmed.to_lowercase();
    for (words, digit) in [
        (&["iii ", "3e ", "derde ", "third "][..], "3"),
        (&["ii ", "2e ", "tweede ", "second "][..], "2"),
        (&["i ", "1e ", "eerste ", "first "][..], "1"),
    ] {
        for word in words {
            if lower.starts_with(word) {
                return format!("{digit} {}", &trimmed[word.len()..]);
            }
        }
    }
    trimmed.to_owned()
}

fn tokens(numbers: &str) -> Result<Vec<Token>, String> {
    let lower = numbers.to_lowercase();
    let mut out = Vec::new();
    let mut chars = lower.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '0'..='9' => {
                let mut n = c.to_digit(10).unwrap_or(0);
                while let Some(d) = chars.peek().and_then(|d| d.to_digit(10)) {
                    n = n * 10 + d;
                    chars.next();
                    if n > u32::from(u16::MAX) {
                        return Err("that number is too large".into());
                    }
                }
                // Half verses ("16a") count as the whole verse.
                if chars.peek().is_some_and(|c| matches!(c, 'a' | 'b' | 'c'))
                    && !chars.clone().nth(1).is_some_and(char::is_alphabetic)
                {
                    chars.next();
                }
                out.push(Token::Number(u16::try_from(n).unwrap_or(u16::MAX)));
            }
            ':' | '.' => out.push(Token::Colon),
            '-' | '–' | '—' | '‒' => out.push(Token::Dash),
            ',' => out.push(Token::Comma),
            ';' => out.push(Token::Semicolon),
            c if c.is_whitespace() => {}
            c if c.is_alphabetic() => {
                // "vers", "verse", "vs", "v" between chapter and verse.
                let mut word = c.to_string();
                while let Some(&next) = chars.peek().filter(|n| n.is_alphabetic()) {
                    word.push(next);
                    chars.next();
                }
                if matches!(word.as_str(), "vers" | "verse" | "verses" | "vs" | "v") {
                    out.push(Token::Colon);
                } else if matches!(word.as_str(), "tot" | "to" | "t/m" | "tm") {
                    out.push(Token::Dash);
                } else {
                    return Err(format!("“{word}” is not part of a reference"));
                }
            }
            '/' => {}
            other => return Err(format!("“{other}” is not part of a reference")),
        }
    }
    Ok(out)
}

fn spans(tokens: &[Token]) -> Result<Vec<Span>, String> {
    let mut spans = Vec::new();
    let mut i = 0;
    // The chapter of the last verse read, for "3:16, 18".
    let mut verse_chapter: Option<u16> = None;
    let number = |i: usize| match tokens.get(i) {
        Some(Token::Number(n)) if *n > 0 => Ok(*n),
        Some(Token::Number(_)) => Err("chapters and verses start at 1".to_owned()),
        _ => Err("a number is missing".to_owned()),
    };
    while i < tokens.len() {
        let a = number(i)?;
        i += 1;
        let from = if tokens.get(i) == Some(&Token::Colon) {
            let v = number(i + 1)?;
            i += 2;
            verse_chapter = Some(a);
            (a, Some(v))
        } else if let Some(chapter) = verse_chapter {
            (chapter, Some(a))
        } else {
            (a, None)
        };
        let to = if tokens.get(i) == Some(&Token::Dash) {
            let b = number(i + 1)?;
            i += 2;
            if tokens.get(i) == Some(&Token::Colon) {
                let v = number(i + 1)?;
                i += 2;
                verse_chapter = Some(b);
                (b, Some(v))
            } else if from.1.is_some() {
                (from.0, Some(b))
            } else {
                (b, None)
            }
        } else {
            from
        };
        let before = |x: (u16, Option<u16>), y: (u16, Option<u16>)| {
            x.0 < y.0 || (x.0 == y.0 && x.1.unwrap_or(0) <= y.1.unwrap_or(u16::MAX))
        };
        if !before(from, to) {
            return Err("the range runs backwards".into());
        }
        spans.push(Span { from, to });
        match tokens.get(i) {
            None => {}
            Some(Token::Comma) => i += 1,
            Some(Token::Semicolon) => {
                verse_chapter = None;
                i += 1;
            }
            Some(_) => return Err("that reference is not complete".into()),
        }
    }
    if spans.is_empty() {
        return Err("add a chapter, e.g. “Joh 3”".into());
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(fc: u16, fv: Option<u16>, tc: u16, tv: Option<u16>) -> Span {
        Span {
            from: (fc, fv),
            to: (tc, tv),
        }
    }

    #[test]
    fn dutch_and_english_references() {
        let cases: &[(&str, u8, &[Span])] = &[
            ("Joh 3:16-18", 43, &[span(3, Some(16), 3, Some(18))]),
            ("Johannes 3:16", 43, &[span(3, Some(16), 3, Some(16))]),
            ("Jn 3:16", 43, &[span(3, Some(16), 3, Some(16))]),
            ("John 3.16", 43, &[span(3, Some(16), 3, Some(16))]),
            ("Joh. 3 : 16", 43, &[span(3, Some(16), 3, Some(16))]),
            ("Johannes 3 vers 16", 43, &[span(3, Some(16), 3, Some(16))]),
            ("1 Kor 13", 46, &[span(13, None, 13, None)]),
            ("1Kor13", 46, &[span(13, None, 13, None)]),
            ("I Korinthe 13:4-7", 46, &[span(13, Some(4), 13, Some(7))]),
            ("1e Kor. 13", 46, &[span(13, None, 13, None)]),
            ("1 Corinthians 13:1", 46, &[span(13, Some(1), 13, Some(1))]),
            ("Ps. 23:1-3", 19, &[span(23, Some(1), 23, Some(3))]),
            ("Psalm 23", 19, &[span(23, None, 23, None)]),
            ("Ps 120-122", 19, &[span(120, None, 122, None)]),
            ("Gen 1:1-2:3", 1, &[span(1, Some(1), 2, Some(3))]),
            ("Gen 1:31–2:3", 1, &[span(1, Some(31), 2, Some(3))]),
            (
                "Joh 3:16, 18",
                43,
                &[
                    span(3, Some(16), 3, Some(16)),
                    span(3, Some(18), 3, Some(18)),
                ],
            ),
            (
                "Joh 3:16-18, 20; 4:1",
                43,
                &[
                    span(3, Some(16), 3, Some(18)),
                    span(3, Some(20), 3, Some(20)),
                    span(4, Some(1), 4, Some(1)),
                ],
            ),
            ("Rom 8:28a", 45, &[span(8, Some(28), 8, Some(28))]),
            ("Openbaring 21:1-4", 66, &[span(21, Some(1), 21, Some(4))]),
            ("Hand 2:1", 44, &[span(2, Some(1), 2, Some(1))]),
            ("Song of Songs 2:1", 22, &[span(2, Some(1), 2, Some(1))]),
            ("Hooglied 2:1", 22, &[span(2, Some(1), 2, Some(1))]),
            ("3 Joh 1", 64, &[span(1, None, 1, None)]),
            ("Mattheüs 5:3-12", 40, &[span(5, Some(3), 5, Some(12))]),
            ("Matteus 5:3", 40, &[span(5, Some(3), 5, Some(3))]),
            ("I Cor 13:4", 46, &[span(13, Some(4), 13, Some(4))]),
            ("1e Petrus 2", 60, &[span(2, None, 2, None)]),
            (
                "Joh 3 vers 16 tot 18",
                43,
                &[span(3, Some(16), 3, Some(18))],
            ),
            (
                "Ps 23; 121",
                19,
                &[span(23, None, 23, None), span(121, None, 121, None)],
            ),
        ];
        for (input, book, spans) in cases {
            let parsed = parse(input).unwrap_or_else(|e| panic!("{input}: {e}"));
            assert_eq!(parsed.book, *book, "{input}");
            assert_eq!(parsed.spans, *spans, "{input}");
            // The spec reads back the same.
            assert_eq!(parse(&parsed.spec()).unwrap(), parsed, "{input}");
        }
        assert_eq!(parse("Joh 3:16-18").unwrap().spec(), "JHN 3:16-3:18");
        for bad in [
            "",
            "3:16",
            "Joh",
            "Jo 3",
            "Joh 3:18-16",
            "Joh 3:",
            "Joh 3:16 xyz",
            "Joh 0:1",
        ] {
            assert!(parse(bad).is_err(), "{bad} should fail");
        }
    }
}
