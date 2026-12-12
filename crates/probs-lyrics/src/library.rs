//! The song library (M4-01): one SQLite file per Mac, with an FTS5 index
//! over titles, authors and lyrics for instant search.
//!
//! Each song is stored whole as JSON next to its search entry. The engine
//! writes through [`SongLibrary`]; the UI searches the same [`Library`].

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use probs_core::ids::SongId;
use probs_core::songs::{Song, SongLibrary};
use rusqlite::{Connection, OptionalExtension, params};

/// The schema version in `PRAGMA user_version`.
const SCHEMA: i64 = 1;

/// A song in a search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SongSummary {
    pub id: SongId,
    pub title: String,
    pub authors: String,
}

#[derive(Debug)]
pub struct Library {
    db: Mutex<Connection>,
}

impl Library {
    /// Opens (or creates) the library file.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let db = Connection::open(path).map_err(|e| e.to_string())?;
        // Readers never wait for the writer.
        db.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        Self::with(db)
    }

    /// A library that lives only as long as this value (tests).
    pub fn in_memory() -> Result<Self, String> {
        Self::with(Connection::open_in_memory().map_err(|e| e.to_string())?)
    }

    fn with(db: Connection) -> Result<Self, String> {
        let version: i64 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version > SCHEMA {
            return Err(format!(
                "the song library was made by a newer ProBS (schema {version})"
            ));
        }
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS songs (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 data TEXT NOT NULL
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS songs_fts USING fts5(
                 id UNINDEXED, title, authors, lyrics,
                 tokenize = 'unicode61 remove_diacritics 2'
             );",
        )
        .map_err(|e| e.to_string())?;
        db.pragma_update(None, "user_version", SCHEMA)
            .map_err(|e| e.to_string())?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn count(&self) -> Result<usize, String> {
        self.db()
            .query_row("SELECT count(*) FROM songs", [], |r| r.get::<_, i64>(0))
            .map(|n| usize::try_from(n).unwrap_or(0))
            .map_err(|e| e.to_string())
    }

    /// Songs matching every word of `query` (word starts, accents and case
    /// ignored), best first: a title match counts most. An empty query
    /// lists every song by title.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SongSummary>, String> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let db = self.db();
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
            .collect();
        let rows = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Result<Vec<SongSummary>, String> {
            let mut statement = db.prepare_cached(sql).map_err(|e| e.to_string())?;
            let found = statement
                .query_map(args, |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for row in found {
                let (id, title, authors) = row.map_err(|e| e.to_string())?;
                if let Ok(id) = id.parse() {
                    out.push(SongSummary { id, title, authors });
                }
            }
            Ok(out)
        };
        if terms.is_empty() {
            // SQLite folds only ASCII case, so sort here: "Één" by "E".
            let mut all = rows("SELECT id, title, authors FROM songs_fts", &[])?;
            all.sort_by_cached_key(|s| fold(&s.title));
            all.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            Ok(all)
        } else {
            rows(
                "SELECT id, title, authors FROM songs_fts WHERE songs_fts MATCH ?1
                 ORDER BY bm25(songs_fts, 0.0, 10.0, 3.0, 1.0) LIMIT ?2",
                &[&terms.join(" "), &limit],
            )
        }
    }
}

/// A sort key: lower case, common Latin accents removed.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

impl SongLibrary for Library {
    fn get(&self, id: SongId) -> Result<Option<Song>, String> {
        let data: Option<String> = self
            .db()
            .query_row(
                "SELECT data FROM songs WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        data.map(|d| serde_json::from_str(&d).map_err(|e| e.to_string()))
            .transpose()
    }

    fn titled(&self, title: &str) -> Result<Vec<SongId>, String> {
        let db = self.db();
        let mut statement = db
            .prepare_cached("SELECT id FROM songs WHERE trim(title) = ?1 COLLATE NOCASE")
            .map_err(|e| e.to_string())?;
        let ids = statement
            .query_map([title.trim()], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for id in ids {
            if let Ok(id) = id.map_err(|e| e.to_string())?.parse() {
                out.push(id);
            }
        }
        Ok(out)
    }

    fn put(&self, song: &Song) -> Result<(), String> {
        let data = serde_json::to_string(song).map_err(|e| e.to_string())?;
        let id = song.id.to_string();
        let mut db = self.db();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO songs (id, title, data) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title, data = excluded.data",
            params![id, song.title, data],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM songs_fts WHERE id = ?1", [&id])
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO songs_fts (id, title, authors, lyrics) VALUES (?1, ?2, ?3, ?4)",
            params![id, song.title, song.authors, song.lyrics()],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    fn delete(&self, id: SongId) -> Result<bool, String> {
        let id = id.to_string();
        let mut db = self.db();
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let gone = tx
            .execute("DELETE FROM songs WHERE id = ?1", [&id])
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM songs_fts WHERE id = ?1", [&id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(gone > 0)
    }
}

#[cfg(test)]
mod tests {
    use probs_core::songs::Section;

    use super::*;

    fn song(title: &str, authors: &str, lyrics: &str) -> Song {
        Song {
            title: title.into(),
            authors: authors.into(),
            sections: vec![Section {
                label: "Verse 1".into(),
                color: None,
                slides: vec![lyrics.into()],
            }],
            ..Song::default()
        }
    }

    fn titles(found: &[SongSummary]) -> Vec<&str> {
        found.iter().map(|s| s.title.as_str()).collect()
    }

    #[test]
    fn stores_searches_and_survives_reopening() {
        let dir = std::env::temp_dir().join(format!("probs-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("Songs.sqlite");
        let morning = song(
            "Morning Has Come",
            "Ann Writer",
            "Light on the hills\nbirds sing",
        );
        {
            let library = Library::open(&path).unwrap();
            library.put(&morning).unwrap();
            library
                .put(&song("Evening Hymn", "Bob Maker", "The day is over"))
                .unwrap();
            library
                .put(&song(
                    "Één Lied",
                    "Céline",
                    "Zing een nieuw lied voor de Heer",
                ))
                .unwrap();
        }
        let library = Library::open(&path).unwrap();
        assert_eq!(library.count().unwrap(), 3);
        assert_eq!(library.get(morning.id).unwrap(), Some(morning.clone()));

        // Word starts, any field, accents and case ignored.
        assert_eq!(
            titles(&library.search("morn", 10).unwrap()),
            ["Morning Has Come"]
        );
        assert_eq!(
            titles(&library.search("hills bir", 10).unwrap()),
            ["Morning Has Come"]
        );
        assert_eq!(
            titles(&library.search("maker", 10).unwrap()),
            ["Evening Hymn"]
        );
        assert_eq!(titles(&library.search("een", 10).unwrap()), ["Één Lied"]);
        assert_eq!(titles(&library.search("celine", 10).unwrap()), ["Één Lied"]);
        assert!(library.search("\"quote) OR (", 10).unwrap().is_empty());
        assert_eq!(
            titles(&library.search("", 10).unwrap()),
            ["Één Lied", "Evening Hymn", "Morning Has Come"],
            "by title, accents folded"
        );

        // A title match ranks above a lyrics match.
        library.put(&song("Hills", "", "nothing else")).unwrap();
        assert_eq!(titles(&library.search("hills", 10).unwrap())[0], "Hills");

        // Updating replaces the search entry; deleting removes it.
        let mut changed = morning.clone();
        changed.title = "Dawn".into();
        library.put(&changed).unwrap();
        assert!(library.search("morning", 10).unwrap().is_empty());
        assert_eq!(library.titled(" dawn ").unwrap(), [morning.id]);
        assert!(library.delete(morning.id).unwrap());
        assert!(!library.delete(morning.id).unwrap());
        assert!(library.search("dawn", 10).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
