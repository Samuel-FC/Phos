//! OpenLyrics 0.9 import and export (M4-03), <https://openlyrics.org>.
//!
//! Verse names map to labels (`v1` → "Verse 1", `c` → "Chorus", `b` →
//! "Bridge", `p` → "Pre-Chorus", `i` → "Intro", `e` → "Ending"); each
//! `<lines>` is a slide, and `verseOrder` becomes the arrangement. Only the
//! first language is read (one language per song, Samuel 2026-12-12).
//! Export writes a label that a verse name cannot express in a `label`
//! attribute, which other programs ignore, so an export reads back as it was.

use std::collections::HashMap;

use probs_core::songs::{Arrangement, Section, SectionKind, Song};
use quick_xml::XmlVersion;
use quick_xml::escape::escape;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

use crate::text::free_label;

/// The arrangement made from `verseOrder`.
pub const VERSE_ORDER: &str = "Default";

/// The label a verse name stands for.
fn label_of(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let split = lower
        .find(|c: char| c.is_ascii_digit())
        .unwrap_or(lower.len());
    let (kind, number) = lower.split_at(split);
    let base = match kind {
        "v" => "Verse",
        "c" => "Chorus",
        "b" => "Bridge",
        "p" => "Pre-Chorus",
        "i" => "Intro",
        "e" => "Ending",
        "o" => "Other",
        _ => return name.trim().to_owned(),
    };
    match number.trim_start_matches('0') {
        "" if kind == "v" => format!("{base} 1"),
        "" => base.to_owned(),
        n => format!("{base} {n}"),
    }
}

/// The verse name for a label, e.g. "Verse 2" → `v2`.
fn name_of(label: &str) -> String {
    let letter = match SectionKind::of(label) {
        SectionKind::Verse => "v",
        SectionKind::Chorus => "c",
        SectionKind::Bridge => "b",
        SectionKind::PreChorus => "p",
        SectionKind::Intro => "i",
        SectionKind::Ending => "e",
        SectionKind::Tag | SectionKind::Other => "o",
    };
    let digits: String = label
        .chars()
        .rev()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{letter}{digits}")
}

/// Reads an OpenLyrics document. `fallback_title` is used when it has none.
pub fn read(xml: &str, fallback_title: &str) -> Result<Song, String> {
    let mut reader = Reader::from_str(xml);
    let mut path: Vec<String> = Vec::new();
    let mut song = Song::default();
    let mut authors: Vec<String> = Vec::new();
    let mut verse_order = String::new();
    let mut is_song = false;
    let mut language: Option<String> = None;
    // The verse being read: its name, label, and whether it is skipped
    // (another language).
    let mut verse: Option<(String, String, bool)> = None;
    let mut slides: Vec<String> = Vec::new();
    let mut lines = String::new();
    let mut text = String::new();
    // Verse name → section label.
    let mut names: HashMap<String, String> = HashMap::new();

    let inside = |path: &[String], name: &str| path.iter().any(|p| p == name);
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("not OpenLyrics: {e}"))?;
        match event {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_owned();
                match name.as_str() {
                    "song" if path.is_empty() => is_song = true,
                    "verse" => {
                        let attr = |key: &str| {
                            e.try_get_attribute(key).ok().flatten().and_then(|a| {
                                a.normalized_value(XmlVersion::Implicit1_0)
                                    .ok()
                                    .map(|v| v.trim().to_owned())
                            })
                        };
                        let verse_name = attr("name").unwrap_or_default();
                        let lang = attr("lang");
                        if language.is_none() {
                            language.clone_from(&lang);
                        }
                        let skip = lang.is_some() && lang != language;
                        let label = attr("label").unwrap_or_else(|| label_of(&verse_name));
                        verse = Some((verse_name, label, skip));
                        slides.clear();
                    }
                    "lines" => lines.clear(),
                    _ => {}
                }
                text.clear();
                path.push(name);
            }
            Event::Empty(e) => {
                if e.local_name().as_ref() == "br" && inside(&path, "lines") {
                    lines.push('\n');
                }
            }
            Event::Text(t) => {
                let content = t.xml10_content();
                if inside(&path, "lines") && !inside(&path, "comment") {
                    // Only <br/> breaks a line; raw newlines are layout.
                    lines.push_str(&content.replace(['\n', '\r'], " "));
                } else {
                    text.push_str(&content);
                }
            }
            Event::GeneralRef(r) => {
                let resolved = match r.resolve_char_ref() {
                    Ok(Some(c)) => c.to_string(),
                    _ => match r.xml10_content().as_ref() {
                        "amp" => "&".into(),
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        _ => String::new(),
                    },
                };
                if inside(&path, "lines") && !inside(&path, "comment") {
                    lines.push_str(&resolved);
                } else {
                    text.push_str(&resolved);
                }
            }
            Event::CData(c) => {
                let content: &str = &c;
                if inside(&path, "lines") {
                    lines.push_str(content);
                } else {
                    text.push_str(content);
                }
            }
            Event::End(_) => {
                let Some(name) = path.pop() else { continue };
                let value = text.split_whitespace().collect::<Vec<_>>().join(" ");
                match name.as_str() {
                    "title" if inside(&path, "titles") && song.title.is_empty() => {
                        song.title = value;
                    }
                    "author" => authors.push(value),
                    "copyright" => song.copyright = value,
                    "ccliNo" => song.ccli = value,
                    "verseOrder" => verse_order = value,
                    "lines" => {
                        let slide = lines
                            .split('\n')
                            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                            .collect::<Vec<_>>()
                            .join("\n")
                            .trim_matches('\n')
                            .to_owned();
                        if !slide.is_empty() {
                            slides.push(slide);
                        }
                    }
                    "verse" => {
                        if let Some((verse_name, label, skip)) = verse.take()
                            && !skip
                            && !slides.is_empty()
                        {
                            let label = free_label(&song.sections, &label);
                            names
                                .entry(verse_name.to_ascii_lowercase())
                                .or_insert(label.clone());
                            song.sections.push(Section {
                                label,
                                color: None,
                                slides: std::mem::take(&mut slides),
                            });
                        }
                    }
                    _ => {}
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !is_song {
        return Err("not an OpenLyrics song".into());
    }
    song.authors = authors
        .into_iter()
        .filter(|a| !a.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if song.title.is_empty() {
        song.title = fallback_title.trim().to_owned();
    }
    let order: Vec<String> = verse_order
        .split_whitespace()
        .filter_map(|n| names.get(&n.to_ascii_lowercase()).cloned())
        .collect();
    let once: Vec<&str> = song.sections.iter().map(|s| s.label.as_str()).collect();
    if !order.is_empty() && order != once {
        song.arrangements.push(Arrangement {
            name: VERSE_ORDER.into(),
            sections: order,
        });
        song.arrangement = Some(VERSE_ORDER.into());
    }
    Ok(song)
}

/// Writes a song as OpenLyrics. `verseOrder` comes from the song's own
/// arrangement (or its first).
pub fn write(song: &Song) -> String {
    let version = probs_core::VERSION;
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <song xmlns=\"http://openlyrics.info/namespace/2009/song\" version=\"0.9\" \
         createdIn=\"ProBS {version}\" modifiedIn=\"ProBS {version}\">\n  <properties>\n"
    );
    out.push_str(&format!(
        "    <titles>\n      <title>{}</title>\n    </titles>\n",
        escape(song.title.as_str())
    ));
    let authors: Vec<&str> = song
        .authors
        .split(',')
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .collect();
    if !authors.is_empty() {
        out.push_str("    <authors>\n");
        for author in authors {
            out.push_str(&format!("      <author>{}</author>\n", escape(author)));
        }
        out.push_str("    </authors>\n");
    }
    if !song.copyright.is_empty() {
        out.push_str(&format!(
            "    <copyright>{}</copyright>\n",
            escape(song.copyright.as_str())
        ));
    }
    if !song.ccli.is_empty() {
        out.push_str(&format!(
            "    <ccliNo>{}</ccliNo>\n",
            escape(song.ccli.as_str())
        ));
    }
    // Unique verse names for the labels.
    let mut names: Vec<String> = Vec::new();
    for (i, section) in song.sections.iter().enumerate() {
        let mut name = name_of(&section.label);
        if names.contains(&name) || name == "o" {
            name = format!("o{}", i + 1);
        }
        names.push(name);
    }
    let arrangement = song
        .arrangement
        .as_deref()
        .and_then(|a| song.arrangement_named(a))
        .or_else(|| song.arrangements.first());
    if let Some(arrangement) = arrangement {
        let order: Vec<&str> = arrangement
            .sections
            .iter()
            .filter_map(|l| song.section_index(l).map(|i| names[i].as_str()))
            .collect();
        out.push_str(&format!(
            "    <verseOrder>{}</verseOrder>\n",
            order.join(" ")
        ));
    }
    out.push_str("  </properties>\n  <lyrics>\n");
    for (section, name) in song.sections.iter().zip(&names) {
        let label = if label_of(name) == section.label {
            String::new()
        } else {
            format!(" label=\"{}\"", escape(section.label.as_str()))
        };
        out.push_str(&format!("    <verse name=\"{name}\"{label}>\n"));
        for slide in &section.slides {
            let lines: Vec<String> = slide.lines().map(|l| escape(l).into_owned()).collect();
            out.push_str(&format!("      <lines>{}</lines>\n", lines.join("<br/>")));
        }
        out.push_str("    </verse>\n");
    }
    out.push_str("  </lyrics>\n</song>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_openlyrics_with_order_languages_chords_and_comments() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<song xmlns="http://openlyrics.info/namespace/2009/song" version="0.9">
  <properties>
    <titles><title>Invented &amp; Sung</title><title>Other title</title></titles>
    <authors><author type="words">Ann Writer</author><author>Bob Maker</author></authors>
    <copyright>2024 Example</copyright>
    <ccliNo>1234567</ccliNo>
    <verseOrder>v1 c v2 c</verseOrder>
  </properties>
  <lyrics>
    <verse name="v1" lang="en">
      <lines><comment>softly</comment>First <chord name="G"/>line<br/>
        second   line</lines>
      <lines>Next &#233;slide</lines>
    </verse>
    <verse name="v1" lang="nl"><lines>Eerste regel</lines></verse>
    <verse name="c" lang="en"><lines>Chorus</lines></verse>
    <verse name="v2" lang="en"><lines>Two</lines></verse>
  </lyrics>
</song>"#;
        let song = read(xml, "fallback").unwrap();
        assert_eq!(song.title, "Invented & Sung");
        assert_eq!(song.authors, "Ann Writer, Bob Maker");
        assert_eq!(song.copyright, "2024 Example");
        assert_eq!(song.ccli, "1234567");
        let labels: Vec<&str> = song.sections.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Verse 1", "Chorus", "Verse 2"],
            "the first language only"
        );
        assert_eq!(
            song.sections[0].slides,
            ["First line\nsecond line", "Next \u{e9}slide"]
        );
        assert_eq!(song.arrangement.as_deref(), Some("Default"));
        assert_eq!(
            song.arrangements[0].sections,
            ["Verse 1", "Chorus", "Verse 2", "Chorus"]
        );
        assert!(read("<html><body/></html>", "x").is_err());
        assert!(read("not xml <<<", "x").is_err());
    }

    #[test]
    fn exports_and_reads_back_the_same_song() {
        let song = Song {
            title: "Round <Trip>".into(),
            authors: "Ann Writer, Bob Maker".into(),
            copyright: "© 2024 Example & Co".into(),
            ccli: "7654321".into(),
            sections: vec![
                Section {
                    label: "Couplet 1".into(),
                    color: None,
                    slides: vec!["Een regel\ntwee".into(), "drie".into()],
                },
                Section {
                    label: "Refrein".into(),
                    color: None,
                    slides: vec!["Zing".into()],
                },
                Section {
                    label: "Verse 2".into(),
                    color: None,
                    slides: vec!["Two".into()],
                },
                Section {
                    label: "Chorus".into(),
                    color: None,
                    slides: vec!["Sing".into()],
                },
                Section {
                    label: "Notes".into(),
                    color: None,
                    slides: vec!["x".into()],
                },
            ],
            arrangements: vec![Arrangement {
                name: "Default".into(),
                sections: vec![
                    "Couplet 1".into(),
                    "Refrein".into(),
                    "Verse 2".into(),
                    "Refrein".into(),
                    "Chorus".into(),
                ],
            }],
            arrangement: Some("Default".into()),
            ..Song::default()
        };
        let xml = write(&song);
        assert!(xml.contains("<verse name=\"v1\" label=\"Couplet 1\">"));
        assert!(xml.contains("<verse name=\"v2\">"));
        assert!(
            xml.contains("<verseOrder>v1 c v2 c o4</verseOrder>"),
            "{xml}"
        );
        let back = read(&xml, "x").unwrap();
        assert_eq!(
            back,
            Song {
                id: back.id,
                ..song
            }
        );
    }
}
