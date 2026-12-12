//! The 66 books of the Protestant canon: their codes and their Dutch and
//! English names. References in either language find them, and passages in
//! Dutch or English translations are named from here, so every translation
//! names its books the same way (Dutch as in the HSV and Statenvertaling).

/// A book of the Bible.
#[derive(Debug)]
pub struct Book {
    /// USFM code ("JHN"); also the book in a reference's `spec`.
    pub usfm: &'static str,
    /// OSIS id ("John").
    pub osis: &'static str,
    pub en: &'static str,
    pub en_short: &'static str,
    pub nl: &'static str,
    pub nl_short: &'static str,
    /// Other names and abbreviations a reference may use.
    pub aliases: &'static [&'static str],
}

macro_rules! books {
    ($( $usfm:literal $osis:literal $en:literal $en_short:literal $nl:literal $nl_short:literal [$($alias:literal),*] ;)*) => {
        &[$(Book { usfm: $usfm, osis: $osis, en: $en, en_short: $en_short, nl: $nl, nl_short: $nl_short, aliases: &[$($alias),*] }),*]
    };
}

/// In canon order: `BOOKS[0]` is Genesis (book 1).
pub static BOOKS: &[Book] = books! {
    "GEN" "Gen" "Genesis" "Gen" "Genesis" "Gen" [];
    "EXO" "Exod" "Exodus" "Exod" "Exodus" "Ex" ["Exo"];
    "LEV" "Lev" "Leviticus" "Lev" "Leviticus" "Lev" [];
    "NUM" "Num" "Numbers" "Num" "Numeri" "Num" [];
    "DEU" "Deut" "Deuteronomy" "Deut" "Deuteronomium" "Deut" ["Dt"];
    "JOS" "Josh" "Joshua" "Josh" "Jozua" "Joz" [];
    "JDG" "Judg" "Judges" "Judg" "Richteren" "Richt" ["Rechters", "Ri"];
    "RUT" "Ruth" "Ruth" "Ruth" "Ruth" "Ruth" [];
    "1SA" "1Sam" "1 Samuel" "1 Sam" "1 Samuël" "1 Sam" [];
    "2SA" "2Sam" "2 Samuel" "2 Sam" "2 Samuël" "2 Sam" [];
    "1KI" "1Kgs" "1 Kings" "1 Kgs" "1 Koningen" "1 Kon" [];
    "2KI" "2Kgs" "2 Kings" "2 Kgs" "2 Koningen" "2 Kon" [];
    "1CH" "1Chr" "1 Chronicles" "1 Chr" "1 Kronieken" "1 Kron" [];
    "2CH" "2Chr" "2 Chronicles" "2 Chr" "2 Kronieken" "2 Kron" [];
    "EZR" "Ezra" "Ezra" "Ezra" "Ezra" "Ezra" [];
    "NEH" "Neh" "Nehemiah" "Neh" "Nehemia" "Neh" [];
    "EST" "Esth" "Esther" "Esth" "Esther" "Est" ["Ester"];
    "JOB" "Job" "Job" "Job" "Job" "Job" [];
    "PSA" "Ps" "Psalms" "Ps" "Psalmen" "Ps" ["Psalm", "Psa", "Pss"];
    "PRO" "Prov" "Proverbs" "Prov" "Spreuken" "Spr" [];
    "ECC" "Eccl" "Ecclesiastes" "Eccl" "Prediker" "Pred" ["Qoheleth", "Koheleth"];
    "SNG" "Song" "Song of Songs" "Song" "Hooglied" "Hoogl" ["Song of Solomon", "Canticles"];
    "ISA" "Isa" "Isaiah" "Isa" "Jesaja" "Jes" [];
    "JER" "Jer" "Jeremiah" "Jer" "Jeremia" "Jer" [];
    "LAM" "Lam" "Lamentations" "Lam" "Klaagliederen" "Klaagl" [];
    "EZK" "Ezek" "Ezekiel" "Ezek" "Ezechiël" "Ez" ["Ezech"];
    "DAN" "Dan" "Daniel" "Dan" "Daniël" "Dan" [];
    "HOS" "Hos" "Hosea" "Hos" "Hosea" "Hos" [];
    "JOL" "Joel" "Joel" "Joel" "Joël" "Joël" [];
    "AMO" "Amos" "Amos" "Amos" "Amos" "Am" [];
    "OBA" "Obad" "Obadiah" "Obad" "Obadja" "Ob" [];
    "JON" "Jonah" "Jonah" "Jonah" "Jona" "Jona" [];
    "MIC" "Mic" "Micah" "Mic" "Micha" "Mi" [];
    "NAM" "Nah" "Nahum" "Nah" "Nahum" "Nah" [];
    "HAB" "Hab" "Habakkuk" "Hab" "Habakuk" "Hab" [];
    "ZEP" "Zeph" "Zephaniah" "Zeph" "Sefanja" "Sef" ["Zefanja", "Zef"];
    "HAG" "Hag" "Haggai" "Hag" "Haggai" "Hag" [];
    "ZEC" "Zech" "Zechariah" "Zech" "Zacharia" "Zach" [];
    "MAL" "Mal" "Malachi" "Mal" "Maleachi" "Mal" [];
    "MAT" "Matt" "Matthew" "Matt" "Mattheüs" "Matt" ["Matteüs", "Mt"];
    "MRK" "Mark" "Mark" "Mark" "Markus" "Mark" ["Marcus", "Mk", "Mc", "Mr"];
    "LUK" "Luke" "Luke" "Luke" "Lukas" "Luk" ["Lucas", "Lk", "Lc", "Lu"];
    "JHN" "John" "John" "John" "Johannes" "Joh" ["Jn", "Jhn"];
    "ACT" "Acts" "Acts" "Acts" "Handelingen" "Hand" ["Handelingen der apostelen", "Ac"];
    "ROM" "Rom" "Romans" "Rom" "Romeinen" "Rom" ["Rm", "Ro"];
    "1CO" "1Cor" "1 Corinthians" "1 Cor" "1 Korinthe" "1 Kor" ["1 Korintiërs", "1 Korinthiërs"];
    "2CO" "2Cor" "2 Corinthians" "2 Cor" "2 Korinthe" "2 Kor" ["2 Korintiërs", "2 Korinthiërs"];
    "GAL" "Gal" "Galatians" "Gal" "Galaten" "Gal" [];
    "EPH" "Eph" "Ephesians" "Eph" "Efeze" "Ef" ["Efeziërs"];
    "PHP" "Phil" "Philippians" "Phil" "Filippenzen" "Fil" ["Php", "Flp"];
    "COL" "Col" "Colossians" "Col" "Kolossenzen" "Kol" [];
    "1TH" "1Thess" "1 Thessalonians" "1 Thess" "1 Thessalonicenzen" "1 Thess" ["1 Tessalonicenzen", "1 Tess", "1 Tes", "1 Th"];
    "2TH" "2Thess" "2 Thessalonians" "2 Thess" "2 Thessalonicenzen" "2 Thess" ["2 Tessalonicenzen", "2 Tess", "2 Tes", "2 Th"];
    "1TI" "1Tim" "1 Timothy" "1 Tim" "1 Timotheüs" "1 Tim" ["1 Timoteüs"];
    "2TI" "2Tim" "2 Timothy" "2 Tim" "2 Timotheüs" "2 Tim" ["2 Timoteüs"];
    "TIT" "Titus" "Titus" "Titus" "Titus" "Tit" [];
    "PHM" "Phlm" "Philemon" "Phlm" "Filemon" "Filem" ["Phm"];
    "HEB" "Heb" "Hebrews" "Heb" "Hebreeën" "Hebr" [];
    "JAS" "Jas" "James" "Jas" "Jakobus" "Jak" [];
    "1PE" "1Pet" "1 Peter" "1 Pet" "1 Petrus" "1 Petr" ["1 Pe"];
    "2PE" "2Pet" "2 Peter" "2 Pet" "2 Petrus" "2 Petr" ["2 Pe"];
    "1JN" "1John" "1 John" "1 John" "1 Johannes" "1 Joh" ["1 Jn"];
    "2JN" "2John" "2 John" "2 John" "2 Johannes" "2 Joh" ["2 Jn"];
    "3JN" "3John" "3 John" "3 John" "3 Johannes" "3 Joh" ["3 Jn"];
    "JUD" "Jude" "Jude" "Jude" "Judas" "Jud" [];
    "REV" "Rev" "Revelation" "Rev" "Openbaring" "Openb" ["Openbaring van Johannes", "Op", "Revelations", "Apocalypse"];
};

/// The book with this number (1 to 66).
pub fn book(number: u8) -> Option<&'static Book> {
    BOOKS.get(usize::from(number).checked_sub(1)?)
}

/// The number of the book with this USFM code or OSIS id.
pub fn by_code(code: &str) -> Option<u8> {
    BOOKS
        .iter()
        .position(|b| b.usfm.eq_ignore_ascii_case(code) || b.osis.eq_ignore_ascii_case(code))
        .and_then(|i| u8::try_from(i + 1).ok())
}

/// The name and short name to show for a book in a translation of this
/// language; `None` for languages without names here.
pub fn names(number: u8, language: &str) -> Option<(&'static str, &'static str)> {
    let b = book(number)?;
    match language {
        "nl" => Some((b.nl, b.nl_short)),
        "en" => Some((b.en, b.en_short)),
        _ => None,
    }
}

/// Lower case, without diacritics, dots or spaces: "1 Kor." → "1kor".
pub(crate) fn key(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '.' | ' ' | '\u{a0}'))
        .flat_map(char::to_lowercase)
        .map(fold)
        .collect()
}

/// A Latin letter without its accent.
pub(crate) fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    }
}

/// Finds a book by any of its names or abbreviations, in Dutch or English
/// ("Joh", "Johannes", "Jn", "1 Kor", "Ps."). A longer unambiguous start of
/// a name also works ("Filip"). Errors list the books a short name could be.
pub fn find(name: &str) -> Result<u8, String> {
    let wanted = key(name);
    if wanted.is_empty() {
        return Err("no book named".into());
    }
    let number = |i: usize| u8::try_from(i + 1).unwrap_or(0);
    let names = |b: &Book| {
        [b.usfm, b.osis, b.en, b.en_short, b.nl, b.nl_short]
            .into_iter()
            .chain(b.aliases.iter().copied())
            .map(key)
            .collect::<Vec<_>>()
    };
    if let Some(i) = BOOKS.iter().position(|b| names(b).contains(&wanted)) {
        return Ok(number(i));
    }
    // An unambiguous start of a name: at least two letters past a number.
    let letters = wanted
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .len();
    let matches: Vec<usize> = BOOKS
        .iter()
        .enumerate()
        .filter(|(_, b)| letters >= 2 && names(b).iter().any(|n| n.starts_with(&wanted)))
        .map(|(i, _)| i)
        .collect();
    match matches.as_slice() {
        [one] => Ok(number(*one)),
        [] => Err(format!("no book called “{}”", name.trim())),
        many => Err(format!(
            "“{}” could be {}",
            name.trim(),
            many.iter()
                .map(|i| BOOKS[*i].en)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_finds_one_book() {
        assert_eq!(BOOKS.len(), 66);
        for (i, b) in BOOKS.iter().enumerate() {
            let n = u8::try_from(i + 1).unwrap();
            for name in [b.usfm, b.osis, b.en, b.en_short, b.nl, b.nl_short]
                .iter()
                .chain(b.aliases)
            {
                assert_eq!(find(name), Ok(n), "{name}");
            }
            assert_eq!(by_code(b.usfm), Some(n));
        }
        assert_eq!(find("1kor."), Ok(46));
        assert_eq!(find("Filip"), Ok(50));
        assert_eq!(find("openbaring"), Ok(66));
        assert!(find("Jo").unwrap_err().contains("Job"), "ambiguous");
        assert!(find("Xyz").is_err());
        assert_eq!(names(43, "nl"), Some(("Johannes", "Joh")));
        assert_eq!(names(43, "de"), None);
    }
}
