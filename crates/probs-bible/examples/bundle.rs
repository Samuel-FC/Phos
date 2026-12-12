//! Converts a public-domain Bible into the bundled format (`bibles/*.tsv`)
//! with ProBS's own importers. See `bibles/README.md` for the sources.
//!
//! cargo run -p probs-bible --example bundle -- --abbrev SV \
//!     --name Statenvertaling --language nl --version 1 \
//!     --rights "…" --out crates/probs-bible/bibles/sv.tsv <files or folder>

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut inputs = Vec::new();
    let (mut abbrev, mut name, mut language, mut version, mut rights, mut out) = (
        None::<String>,
        None::<String>,
        None::<String>,
        None::<String>,
        None::<String>,
        None::<PathBuf>,
    );
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--abbrev" => abbrev = args.next(),
            "--name" => name = args.next(),
            "--language" => language = args.next(),
            "--version" => version = args.next(),
            "--rights" => rights = args.next(),
            "--out" => out = args.next().map(PathBuf::from),
            other => inputs.push(PathBuf::from(other)),
        }
    }
    let (Some(abbrev), Some(name), Some(language), Some(version), Some(rights), Some(out)) =
        (abbrev, name, language, version, rights, out)
    else {
        eprintln!("usage: bundle --abbrev --name --language --version --rights --out <inputs>");
        return ExitCode::FAILURE;
    };
    let mut bible = match probs_bible::import(&inputs) {
        Ok(bible) => bible,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    bible.translation.abbrev = abbrev;
    bible.translation.name = name;
    bible.translation.language = language;
    bible.translation.rights = rights;
    bible.translation.bundled = true;
    let verses: usize = bible.books.iter().map(|b| b.verses.len()).sum();
    if let Err(e) = std::fs::write(&out, probs_bible::tsv::write(&bible, &version)) {
        eprintln!("{}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!(
        "{}: {} books, {verses} verses",
        out.display(),
        bible.books.len()
    );
    ExitCode::SUCCESS
}
