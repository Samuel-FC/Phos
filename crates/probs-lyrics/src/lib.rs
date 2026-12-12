//! Songs: the song library database and lyrics importers (M4).
//!
//! Importers cover plain text with section tags, OpenLyrics, ChordPro and
//! ProPresenter 7+ `.pro` files. No song lyrics are ever committed to this
//! repository; test fixtures use public-domain or invented text.
//!
//! The song model itself is `probs_core::songs`, because the live state and
//! the render need it. Design: `docs/ARCHITECTURE.md` §10.

pub mod chordpro;
pub mod library;
pub mod openlyrics;
pub mod propresenter;
pub mod rtf;
pub mod text;

use std::path::{Path, PathBuf};

use probs_core::songs::Song;

pub use library::{Library, SongSummary};

/// The file extensions [`import_file`] reads.
pub const EXTENSIONS: &[&str] = &["pro", "xml", "cho", "chordpro", "chopro", "crd", "txt"];

/// Reads one song file: a ProPresenter presentation, OpenLyrics, ChordPro
/// or plain text with section tags, told apart by content. A song without a
/// title is named after the file.
pub fn import_file(path: &Path) -> Result<Song, String> {
    let data = std::fs::read(path).map_err(|e| format!("could not read it: {e}"))?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let song = import_bytes(&data, &stem)?;
    if song.sections.is_empty() {
        return Err("it has no lyrics".into());
    }
    song.check()?;
    Ok(song)
}

/// Reads a song from a file's bytes (see [`import_file`]).
pub fn import_bytes(data: &[u8], title: &str) -> Result<Song, String> {
    let as_text = std::str::from_utf8(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data));
    match as_text {
        Ok(text) if text.trim_start().starts_with('<') => openlyrics::read(text, title),
        Ok(text) if chordpro::looks_like(text) => Ok(chordpro::read(text, title)),
        // ProPresenter files are binary; a text file that is not one is
        // pasted lyrics.
        _ => match propresenter::read(data, title) {
            Ok(song) => Ok(song),
            Err(e) => match as_text {
                Ok(text) => Ok(text::song(title, text)),
                Err(_) => Err(e),
            },
        },
    }
}

/// The song files in `dir` and its sub-folders, by name; hidden files and
/// folders are skipped.
pub fn song_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let hidden = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| {
                EXTENSIONS
                    .iter()
                    .any(|x| e.to_string_lossy().eq_ignore_ascii_case(x))
            }) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_formats_apart_by_content() {
        let open = import_bytes(
            b"\xef\xbb\xbf<?xml version=\"1.0\"?><song><lyrics><verse name=\"v1\"><lines>a</lines></verse></lyrics></song>",
            "Name",
        )
        .unwrap();
        assert_eq!(
            (open.title.as_str(), open.sections[0].label.as_str()),
            ("Name", "Verse 1")
        );
        let chord = import_bytes(b"{title: T}\n{soc}\n[G]la\n{eoc}", "x").unwrap();
        assert_eq!(chord.sections[0].slides, ["la"]);
        let plain = import_bytes(b"[Verse 1]\nhello", "Plain").unwrap();
        assert_eq!(plain.sections[0].slides, ["hello"]);
        assert!(import_bytes(&[0x0a, 0xff, 0xfe], "x").is_err());
    }

    #[test]
    fn finds_song_files_in_folders() {
        let dir = std::env::temp_dir().join(format!("probs-songs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Sub")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        for f in ["b.txt", "Sub/a.PRO", ".hidden/c.txt", "d.jpg", "e.cho"] {
            std::fs::write(dir.join(f), "[Verse 1]\nx").unwrap();
        }
        let names: Vec<String> = song_files(&dir)
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["Sub/a.PRO", "b.txt", "e.cho"]);
        let song = import_file(&dir.join("b.txt")).unwrap();
        assert_eq!(song.title, "b");
        std::fs::write(dir.join("empty.txt"), "\n\n").unwrap();
        assert!(import_file(&dir.join("empty.txt")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
