//! Bible texts (M5): the Bible library, importers (Zefania XML, OSIS, USFM,
//! Beblia XML)
//! and the Dutch/English reference parser ("Joh 3:16-18", "1 Kor 13",
//! "Ps. 23:1-3").
//!
//! Only public-domain translations are bundled; licensed ones are imported by
//! the user.
//!
//! Design: `docs/ARCHITECTURE.md` §10.

pub mod books;
pub mod bundled;
pub mod library;
pub mod reference;
pub mod tsv;
pub mod usfm;
pub mod xml;

use std::path::{Path, PathBuf};

use phos_core::bible::BibleText;

pub use library::{Bibles, SearchHit};

/// File extensions the importer reads.
pub const EXTENSIONS: &[&str] = &["xml", "osis", "usfm", "sfm", "usx", "tsv", "txt"];

/// Reads a translation from files: one Zefania, OSIS or Beblia file, or the USFM
/// files of its books (or a folder of them). The translation's name,
/// abbreviation and language are taken from the files where they say so;
/// the importer asks for the rest.
pub fn import(paths: &[PathBuf]) -> Result<BibleText, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file() && !hidden(p))
                .collect();
            inside.sort();
            files.extend(inside);
        } else {
            files.push(path.clone());
        }
    }
    let mut usfm_books = Vec::new();
    let mut title = String::new();
    for file in &files {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_start_matches('\u{feff}');
        let head: String = text.chars().take(4000).collect();
        if head.contains("<XMLBIBLE") || head.contains("<xmlbible") {
            return single(&files, xml::read_zefania(text));
        }
        if head.contains("<osis") {
            return single(&files, xml::read_osis(text));
        }
        if head.contains("<bible ") || head.contains("<bible>") {
            return single(&files, xml::read_beblia(text));
        }
        if head.starts_with("#phos-bible") || head.starts_with("#probs-bible") {
            return single(&files, tsv::read(text));
        }
        if head.contains("\\id ") || head.contains("\\c ") {
            if let Some((book, id_title)) = usfm::read_book(text)? {
                if title.is_empty() {
                    title = id_title;
                }
                usfm_books.push(book);
            }
            continue;
        }
        if files.len() == 1 {
            return Err(
                "not a Bible file Phos can read (Zefania XML, OSIS, Beblia XML or USFM)".into(),
            );
        }
    }
    if usfm_books.is_empty() {
        return Err("no Bible books found (Zefania XML, OSIS, Beblia XML or USFM)".into());
    }
    usfm_books.sort_by_key(|b| b.book);
    usfm_books.dedup_by_key(|b| b.book);
    let mut bible = BibleText {
        books: usfm_books,
        ..BibleText::default()
    };
    // "World English Bible (WEB)" → name and abbreviation.
    if let Some((name, rest)) = title.split_once('(') {
        bible.translation.name = name.trim().to_owned();
        bible.translation.abbrev = rest.trim_end_matches(')').trim().to_owned();
    } else {
        bible.translation.name = title;
    }
    Ok(bible)
}

fn single(files: &[PathBuf], read: Result<BibleText, String>) -> Result<BibleText, String> {
    if files.len() > 1 {
        return Err("choose one Zefania, OSIS or Beblia file at a time".into());
    }
    read
}

fn hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}
