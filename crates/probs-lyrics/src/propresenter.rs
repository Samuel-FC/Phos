//! ProPresenter 7+ presentations (`.pro`, M4-05). The file is a protobuf
//! `Presentation`; only the fields a song needs are read, by number, with a
//! small wire-format reader (no generated code). Field numbers follow
//! ProPresenter's own layout, as seen in the church's library (ProPresenter
//! 21 for Mac) and in the community `.proto` descriptions:
//!
//! ```text
//! Presentation: 3 name, 11 arrangements, 12 cue groups, 13 cues, 14 CCLI
//! CueGroup:     1 group (1 uuid, 2 name, 3 colour), 2 cue uuids
//! Arrangement:  1 uuid, 2 name, 3 group uuids
//! Cue:          1 uuid, 10 actions
//! Action:       23 slide → 2 presentation slide → 1 slide → 1 elements
//!               → 1 element (2 name, 13 text → 5 RTF)
//! CCLI:         1 author, 3 title, 4 publisher, 5 year, 6 song number
//! UUID:         1 string;   Colour: 1 red, 2 green, 3 blue, 4 alpha (floats)
//! ```
//!
//! Groups become sections (with their colour), each cue a slide (the text
//! of its first text box with text), and arrangements are kept. Empty
//! slides and groups are left out.

use std::collections::HashMap;

use probs_core::props::Rgba;
use probs_core::songs::{Arrangement, Section, Song};

use crate::rtf;
use crate::text::{UNLABELLED, free_label};

/// A field of a protobuf message.
#[derive(Clone, Copy, Debug)]
enum Value<'a> {
    Varint(u64),
    Fixed64,
    Bytes(&'a [u8]),
    Fixed32(u32),
}

/// The fields of a message, in order. Stops at the first malformed byte.
fn fields(mut data: &[u8]) -> Result<Vec<(u64, Value<'_>)>, String> {
    let bad = || "not a ProPresenter presentation".to_owned();
    let mut out = Vec::new();
    while !data.is_empty() {
        let key = varint(&mut data).ok_or_else(bad)?;
        let (number, wire) = (key >> 3, key & 7);
        if number == 0 {
            return Err(bad());
        }
        let value = match wire {
            0 => Value::Varint(varint(&mut data).ok_or_else(bad)?),
            1 => {
                data = data.get(8..).ok_or_else(bad)?;
                Value::Fixed64
            }
            2 => {
                let len = usize::try_from(varint(&mut data).ok_or_else(bad)?).map_err(|_| bad())?;
                let bytes = data.get(..len).ok_or_else(bad)?;
                data = &data[len..];
                Value::Bytes(bytes)
            }
            5 => {
                let bytes: [u8; 4] = data
                    .get(..4)
                    .ok_or_else(bad)?
                    .try_into()
                    .map_err(|_| bad())?;
                data = &data[4..];
                Value::Fixed32(u32::from_le_bytes(bytes))
            }
            _ => return Err(bad()),
        };
        out.push((number, value));
    }
    Ok(out)
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

/// The messages (or strings) in field `number`.
fn all(data: &[u8], number: u64) -> Vec<&[u8]> {
    fields(data)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(n, v)| match v {
            Value::Bytes(b) if n == number => Some(b),
            _ => None,
        })
        .collect()
}

fn first(data: &[u8], number: u64) -> Option<&[u8]> {
    all(data, number).into_iter().next()
}

fn string(data: &[u8], number: u64) -> String {
    first(data, number)
        .map(|b| String::from_utf8_lossy(b).trim().to_owned())
        .unwrap_or_default()
}

fn number(data: &[u8], field: u64) -> Option<u64> {
    fields(data).ok()?.into_iter().find_map(|(n, v)| match v {
        Value::Varint(x) if n == field => Some(x),
        _ => None,
    })
}

/// A `UUID { string string = 1; }` in field `number`.
fn uuid(data: &[u8], number: u64) -> String {
    first(data, number)
        .map(|u| string(u, 1).to_ascii_uppercase())
        .unwrap_or_default()
}

fn color(data: &[u8]) -> Option<Rgba> {
    let mut rgba = [0.0f32, 0.0, 0.0, 0.0];
    for (n, v) in fields(data).ok()? {
        if let (1..=4, Value::Fixed32(bits)) = (n, v) {
            rgba[usize::try_from(n - 1).ok()?] = f32::from_bits(bits);
        }
    }
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Rgba {
        r: byte(rgba[0]),
        g: byte(rgba[1]),
        b: byte(rgba[2]),
        a: 255,
    })
}

/// Whether a section label was made from a group `name` ("Chorus (2)"
/// from "Chorus").
fn same_name(label: &str, name: &str) -> bool {
    label.eq_ignore_ascii_case(name)
        || label
            .strip_suffix(')')
            .and_then(|l| l.rsplit_once(" ("))
            .is_some_and(|(base, n)| {
                base.eq_ignore_ascii_case(name) && n.bytes().all(|b| b.is_ascii_digit())
            })
}

/// The text of a cue: its first text box with text.
fn cue_text(cue: &[u8]) -> Option<String> {
    for action in all(cue, 10) {
        for slide in all(action, 23) {
            let elements = first(slide, 2)
                .and_then(|p| first(p, 1))
                .map(|base| all(base, 1))
                .unwrap_or_default();
            for element in elements {
                let Some(graphic) = first(element, 1) else {
                    continue;
                };
                for text in all(graphic, 13) {
                    if let Some(rtf_data) = first(text, 5) {
                        let text = rtf::to_text(rtf_data);
                        if !text.trim().is_empty() {
                            return Some(text);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Reads a presentation. `fallback_title` is used when it has no name
/// (ProPresenter names it after the file).
pub fn read(data: &[u8], fallback_title: &str) -> Result<Song, String> {
    let top = fields(data)?;
    if !top.iter().any(|(n, _)| *n == 12 || *n == 13) {
        return Err("not a ProPresenter presentation".into());
    }
    let cues: HashMap<String, Option<String>> = all(data, 13)
        .into_iter()
        .map(|cue| (uuid(cue, 1), cue_text(cue)))
        .collect();

    let mut song = Song {
        title: string(data, 3),
        ..Song::default()
    };
    if song.title.is_empty() {
        song.title = fallback_title.trim().to_owned();
    }
    // Group uuid → section label, and the groups in the order listed
    // (ProPresenter's order when no arrangement is chosen).
    let mut labels: HashMap<String, String> = HashMap::new();
    let mut listed: Vec<String> = Vec::new();
    for cue_group in all(data, 12) {
        let group = first(cue_group, 1).unwrap_or_default();
        let slides: Vec<String> = all(cue_group, 2)
            .into_iter()
            .filter_map(|id| {
                cues.get(&string(id, 1).to_ascii_uppercase())
                    .cloned()
                    .flatten()
            })
            .collect();
        if slides.is_empty() {
            continue;
        }
        let name = string(group, 2);
        let name = if name.is_empty() {
            UNLABELLED
        } else {
            name.as_str()
        };
        // A group listed again with the same slides is the same section.
        let label = match song
            .sections
            .iter()
            .find(|s| s.slides == slides && same_name(&s.label, name))
        {
            Some(same) => same.label.clone(),
            None => {
                let label = free_label(&song.sections, name);
                song.sections.push(Section {
                    label: label.clone(),
                    color: first(group, 3).and_then(color),
                    slides,
                });
                label
            }
        };
        labels.insert(uuid(group, 1), label.clone());
        listed.push(label);
    }
    for arrangement in all(data, 11) {
        let name = string(arrangement, 2);
        let sections: Vec<String> = all(arrangement, 3)
            .into_iter()
            .filter_map(|id| labels.get(&string(id, 1).to_ascii_uppercase()).cloned())
            .collect();
        if name.is_empty() || sections.is_empty() || song.arrangement_named(&name).is_some() {
            continue;
        }
        song.arrangements.push(Arrangement { name, sections });
    }
    // The arrangement ProPresenter had selected (field 10), if it is kept.
    let selected = uuid(data, 10);
    song.arrangement = all(data, 11)
        .into_iter()
        .find(|a| !selected.is_empty() && uuid(a, 1) == selected)
        .map(|a| string(a, 2))
        .filter(|name| song.arrangement_named(name).is_some());

    // Groups listed more than once: their order is an arrangement, the
    // one shown unless ProPresenter had another selected.
    let once: Vec<&str> = song.sections.iter().map(|s| s.label.as_str()).collect();
    if listed != once {
        let name = ["Default", "Song order", "Groups"]
            .into_iter()
            .find(|n| song.arrangement_named(n).is_none())
            .unwrap_or("Song order")
            .to_owned();
        song.arrangements.insert(
            0,
            Arrangement {
                name: name.clone(),
                sections: listed,
            },
        );
        if song.arrangement.is_none() {
            song.arrangement = Some(name);
        }
    }

    if let Some(ccli) = first(data, 14) {
        song.authors = string(ccli, 1);
        if let Some(n) = number(ccli, 6).filter(|n| *n > 0) {
            song.ccli = n.to_string();
        }
        let publisher = string(ccli, 4);
        song.copyright = match number(ccli, 5).filter(|y| *y > 0) {
            Some(year) if !publisher.is_empty() => format!("© {year} {publisher}"),
            Some(year) => format!("© {year}"),
            None => publisher,
        };
        if song.title.is_empty() {
            song.title = string(ccli, 3);
        }
    }
    if song.title.is_empty() {
        song.title = "Untitled".into();
    }
    Ok(song)
}

/// Writes protobuf messages, to build presentations in tests.
#[cfg(test)]
pub(crate) mod write {
    pub fn varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            out.push((v as u8) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }

    pub fn bytes(out: &mut Vec<u8>, field: u64, data: &[u8]) {
        varint(out, field << 3 | 2);
        varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    pub fn number(out: &mut Vec<u8>, field: u64, v: u64) {
        varint(out, field << 3);
        varint(out, v);
    }

    pub fn float(out: &mut Vec<u8>, field: u64, v: f32) {
        varint(out, field << 3 | 5);
        out.extend_from_slice(&v.to_le_bytes());
    }

    pub fn msg(field: u64, build: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut inner = Vec::new();
        build(&mut inner);
        let mut out = Vec::new();
        bytes(&mut out, field, &inner);
        out
    }

    pub fn uuid(field: u64, id: &str) -> Vec<u8> {
        msg(field, |m| bytes(m, 1, id.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::write::{self, bytes, float, msg};
    use super::*;

    fn cue(id: &str, texts: &[&str]) -> Vec<u8> {
        msg(13, |c| {
            c.extend(write::uuid(1, id));
            c.extend(msg(10, |action| {
                action.extend(msg(23, |slide| {
                    slide.extend(msg(2, |presentation| {
                        presentation.extend(msg(1, |base| {
                            for (i, text) in texts.iter().enumerate() {
                                base.extend(msg(1, |element| {
                                    element.extend(msg(1, |graphic| {
                                        bytes(graphic, 2, format!("Text {i}").as_bytes());
                                        graphic.extend(msg(13, |t| {
                                            let rtf = format!(
                                                "{{\\rtf1\\ansi{{\\fonttbl\\f0 Font;}}\\f0 {}}}",
                                                text.replace('\n', "\\\n")
                                            );
                                            bytes(t, 5, rtf.as_bytes());
                                        }));
                                    }));
                                }));
                            }
                        }));
                    }));
                }));
            }));
        })
    }

    fn group(id: &str, name: &str, cues: &[&str]) -> Vec<u8> {
        msg(12, |g| {
            g.extend(msg(1, |group| {
                group.extend(write::uuid(1, id));
                bytes(group, 2, name.as_bytes());
                group.extend(msg(3, |c| {
                    float(c, 1, 1.0);
                    float(c, 4, 1.0);
                }));
            }));
            for c in cues {
                g.extend(write::uuid(2, c));
            }
        })
    }

    /// An invented song, built the way ProPresenter writes one.
    fn presentation() -> Vec<u8> {
        let mut p = Vec::new();
        p.extend(msg(1, |app| write::number(app, 1, 1)));
        p.extend(write::uuid(2, "0000-SONG"));
        bytes(&mut p, 3, b"Invented Song");
        p.extend(write::uuid(10, "arr-2"));
        p.extend(msg(11, |a| {
            a.extend(write::uuid(1, "ARR-1"));
            bytes(a, 2, b"Short");
            a.extend(write::uuid(3, "g-verse"));
        }));
        p.extend(msg(11, |a| {
            a.extend(write::uuid(1, "ARR-2"));
            bytes(a, 2, b"Full");
            for g in ["g-verse", "g-chorus", "g-verse", "g-chorus", "g-gone"] {
                a.extend(write::uuid(3, g));
            }
        }));
        p.extend(group("G-VERSE", "Verse 1", &["c1", "c2"]));
        p.extend(group("G-CHORUS", "Chorus", &["c3", "c4"]));
        p.extend(group("G-EMPTY", "Blank", &["c5"]));
        p.extend(group("G-OTHER", "Chorus", &["c6"]));
        p.extend(group("G-AGAIN", "Chorus", &["c3", "c4"]));
        p.extend(cue("C1", &["Line one\nLine two"]));
        p.extend(cue("C2", &["", "Second text box"]));
        p.extend(cue("C3", &["Chorus text"]));
        p.extend(cue("C4", &["Caf\\'e9 \\uc0\\u8220 sung\\u8221"]));
        p.extend(cue("C5", &[""]));
        p.extend(cue("C6", &["Another chorus"]));
        p.extend(msg(14, |c| {
            bytes(c, 1, b"Ann Writer");
            bytes(c, 3, b"Invented Song");
            bytes(c, 4, b"Example Music");
            write::number(c, 5, 2024);
            write::number(c, 6, 1_234_567);
        }));
        p
    }

    #[test]
    fn reads_groups_slides_arrangements_and_credits() {
        let song = read(&presentation(), "file name").unwrap();
        assert_eq!(song.title, "Invented Song");
        let labels: Vec<&str> = song.sections.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Verse 1", "Chorus", "Chorus (2)"],
            "empty groups are left out"
        );
        assert_eq!(
            song.sections[0].slides,
            ["Line one\nLine two", "Second text box"]
        );
        assert_eq!(
            song.sections[1].slides,
            ["Chorus text", "Caf\u{e9} \u{201c}sung\u{201d}"]
        );
        assert_eq!(
            song.sections[0].color,
            Some(Rgba {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            })
        );
        assert_eq!(song.arrangements.len(), 3);
        assert_eq!(
            song.arrangements[0].sections,
            ["Verse 1", "Chorus", "Chorus (2)", "Chorus"],
            "a group listed again with the same slides repeats its section"
        );
        assert_eq!(song.arrangements[0].name, "Default");
        assert_eq!(
            song.arrangements[2].sections,
            ["Verse 1", "Chorus", "Verse 1", "Chorus"],
            "unknown groups are skipped"
        );
        assert_eq!(song.arrangement.as_deref(), Some("Full"));
        assert_eq!(song.authors, "Ann Writer");
        assert_eq!(song.ccli, "1234567");
        assert_eq!(song.copyright, "© 2024 Example Music");
        assert!(song.check().is_ok());
    }

    #[test]
    fn refuses_other_files() {
        assert!(read(b"{title: A ChordPro song}", "x").is_err());
        assert!(read(&[0x0a, 0xff], "x").is_err());
        let mut no_name = presentation();
        no_name.clear();
        no_name.extend(group("G", "", &["c"]));
        no_name.extend(cue("C", &["Just text"]));
        let song = read(&no_name, "From The File").unwrap();
        assert_eq!(song.title, "From The File");
        assert_eq!(song.sections[0].label, "Lyrics");
    }
}
