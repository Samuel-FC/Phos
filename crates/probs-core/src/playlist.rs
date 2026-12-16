//! The project's song and Bible playlists (FB-13). An edit (add, remove,
//! move, arrangement) changes the project, so it is undone and saved with
//! it. A step (select, next, previous) selects the entry's song or passage
//! the way `lyrics.select_song` and `bible.select` do, and remembers the
//! entry, so Next Song goes on from it. Nothing changes on screen. A
//! passage entry may have its own translation; Bible Settings' translation
//! is for the others.

use crate::apply::{CommandError, Reply};
use crate::bible::{self, BibleLibrary, BibleLive};
use crate::command::{Command, Presenting, Ref};
use crate::ids::EntryId;
use crate::model::{PassageEntry, PlaylistKind, Project, SongEntry};
use crate::songs::{self, LyricsLive, SongLibrary};

/// Applies `playlist.add_*`, `.import`, `.remove`, `.move` and `.set_*` to
/// the project. Songs are looked up in `songs`; passages are read in the
/// translation in use (`bible`).
pub fn apply_edit(
    project: &mut Project,
    songs: &dyn SongLibrary,
    bibles: &dyn BibleLibrary,
    bible: &BibleLive,
    command: &Command,
) -> Result<Reply, CommandError> {
    let lists = &mut project.playlists;
    match command {
        Command::PlaylistAddSong { song, index } => {
            let song = songs::resolve_song(songs, song)?;
            let entry = SongEntry {
                id: EntryId::new(),
                song: song.id,
                title: song.title,
                arrangement: None,
            };
            let id = entry.id;
            insert(&mut lists.songs, *index, entry);
            Ok(Reply::created(id))
        }
        Command::PlaylistAddPassage { reference, index } => {
            let reference = reference.trim();
            if reference.is_empty() {
                return Err(CommandError::invalid("type a reference, e.g. Joh 3:16-20"));
            }
            let translation = bible::pick_translation(bibles, bible, None)?;
            let passage = bibles
                .passage(&translation, reference)
                .map_err(CommandError::invalid)?;
            let entry = PassageEntry {
                id: EntryId::new(),
                reference: passage.spec.clone(),
                title: passage.title(),
                translation: None,
            };
            let id = entry.id;
            insert(&mut lists.passages, *index, entry);
            Ok(Reply::created(id))
        }
        Command::PlaylistImport {
            list,
            items,
            replace,
        } => {
            let ids = match list {
                PlaylistKind::Songs => {
                    let mut entries = Vec::with_capacity(items.len());
                    for item in items {
                        let song = songs::resolve_song(songs, &Ref(item.clone()))?;
                        entries.push(SongEntry {
                            id: EntryId::new(),
                            song: song.id,
                            title: song.title,
                            arrangement: None,
                        });
                    }
                    if *replace {
                        lists.songs.clear();
                    }
                    let ids: Vec<EntryId> = entries.iter().map(|e| e.id).collect();
                    lists.songs.extend(entries);
                    ids
                }
                PlaylistKind::Passages => {
                    let translation = bible::pick_translation(bibles, bible, None)?;
                    let mut entries = Vec::with_capacity(items.len());
                    for item in items {
                        let reference = item.trim();
                        let passage = bibles
                            .passage(&translation, reference)
                            .map_err(|e| CommandError::invalid(format!("{reference:?}: {e}")))?;
                        entries.push(PassageEntry {
                            id: EntryId::new(),
                            reference: passage.spec.clone(),
                            title: passage.title(),
                            translation: None,
                        });
                    }
                    if *replace {
                        lists.passages.clear();
                    }
                    let ids: Vec<EntryId> = entries.iter().map(|e| e.id).collect();
                    lists.passages.extend(entries);
                    ids
                }
            };
            Ok(Reply {
                replies: ids.into_iter().map(Reply::created).collect(),
                ..Reply::default()
            })
        }
        Command::PlaylistRemove { entry } => {
            let before = lists.songs.len() + lists.passages.len();
            lists.songs.retain(|e| e.id != *entry);
            lists.passages.retain(|e| e.id != *entry);
            if lists.songs.len() + lists.passages.len() == before {
                return Err(not_found(*entry));
            }
            Ok(Reply::default())
        }
        Command::PlaylistMove { entry, index } => {
            if !move_to(&mut lists.songs, |e| e.id == *entry, *index)
                && !move_to(&mut lists.passages, |e| e.id == *entry, *index)
            {
                return Err(not_found(*entry));
            }
            Ok(Reply::default())
        }
        Command::PlaylistSetArrangement { entry, arrangement } => {
            let found = lists
                .songs
                .iter_mut()
                .find(|e| e.id == *entry)
                .ok_or_else(|| not_found(*entry))?;
            if let Some(name) = arrangement
                && let Ok(Some(song)) = songs.get(found.song)
                && song.arrangement_named(name).is_none()
            {
                return Err(CommandError::invalid(format!(
                    "{:?} has no arrangement {name:?}",
                    song.title
                )));
            }
            found.arrangement.clone_from(arrangement);
            Ok(Reply::default())
        }
        Command::PlaylistSetTranslation { entry, translation } => {
            let found = lists
                .passages
                .iter_mut()
                .find(|e| e.id == *entry)
                .ok_or_else(|| not_found(*entry))?;
            if let Some(abbrev) = translation {
                // It must read this passage, so a typo is caught now.
                bibles
                    .passage(abbrev, &found.reference)
                    .map_err(CommandError::invalid)?;
            }
            found.translation.clone_from(translation);
            Ok(Reply::default())
        }
        _ => Err(CommandError::invalid(format!(
            "{} is not a playlist edit",
            command.name()
        ))),
    }
}

/// Applies `playlist.select`, `.next` and `.previous`: selects the entry's
/// song (in its arrangement) or passage, and with `show` puts its first
/// slide on air. Returns what it put in front.
pub fn apply_step(
    project: &Project,
    songs: &dyn SongLibrary,
    bibles: &dyn BibleLibrary,
    lyrics: &mut LyricsLive,
    bible: &mut BibleLive,
    command: &Command,
    now_ms: u64,
) -> Result<(Reply, Presenting), CommandError> {
    let lists = &project.playlists;
    let show_first = matches!(
        command,
        Command::PlaylistNext { show: true, .. } | Command::PlaylistPrevious { show: true, .. }
    );
    let (kind, at) = match command {
        Command::PlaylistSelect { entry } => {
            if let Some(at) = lists.songs.iter().position(|e| e.id == *entry) {
                (PlaylistKind::Songs, at)
            } else if let Some(at) = lists.passages.iter().position(|e| e.id == *entry) {
                (PlaylistKind::Passages, at)
            } else {
                return Err(not_found(*entry));
            }
        }
        Command::PlaylistNext { list, .. } | Command::PlaylistPrevious { list, .. } => {
            let (count, current) = match list {
                PlaylistKind::Songs => (
                    lists.songs.len(),
                    lyrics
                        .entry
                        .and_then(|id| lists.songs.iter().position(|e| e.id == id)),
                ),
                PlaylistKind::Passages => (
                    lists.passages.len(),
                    bible
                        .entry
                        .and_then(|id| lists.passages.iter().position(|e| e.id == id)),
                ),
            };
            if count == 0 {
                return Err(CommandError::invalid("the playlist is empty"));
            }
            let forward = matches!(command, Command::PlaylistNext { .. });
            // At either end it stays put, like the slides do.
            let at = match (current, forward) {
                (None, true) => 0,
                (None, false) => count - 1,
                (Some(at), true) => (at + 1).min(count - 1),
                (Some(at), false) => at.saturating_sub(1),
            };
            // FB-46: ↓ at the last song keeps its slide on air.
            if show_first && current == Some(at) {
                let presenting = match list {
                    PlaylistKind::Songs => Presenting::Lyrics,
                    PlaylistKind::Passages => Presenting::Bible,
                };
                return Ok((Reply::default(), presenting));
            }
            (*list, at)
        }
        _ => {
            return Err(CommandError::invalid(format!(
                "{} is not a playlist step",
                command.name()
            )));
        }
    };
    match kind {
        PlaylistKind::Songs => {
            let entry = &lists.songs[at];
            let select = |song: Ref| Command::LyricsSelectSong { song };
            // Not under its id on this Mac: by its title.
            if songs::apply_songs(songs, lyrics, &select(Ref::from(entry.song)), now_ms).is_err() {
                songs::apply_songs(
                    songs,
                    lyrics,
                    &select(Ref::from(entry.title.as_str())),
                    now_ms,
                )
                .map_err(|_| {
                    CommandError::invalid(format!(
                        "{:?} is not in this Mac's song library",
                        entry.title
                    ))
                })?;
            }
            if entry.arrangement.is_some() {
                // An arrangement the song no longer has leaves its own.
                let _ = songs::apply_songs(
                    songs,
                    lyrics,
                    &Command::LyricsSetArrangement {
                        arrangement: entry.arrangement.clone(),
                    },
                    now_ms,
                );
            }
            lyrics.entry = Some(entry.id);
            if show_first {
                songs::apply_songs(
                    songs,
                    lyrics,
                    &Command::LyricsShowSlide {
                        song: None,
                        position: 0,
                    },
                    now_ms,
                )?;
            }
            Ok((Reply::default(), Presenting::Lyrics))
        }
        PlaylistKind::Passages => {
            let entry = &lists.passages[at];
            match &entry.translation {
                Some(own) => bible.select_own(bibles, &entry.reference, own)?,
                None => {
                    bible::apply_bible(
                        bibles,
                        bible,
                        &Command::BibleSelect {
                            reference: entry.reference.clone(),
                            translation: None,
                        },
                        now_ms,
                    )?;
                }
            }
            bible.entry = Some(entry.id);
            if show_first {
                bible::apply_bible(
                    bibles,
                    bible,
                    &Command::BibleShowSlide { position: 0 },
                    now_ms,
                )?;
            }
            Ok((Reply::default(), Presenting::Bible))
        }
    }
}

/// After an edit, undo or redo: the selected passage follows its entry's
/// translation (its own, or Bible Settings' again), and so do its verses
/// on screen. Nothing happens when they already match.
pub fn resync(project: &Project, bibles: &dyn BibleLibrary, bible: &mut BibleLive, now_ms: u64) {
    let Some(id) = bible.entry else {
        return;
    };
    let Some(entry) = project.playlists.passages.iter().find(|e| e.id == id) else {
        return;
    };
    let Some(selected) = &bible.selected else {
        return;
    };
    let own = entry.translation.is_some();
    let wanted = match &entry.translation {
        Some(own) => own.clone(),
        None => match bible::pick_translation(bibles, bible, None) {
            Ok(t) => t,
            Err(_) => return,
        },
    };
    if selected.translation.abbrev == wanted && bible.own == own {
        return;
    }
    if let Ok(passage) = bibles.passage(&wanted, &entry.reference) {
        bible.replace_selected(passage, own, now_ms);
    }
}

fn insert<T>(list: &mut Vec<T>, index: Option<usize>, entry: T) {
    let at = index.unwrap_or(list.len()).min(list.len());
    list.insert(at, entry);
}

/// Moves the entry `is` finds to `index`; false when there is none.
fn move_to<T>(list: &mut Vec<T>, is: impl Fn(&T) -> bool, index: usize) -> bool {
    let Some(from) = list.iter().position(is) else {
        return false;
    };
    let entry = list.remove(from);
    list.insert(index.min(list.len()), entry);
    true
}

fn not_found(entry: EntryId) -> CommandError {
    CommandError::NotFound {
        kind: "playlist entry".into(),
        reference: entry.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bible::{BibleText, Passage, Translation, VerseText};
    use crate::songs::{Arrangement, MemoryLibrary, Section, Song};

    #[derive(Debug)]
    struct OneBible;

    impl BibleLibrary for OneBible {
        fn translations(&self) -> Result<Vec<Translation>, String> {
            Ok(["SV", "KJV", "NBV"]
                .map(|abbrev| Translation {
                    abbrev: abbrev.into(),
                    name: abbrev.into(),
                    ..Translation::default()
                })
                .into())
        }

        fn passage(&self, translation: &str, reference: &str) -> Result<Passage, String> {
            if !matches!(reference, "Joh 3:16-17" | "JHN 3:16-17") {
                return Err(format!("unknown {reference}"));
            }
            if !matches!(translation, "SV" | "KJV" | "NBV") {
                return Err(format!("no translation {translation}"));
            }
            Ok(Passage {
                translation: Translation {
                    abbrev: translation.into(),
                    ..Translation::default()
                },
                book: 43,
                book_name: "Johannes".into(),
                book_short: "Joh".into(),
                spec: "JHN 3:16-17".into(),
                verses: [16, 17]
                    .map(|verse| VerseText {
                        chapter: 3,
                        verse,
                        text: format!("verse {verse}"),
                    })
                    .into(),
            })
        }

        fn add(&self, _: &BibleText) -> Result<(), String> {
            Ok(())
        }

        fn delete(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    fn song(title: &str) -> Song {
        Song {
            title: title.into(),
            sections: vec![
                Section {
                    label: "Verse".into(),
                    color: None,
                    slides: vec!["v".into()],
                },
                Section {
                    label: "Chorus".into(),
                    color: None,
                    slides: vec!["c".into()],
                },
            ],
            arrangements: vec![Arrangement {
                name: "Short".into(),
                sections: vec!["Chorus".into()],
            }],
            ..Song::default()
        }
    }

    struct Service {
        project: Project,
        songs: MemoryLibrary,
        lyrics: LyricsLive,
        bible: BibleLive,
    }

    impl Service {
        fn new(titles: &[&str]) -> Self {
            let songs = MemoryLibrary::default();
            for title in titles {
                songs.put(&song(title)).unwrap();
            }
            Self {
                project: Project::default(),
                songs,
                lyrics: LyricsLive::default(),
                bible: BibleLive::default(),
            }
        }

        fn edit(&mut self, json: &str) -> Result<Reply, CommandError> {
            let command: Command = serde_json::from_str(json).unwrap();
            apply_edit(
                &mut self.project,
                &self.songs,
                &OneBible,
                &self.bible,
                &command,
            )
        }

        fn add(&mut self, json: &str) -> EntryId {
            self.edit(json).unwrap().created.unwrap().parse().unwrap()
        }

        fn step(&mut self, json: &str) -> Result<Presenting, CommandError> {
            let command: Command = serde_json::from_str(json).unwrap();
            apply_step(
                &self.project,
                &self.songs,
                &OneBible,
                &mut self.lyrics,
                &mut self.bible,
                &command,
                0,
            )
            .map(|(_, presenting)| presenting)
        }

        fn songs(&self) -> Vec<&str> {
            self.project
                .playlists
                .songs
                .iter()
                .map(|e| e.title.as_str())
                .collect()
        }

        fn selected(&self) -> Option<&str> {
            self.lyrics.selected.as_ref().map(|s| s.song.title.as_str())
        }
    }

    #[test]
    fn songs_are_added_moved_and_removed_without_touching_the_library() {
        let mut s = Service::new(&["Opening", "Closing", "Offering"]);
        s.add(r#"{"type":"playlist.add_song","song":"Opening"}"#);
        let closing = s.add(r#"{"type":"playlist.add_song","song":"closing"}"#);
        s.add(r#"{"type":"playlist.add_song","song":"Offering","index":1}"#);
        assert_eq!(s.songs(), ["Opening", "Offering", "Closing"]);
        assert!(
            s.edit(r#"{"type":"playlist.add_song","song":"Nope"}"#)
                .is_err()
        );

        s.edit(&format!(
            r#"{{"type":"playlist.move","entry":"{closing}","index":0}}"#
        ))
        .unwrap();
        assert_eq!(s.songs(), ["Closing", "Opening", "Offering"]);
        s.edit(&format!(
            r#"{{"type":"playlist.remove","entry":"{closing}"}}"#
        ))
        .unwrap();
        assert_eq!(s.songs(), ["Opening", "Offering"]);
        assert_eq!(
            s.songs.titled("Closing").unwrap().len(),
            1,
            "still in the library"
        );
        assert!(
            s.edit(&format!(
                r#"{{"type":"playlist.remove","entry":"{closing}"}}"#
            ))
            .is_err()
        );
    }

    #[test]
    fn next_song_selects_only_and_stays_at_the_ends() {
        let mut s = Service::new(&["One", "Two", "Three"]);
        for title in ["One", "Two", "Three"] {
            s.add(&format!(
                r#"{{"type":"playlist.add_song","song":"{title}"}}"#
            ));
        }
        let next = r#"{"type":"playlist.next"}"#;
        assert_eq!(s.step(next).unwrap(), Presenting::Lyrics);
        assert_eq!(s.selected(), Some("One"), "the first when none is selected");
        s.step(next).unwrap();
        s.step(next).unwrap();
        assert_eq!(s.selected(), Some("Three"));
        s.step(next).unwrap();
        assert_eq!(s.selected(), Some("Three"), "stays at the end");
        s.step(r#"{"type":"playlist.previous","list":"songs"}"#)
            .unwrap();
        assert_eq!(s.selected(), Some("Two"));
        assert!(s.lyrics.shown.is_none(), "nothing went on air");

        let one = s.project.playlists.songs[0].id;
        s.step(&format!(r#"{{"type":"playlist.select","entry":"{one}"}}"#))
            .unwrap();
        assert_eq!((s.selected(), s.lyrics.entry), (Some("One"), Some(one)));
    }

    /// FB-46: ↓ and ↑ go to the next or previous song with its first slide
    /// on air; at the end the slide on air stays.
    #[test]
    fn down_shows_the_next_songs_first_slide() {
        let mut s = Service::new(&["One", "Two"]);
        for title in ["One", "Two"] {
            s.add(&format!(
                r#"{{"type":"playlist.add_song","song":"{title}"}}"#
            ));
        }
        let down = r#"{"type":"playlist.next","show":true}"#;
        let shown = |s: &Service| {
            s.lyrics
                .shown
                .as_ref()
                .map(|shown| (shown.song.title.clone(), shown.position, s.lyrics.on_air))
        };
        s.step(down).unwrap();
        assert_eq!(shown(&s), Some(("One".into(), 0, true)));
        s.lyrics.shown.as_mut().unwrap().position = 1;
        s.step(down).unwrap();
        assert_eq!(shown(&s), Some(("Two".into(), 0, true)));
        s.lyrics.shown.as_mut().unwrap().position = 1;
        s.step(down).unwrap();
        assert_eq!(shown(&s), Some(("Two".into(), 1, true)), "stays at the end");
        s.step(r#"{"type":"playlist.previous","show":true}"#)
            .unwrap();
        assert_eq!(shown(&s), Some(("One".into(), 0, true)));

        // Bible passages the same way.
        s.add(r#"{"type":"playlist.add_passage","reference":"Joh 3:16-17"}"#);
        let presenting = s
            .step(r#"{"type":"playlist.next","list":"passages","show":true}"#)
            .unwrap();
        assert_eq!(presenting, Presenting::Bible);
        assert!(s.bible.on_air && s.bible.shown.is_some());
    }

    #[test]
    fn an_entry_keeps_its_arrangement_and_finds_its_song_by_title() {
        let mut s = Service::new(&["Hymn"]);
        let hymn = s.add(r#"{"type":"playlist.add_song","song":"Hymn"}"#);
        let set = |name: &str| {
            format!(
                r#"{{"type":"playlist.set_arrangement","entry":"{hymn}","arrangement":"{name}"}}"#
            )
        };
        assert!(s.edit(&set("Long")).is_err(), "no such arrangement");
        s.edit(&set("Short")).unwrap();
        s.step(r#"{"type":"playlist.next"}"#).unwrap();
        let selected = s.lyrics.selected.as_ref().unwrap();
        assert_eq!(selected.arrangement.as_deref(), Some("Short"));

        // On another Mac the song has another id: found by its title.
        let other = MemoryLibrary::default();
        other.put(&song("Hymn")).unwrap();
        s.songs = other;
        s.lyrics = LyricsLive::default();
        s.step(r#"{"type":"playlist.next"}"#).unwrap();
        assert_eq!(s.selected(), Some("Hymn"));
        s.songs = MemoryLibrary::default();
        s.lyrics = LyricsLive::default();
        assert!(s.step(r#"{"type":"playlist.next"}"#).is_err(), "missing");
    }

    #[test]
    fn passages_are_kept_language_neutral_and_selected() {
        let mut s = Service::new(&[]);
        let john = s.add(r#"{"type":"playlist.add_passage","reference":"Joh 3:16-17"}"#);
        let entry = &s.project.playlists.passages[0];
        assert_eq!(
            (entry.reference.as_str(), entry.title.as_str()),
            ("JHN 3:16-17", "Johannes 3:16-17")
        );
        assert!(
            s.edit(r#"{"type":"playlist.add_passage","reference":"Nope 1"}"#)
                .is_err()
        );
        assert!(
            s.step(r#"{"type":"playlist.next"}"#).is_err(),
            "the song playlist is empty"
        );
        let presenting = s
            .step(r#"{"type":"playlist.next","list":"passages"}"#)
            .unwrap();
        assert_eq!(presenting, Presenting::Bible);
        assert_eq!(s.bible.entry, Some(john));
        assert_eq!(s.bible.selected.as_ref().unwrap().verses.len(), 2);
        assert!(s.bible.shown.is_none(), "nothing went on air");
    }

    #[test]
    fn a_passage_can_keep_its_own_translation() {
        let bible = |s: &mut Service, json: &str| {
            let command: Command = serde_json::from_str(json).unwrap();
            bible::apply_bible(&OneBible, &mut s.bible, &command, 0).unwrap();
        };
        let reads = |s: &Service| {
            (
                s.bible
                    .selected
                    .as_ref()
                    .unwrap()
                    .translation
                    .abbrev
                    .clone(),
                s.bible
                    .shown
                    .as_ref()
                    .map(|v| v.passage.translation.abbrev.clone()),
            )
        };
        let mut s = Service::new(&[]);
        let john = s.add(r#"{"type":"playlist.add_passage","reference":"Joh 3:16-17"}"#);
        let other = s.add(r#"{"type":"playlist.add_passage","reference":"Joh 3:16-17"}"#);
        let set = |translation: &str| {
            format!(
                r#"{{"type":"playlist.set_translation","entry":"{john}","translation":{translation}}}"#
            )
        };
        let select = |entry: EntryId| format!(r#"{{"type":"playlist.select","entry":"{entry}"}}"#);
        assert!(s.edit(&set(r#""XYZ""#)).is_err(), "no such translation");
        s.edit(&set(r#""KJV""#)).unwrap();

        // Read in its own translation; Bible Settings' stays SV.
        bible(
            &mut s,
            r#"{"type":"bible.set_translation","translation":"SV"}"#,
        );
        s.step(&select(john)).unwrap();
        assert_eq!(reads(&s), ("KJV".into(), None));
        assert_eq!(s.bible.translation.as_deref(), Some("SV"));

        // On air, then Bible Settings switches: it keeps KJV, the other
        // passage follows.
        bible(&mut s, r#"{"type":"bible.show_slide","position":0}"#);
        bible(
            &mut s,
            r#"{"type":"bible.set_translation","translation":"NBV"}"#,
        );
        assert_eq!(reads(&s), ("KJV".into(), Some("KJV".into())));
        s.step(&select(other)).unwrap();
        assert_eq!(reads(&s), ("NBV".into(), Some("KJV".into())));
        assert!(!s.bible.own);

        // Dropping its own translation brings it, and its verses on air,
        // back to Bible Settings'.
        s.step(&select(john)).unwrap();
        s.edit(&set("null")).unwrap();
        resync(&s.project, &OneBible, &mut s.bible, 0);
        assert_eq!(reads(&s), ("NBV".into(), Some("NBV".into())));
        assert!(!s.bible.own);
    }

    /// FB-49: a Voordienst setlist or a sermon's references fill a playlist
    /// at once, in place of what it held or at the end; one unknown item
    /// changes nothing.
    #[test]
    fn a_playlist_is_imported_at_once() {
        let mut s = Service::new(&["Opening", "Closing", "Offering"]);
        s.add(r#"{"type":"playlist.add_song","song":"Offering"}"#);
        let reply = s
            .edit(r#"{"type":"playlist.import","items":["closing","Opening"],"replace":true}"#)
            .unwrap();
        assert_eq!(reply.replies.len(), 2);
        assert_eq!(s.songs(), ["Closing", "Opening"]);
        s.edit(r#"{"type":"playlist.import","items":["Offering"]}"#)
            .unwrap();
        assert_eq!(s.songs(), ["Closing", "Opening", "Offering"]);
        assert!(
            s.edit(r#"{"type":"playlist.import","items":["Opening","Unknown"],"replace":true}"#)
                .is_err()
        );
        assert_eq!(s.songs(), ["Closing", "Opening", "Offering"], "unchanged");

        s.add(r#"{"type":"playlist.add_passage","reference":"Joh 3:16-17"}"#);
        s.edit(
            r#"{"type":"playlist.import","list":"passages","items":["JHN 3:16-17","Joh 3:16-17"],"replace":true}"#,
        )
        .unwrap();
        let passages = &s.project.playlists.passages;
        assert_eq!(passages.len(), 2);
        assert_eq!(passages[0].reference, "JHN 3:16-17");
        assert_eq!(passages[1].title, "Johannes 3:16-17");
        assert!(
            s.edit(r#"{"type":"playlist.import","list":"passages","items":["Nope 1"]}"#)
                .is_err()
        );
        assert_eq!(s.project.playlists.passages.len(), 2, "unchanged");
        assert_eq!(s.songs().len(), 3, "the song playlist is left alone");
    }
}
