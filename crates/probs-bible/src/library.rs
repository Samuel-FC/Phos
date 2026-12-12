//! The Bible library (M5-01): one SQLite file per Mac with every
//! translation's verses, indexed by book, chapter and verse for passages and
//! with FTS5 for word search.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use probs_core::bible::{BibleLibrary, BibleText, Passage, Translation, VerseText};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{books, reference};

/// The schema version in `PRAGMA user_version`.
const SCHEMA: i64 = 1;

/// A passage longer than this is refused: it is not something to show.
const MAX_VERSES: usize = 1000;

/// A verse found by [`Bibles::search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub book: u8,
    pub chapter: u16,
    pub verse: u16,
    pub text: String,
    /// "Johannes 3:16", to select it with.
    pub reference: String,
}

#[derive(Debug)]
pub struct Bibles {
    db: Mutex<Connection>,
}

fn sql(e: rusqlite::Error) -> String {
    e.to_string()
}

impl Bibles {
    /// Opens (or creates) the library file.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let db = Connection::open(path).map_err(sql)?;
        db.pragma_update(None, "journal_mode", "WAL").map_err(sql)?;
        Self::with(db)
    }

    /// A library that lives only as long as this value (tests).
    pub fn in_memory() -> Result<Self, String> {
        Self::with(Connection::open_in_memory().map_err(sql)?)
    }

    fn with(db: Connection) -> Result<Self, String> {
        let version: i64 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(sql)?;
        if version > SCHEMA {
            return Err(format!(
                "the Bible library was made by a newer ProBS (schema {version})"
            ));
        }
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS translations (
                 abbrev TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 language TEXT NOT NULL,
                 bundled INTEGER NOT NULL,
                 rights TEXT NOT NULL,
                 version TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS books (
                 translation TEXT NOT NULL,
                 book INTEGER NOT NULL,
                 name TEXT NOT NULL,
                 short TEXT NOT NULL,
                 PRIMARY KEY (translation, book)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS verses (
                 translation TEXT NOT NULL,
                 book INTEGER NOT NULL,
                 chapter INTEGER NOT NULL,
                 verse INTEGER NOT NULL,
                 text TEXT NOT NULL,
                 PRIMARY KEY (translation, book, chapter, verse)
             ) WITHOUT ROWID;
             CREATE VIRTUAL TABLE IF NOT EXISTS verses_fts USING fts5(
                 text, translation UNINDEXED, book UNINDEXED,
                 chapter UNINDEXED, verse UNINDEXED,
                 tokenize = 'unicode61 remove_diacritics 2'
             );",
        )
        .map_err(sql)?;
        db.pragma_update(None, "user_version", SCHEMA)
            .map_err(sql)?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The version a translation was installed with; `None`: not installed.
    pub fn installed(&self, abbrev: &str) -> Result<Option<(bool, String)>, String> {
        self.db()
            .query_row(
                "SELECT bundled, version FROM translations WHERE abbrev = ?1",
                [abbrev],
                |r| Ok((r.get::<_, bool>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(sql)
    }

    /// Adds a translation with this version, replacing one with the same
    /// abbreviation.
    pub fn add_version(&self, bible: &BibleText, version: &str) -> Result<(), String> {
        let t = &bible.translation;
        let mut db = self.db();
        let tx = db.transaction().map_err(sql)?;
        remove(&tx, &t.abbrev)?;
        tx.execute(
            "INSERT INTO translations (abbrev, name, language, bundled, rights, version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![t.abbrev, t.name, t.language, t.bundled, t.rights, version],
        )
        .map_err(sql)?;
        {
            let mut book = tx
                .prepare("INSERT OR REPLACE INTO books VALUES (?1, ?2, ?3, ?4)")
                .map_err(sql)?;
            let mut verse = tx
                .prepare("INSERT OR REPLACE INTO verses VALUES (?1, ?2, ?3, ?4, ?5)")
                .map_err(sql)?;
            let mut fts = tx
                .prepare("INSERT INTO verses_fts VALUES (?1, ?2, ?3, ?4, ?5)")
                .map_err(sql)?;
            for b in &bible.books {
                book.execute(params![t.abbrev, b.book, b.name, b.short])
                    .map_err(sql)?;
                for v in &b.verses {
                    verse
                        .execute(params![t.abbrev, b.book, v.chapter, v.verse, v.text])
                        .map_err(sql)?;
                    fts.execute(params![v.text, t.abbrev, b.book, v.chapter, v.verse])
                        .map_err(sql)?;
                }
            }
        }
        tx.commit().map_err(sql)
    }

    /// The names to show for a book in a translation: Dutch and English
    /// from ProBS's table ("Psalm" for a single psalm), others from the file.
    fn names(db: &Connection, t: &Translation, book: u8) -> Result<(String, String), String> {
        if book == 19 && matches!(t.language.as_str(), "nl" | "en") {
            return Ok(("Psalm".into(), "Ps".into()));
        }
        if let Some((name, short)) = books::names(book, &t.language) {
            return Ok((name.into(), short.into()));
        }
        let stored: Option<(String, String)> = db
            .query_row(
                "SELECT name, short FROM books WHERE translation = ?1 AND book = ?2",
                params![t.abbrev, book],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)?;
        let fallback = books::names(book, "en").unwrap_or(("", ""));
        Ok(match stored {
            Some((name, short)) if !name.is_empty() => {
                let short = if short.is_empty() {
                    name.clone()
                } else {
                    short
                };
                (name, short)
            }
            _ => (fallback.0.into(), fallback.1.into()),
        })
    }

    fn translation(db: &Connection, abbrev: &str) -> Result<Translation, String> {
        db.query_row(
            "SELECT abbrev, name, language, bundled, rights FROM translations
             WHERE abbrev = ?1 COLLATE NOCASE",
            [abbrev.trim()],
            |r| {
                Ok(Translation {
                    abbrev: r.get(0)?,
                    name: r.get(1)?,
                    language: r.get(2)?,
                    bundled: r.get(3)?,
                    rights: r.get(4)?,
                })
            },
        )
        .optional()
        .map_err(sql)?
        .ok_or_else(|| format!("no translation “{}”", abbrev.trim()))
    }

    /// Verses of a translation containing every word of `query` (word
    /// starts, accents and case ignored), in Bible order.
    pub fn search(
        &self,
        translation: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>, String> {
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let db = self.db();
        let t = Self::translation(&db, translation)?;
        let mut statement = db
            .prepare_cached(
                "SELECT book, chapter, verse, text FROM verses_fts
                 WHERE verses_fts MATCH ?1 AND translation = ?2
                 ORDER BY book, chapter, verse LIMIT ?3",
            )
            .map_err(sql)?;
        let rows = statement
            .query_map(
                params![
                    format!("text : ({})", terms.join(" ")),
                    t.abbrev,
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                |r| {
                    Ok((
                        r.get::<_, u8>(0)?,
                        r.get::<_, u16>(1)?,
                        r.get::<_, u16>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .map_err(sql)?;
        let mut hits = Vec::new();
        for row in rows {
            let (book, chapter, verse, text) = row.map_err(sql)?;
            let (name, _) = Self::names(&db, &t, book)?;
            hits.push(SearchHit {
                book,
                chapter,
                verse,
                text,
                reference: format!("{name} {chapter}:{verse}"),
            });
        }
        Ok(hits)
    }
}

/// Deletes a translation's rows inside a transaction.
fn remove(db: &Connection, abbrev: &str) -> Result<(), String> {
    for table in ["translations", "books", "verses", "verses_fts"] {
        let column = if table == "translations" {
            "abbrev"
        } else {
            "translation"
        };
        db.execute(
            &format!("DELETE FROM {table} WHERE {column} = ?1"),
            [abbrev],
        )
        .map_err(sql)?;
    }
    Ok(())
}

impl BibleLibrary for Bibles {
    fn translations(&self) -> Result<Vec<Translation>, String> {
        let db = self.db();
        // The church's own (imported) translations first.
        let mut statement = db
            .prepare_cached(
                "SELECT abbrev, name, language, bundled, rights FROM translations
                 ORDER BY bundled, name COLLATE NOCASE",
            )
            .map_err(sql)?;
        let rows = statement
            .query_map([], |r| {
                Ok(Translation {
                    abbrev: r.get(0)?,
                    name: r.get(1)?,
                    language: r.get(2)?,
                    bundled: r.get(3)?,
                    rights: r.get(4)?,
                })
            })
            .map_err(sql)?;
        rows.collect::<Result<_, _>>().map_err(sql)
    }

    fn passage(&self, translation: &str, wanted: &str) -> Result<Passage, String> {
        let parsed = reference::parse(wanted)?;
        let db = self.db();
        let t = Self::translation(&db, translation)?;
        let (book_name, book_short) = Self::names(&db, &t, parsed.book)?;
        let mut statement = db
            .prepare_cached(
                "SELECT chapter, verse, text FROM verses
                 WHERE translation = ?1 AND book = ?2
                   AND (chapter > ?3 OR (chapter = ?3 AND verse >= ?4))
                   AND (chapter < ?5 OR (chapter = ?5 AND verse <= ?6))
                 ORDER BY chapter, verse",
            )
            .map_err(sql)?;
        let mut verses: Vec<VerseText> = Vec::new();
        for span in &parsed.spans {
            let rows = statement
                .query_map(
                    params![
                        t.abbrev,
                        parsed.book,
                        span.from.0,
                        span.from.1.unwrap_or(0),
                        span.to.0,
                        span.to.1.unwrap_or(u16::MAX)
                    ],
                    |r| {
                        Ok(VerseText {
                            chapter: r.get(0)?,
                            verse: r.get(1)?,
                            text: r.get(2)?,
                        })
                    },
                )
                .map_err(sql)?;
            let before = verses.len();
            for row in rows {
                verses.push(row.map_err(sql)?);
                if verses.len() > MAX_VERSES {
                    return Err(format!(
                        "that is more than {MAX_VERSES} verses; choose a shorter passage"
                    ));
                }
            }
            if verses.len() == before {
                let place = match span.from {
                    (c, Some(v)) => format!("{book_name} {c}:{v}"),
                    (c, None) => format!("{book_name} {c}"),
                };
                return Err(format!("{place} is not in the {}", t.name));
            }
        }
        Ok(Passage {
            translation: t,
            book: parsed.book,
            book_name,
            book_short,
            spec: parsed.spec(),
            verses,
        })
    }

    fn add(&self, bible: &BibleText) -> Result<(), String> {
        if let Some((true, _)) = self.installed(&bible.translation.abbrev)? {
            return Err(format!(
                "“{}” is a bundled translation; choose another abbreviation",
                bible.translation.abbrev
            ));
        }
        let mut imported = bible.clone();
        imported.translation.bundled = false;
        self.add_version(&imported, "")
    }

    fn delete(&self, translation: &str) -> Result<(), String> {
        match self.installed(translation)? {
            None => Err(format!("no translation “{translation}”")),
            Some((true, _)) => Err("bundled translations stay installed".into()),
            Some((false, _)) => {
                let mut db = self.db();
                let tx = db.transaction().map_err(sql)?;
                remove(&tx, translation)?;
                tx.commit().map_err(sql)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use probs_core::bible::BookText;

    use super::*;

    pub(crate) fn sample(abbrev: &str, language: &str) -> BibleText {
        let verse = |chapter, verse, text: &str| VerseText {
            chapter,
            verse,
            text: text.into(),
        };
        BibleText {
            translation: Translation {
                abbrev: abbrev.into(),
                name: format!("{abbrev} Bible"),
                language: language.into(),
                bundled: false,
                rights: String::new(),
            },
            books: vec![
                BookText {
                    book: 19,
                    name: "Psalmen".into(),
                    short: "Ps".into(),
                    verses: vec![
                        verse(23, 1, "De Heer is mijn herder"),
                        verse(23, 2, "Hij doet mij neerliggen"),
                    ],
                },
                BookText {
                    book: 43,
                    name: "Jean".into(),
                    short: String::new(),
                    verses: vec![
                        verse(3, 15, "opdat een iegelijk"),
                        verse(3, 16, "Want alzo lief heeft God de wereld gehad"),
                        verse(3, 17, "Want God heeft Zijn Zoon niet gezonden"),
                        verse(4, 1, "Als dan de Heere verstond"),
                    ],
                },
            ],
        }
    }

    #[test]
    fn passages_search_names_and_translations() {
        let bibles = Bibles::in_memory().unwrap();
        bibles.add(&sample("SMP", "nl")).unwrap();
        bibles.add(&sample("FR", "fr")).unwrap();
        let p = bibles.passage("smp", "Joh 3:16-4:1").unwrap();
        assert_eq!(p.book_name, "Johannes", "Dutch names from the table");
        assert_eq!(p.verses.len(), 3);
        assert_eq!(p.spec, "JHN 3:16-4:1");
        assert_eq!(p.title(), "Johannes 3:16-4:1");
        assert_eq!(
            bibles.passage("SMP", "Ps 23").unwrap().title(),
            "Psalm 23:1-2"
        );
        assert_eq!(bibles.passage("FR", "Jn 3:16").unwrap().book_name, "Jean");
        let missing = bibles.passage("SMP", "Joh 5:1").unwrap_err();
        assert!(missing.contains("Johannes 5:1"), "{missing}");
        assert!(bibles.passage("NONE", "Joh 3:16").is_err());

        let hits = bibles.search("SMP", "god WERELD", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].reference, "Johannes 3:16");
        assert!(bibles.search("FR", "herder", 10).unwrap().len() == 1);
        assert!(bibles.search("SMP", "  ", 10).unwrap().is_empty());

        let names: Vec<_> = bibles
            .translations()
            .unwrap()
            .into_iter()
            .map(|t| t.abbrev)
            .collect();
        assert_eq!(names, ["FR", "SMP"]);
        bibles.delete("FR").unwrap();
        assert!(bibles.search("FR", "herder", 10).is_err());
        assert_eq!(bibles.translations().unwrap().len(), 1);
        // A bundled translation can be replaced by a new version but not
        // deleted or overwritten by an import.
        let mut bundled = sample("KJV", "en");
        bundled.translation.bundled = true;
        bibles.add_version(&bundled, "1").unwrap();
        assert_eq!(bibles.installed("KJV").unwrap(), Some((true, "1".into())));
        assert!(bibles.delete("KJV").is_err());
        assert!(bibles.add(&sample("KJV", "en")).is_err());
        assert_eq!(bibles.passage("KJV", "Ps 23:1").unwrap().book_name, "Psalm");
    }
}
