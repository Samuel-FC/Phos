//! What the app gives the API besides the engine (M6): this Mac's song and
//! Bible libraries, and later what the screens show (thumbnails, M6-03).

use std::sync::Arc;

use probs_api::{ApiHost, SongListing};
use probs_bible::Bibles;
use probs_core::bible::{BibleLibrary, Translation};
use probs_lyrics::Library;

#[derive(Debug)]
pub(crate) struct AppHost {
    pub songs: Option<Arc<Library>>,
    pub bibles: Option<Arc<Bibles>>,
}

impl ApiHost for AppHost {
    fn songs(&self, query: &str, limit: usize) -> Result<Vec<SongListing>, String> {
        let Some(library) = &self.songs else {
            return Err("the song library could not be opened".into());
        };
        Ok(library
            .search(query, limit)?
            .into_iter()
            .map(|s| SongListing {
                id: s.id,
                title: s.title,
                authors: s.authors,
            })
            .collect())
    }

    fn bibles(&self) -> Result<Vec<Translation>, String> {
        match &self.bibles {
            Some(bibles) => bibles.translations(),
            None => Ok(Vec::new()),
        }
    }
}
