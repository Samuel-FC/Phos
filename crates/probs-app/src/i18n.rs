//! The translation layer (M1-13). UI text is looked up by key in a catalogue
//! (`locales/en.ftl`), so a Dutch catalogue can be added later without
//! touching the UI code.
//!
//! The catalogue uses the simple-message subset of Fluent syntax
//! (`key = text`, placeables `{ $name }`, and string literals like `{"{"}`
//! for a literal brace), so it can move to the `fluent` crate unchanged if
//! plurals or selectors are ever needed.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

const EN: &str = include_str!("../locales/en.ftl");

fn catalogue() -> &'static HashMap<&'static str, String> {
    static CATALOGUE: OnceLock<HashMap<&'static str, String>> = OnceLock::new();
    CATALOGUE.get_or_init(|| parse(EN))
}

fn parse(text: &'static str) -> HashMap<&'static str, String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once(" = "))
        .map(|(key, value)| (key.trim(), unquote(value.trim())))
        .collect()
}

/// Replaces Fluent string literals (`{"{"}`) by their text.
fn unquote(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("{\"") {
        let after = &rest[start + 2..];
        match after.find("\"}") {
            Some(end) => {
                out.push_str(&rest[..start]);
                out.push_str(&after[..end]);
                rest = &after[end + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// The text for `key`. A missing key shows the key itself (and fails the
/// catalogue test).
pub(crate) fn t(key: &'static str) -> &'static str {
    catalogue().get(key).map_or(key, String::as_str)
}

/// The text for `key` with `{ $name }` placeables filled in.
pub(crate) fn tf(key: &'static str, args: &[(&str, &dyn Display)]) -> String {
    let mut text = t(key).to_owned();
    for (name, value) in args {
        text = text.replace(&format!("{{ ${name} }}"), &value.to_string());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeables_are_filled_in() {
        assert_eq!(tf("scene-default-name", &[("n", &3)]), "Scene 3".to_owned());
        assert_eq!(
            unquote(r#"like {"{"}Walk-in{"}"}, to"#),
            "like {Walk-in}, to"
        );
        assert_eq!(unquote(r#"open {"{"} only"#), "open { only");
    }

    /// Every key used in the source exists in the English catalogue.
    #[test]
    fn every_key_is_in_the_catalogue() {
        let mut files = Vec::new();
        let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        let mut missing = Vec::new();
        for path in files {
            let code = std::fs::read_to_string(&path).unwrap();
            for call in ["t(\"", "tf(\""] {
                for (i, _) in code.match_indices(call) {
                    let prev = code[..i].chars().last().unwrap_or(' ');
                    if prev.is_alphanumeric() || prev == '_' {
                        continue;
                    }
                    let rest = &code[i + call.len()..];
                    let key = &rest[..rest.find('"').unwrap()];
                    if !catalogue().contains_key(key) {
                        missing.push(format!("{}: {key}", path.display()));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "missing from en.ftl: {missing:#?}");
    }
}
