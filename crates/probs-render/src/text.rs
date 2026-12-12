//! Static text layers (M2-04): text is shaped and rasterised on the CPU with
//! cosmic-text and system fonts into an RGBA image, which the compositor
//! uploads once and reuses until the text or its style changes.

use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap,
};

/// How a text block looks.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub family: String,
    /// In canvas pixels.
    pub size: f32,
    /// sRGB, straight alpha.
    pub color: [u8; 4],
    pub align: TextAlign,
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

pub struct TextRenderer {
    fonts: FontSystem,
    swash: SwashCache,
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRenderer {
    /// Loads the system fonts (takes a moment: do it once, off the UI thread).
    pub fn new() -> Self {
        Self {
            fonts: FontSystem::new(),
            swash: SwashCache::new(),
        }
    }

    /// Whether any font is available (a bare Linux CI machine may have none).
    pub fn has_fonts(&self) -> bool {
        self.fonts.db().faces().next().is_some()
    }

    /// Rasterises `text` into a `width`×`height` RGBA image (sRGB, straight
    /// alpha), wrapped to the width and centred vertically.
    pub fn rasterize(&mut self, text: &str, style: &TextStyle, width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width.max(1), height.max(1));
        let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
        if text.trim().is_empty() {
            return pixels;
        }
        let size = style.size.max(1.0);
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.2));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(Some(w as f32), None);
        let attrs = Attrs::new().family(Family::Name(&style.family));
        let align = match style.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(align));
        buffer.shape_until_scroll(&mut self.fonts, false);
        let text_height: f32 = buffer
            .layout_runs()
            .map(|run| run.line_top + run.line_height)
            .fold(0.0, f32::max);
        let offset_y = ((h as f32 - text_height) / 2.0).max(0.0).round() as i32;

        let [r, g, b, a] = style.color;
        buffer.draw(
            &mut self.fonts,
            &mut self.swash,
            Color::rgba(r, g, b, a),
            |x, y, gw, gh, color| {
                let coverage = color.a();
                if coverage == 0 {
                    return;
                }
                for dy in 0..gh as i32 {
                    for dx in 0..gw as i32 {
                        let (px, py) = (x + dx, y + dy + offset_y);
                        if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                            continue;
                        }
                        let i = ((py as usize) * (w as usize) + px as usize) * 4;
                        // Straight-alpha "over" with one colour per glyph.
                        let below = f32::from(pixels[i + 3]) / 255.0;
                        let above = f32::from(coverage) / 255.0;
                        let alpha = above + below * (1.0 - above);
                        pixels[i] = color.r();
                        pixels[i + 1] = color.g();
                        pixels[i + 2] = color.b();
                        pixels[i + 3] = (alpha * 255.0).round() as u8;
                    }
                }
            },
        );
        pixels
    }
}
