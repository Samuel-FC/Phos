//! Properties and their inheritance (ARCHITECTURE §4, M1-05).
//!
//! A source holds the global defaults of its properties; each item placing it
//! holds a sparse set of overrides. The effective value of a property is the
//! item's override if there is one, else the source's default. Changing a
//! default therefore reaches every item that does not override it, and
//! resetting an override brings the default back.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

/// An sRGB colour with alpha, written as `#rrggbb` or `#rrggbbaa`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

impl fmt::Display for Rgba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "#{:02x}{:02x}{:02x}{:02x}",
            self.r, self.g, self.b, self.a
        )
    }
}

impl FromStr for Rgba {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let hex = s
            .strip_prefix('#')
            .filter(|h| (h.len() == 6 || h.len() == 8) && h.is_ascii())
            .ok_or_else(|| format!("{s:?} is not a colour like #rrggbb or #rrggbbaa"))?;
        let byte = |i: usize| {
            hex.get(i..i + 2)
                .and_then(|b| u8::from_str_radix(b, 16).ok())
                .ok_or_else(|| format!("{s:?} is not a colour like #rrggbb or #rrggbbaa"))
        };
        Ok(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a: if hex.len() == 8 { byte(6)? } else { 255 },
        })
    }
}

impl TryFrom<String> for Rgba {
    type Error = String;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<Rgba> for String {
    fn from(c: Rgba) -> Self {
        c.to_string()
    }
}

impl JsonSchema for Rgba {
    fn schema_name() -> Cow<'static, str> {
        "Rgba".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$",
            "description": "sRGB colour, #rrggbb or #rrggbbaa"
        })
    }
}

/// A property value: `{"number": 64}`, `{"color": "#ffffffff"}`…
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PropValue {
    Bool(bool),
    Number(f64),
    Text(String),
    Color(Rgba),
}

/// Well-known property keys. Keys are plain strings so new properties need no
/// schema change; these constants keep the spelling in one place.
pub mod keys {
    pub const COLOR: &str = "color";
    pub const FONT_FAMILY: &str = "font_family";
    pub const FONT_SIZE: &str = "font_size";
    pub const TEXT: &str = "text";
    pub const ALIGN: &str = "align";
    /// "top", "middle" (default) or "bottom".
    pub const VALIGN: &str = "valign";
    /// Makes the text at least Bold (weight 700), whatever its typeface.
    pub const BOLD: &str = "bold";
    pub const ITALIC: &str = "italic";
    /// The typeface's weight (FB-52), 100 (Thin) to 900 (Black); 400 is
    /// Regular, 600 SemiBold, 700 Bold. The family's face nearest to it is
    /// used.
    pub const FONT_WEIGHT: &str = "font_weight";
    /// A line under the text (FB-52).
    pub const UNDERLINE: &str = "underline";
    /// A line through the text (FB-52).
    pub const STRIKETHROUGH: &str = "strikethrough";
    /// Line spacing as a multiple of the font size (default 1.2).
    pub const LINE_HEIGHT: &str = "line_height";
    /// Shrinks the text until it fits its box (default on).
    pub const AUTO_FIT: &str = "auto_fit";
    /// Outline width in canvas pixels (0: none).
    pub const OUTLINE_WIDTH: &str = "outline_width";
    pub const OUTLINE_COLOR: &str = "outline_color";
    pub const SHADOW: &str = "shadow";
    pub const SHADOW_COLOR: &str = "shadow_color";
    /// Blur radius in canvas pixels.
    pub const SHADOW_BLUR: &str = "shadow_blur";
    /// How far the shadow falls, down and to the right, in canvas pixels.
    pub const SHADOW_OFFSET: &str = "shadow_offset";
    /// A box behind the text, fitted around it.
    pub const BOX: &str = "box";
    pub const BOX_COLOR: &str = "box_color";
    pub const BOX_PADDING: &str = "box_padding";
    pub const BOX_RADIUS: &str = "box_radius";
    /// How an image, video or live input fills its layer's box (FB-44):
    /// [`FIT_CONTAIN`] (Fit: whole, centred, keeping its shape),
    /// [`FIT_COVER`] (Fill: cropped to fill the box) or [`FIT_STRETCH`].
    /// Unset is Stretch, as before FB-44; new images and videos get Fit.
    pub const FIT: &str = "fit";
    pub const FIT_CONTAIN: &str = "contain";
    pub const FIT_COVER: &str = "cover";
    pub const FIT_STRETCH: &str = "stretch";
    /// Timer, clock and video countdown format (`timers::TimeFormat`).
    pub const FORMAT: &str = "format";
    /// A countdown's colour once it reaches zero.
    pub const OVERRUN_COLOR: &str = "overrun_color";
    /// Crossfade when the content changes, in milliseconds (0: cut).
    pub const FADE_MS: &str = "fade_ms";
    /// What a Next lyrics element shows: `slide` (the whole next slide,
    /// Samuel 2026-12-12) or `first_line`.
    pub const LINES: &str = "lines";
    /// A Bible reference's book name: `full` ("Johannes 3:16", Samuel
    /// 2026-12-13) or `short` ("Joh 3:16").
    pub const BOOK_NAMES: &str = "book_names";
    /// Whether a Bible reference names the translation: "Johannes 3:16 (SV)".
    pub const SHOW_TRANSLATION: &str = "show_translation";
    /// Space between the layer's edges and its text, in canvas pixels
    /// (FB-38): all sides, unless a side has its own.
    pub const PADDING: &str = "padding";
    pub const PADDING_LEFT: &str = "padding_left";
    pub const PADDING_RIGHT: &str = "padding_right";
    pub const PADDING_TOP: &str = "padding_top";
    pub const PADDING_BOTTOM: &str = "padding_bottom";
    /// A text element's text from a URL (FB-38), fetched every
    /// `TEXT_URL_EVERY` seconds (5 by default).
    pub const TEXT_URL: &str = "text_url";
    /// The value to show from the URL's JSON, e.g. `number` (empty: the
    /// whole answer).
    pub const TEXT_URL_PATH: &str = "text_url_path";
    pub const TEXT_URL_EVERY: &str = "text_url_every";
}

/// A set of properties, sorted by key so saved files diff cleanly.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct PropertyBag(pub BTreeMap<String, PropValue>);

impl PropertyBag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&PropValue> {
        self.0.get(key)
    }

    pub fn set(&mut self, key: impl Into<String>, value: PropValue) {
        self.0.insert(key.into(), value);
    }

    /// Removes `key`; returns whether it was there.
    pub fn remove(&mut self, key: &str) -> bool {
        self.0.remove(key).is_some()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn with(mut self, key: impl Into<String>, value: PropValue) -> Self {
        self.set(key, value);
        self
    }

    /// These properties as defaults, with `overrides` on top.
    pub fn merged(&self, overrides: &PropertyBag) -> PropertyBag {
        let mut out = self.clone();
        for (key, value) in &overrides.0 {
            out.0.insert(key.clone(), value.clone());
        }
        out
    }
}

/// Where an item's effective property value comes from, for the inspector's
/// hollow (inherited) and filled (overridden) dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Inherited,
    Overridden,
}

/// The effective value of `key` for an item, and where it comes from.
pub fn effective<'a>(
    defaults: &'a PropertyBag,
    overrides: &'a PropertyBag,
    key: &str,
) -> Option<(&'a PropValue, Origin)> {
    overrides
        .get(key)
        .map(|v| (v, Origin::Overridden))
        .or_else(|| defaults.get(key).map(|v| (v, Origin::Inherited)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_parse_and_print() {
        assert_eq!("#ff8000".parse::<Rgba>(), Ok(Rgba::rgb(255, 128, 0)));
        let c: Rgba = "#01020304".parse().unwrap();
        assert_eq!((c.r, c.g, c.b, c.a), (1, 2, 3, 4));
        assert_eq!(c.to_string(), "#01020304");
        assert!("#fff".parse::<Rgba>().is_err());
        assert!("ff0000".parse::<Rgba>().is_err());
        assert!("#gg0000".parse::<Rgba>().is_err());
        assert_eq!(
            serde_json::to_string(&Rgba::WHITE).unwrap(),
            "\"#ffffffff\""
        );
    }

    #[test]
    fn overrides_win_and_reset_restores_the_default() {
        let defaults = PropertyBag::new()
            .with(keys::FONT_SIZE, PropValue::Number(64.0))
            .with(keys::COLOR, PropValue::Color(Rgba::WHITE));
        let mut overrides = PropertyBag::new().with(keys::FONT_SIZE, PropValue::Number(48.0));

        let merged = defaults.merged(&overrides);
        assert_eq!(merged.get(keys::FONT_SIZE), Some(&PropValue::Number(48.0)));
        assert_eq!(
            merged.get(keys::COLOR),
            Some(&PropValue::Color(Rgba::WHITE))
        );
        assert_eq!(
            effective(&defaults, &overrides, keys::FONT_SIZE).map(|(_, o)| o),
            Some(Origin::Overridden)
        );
        assert_eq!(
            effective(&defaults, &overrides, keys::COLOR).map(|(_, o)| o),
            Some(Origin::Inherited)
        );

        assert!(overrides.remove(keys::FONT_SIZE));
        assert_eq!(
            defaults.merged(&overrides).get(keys::FONT_SIZE),
            Some(&PropValue::Number(64.0))
        );
    }

    #[test]
    fn a_changed_default_reaches_items_without_an_override() {
        let mut defaults = PropertyBag::new().with(keys::COLOR, PropValue::Color(Rgba::WHITE));
        let plain = PropertyBag::new();
        let red = PropertyBag::new().with(keys::COLOR, PropValue::Color(Rgba::rgb(255, 0, 0)));
        defaults.set(keys::COLOR, PropValue::Color(Rgba::BLACK));
        assert_eq!(
            effective(&defaults, &plain, keys::COLOR).map(|(v, _)| v),
            Some(&PropValue::Color(Rgba::BLACK))
        );
        assert_eq!(
            effective(&defaults, &red, keys::COLOR).map(|(v, _)| v),
            Some(&PropValue::Color(Rgba::rgb(255, 0, 0)))
        );
    }

    #[test]
    fn values_have_a_readable_json_form() {
        let bag = PropertyBag::new()
            .with("font_size", PropValue::Number(64.0))
            .with("color", PropValue::Color(Rgba::WHITE));
        assert_eq!(
            serde_json::to_string(&bag).unwrap(),
            r##"{"color":{"color":"#ffffffff"},"font_size":{"number":64.0}}"##
        );
    }
}
