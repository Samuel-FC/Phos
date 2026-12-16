//! The ProBS dark theme. Colours come from the mockup canvas (`mockups/canvas/`).
//!
//! ProBS always uses its dark theme, whatever the macOS appearance: it runs in
//! dark rooms next to video monitors, and the live/preview colours are tuned
//! for a dark background.

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Theme, ThemePreference, Visuals,
};

use crate::fonts;

/// Named colours from the mockups. Not all are used yet; the operator UI (M1)
/// uses the rest, so they are kept here as the single source of truth.
#[allow(
    dead_code,
    reason = "the full mockup palette, used progressively from M1"
)]
pub(crate) mod palette {
    use egui::Color32;

    /// Window background, behind every panel.
    pub(crate) const BG_APP: Color32 = Color32::from_rgb(0x0f, 0x11, 0x15);
    /// Panels and docks.
    pub(crate) const BG_PANEL: Color32 = Color32::from_rgb(0x17, 0x1a, 0x20);
    /// Raised surfaces: cards, buttons, dialogs.
    pub(crate) const BG_RAISED: Color32 = Color32::from_rgb(0x1d, 0x21, 0x28);
    /// Hovered surfaces.
    pub(crate) const BG_HOVER: Color32 = Color32::from_rgb(0x23, 0x28, 0x32);
    /// Default border.
    pub(crate) const BORDER: Color32 = Color32::from_rgb(0x2f, 0x35, 0x40);
    /// Hairlines between panels.
    pub(crate) const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x26, 0x2b, 0x33);
    /// Primary text.
    pub(crate) const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xeb);
    /// Secondary text: labels, hints, metadata.
    pub(crate) const TEXT_DIM: Color32 = Color32::from_rgb(0xa3, 0xab, 0xb7);
    /// Accent: selection, links, focus.
    pub(crate) const ACCENT: Color32 = Color32::from_rgb(0x8a, 0xb4, 0xf8);
    /// Accent background: selected rows, pressed buttons.
    pub(crate) const ACCENT_BG: Color32 = Color32::from_rgb(0x14, 0x24, 0x3a);
    /// The border of a selected row or an active segment (the mockups' selection blue).
    pub(crate) const ACCENT_BORDER: Color32 = Color32::from_rgb(0x2c, 0x4a, 0x6e);
    /// Live (program) frame and badges.
    pub(crate) const LIVE: Color32 = Color32::from_rgb(0xc6, 0x2a, 0x2f);
    /// Text on a live tint.
    pub(crate) const LIVE_TEXT: Color32 = Color32::from_rgb(0xff, 0x8f, 0x92);
    /// Preview frame and "ok" status.
    pub(crate) const PREVIEW: Color32 = Color32::from_rgb(0x6f, 0xdc, 0x9f);
    /// Warnings, e.g. an online-only Dropbox file.
    pub(crate) const WARN: Color32 = Color32::from_rgb(0xf2, 0xc9, 0x4c);
    /// A screen's dot when its outputs are on air (FB-12): a stronger green
    /// than the preview colour, so it stands out from the cue frames.
    pub(crate) const ON_AIR: Color32 = Color32::from_rgb(0x30, 0xd1, 0x58);
    /// A livestream on a bad connection (L-03): it drops packets.
    pub(crate) const ORANGE: Color32 = Color32::from_rgb(0xff, 0x9f, 0x0a);
    /// A livestream without a connection (L-03): brighter than [`LIVE`], so
    /// a small icon or word reads on a dark panel.
    pub(crate) const ALERT: Color32 = Color32::from_rgb(0xff, 0x45, 0x3a);
}

use palette::*;

/// Applies the ProBS theme to an egui context: colours, fonts and text sizes.
pub(crate) fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts::definitions());
    ctx.set_theme(ThemePreference::Dark);
    ctx.set_visuals_of(Theme::Dark, visuals());
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            // egui's default of 9 pt is too small to read across a dark room.
            (
                TextStyle::Small,
                FontId::new(11.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(13.0, FontFamily::Proportional),
            ),
            (TextStyle::Heading, fonts::semibold(18.0)),
            (TextStyle::Monospace, fonts::mono(12.0)),
        ]
        .into();
    });
}

/// The egui visuals for the ProBS dark theme.
pub(crate) fn visuals() -> Visuals {
    let mut v = Visuals::dark();

    v.panel_fill = BG_PANEL;
    v.window_fill = BG_RAISED;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(6);
    v.extreme_bg_color = BG_APP;
    v.faint_bg_color = BG_RAISED;
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARN;
    v.error_fg_color = LIVE_TEXT;
    v.selection.bg_fill = ACCENT_BG;
    v.selection.stroke = Stroke::new(1.0, ACCENT);

    let radius = CornerRadius::same(6);
    let w = &mut v.widgets;

    // Labels, separators and frames.
    w.noninteractive.bg_fill = BG_PANEL;
    w.noninteractive.weak_bg_fill = BG_PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = radius;

    // Buttons and inputs at rest.
    w.inactive.bg_fill = BG_RAISED;
    w.inactive.weak_bg_fill = BG_RAISED;
    w.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = radius;

    w.hovered.bg_fill = BG_HOVER;
    w.hovered.weak_bg_fill = BG_HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, TEXT_DIM);
    w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.hovered.corner_radius = radius;

    w.active.bg_fill = ACCENT_BG;
    w.active.weak_bg_fill = ACCENT_BG;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.active.corner_radius = radius;

    w.open.bg_fill = BG_HOVER;
    w.open.weak_bg_fill = BG_HOVER;
    w.open.bg_stroke = Stroke::new(1.0, BORDER);
    w.open.fg_stroke = Stroke::new(1.0, TEXT);
    w.open.corner_radius = radius;

    v
}

/// `wgpu` clear colour for the window background. The surface format is not
/// sRGB (egui outputs gamma-space colours), so the 8-bit values map directly.
pub(crate) fn clear_color() -> wgpu::Color {
    let [r, g, b, a] = BG_APP.to_array();
    wgpu::Color {
        r: f64::from(r) / 255.0,
        g: f64::from(g) / 255.0,
        b: f64::from(b) / 255.0,
        a: f64::from(a) / 255.0,
    }
}

#[cfg(test)]
mod tests {
    use super::palette::*;
    use egui::Color32;

    /// WCAG 2.x contrast ratio between two opaque colours.
    fn contrast(a: Color32, b: Color32) -> f64 {
        fn luminance(c: Color32) -> f64 {
            let lin = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        }
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// Operators read this UI from a distance in a dark room: primary text must
    /// meet WCAG AAA (7:1) and secondary text WCAG AA (4.5:1) on every surface.
    #[test]
    fn text_is_readable_on_every_surface() {
        for bg in [BG_APP, BG_PANEL, BG_RAISED, BG_HOVER] {
            assert!(contrast(TEXT, bg) >= 7.0, "TEXT on {bg:?}");
            assert!(contrast(TEXT_DIM, bg) >= 4.5, "TEXT_DIM on {bg:?}");
        }
    }

    #[test]
    fn visuals_are_dark() {
        let v = super::visuals();
        assert!(v.dark_mode);
        assert_eq!(v.panel_fill, BG_PANEL);
    }
}
