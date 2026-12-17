//! The UI fonts (ADR-030): SF Pro for text and SF Mono for numbers and
//! timecodes, read from macOS at start, never bundled.
//!
//! SF Pro is one variable file: Regular and Semibold are the same font at
//! another weight, at the optical size Apple uses for small text. Inter and
//! JetBrains Mono (SIL OFL 1.1, compiled in, ADR-014) stay behind them, for
//! a Mac without the files and for a Windows build later; egui's own fonts
//! come last, for symbols both lack. The files, their licence texts and
//! where they came from are in `assets/fonts/`.

use std::sync::{Arc, OnceLock};

use egui::epaint::text::{FontTweak, VariationCoords};
use egui::{FontData, FontDefinitions, FontFamily, FontId};

const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../assets/fonts/JetBrainsMonoNL-Regular.ttf");

/// Font names as registered in [`FontDefinitions::font_data`].
const SF_PRO: &str = "SF Pro";
const SF_PRO_SEMIBOLD: &str = "SF Pro Semibold";
const SF_MONO: &str = "SF Mono";
const INTER: &str = "Inter";
const INTER_SEMIBOLD_NAME: &str = "Inter SemiBold";
const MONO: &str = "JetBrains Mono NL";

/// The family name of the semibold UI font, for titles and emphasis.
const SEMIBOLD_FAMILY: &str = "semibold";

/// SF Pro's weights, as its `wght` axis counts them.
const REGULAR: f32 = 400.0;
const SEMIBOLD: f32 = 590.0;
/// SF Pro's optical size for text under 20 points ("SF Pro Text").
const TEXT_OPTICAL_SIZE: f32 = 17.0;

/// egui's `strong()` only brightens the colour; this is the real bold face.
pub(crate) fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD_FAMILY.into()))
}

/// The monospaced font, for numbers, versions and timecodes.
pub(crate) fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// The system's SF Pro and SF Mono files, read once.
#[derive(Clone)]
pub(crate) struct SystemFonts {
    text: Arc<Vec<u8>>,
    mono: Arc<Vec<u8>>,
}

/// This Mac's system fonts, if it has them.
fn system() -> Option<SystemFonts> {
    static FONTS: OnceLock<Option<SystemFonts>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            #[cfg(target_os = "macos")]
            {
                probs_platform_macos::appearance::system_fonts().map(|(text, mono)| SystemFonts {
                    text: Arc::new(text),
                    mono: Arc::new(mono),
                })
            }
            #[cfg(not(target_os = "macos"))]
            None
        })
        .clone()
}

/// The UI's fonts: the system's when there, ours behind them.
pub(crate) fn definitions() -> FontDefinitions {
    definitions_with(system())
}

/// One face of a variable font, at the given axis values.
fn variable(bytes: &Arc<Vec<u8>>, coords: &[(&[u8; 4], f32)]) -> Arc<FontData> {
    let tweak = FontTweak {
        coords: VariationCoords::new(coords.iter().copied()),
        ..FontTweak::default()
    };
    Arc::new(FontData::from_blob(bytes.clone(), 0).tweak(tweak))
}

fn definitions_with(system: Option<SystemFonts>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in [
        (INTER, INTER_REGULAR),
        (INTER_SEMIBOLD_NAME, INTER_SEMIBOLD),
        (MONO, JETBRAINS_MONO),
    ] {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    let mut text: Vec<&str> = vec![INTER];
    let mut strong: Vec<&str> = vec![INTER_SEMIBOLD_NAME, INTER];
    let mut mono: Vec<&str> = vec![MONO, INTER];
    if let Some(sf) = &system {
        let at = |weight: f32| [(b"wght", weight), (b"opsz", TEXT_OPTICAL_SIZE)];
        fonts
            .font_data
            .insert(SF_PRO.to_owned(), variable(&sf.text, &at(REGULAR)));
        fonts.font_data.insert(
            SF_PRO_SEMIBOLD.to_owned(),
            variable(&sf.text, &at(SEMIBOLD)),
        );
        // SF Mono's own default is Light.
        fonts.font_data.insert(
            SF_MONO.to_owned(),
            variable(&sf.mono, &[(b"wght", REGULAR)]),
        );
        text.insert(0, SF_PRO);
        strong.insert(0, SF_PRO_SEMIBOLD);
        // SF Pro after SF Mono: a symbol missing from the mono font then
        // still matches the surrounding UI text.
        mono = vec![SF_MONO, SF_PRO, MONO, INTER];
    }

    let fallbacks = |family: &FontFamily, fonts: &FontDefinitions| {
        fonts.families.get(family).cloned().unwrap_or_default()
    };
    let proportional = fallbacks(&FontFamily::Proportional, &fonts);
    let monospace = fallbacks(&FontFamily::Monospace, &fonts);
    let chain = |first: &[&str], rest: &[String]| -> Vec<String> {
        first
            .iter()
            .map(|name| (*name).to_owned())
            .chain(rest.iter().cloned())
            .collect()
    };
    fonts
        .families
        .insert(FontFamily::Proportional, chain(&text, &proportional));
    fonts.families.insert(
        FontFamily::Name(SEMIBOLD_FAMILY.into()),
        chain(&strong, &proportional),
    );
    fonts
        .families
        .insert(FontFamily::Monospace, chain(&mono, &monospace));
    fonts
}

#[cfg(test)]
mod tests {
    use egui::FontFamily;

    use super::*;

    fn check(fonts: &FontDefinitions) {
        // Every name in every family must point at loaded font data, and
        // egui's fallbacks stay.
        for names in fonts.families.values() {
            for name in names {
                assert!(fonts.font_data.contains_key(name), "{name} is not loaded");
            }
        }
        assert!(fonts.families[&FontFamily::Proportional].len() > 2);
    }

    #[test]
    fn the_system_fonts_come_first_and_ours_stay_behind_them() {
        let Some(system) = system() else {
            return;
        };
        let fonts = definitions_with(Some(system));
        check(&fonts);
        let family = |family: FontFamily| fonts.families[&family].clone();
        assert_eq!(family(FontFamily::Proportional)[..2], [SF_PRO, INTER]);
        assert_eq!(family(FontFamily::Monospace)[0], SF_MONO);
        assert_eq!(
            family(FontFamily::Name(SEMIBOLD_FAMILY.into()))[..2],
            [SF_PRO_SEMIBOLD, INTER_SEMIBOLD_NAME]
        );
    }

    #[test]
    fn without_the_system_fonts_ours_are_used() {
        let fonts = definitions_with(None);
        check(&fonts);
        let family = |family: FontFamily| fonts.families[&family].clone();
        assert_eq!(family(FontFamily::Proportional)[0], INTER);
        assert_eq!(family(FontFamily::Monospace)[0], MONO);
        assert_eq!(
            family(FontFamily::Name(SEMIBOLD_FAMILY.into()))[0],
            INTER_SEMIBOLD_NAME
        );
    }
}
