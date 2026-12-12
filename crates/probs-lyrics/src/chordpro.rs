//! ChordPro import (M4-04): chords are stripped, sections kept.
//!
//! Sections come from `{start_of_verse: Verse 1}` / `{sov}`, `{soc}`,
//! `{sob}` and their ends, from `{comment: Chorus}` lines that name a
//! section, and `{chorus}` repeats the chorus. Tabs and grids are skipped.
//! The song is then read like pasted lyrics ([`crate::text`]).

use probs_core::songs::Song;

use crate::text;

/// Reads a ChordPro song. `fallback_title` is used when it has no title.
pub fn read(source: &str, fallback_title: &str) -> Song {
    let mut title = String::new();
    let mut authors: Vec<String> = Vec::new();
    let mut copyright = String::new();
    let mut ccli = String::new();
    let mut tagged = String::new();
    let mut skipping = false;
    let mut verses = 0;
    let mut last_chorus: Option<String> = None;
    let heading = |tagged: &mut String, label: &str| {
        tagged.push_str("\n[");
        tagged.push_str(label);
        tagged.push_str("]\n");
    };
    for raw in source.lines() {
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('{').and_then(|l| l.strip_suffix('}')) {
            let (name, value) = match inner.split_once([':', ' ']) {
                Some((n, v)) => (n.trim().to_ascii_lowercase(), v.trim().to_owned()),
                None => (inner.trim().to_ascii_lowercase(), String::new()),
            };
            match name.as_str() {
                "title" | "t" => title = value,
                "artist" | "composer" | "lyricist" | "subtitle" | "st" => {
                    if !value.is_empty() && !authors.contains(&value) {
                        authors.push(value);
                    }
                }
                "copyright" => copyright = value,
                "ccli" | "ccli_song_number" => ccli = value,
                "start_of_tab" | "sot" | "start_of_grid" | "sog" | "start_of_abc"
                | "start_of_ly" => skipping = true,
                "end_of_tab" | "eot" | "end_of_grid" | "eog" | "end_of_abc" | "end_of_ly" => {
                    skipping = false;
                }
                "start_of_verse" | "sov" => {
                    verses += 1;
                    let label = if value.is_empty() {
                        format!("Verse {verses}")
                    } else {
                        value
                    };
                    heading(&mut tagged, &label);
                }
                "start_of_chorus" | "soc" => {
                    let label = if value.is_empty() {
                        "Chorus".to_owned()
                    } else {
                        value
                    };
                    heading(&mut tagged, &label);
                    last_chorus = Some(label);
                }
                "start_of_bridge" | "sob" => {
                    let label = if value.is_empty() {
                        "Bridge".to_owned()
                    } else {
                        value
                    };
                    heading(&mut tagged, &label);
                }
                "end_of_verse" | "eov" | "end_of_chorus" | "eoc" | "end_of_bridge" | "eob" => {
                    tagged.push('\n');
                }
                "chorus" => {
                    let label = last_chorus.clone().unwrap_or_else(|| "Chorus".into());
                    heading(&mut tagged, &label);
                    tagged.push('\n');
                }
                "comment" | "c" | "comment_italic" | "ci" | "comment_box" | "cb" => {
                    if let Some(label) = text::heading(&value) {
                        heading(&mut tagged, &label);
                    }
                }
                _ => {}
            }
            continue;
        }
        if skipping {
            continue;
        }
        if line.is_empty() {
            tagged.push('\n');
            continue;
        }
        let lyric = strip_chords(raw);
        // A line of chords only is not a line of the song.
        if !lyric.trim().is_empty() {
            tagged.push_str(lyric.trim_end());
            tagged.push('\n');
        }
    }
    let mut song = text::song(
        if title.trim().is_empty() {
            fallback_title
        } else {
            &title
        },
        &tagged,
    );
    song.authors = authors.join(", ");
    song.copyright = copyright;
    song.ccli = ccli;
    song
}

/// A line without its `[G]`-style chords, words joined where a chord split
/// them.
fn strip_chords(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_chord = false;
    for c in line.chars() {
        match c {
            '[' => in_chord = true,
            ']' if in_chord => in_chord = false,
            c if !in_chord => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether text looks like ChordPro (it has a `{title}` or section
/// directive).
pub fn looks_like(source: &str) -> bool {
    source.lines().take(200).any(|l| {
        let l = l.trim().to_ascii_lowercase();
        l.starts_with("{title")
            || l.starts_with("{t:")
            || l.starts_with("{start_of_")
            || l.starts_with("{soc")
            || l.starts_with("{sov")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_go_sections_stay() {
        let source = "\
{title: Invented Tune}
{artist: Ann Writer}
{copyright: 2024 Example}
# a comment line
{start_of_verse: Verse 1}
[G]First [D/F#]li[Em]ne of it
[C]   [G]
Second line

Second slide
{end_of_verse}
{start_of_chorus}
[C]Sing [G]out
{end_of_chorus}
{start_of_tab}
e|---0---|
{end_of_tab}
{c: Verse 2}
Another verse
{chorus}
";
        assert!(looks_like(source));
        let song = read(source, "file");
        assert_eq!(song.title, "Invented Tune");
        assert_eq!(song.authors, "Ann Writer");
        assert_eq!(song.copyright, "2024 Example");
        let labels: Vec<&str> = song.sections.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["Verse 1", "Chorus", "Verse 2"]);
        assert_eq!(
            song.sections[0].slides,
            ["First line of it\nSecond line", "Second slide"]
        );
        assert_eq!(song.sections[1].slides, ["Sing out"]);
        assert_eq!(
            song.arrangements[0].sections,
            ["Verse 1", "Chorus", "Verse 2", "Chorus"]
        );
        assert!(song.check().is_ok());
        assert!(!looks_like("Just some lyrics\n[Chorus]"));
    }
}
