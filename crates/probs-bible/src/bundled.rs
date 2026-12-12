//! The public-domain translations shipped with ProBS (M5-03): the
//! Statenvertaling, the King James Version and the World English Bible.
//! Sources and licences: `bibles/README.md`.

use probs_core::bible::BibleLibrary as _;

use crate::{Bibles, tsv};

/// The bundled files, in the order they are installed.
pub const BUNDLED: [&str; 3] = [
    include_str!("../bibles/sv.tsv"),
    include_str!("../bibles/kjv.tsv"),
    include_str!("../bibles/web.tsv"),
];

/// Installs bundled translations that are missing or older than the ones
/// shipped. A translation the church imported under the same abbreviation
/// is left alone. Returns the abbreviations installed.
pub fn install(bibles: &Bibles) -> Result<Vec<String>, String> {
    let mut installed = Vec::new();
    for source in BUNDLED {
        let (translation, version) = tsv::header(source)?;
        match bibles.installed(&translation.abbrev)? {
            Some((true, have)) if have == version => continue,
            Some((false, _)) => continue,
            _ => {}
        }
        let mut bible = tsv::read(source)?;
        bible.translation.bundled = true;
        bibles.add_version(&bible, &version)?;
        installed.push(translation.abbrev);
    }
    // The library must answer for what it installed.
    let _ = bibles.translations()?;
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn bundled_translations_install_once_and_read_back() {
        let bibles = Bibles::in_memory().unwrap();
        let started = Instant::now();
        assert_eq!(install(&bibles).unwrap(), ["SV", "KJV", "WEB"]);
        eprintln!("installed in {:?}", started.elapsed());
        assert!(install(&bibles).unwrap().is_empty(), "already installed");
        let john = bibles.passage("SV", "Joh 3:16").unwrap();
        assert_eq!(john.title(), "Johannes 3:16");
        assert!(
            john.verses[0]
                .text
                .starts_with("Want alzo lief heeft God de wereld")
        );
        let kjv = bibles.passage("KJV", "Ps 23:1").unwrap();
        assert_eq!(
            kjv.verses[0].text,
            "The LORD is my shepherd; I shall not want."
        );
        let web = bibles.passage("WEB", "1 Kor 13:4-7").unwrap();
        assert_eq!(web.title(), "1 Corinthians 13:4-7");
        assert_eq!(web.verses.len(), 4);
        let hits = bibles.search("SV", "eniggeboren zoon", 50).unwrap();
        assert!(hits.iter().any(|h| h.reference == "Johannes 3:16"));
        let names: Vec<_> = bibles
            .translations()
            .unwrap()
            .into_iter()
            .map(|t| (t.abbrev, t.bundled))
            .collect();
        assert_eq!(
            names,
            [
                ("KJV".into(), true),
                ("SV".into(), true),
                ("WEB".into(), true)
            ]
        );
    }
}
