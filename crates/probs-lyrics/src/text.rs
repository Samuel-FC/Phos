//! Songs as plain text (M4-02), the editor's format and the "paste lyrics"
//! importer:
//!
//! ```text
//! [Verse 1]
//! First line
//! Second line
//!
//! A blank line starts a new slide
//!
//! [Chorus]
//! …
//! ```
//!
//! A heading is a `[Label]` line, or a line that is only a known section
//! name ("Chorus", "Verse 2:", "REFREIN"). A heading that comes back with no
//! lines, or with the same lines, repeats that section: the order of the
//! headings becomes the song's arrangement.

use probs_core::songs::{Arrangement, Section, SectionKind, Song};

/// Text before the first heading goes in a section with this label.
pub const UNLABELLED: &str = "Lyrics";
/// The arrangement made from the order of the headings.
pub const PASTED_ORDER: &str = "Default";

/// Sections (each once) and the order their headings came in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub sections: Vec<Section>,
    pub order: Vec<String>,
}

/// The label of a heading line, if it is one.
pub fn heading(line: &str) -> Option<String> {
    let line = line.trim();
    if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
        let inner = inner.trim();
        return (!inner.is_empty()).then(|| inner.to_owned());
    }
    let bare = line.strip_suffix(':').unwrap_or(line).trim();
    let words = bare.split_whitespace().count();
    if bare.is_empty() || words > 2 || SectionKind::of(bare) == SectionKind::Other {
        return None;
    }
    // Single letters ("C", "V") are lyrics, not headings, when bare.
    if bare.chars().filter(|c| c.is_alphabetic()).count() < 3 {
        return None;
    }
    Some(tidy_label(bare))
}

/// "REFREIN" → "Refrein", "verse 2" → "Verse 2".
fn tidy_label(label: &str) -> String {
    let lower = label.to_lowercase();
    let mut chars = lower.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Parses tagged lyrics.
pub fn parse(text: &str) -> Parsed {
    // (label, slides) as they come, repeats included.
    let mut blocks: Vec<(String, Vec<String>)> = Vec::new();
    let mut slide: Vec<&str> = Vec::new();
    let end_slide = |blocks: &mut Vec<(String, Vec<String>)>, slide: &mut Vec<&str>| {
        if slide.is_empty() {
            return;
        }
        if blocks.is_empty() {
            blocks.push((UNLABELLED.to_owned(), Vec::new()));
        }
        if let Some((_, slides)) = blocks.last_mut() {
            slides.push(slide.join("\n"));
        }
        slide.clear();
    };
    for line in text.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            end_slide(&mut blocks, &mut slide);
        } else if let Some(label) = heading(line) {
            end_slide(&mut blocks, &mut slide);
            blocks.push((label, Vec::new()));
        } else {
            slide.push(line.trim_start_matches('\u{feff}'));
        }
    }
    end_slide(&mut blocks, &mut slide);

    let mut parsed = Parsed::default();
    for (label, slides) in blocks {
        let same = parsed
            .sections
            .iter()
            .find(|s| s.label.eq_ignore_ascii_case(&label));
        match same {
            // A repeat: the heading alone, or the same lines again.
            Some(s) if slides.is_empty() || s.slides == slides => {
                let label = s.label.clone();
                parsed.order.push(label);
            }
            Some(_) => {
                let label = free_label(&parsed.sections, &label);
                parsed.order.push(label.clone());
                parsed.sections.push(Section {
                    label,
                    color: None,
                    slides,
                });
            }
            None if slides.is_empty() => {}
            None => {
                parsed.order.push(label.clone());
                parsed.sections.push(Section {
                    label,
                    color: None,
                    slides,
                });
            }
        }
    }
    parsed
}

/// `label`, or "label (2)", "label (3)"… if a section already has it.
pub fn free_label(sections: &[Section], label: &str) -> String {
    let taken = |l: &str| sections.iter().any(|s| s.label.eq_ignore_ascii_case(l));
    if !taken(label) {
        return label.to_owned();
    }
    (2..)
        .map(|n| format!("{label} ({n})"))
        .find(|l| !taken(l))
        .unwrap_or_else(|| label.to_owned())
}

/// A song from pasted lyrics. When the headings repeat sections, their
/// order becomes the song's arrangement.
pub fn song(title: &str, text: &str) -> Song {
    let parsed = parse(text);
    let mut song = Song {
        title: title.trim().to_owned(),
        ..Song::default()
    };
    let once: Vec<&str> = parsed.sections.iter().map(|s| s.label.as_str()).collect();
    if parsed.order != once {
        song.arrangements.push(Arrangement {
            name: PASTED_ORDER.into(),
            sections: parsed.order.clone(),
        });
        song.arrangement = Some(PASTED_ORDER.into());
    }
    song.sections = parsed.sections;
    song
}

/// The sections of a song as tagged text, each once.
pub fn write(song: &Song) -> String {
    let mut out = String::new();
    for section in &song.sections {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push('[');
        out.push_str(&section.label);
        out.push_str("]\n");
        out.push_str(&section.slides.join("\n\n"));
    }
    out
}

/// Arrangements as lines: `Name: Verse 1, Chorus, Verse 2`.
pub fn write_arrangements(song: &Song) -> String {
    song.arrangements
        .iter()
        .map(|a| format!("{}: {}", a.name, a.sections.join(", ")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Reads arrangement lines (see [`write_arrangements`]); blank lines are
/// skipped.
pub fn parse_arrangements(text: &str) -> Result<Vec<Arrangement>, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let (name, sections) = line.split_once(':').ok_or_else(|| {
                format!("{:?}: write it as \"Name: Verse 1, Chorus\"", line.trim())
            })?;
            Ok(Arrangement {
                name: name.trim().to_owned(),
                sections: sections
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(p: &Parsed) -> Vec<&str> {
        p.sections.iter().map(|s| s.label.as_str()).collect()
    }

    #[test]
    fn headings_slides_and_repeats() {
        let text = "\u{feff}Before any heading\n\n[Verse 1]\nLine one\nLine two  \n\n\nNew slide\n\
                    CHORUS:\nSing it\n\n[Verse 2]\nSecond verse\n\n[Chorus]\n\nRefrein\nAnders\n\n[Chorus]\nSing it\n";
        let p = parse(text);
        assert_eq!(
            labels(&p),
            ["Lyrics", "Verse 1", "Chorus", "Verse 2", "Refrein"]
        );
        assert_eq!(p.sections[1].slides, ["Line one\nLine two", "New slide"]);
        assert_eq!(p.sections[2].slides, ["Sing it"]);
        assert_eq!(
            p.order,
            [
                "Lyrics", "Verse 1", "Chorus", "Verse 2", "Chorus", "Refrein", "Chorus"
            ]
        );
        // Not headings: lyrics that merely contain a section word.
        assert_eq!(heading("The chorus of angels sings"), None);
        assert_eq!(heading("C"), None);
        assert_eq!(heading("Bridge 2"), Some("Bridge 2".into()));
        assert_eq!(heading("[ Tag ]"), Some("Tag".into()));
    }

    #[test]
    fn the_same_label_with_other_lines_gets_a_number() {
        let p = parse("[Chorus]\na\n\n[Chorus]\nb\n\n[Chorus]\na");
        assert_eq!(labels(&p), ["Chorus", "Chorus (2)"]);
        assert_eq!(p.order, ["Chorus", "Chorus (2)", "Chorus"]);
    }

    #[test]
    fn pasted_repeats_become_the_arrangement_and_text_round_trips() {
        let s = song(
            " Test ",
            "[Verse 1]\na\n\n[Chorus]\nc\n\n[Verse 2]\nb\n\n[Chorus]",
        );
        assert_eq!(s.title, "Test");
        assert_eq!(s.arrangement.as_deref(), Some("Default"));
        assert_eq!(
            s.arrangements[0].sections,
            ["Verse 1", "Chorus", "Verse 2", "Chorus"]
        );
        assert!(s.check().is_ok());
        let plain = song("Plain", "[Verse 1]\na\n\n[Chorus]\nc");
        assert!(plain.arrangements.is_empty() && plain.arrangement.is_none());

        let written = write(&s);
        assert_eq!(written, "[Verse 1]\na\n\n[Chorus]\nc\n\n[Verse 2]\nb");
        assert_eq!(parse(&written).sections, s.sections);

        let lines = write_arrangements(&s);
        assert_eq!(lines, "Default: Verse 1, Chorus, Verse 2, Chorus");
        assert_eq!(
            parse_arrangements(&format!("\n{lines}\n")).unwrap(),
            s.arrangements
        );
        assert!(parse_arrangements("no colon here").is_err());
    }
}
