//! Text layers (M2-04, styled in M3-04): text is shaped and rasterised on
//! the CPU with cosmic-text and system fonts into an RGBA image, which the
//! compositor uploads once and reuses until the text or its style changes.
//!
//! Styling: font family, its weight (FB-52), size, bold and italic,
//! underline and strikethrough (FB-52), colour, horizontal and
//! vertical alignment, line height, an outline, a soft shadow, a box fitted
//! around the text, and auto-fit (the text shrinks until it fits its box).
//! Effects are computed only around the text, so a small timer on a large
//! layer stays cheap.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache,
    UnderlineStyle, Weight, Wrap,
};
use phos_core::props::{PropValue, PropertyBag, Rgba, keys};

/// How a text block looks. Sizes are in canvas pixels; colours are sRGB
/// with straight alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub family: String,
    pub size: f32,
    pub color: [u8; 4],
    pub align: TextAlign,
    pub valign: VAlign,
    /// The typeface's weight, 1 to 1000 (400 Regular, 700 Bold): the
    /// family's nearest face is used (FB-52).
    pub weight: u16,
    /// At least Bold, whatever the weight.
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// Line spacing as a multiple of the size.
    pub line_height: f32,
    /// Shrink until the text fits (never grow).
    pub auto_fit: bool,
    pub outline: Option<Outline>,
    pub shadow: Option<Shadow>,
    pub text_box: Option<TextBox>,
    /// Space between the layer's edges and the text (FB-38): left, top,
    /// right, bottom, in canvas pixels.
    pub padding: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    pub color: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: [u8; 4],
    pub blur: f32,
    /// Down and to the right.
    pub offset: f32,
}

/// A box behind the text, fitted around it with `padding`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBox {
    pub color: [u8; 4],
    pub padding: f32,
    pub radius: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: "Inter".into(),
            size: 64.0,
            color: [255; 4],
            align: TextAlign::Center,
            valign: VAlign::Middle,
            weight: 400,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            line_height: 1.2,
            auto_fit: true,
            outline: None,
            shadow: None,
            text_box: None,
            padding: [0.0; 4],
        }
    }
}

// Styles key the texture cache: compare and hash floats by their bits.
impl Eq for TextStyle {}

impl Hash for TextStyle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.family.hash(state);
        self.size.to_bits().hash(state);
        self.color.hash(state);
        self.align.hash(state);
        self.valign.hash(state);
        (self.weight, self.bold, self.italic, self.auto_fit).hash(state);
        (self.underline, self.strikethrough).hash(state);
        self.line_height.to_bits().hash(state);
        if let Some(o) = self.outline {
            (o.width.to_bits(), o.color).hash(state);
        }
        if let Some(s) = self.shadow {
            (s.color, s.blur.to_bits(), s.offset.to_bits()).hash(state);
        }
        if let Some(b) = self.text_box {
            (b.color, b.padding.to_bits(), b.radius.to_bits()).hash(state);
        }
        self.padding.map(f32::to_bits).hash(state);
    }
}

fn rgba(c: Rgba) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}

/// The value of a text style property that neither the element nor the
/// placement sets (`None`: not a style property).
pub fn default_prop(key: &str) -> Option<PropValue> {
    let color = |r, g, b, a| PropValue::Color(Rgba { r, g, b, a });
    Some(match key {
        keys::FONT_FAMILY => PropValue::Text("Inter".into()),
        keys::FONT_SIZE => PropValue::Number(64.0),
        keys::COLOR => color(255, 255, 255, 255),
        keys::ALIGN => PropValue::Text("center".into()),
        keys::VALIGN => PropValue::Text("middle".into()),
        keys::FONT_WEIGHT => PropValue::Number(400.0),
        keys::BOLD
        | keys::ITALIC
        | keys::UNDERLINE
        | keys::STRIKETHROUGH
        | keys::SHADOW
        | keys::BOX => PropValue::Bool(false),
        keys::AUTO_FIT => PropValue::Bool(true),
        keys::LINE_HEIGHT => PropValue::Number(1.2),
        keys::OUTLINE_WIDTH => PropValue::Number(0.0),
        keys::OUTLINE_COLOR => color(0, 0, 0, 255),
        keys::SHADOW_COLOR => color(0, 0, 0, 180),
        keys::SHADOW_BLUR => PropValue::Number(8.0),
        keys::SHADOW_OFFSET => PropValue::Number(4.0),
        keys::BOX_COLOR => color(0, 0, 0, 160),
        keys::BOX_PADDING => PropValue::Number(24.0),
        keys::BOX_RADIUS => PropValue::Number(12.0),
        keys::PADDING => PropValue::Number(0.0),
        _ => return None,
    })
}

impl TextStyle {
    /// The weight the text is drawn with: its typeface's, at least Bold
    /// when `bold` is on.
    pub fn drawn_weight(&self) -> u16 {
        if self.bold {
            self.weight.max(700)
        } else {
            self.weight
        }
    }

    /// The style an element's effective properties describe; what they do
    /// not set (or set to something unusable) has its [`default_prop`].
    pub fn from_props(props: &PropertyBag) -> Self {
        let value = |key: &str, ok: &dyn Fn(&PropValue) -> bool| {
            props
                .get(key)
                .filter(|v| ok(v))
                .cloned()
                .or_else(|| default_prop(key))
        };
        let number = |key: &str, max: f32| match value(
            key,
            &|v| matches!(v, PropValue::Number(n) if n.is_finite()),
        ) {
            Some(PropValue::Number(n)) => (n as f32).clamp(0.0, max),
            _ => 0.0,
        };
        let flag = |key: &str| {
            matches!(
                value(key, &|v| matches!(v, PropValue::Bool(_))),
                Some(PropValue::Bool(true))
            )
        };
        let color = |key: &str| match value(key, &|v| matches!(v, PropValue::Color(_))) {
            Some(PropValue::Color(c)) => rgba(c),
            _ => [0, 0, 0, 255],
        };
        let text = |key: &str| match value(key, &|v| matches!(v, PropValue::Text(_))) {
            Some(PropValue::Text(t)) => t,
            _ => String::new(),
        };
        let outline_width = number(keys::OUTLINE_WIDTH, 200.0);
        Self {
            family: text(keys::FONT_FAMILY),
            size: number(keys::FONT_SIZE, 2000.0).max(1.0),
            color: color(keys::COLOR),
            align: TextAlign::parse(&text(keys::ALIGN)),
            valign: VAlign::parse(&text(keys::VALIGN)),
            weight: number(keys::FONT_WEIGHT, 1000.0).round().max(1.0) as u16,
            bold: flag(keys::BOLD),
            italic: flag(keys::ITALIC),
            underline: flag(keys::UNDERLINE),
            strikethrough: flag(keys::STRIKETHROUGH),
            line_height: number(keys::LINE_HEIGHT, 5.0).max(0.5),
            auto_fit: flag(keys::AUTO_FIT),
            outline: (outline_width > 0.0).then(|| Outline {
                width: outline_width,
                color: color(keys::OUTLINE_COLOR),
            }),
            shadow: flag(keys::SHADOW).then(|| Shadow {
                color: color(keys::SHADOW_COLOR),
                blur: number(keys::SHADOW_BLUR, 200.0),
                offset: number(keys::SHADOW_OFFSET, 500.0),
            }),
            text_box: flag(keys::BOX).then(|| TextBox {
                color: color(keys::BOX_COLOR),
                padding: number(keys::BOX_PADDING, 1000.0),
                radius: number(keys::BOX_RADIUS, 1000.0),
            }),
            padding: {
                // A side's own padding, else the padding for all sides.
                let all = number(keys::PADDING, 10_000.0);
                let side = |key: &str| match props.get(key) {
                    Some(PropValue::Number(n)) if n.is_finite() => (*n as f32).clamp(0.0, 10_000.0),
                    _ => all,
                };
                [
                    side(keys::PADDING_LEFT),
                    side(keys::PADDING_TOP),
                    side(keys::PADDING_RIGHT),
                    side(keys::PADDING_BOTTOM),
                ]
            },
        }
    }
}

/// Fonts that ship with the app (e.g. Inter), offered next to the system
/// fonts. Add them before the renderer starts.
static BUNDLED: Mutex<Vec<&'static [u8]>> = Mutex::new(Vec::new());

/// Makes a font that ships with the app available to text layers.
pub fn add_font(data: &'static [u8]) {
    BUNDLED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(data);
}

fn bundled() -> Vec<cosmic_text::fontdb::Source> {
    BUNDLED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|data| cosmic_text::fontdb::Source::Binary(Arc::new(*data)))
        .collect()
}

/// A font family text layers can use, with its typefaces (FB-52).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFamily {
    pub name: String,
    /// Lightest first, each upright face before its italic.
    pub faces: Vec<FontFace>,
}

/// One typeface of a family: Regular, SemiBold, Bold Italic…
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontFace {
    pub weight: u16,
    pub italic: bool,
    /// The font's own name for the face ("ExtraLight", "Book", "W3"), when
    /// it has one (FB-61); otherwise it is named after its weight.
    pub style: Option<String>,
}

impl FontFace {
    pub const REGULAR: Self = Self::new(400, false);

    /// A face named after its weight.
    pub const fn new(weight: u16, italic: bool) -> Self {
        Self {
            weight,
            italic,
            style: None,
        }
    }

    /// The usual name of a weight, as macOS and type designers use them.
    pub fn weight_name(weight: u16) -> &'static str {
        match weight {
            0..=149 => "Thin",
            150..=249 => "ExtraLight",
            250..=349 => "Light",
            350..=449 => "Regular",
            450..=549 => "Medium",
            550..=649 => "SemiBold",
            650..=749 => "Bold",
            750..=849 => "ExtraBold",
            _ => "Black",
        }
    }

    /// "Regular", "Italic", "SemiBold", "Bold Italic"…: the font's own name
    /// for the face, or else the usual name of its weight.
    pub fn name(&self) -> String {
        if let Some(style) = &self.style {
            return style.clone();
        }
        match (Self::weight_name(self.weight), self.italic) {
            ("Regular", true) => "Italic".into(),
            (weight, true) => format!("{weight} Italic"),
            (weight, false) => weight.into(),
        }
    }
}

/// One face as a font file offers it, before grouping into families.
struct ListedFace<'a> {
    /// The family it names first.
    family: &'a str,
    face: FontFace,
    /// Not Condensed or Expanded.
    normal_width: bool,
}

/// Groups font faces into families: the family each face names first
/// (fontdb takes the typographic family, so a SemiBold face belongs to its
/// family), hidden system fonts (".SF…") left out. Text is drawn at normal
/// width, so a family's Condensed and Expanded faces are left out when it
/// has normal-width ones (they would never be drawn). A weight and slant is
/// listed once, and so is a name (FB-61: two faces called "Light" can't be
/// told apart).
fn families_of<'a>(faces: impl IntoIterator<Item = ListedFace<'a>>) -> Vec<FontFamily> {
    let mut families: std::collections::BTreeMap<String, (String, Vec<(FontFace, bool)>)> =
        std::collections::BTreeMap::new();
    for listed in faces {
        if listed.family.starts_with('.') {
            continue;
        }
        let (_, list) = families
            .entry(listed.family.to_lowercase())
            .or_insert_with(|| (listed.family.to_owned(), Vec::new()));
        list.push((listed.face, listed.normal_width));
    }
    families
        .into_values()
        .map(|(name, mut faces)| {
            if faces.iter().any(|(_, normal_width)| *normal_width) {
                faces.retain(|(_, normal_width)| *normal_width);
            }
            faces.sort_by_key(|(face, _)| (face.weight, face.italic));
            faces.dedup_by_key(|(face, _)| (face.weight, face.italic));
            let mut names = std::collections::HashSet::new();
            let faces = faces
                .into_iter()
                .map(|(face, _)| face)
                .filter(|face| names.insert(face.name().to_lowercase()))
                .collect();
            FontFamily { name, faces }
        })
        .collect()
}

const WGHT: skrifa::Tag = skrifa::Tag::new(b"wght");

/// A weight-axis position as a font weight.
fn to_weight(value: f32) -> u16 {
    value.round().clamp(1.0, 1000.0) as u16
}

/// The standard weights (100, 200 … 900) a weight axis reaches, or its
/// default when it reaches none.
fn standard_weights(min: f32, max: f32, default: f32) -> Vec<u16> {
    let weights: Vec<u16> = (1..=9)
        .map(|n| n * 100)
        .filter(|&weight| (min..=max).contains(&f32::from(weight)))
        .collect();
    if weights.is_empty() {
        vec![to_weight(default)]
    } else {
        weights
    }
}

/// The faces one font offers, with the font's own names for them
/// (FB-61). A variable font offers its named instances along its weight
/// axis, or the standard weights in its range when it names none: the
/// renderer draws it at any weight. Other fonts offer themselves at
/// `weight`, their own weight, named by their subfamily name.
fn typefaces(data: &[u8], index: u32, weight: u16) -> Vec<(u16, Option<String>)> {
    use skrifa::MetadataProvider;
    use skrifa::string::StringId;

    let Ok(font) = skrifa::FontRef::from_index(data, index) else {
        return vec![(weight, None)];
    };
    let text = |id: StringId| {
        let text = font.localized_strings(id).english_or_first()?.to_string();
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let axes = font.axes();
    // Apple's old variable fonts (Skia) count weight from about 0.5 to 3,
    // not 1 to 1000: they stay one face.
    let Some(wght) = axes
        .get_by_tag(WGHT)
        .filter(|axis| axis.min_value() >= 1.0 && axis.max_value() <= 1000.0)
    else {
        let style =
            text(StringId::TYPOGRAPHIC_SUBFAMILY_NAME).or_else(|| text(StringId::SUBFAMILY_NAME));
        return vec![(weight, style)];
    };
    // Text is drawn with the other axes at their defaults (width, slant,
    // optical size…), so only instances that change the weight alone are
    // offered.
    let named: Vec<(u16, Option<String>)> = font
        .named_instances()
        .iter()
        .filter_map(|instance| {
            let mut at = None;
            for (axis, value) in axes.iter().zip(instance.user_coords()) {
                if axis.tag() == WGHT {
                    at = Some(value);
                } else if (value - axis.default_value()).abs() > 0.001 {
                    return None;
                }
            }
            Some((to_weight(at?), text(instance.subfamily_name_id())))
        })
        .collect();
    if !named.is_empty() {
        return named;
    }
    standard_weights(wght.min_value(), wght.max_value(), wght.default_value())
        .into_iter()
        .map(|weight| (weight, None))
        .collect()
}

/// The font families text layers can use, sorted, with their typefaces
/// (takes a moment: call it off the UI thread).
pub fn font_families() -> Vec<FontFamily> {
    use cosmic_text::fontdb;

    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    for source in bundled() {
        db.load_font_source(source);
    }
    let mut faces = Vec::new();
    for info in db.faces() {
        let Some((family, _)) = info.families.first() else {
            continue;
        };
        if family.starts_with('.') {
            continue;
        }
        let italic = info.style != fontdb::Style::Normal;
        let normal_width = info.stretch == fontdb::Stretch::Normal;
        // fontdb lists a variable font once, at its default weight.
        let offered = db
            .with_face_data(info.id, |data, index| typefaces(data, index, info.weight.0))
            .unwrap_or_else(|| vec![(info.weight.0, None)]);
        for (weight, style) in offered {
            faces.push(ListedFace {
                family,
                face: FontFace {
                    weight,
                    italic,
                    style,
                },
                normal_width,
            });
        }
    }
    families_of(faces)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub fn parse(value: &str) -> Self {
        match value {
            "left" => Self::Left,
            "right" => Self::Right,
            _ => Self::Center,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VAlign {
    Top,
    Middle,
    Bottom,
}

impl VAlign {
    pub fn parse(value: &str) -> Self {
        match value {
            "top" => Self::Top,
            "bottom" => Self::Bottom,
            _ => Self::Middle,
        }
    }
}

pub struct TextRenderer {
    fonts: FontSystem,
    swash: SwashCache,
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

/// The smallest size auto-fit shrinks to.
const MIN_FIT_SIZE: f32 = 6.0;

impl TextRenderer {
    /// Loads the system fonts and the bundled ones (takes a moment: do it
    /// once, off the UI thread).
    pub fn new() -> Self {
        Self {
            fonts: FontSystem::new_with_fonts(bundled()),
            swash: SwashCache::new(),
        }
    }

    /// Whether any font is available (a bare Linux CI machine may have none).
    pub fn has_fonts(&self) -> bool {
        self.fonts.db().faces().next().is_some()
    }

    fn layout(&mut self, text: &str, style: &TextStyle, size: f32, width: f32) -> Buffer {
        let size = size.max(1.0);
        let mut buffer = Buffer::new(
            &mut self.fonts,
            Metrics::new(size, size * style.line_height),
        );
        // Auto-fit never breaks a word: it shrinks the text instead.
        buffer.set_wrap(if style.auto_fit {
            Wrap::Word
        } else {
            Wrap::WordOrGlyph
        });
        buffer.set_size(Some(width), None);
        let mut attrs = Attrs::new()
            .family(Family::Name(&style.family))
            .weight(Weight(style.drawn_weight()))
            .style(if style.italic {
                Style::Italic
            } else {
                Style::Normal
            });
        if style.underline {
            attrs = attrs.underline(UnderlineStyle::Single);
        }
        if style.strikethrough {
            attrs = attrs.strikethrough();
        }
        let align = match style.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(align));
        buffer.shape_until_scroll(&mut self.fonts, false);
        buffer
    }

    /// Rasterises `text` into a `width`×`height` RGBA image (sRGB, straight
    /// alpha), wrapped to the width and placed by the alignment.
    pub fn rasterize(&mut self, text: &str, style: &TextStyle, width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width.max(1), height.max(1));
        if text.trim().is_empty() {
            return vec![0u8; (w as usize) * (h as usize) * 4];
        }
        // The box and the outline stay inside the layer, and the padding
        // (FB-38) keeps the text off its edges.
        let inset =
            style.text_box.map_or(0.0, |b| b.padding) + style.outline.map_or(0.0, |o| o.width);
        let [left, top, right, bottom] = style.padding;
        let area_w = (w as f32 - 2.0 * inset - left - right).max(1.0);
        let area_h = (h as f32 - 2.0 * inset - top - bottom).max(1.0);

        let size = style.size.max(1.0);
        let mut buffer = self.layout(text, style, size, area_w);
        if style.auto_fit && !fits(&buffer, area_w, area_h) {
            let (mut lo, mut hi) = (MIN_FIT_SIZE.min(size), size);
            for _ in 0..12 {
                let mid = (lo + hi) / 2.0;
                if fits(&self.layout(text, style, mid, area_w), area_w, area_h) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            buffer = self.layout(text, style, lo, area_w);
        }
        let Some(block) = Block::of(&buffer) else {
            return vec![0u8; (w as usize) * (h as usize) * 4];
        };
        let x0 = inset + left;
        let y0 = inset
            + top
            + match style.valign {
                VAlign::Top => 0.0,
                VAlign::Middle => ((area_h - block.height) / 2.0).max(0.0),
                VAlign::Bottom => (area_h - block.height).max(0.0),
            };

        // The glyphs, straight alpha, in their own colour (emoji keep theirs).
        let mut fill = Canvas::new(w, h);
        let [r, g, b, a] = style.color;
        let (ox, oy) = (x0.round() as i32, y0.round() as i32);
        buffer.draw(
            &mut self.fonts,
            &mut self.swash,
            Color::rgba(r, g, b, a),
            |x, y, gw, gh, color| {
                if color.a() == 0 {
                    return;
                }
                for dy in 0..gh as i32 {
                    for dx in 0..gw as i32 {
                        fill.over(
                            x + dx + ox,
                            y + dy + oy,
                            [color.r(), color.g(), color.b()],
                            f32::from(color.a()) / 255.0,
                        );
                    }
                }
            },
        );
        if style.outline.is_none() && style.shadow.is_none() && style.text_box.is_none() {
            return fill.pixels;
        }

        // Effects only where the text is, plus their reach.
        let text_rect = [x0 + block.left, y0, x0 + block.right, y0 + block.height];
        let reach = style.outline.map_or(0.0, |o| o.width)
            + style.shadow.map_or(0.0, |s| s.blur * 2.0 + s.offset)
            + style.text_box.map_or(0.0, |b| b.padding)
            + 2.0;
        let region = Region::around(text_rect, reach, w, h);
        let coverage = region.alphas(&fill);
        let outline = style.outline.map(|o| {
            let inside: Vec<bool> = coverage.iter().map(|a| *a >= 0.5).collect();
            let d2 = distance_squared(&inside, region.w, region.h);
            coverage
                .iter()
                .zip(d2)
                .map(|(a, d2)| (o.width + 0.5 - d2.sqrt() as f32).clamp(0.0, 1.0).max(*a))
                .collect::<Vec<f32>>()
        });
        let shape = outline.as_ref().unwrap_or(&coverage);
        let shadow = style.shadow.map(|s| {
            let mut blurred = shape.clone();
            box_blur(
                &mut blurred,
                region.w,
                region.h,
                (s.blur / 3.0).round() as usize,
            );
            let off = s.offset.round() as usize;
            let mut moved = vec![0.0f32; blurred.len()];
            for y in off..region.h {
                for x in off..region.w {
                    moved[y * region.w + x] = blurred[(y - off) * region.w + (x - off)];
                }
            }
            moved
        });

        // Box, shadow and outline go under the glyphs; where none of them
        // reaches, the glyphs stay as they are.
        let box_rect = style.text_box.map(|b| {
            (
                [
                    text_rect[0] - b.padding,
                    text_rect[1] - b.padding,
                    text_rect[2] + b.padding,
                    text_rect[3] + b.padding,
                ],
                b,
            )
        });
        for y in 0..region.h {
            for x in 0..region.w {
                let (px, py) = ((region.x + x) as i32, (region.y + y) as i32);
                let i = y * region.w + x;
                let mut under = Pixel::CLEAR;
                if let Some((rect, b)) = box_rect {
                    let cover =
                        rounded_rect_cover(rect, b.radius, px as f32 + 0.5, py as f32 + 0.5);
                    under.over(b.color, cover);
                }
                if let (Some(s), Some(shadow)) = (style.shadow, &shadow) {
                    under.over(s.color, shadow[i]);
                }
                if let (Some(o), Some(outline)) = (style.outline, &outline) {
                    under.over(o.color, outline[i]);
                }
                if under.a > 0.0 {
                    fill.under(px, py, under);
                }
            }
        }
        fill.pixels
    }
}

/// A straight-alpha colour being built up, 0 to 255 per channel.
#[derive(Clone, Copy)]
struct Pixel {
    rgb: [f32; 3],
    a: f32,
}

impl Pixel {
    const CLEAR: Self = Self {
        rgb: [0.0; 3],
        a: 0.0,
    };

    /// `color` at `cover` over this.
    fn over(&mut self, color: [u8; 4], cover: f32) {
        let alpha = cover * f32::from(color[3]) / 255.0;
        if alpha <= 0.0 {
            return;
        }
        let out = alpha + self.a * (1.0 - alpha);
        for c in 0..3 {
            self.rgb[c] =
                (f32::from(color[c]) * alpha + self.rgb[c] * self.a * (1.0 - alpha)) / out;
        }
        self.a = out;
    }
}

/// Whether laid-out text fits `width`×`height`.
fn fits(buffer: &Buffer, width: f32, height: f32) -> bool {
    Block::of(buffer).is_none_or(|b| b.right - b.left <= width + 0.5 && b.height <= height + 0.5)
}

/// The extent of laid-out text, relative to its buffer.
struct Block {
    left: f32,
    right: f32,
    height: f32,
}

impl Block {
    fn of(buffer: &Buffer) -> Option<Self> {
        let mut block: Option<Self> = None;
        for run in buffer.layout_runs() {
            if run.glyphs.is_empty() {
                continue;
            }
            let left = run.glyphs.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
            let right = run
                .glyphs
                .iter()
                .map(|g| g.x + g.w)
                .fold(f32::NEG_INFINITY, f32::max);
            let bottom = run.line_top + run.line_height;
            block = Some(match block {
                None => Self {
                    left,
                    right,
                    height: bottom,
                },
                Some(b) => Self {
                    left: b.left.min(left),
                    right: b.right.max(right),
                    height: b.height.max(bottom),
                },
            });
        }
        block
    }
}

/// An RGBA image with straight alpha and "over" compositing.
struct Canvas {
    w: u32,
    h: u32,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            pixels: vec![0; (w as usize) * (h as usize) * 4],
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as u32) < self.w && (y as u32) < self.h)
            .then(|| ((y as usize) * (self.w as usize) + x as usize) * 4)
    }

    fn get(&self, x: i32, y: i32) -> [u8; 4] {
        self.index(x, y).map_or([0; 4], |i| {
            [
                self.pixels[i],
                self.pixels[i + 1],
                self.pixels[i + 2],
                self.pixels[i + 3],
            ]
        })
    }

    /// Puts `below` under the pixel at (`x`, `y`).
    fn under(&mut self, x: i32, y: i32, below: Pixel) {
        let Some(i) = self.index(x, y) else {
            return;
        };
        let above = f32::from(self.pixels[i + 3]) / 255.0;
        let out = above + below.a * (1.0 - above);
        for c in 0..3 {
            let mixed = (f32::from(self.pixels[i + c]) * above
                + below.rgb[c] * below.a * (1.0 - above))
                / out;
            self.pixels[i + c] = mixed.round().clamp(0.0, 255.0) as u8;
        }
        self.pixels[i + 3] = (out * 255.0).round() as u8;
    }

    /// Straight-alpha "over".
    fn over(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let Some(i) = self.index(x, y) else {
            return;
        };
        let below = f32::from(self.pixels[i + 3]) / 255.0;
        let out = alpha + below * (1.0 - alpha);
        for c in 0..3 {
            let mixed = (f32::from(rgb[c]) * alpha
                + f32::from(self.pixels[i + c]) * below * (1.0 - alpha))
                / out;
            self.pixels[i + c] = mixed.round().clamp(0.0, 255.0) as u8;
        }
        self.pixels[i + 3] = (out * 255.0).round() as u8;
    }
}

/// The part of the image effects are computed in.
struct Region {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Region {
    fn around(rect: [f32; 4], reach: f32, w: u32, h: u32) -> Self {
        let clamp = |v: f32, max: u32| (v.floor().max(0.0) as usize).min(max as usize);
        let (x0, y0) = (clamp(rect[0] - reach, w), clamp(rect[1] - reach, h));
        let (x1, y1) = (
            clamp(rect[2] + reach + 1.0, w),
            clamp(rect[3] + reach + 1.0, h),
        );
        Self {
            x: x0,
            y: y0,
            w: x1.saturating_sub(x0),
            h: y1.saturating_sub(y0),
        }
    }

    /// The canvas's alpha over this region, 0 to 1.
    fn alphas(&self, canvas: &Canvas) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.w * self.h);
        for y in 0..self.h {
            for x in 0..self.w {
                let a = canvas.get((self.x + x) as i32, (self.y + y) as i32)[3];
                out.push(f32::from(a) / 255.0);
            }
        }
        out
    }
}

/// How much of the pixel centred on (`x`, `y`) a rounded rectangle covers
/// (anti-aliased over one pixel).
fn rounded_rect_cover(rect: [f32; 4], radius: f32, x: f32, y: f32) -> f32 {
    let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    let (hw, hh) = ((rect[2] - rect[0]) / 2.0, (rect[3] - rect[1]) / 2.0);
    let r = radius.min(hw).min(hh).max(0.0);
    let qx = (x - cx).abs() - (hw - r);
    let qy = (y - cy).abs() - (hh - r);
    let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
    (0.5 - outside).clamp(0.0, 1.0)
}

/// The squared distance from every pixel to the nearest `inside` one
/// (Felzenszwalb and Huttenlocher's exact transform, in two passes).
fn distance_squared(inside: &[bool], w: usize, h: usize) -> Vec<f64> {
    // Larger than any distance in the image, small enough to stay exact.
    let far = ((w * w + h * h) as f64 + 1.0) * 4.0;
    let mut grid: Vec<f64> = inside.iter().map(|i| if *i { 0.0 } else { far }).collect();
    let n = w.max(h);
    let (mut f, mut d) = (vec![0.0; n], vec![0.0; n]);
    let (mut v, mut z) = (vec![0usize; n], vec![0.0; n + 1]);
    for x in 0..w {
        for y in 0..h {
            f[y] = grid[y * w + x];
        }
        transform_1d(&f[..h], &mut d[..h], &mut v, &mut z);
        for y in 0..h {
            grid[y * w + x] = d[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&grid[y * w..(y + 1) * w]);
        transform_1d(&f[..w], &mut d[..w], &mut v, &mut z);
        grid[y * w..(y + 1) * w].copy_from_slice(&d[..w]);
    }
    grid
}

/// The 1D squared-distance transform of `f` into `d`: the lower envelope of
/// the parabolas rooted at each sample.
fn transform_1d(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    // Where the parabolas rooted at q and v[k] cross.
    let cross = |q: usize, p: usize| {
        let (qf, pf) = (q as f64, p as f64);
        ((f[q] + qf * qf) - (f[p] + pf * pf)) / (2.0 * qf - 2.0 * pf)
    };
    for q in 1..n {
        let mut s = cross(q, v[k]);
        // z[0] is -inf, so this stops at k = 0.
        while s <= z[k] {
            k -= 1;
            s = cross(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    let mut k = 0usize;
    for (q, out) in d.iter_mut().enumerate() {
        let qf = q as f64;
        while z[k + 1] < qf {
            k += 1;
        }
        let p = v[k] as f64;
        *out = (qf - p) * (qf - p) + f[v[k]];
    }
}

/// Three box blurs of `radius` (close to a Gaussian), zero outside.
fn box_blur(values: &mut [f32], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    let mut line = vec![0.0f32; w.max(h)];
    let size = (2 * radius + 1) as f32;
    // One pass over `count` lines of `len` values; `at(line, i)` indexes.
    let mut pass =
        |values: &mut [f32], len: usize, count: usize, at: &dyn Fn(usize, usize) -> usize| {
            for l in 0..count {
                let mut sum = 0.0f32;
                for i in 0..=radius.min(len - 1) {
                    sum += values[at(l, i)];
                }
                for (i, slot) in line.iter_mut().enumerate().take(len) {
                    *slot = sum / size;
                    if i + radius + 1 < len {
                        sum += values[at(l, i + radius + 1)];
                    }
                    if i >= radius {
                        sum -= values[at(l, i - radius)];
                    }
                }
                for (i, value) in line.iter().enumerate().take(len) {
                    values[at(l, i)] = *value;
                }
            }
        };
    for _ in 0..3 {
        pass(values, w, h, &|row, i| row * w + i);
        pass(values, h, w, &|col, i| i * w + col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_are_exact() {
        // One inside pixel in the middle of 7×5.
        let (w, h) = (7, 5);
        let mut inside = vec![false; w * h];
        inside[2 * w + 3] = true;
        let d2 = distance_squared(&inside, w, h);
        assert_eq!(d2[2 * w + 3], 0.0);
        assert_eq!(d2[2 * w + 5], 4.0);
        assert_eq!(d2[0], 9.0 + 4.0);
        assert_eq!(d2[4 * w + 6], 9.0 + 4.0);
        // Two inside pixels: each pixel is near the closer one.
        inside[w] = true;
        let d2 = distance_squared(&inside, w, h);
        assert_eq!(d2[0], 1.0);
        assert_eq!(d2[2 * w + 6], 9.0);
    }

    #[test]
    fn blur_keeps_the_total_away_from_edges() {
        let (w, h) = (21, 21);
        let mut v = vec![0.0f32; w * h];
        v[10 * w + 10] = 1.0;
        box_blur(&mut v, w, h, 2);
        let total: f32 = v.iter().sum();
        assert!((total - 1.0).abs() < 1e-4, "{total}");
        assert!(v[10 * w + 10] < 0.2 && v[10 * w + 12] > 0.0);
    }

    #[test]
    fn rounded_corners_are_cut() {
        let rect = [0.0, 0.0, 100.0, 50.0];
        assert_eq!(rounded_rect_cover(rect, 10.0, 50.0, 25.0), 1.0);
        assert_eq!(rounded_rect_cover(rect, 10.0, 0.5, 0.5), 0.0, "corner");
        assert_eq!(rounded_rect_cover(rect, 0.0, 0.5, 0.5), 1.0);
        assert_eq!(rounded_rect_cover(rect, 10.0, 120.0, 25.0), 0.0);
    }

    fn listed(family: &str, weight: u16, italic: bool) -> ListedFace<'_> {
        ListedFace {
            family,
            face: FontFace::new(weight, italic),
            normal_width: true,
        }
    }

    #[test]
    fn faces_are_grouped_by_family_with_their_weights() {
        let faces = [
            listed("Montserrat", 600, false),
            listed("Montserrat", 400, false),
            listed("Montserrat", 400, true),
            listed("montserrat", 700, false),
            listed("Montserrat", 600, false), // a second SemiBold: once
            listed(".SF NS", 400, false),
            listed("Arial", 400, false),
        ];
        let families = families_of(faces);
        let names: Vec<&str> = families.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Arial", "Montserrat"], "hidden fonts left out");
        let montserrat: Vec<String> = families[1].faces.iter().map(FontFace::name).collect();
        assert_eq!(montserrat, ["Regular", "Italic", "SemiBold", "Bold"]);
        assert_eq!(FontFace::new(300, true).name(), "Light Italic");
    }

    #[test]
    fn faces_keep_their_own_names_and_none_is_listed_twice() {
        let named = |weight, style: &str, normal_width| ListedFace {
            family: "Manrope",
            face: FontFace {
                weight,
                italic: false,
                style: Some(style.into()),
            },
            normal_width,
        };
        let faces = [
            // FB-61: Manrope's ExtraLight file says weight 250, which is
            // "Light" by number.
            named(250, "ExtraLight", true),
            named(300, "Light", true),
            // Text is drawn at normal width: no Condensed faces, not even
            // for a weight only they have.
            named(700, "Condensed Bold", false),
            named(700, "Bold", true),
            named(900, "Condensed Black", false),
            // The same name at another weight (static and variable files of
            // one family): once.
            named(200, "ExtraLight", true),
            listed("Manrope", 400, false),
        ];
        let families = families_of(faces);
        let faces: Vec<(u16, String)> = families[0]
            .faces
            .iter()
            .map(|f| (f.weight, f.name()))
            .collect();
        assert_eq!(
            faces,
            [
                (200, "ExtraLight".into()),
                (300, "Light".into()),
                (400, "Regular".into()),
                (700, "Bold".into()),
            ]
        );
        // A family with only Condensed faces keeps them.
        let condensed = families_of([ListedFace {
            normal_width: false,
            ..listed("Futura Condensed", 500, false)
        }]);
        assert_eq!(condensed[0].faces, [FontFace::new(500, false)]);
    }

    #[test]
    fn a_weight_axis_offers_the_standard_weights_in_its_range() {
        assert_eq!(
            standard_weights(200.0, 800.0, 200.0),
            [200, 300, 400, 500, 600, 700, 800]
        );
        assert_eq!(standard_weights(1.0, 1000.0, 400.0).len(), 9);
        // A narrow axis between two steps: its default.
        assert_eq!(standard_weights(420.0, 480.0, 450.4), [450]);
        // Not a font: the face as fontdb listed it.
        assert_eq!(typefaces(b"not a font", 0, 300), [(300, None)]);
    }

    #[test]
    fn weight_and_decorations_come_from_properties() {
        let style = TextStyle::from_props(&PropertyBag::new());
        assert_eq!(style.weight, 400);
        assert!(!style.underline && !style.strikethrough);
        let semibold = PropertyBag::new()
            .with(keys::FONT_WEIGHT, PropValue::Number(600.0))
            .with(keys::UNDERLINE, PropValue::Bool(true))
            .with(keys::STRIKETHROUGH, PropValue::Bool(true));
        let style = TextStyle::from_props(&semibold);
        assert_eq!((style.weight, style.drawn_weight()), (600, 600));
        assert!(style.underline && style.strikethrough);
        // Bold is at least Bold: a Light face becomes Bold, Black stays.
        let bold = |weight: f64| {
            TextStyle::from_props(
                &PropertyBag::new()
                    .with(keys::FONT_WEIGHT, PropValue::Number(weight))
                    .with(keys::BOLD, PropValue::Bool(true)),
            )
            .drawn_weight()
        };
        assert_eq!((bold(300.0), bold(900.0)), (700, 900));
        // An old project's bold text looks as before.
        let old = PropertyBag::new().with(keys::BOLD, PropValue::Bool(true));
        assert_eq!(TextStyle::from_props(&old).drawn_weight(), 700);
    }

    #[test]
    fn styles_come_from_properties() {
        let props = PropertyBag::new()
            .with(keys::FONT_SIZE, PropValue::Number(f64::NAN))
            .with(keys::OUTLINE_WIDTH, PropValue::Number(4.0))
            .with(keys::BOX, PropValue::Bool(true))
            .with(keys::VALIGN, PropValue::Text("bottom".into()));
        let style = TextStyle::from_props(&props);
        assert_eq!(style.size, 64.0, "not a number: the default");
        assert_eq!(style.outline.map(|o| o.width), Some(4.0));
        assert_eq!(style.text_box.map(|b| b.padding), Some(24.0));
        assert_eq!(style.valign, VAlign::Bottom);
        assert!(style.auto_fit && style.shadow.is_none());
        assert_eq!(style.padding, [0.0; 4]);
        // FB-38: padding for all sides, unless a side has its own.
        let padded = PropertyBag::new()
            .with(keys::PADDING, PropValue::Number(20.0))
            .with(keys::PADDING_TOP, PropValue::Number(5.0));
        assert_eq!(
            TextStyle::from_props(&padded).padding,
            [20.0, 5.0, 20.0, 20.0]
        );
    }
}
