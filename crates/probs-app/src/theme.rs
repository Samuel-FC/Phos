//! The ProBS dark theme (FB-53, ADR-030): macOS's dark greys and controls,
//! with the Mac's own accent colour.
//!
//! ProBS always uses its dark theme, whatever the macOS appearance: it runs in
//! dark rooms next to video monitors, and the live/preview colours are tuned
//! for a dark background. Live red and Preview green never follow the
//! accent colour.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Theme, ThemePreference, Visuals,
};

use crate::fonts;

/// The UI's colours: Apple's dark system greys, and the fixed cue colours.
pub(crate) mod palette {
    use egui::Color32;

    /// Window background, behind every panel.
    pub(crate) const BG_APP: Color32 = Color32::from_rgb(0x11, 0x11, 0x13);
    /// Panels and docks.
    pub(crate) const BG_PANEL: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1e);
    /// Controls at rest (buttons, fields, segmented pills), cards, dialogs.
    pub(crate) const BG_RAISED: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x2e);
    /// Hovered controls.
    pub(crate) const BG_HOVER: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3c);
    /// Default border.
    pub(crate) const BORDER: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3c);
    /// Hairlines between panels and sections.
    pub(crate) const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x30);
    /// Primary text.
    pub(crate) const TEXT: Color32 = Color32::from_rgb(0xeb, 0xeb, 0xef);
    /// Secondary text: labels, hints, metadata.
    pub(crate) const TEXT_DIM: Color32 = Color32::from_rgb(0xa8, 0xa8, 0xae);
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

    /// The Mac's accent colour (System Settings ▸ Appearance): selection,
    /// links, focus, the picked segment.
    pub(crate) fn accent() -> Color32 {
        let [r, g, b, _] = super::ACCENT
            .load(std::sync::atomic::Ordering::Relaxed)
            .to_be_bytes();
        Color32::from_rgb(r, g, b)
    }

    /// The accent faded into the panel: selected rows, pressed buttons.
    pub(crate) fn accent_bg() -> Color32 {
        mix(BG_PANEL, accent(), 0.28)
    }

    /// The border of a selected row or an active segment.
    pub(crate) fn accent_border() -> Color32 {
        mix(BG_PANEL, accent(), 0.6)
    }

    /// `a` → `b` by `t`.
    pub(crate) fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
        let c = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
        Color32::from_rgb(c(a.r(), b.r()), c(a.g(), b.g()), c(a.b(), b.b()))
    }
}

use palette::*;

/// macOS's default (blue) accent in dark mode, until the Mac's is read.
const DEFAULT_ACCENT: u32 = 0x0a84_ff00;
/// The accent colour as `0xRRGGBB00`.
static ACCENT: AtomicU32 = AtomicU32::new(DEFAULT_ACCENT);

/// How often the Mac's accent colour is looked up again: a change in
/// System Settings shows within this time.
const ACCENT_EVERY: Duration = Duration::from_secs(2);

/// The corner radius of buttons, fields and segmented pills.
pub(crate) const CONTROL_RADIUS: u8 = 6;
/// The height of a control row.
pub(crate) const CONTROL_HEIGHT: f32 = 22.0;

/// Applies the ProBS theme to an egui context: colours, fonts and text sizes.
pub(crate) fn apply(ctx: &egui::Context) {
    read_accent();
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
        style.spacing.interact_size.y = CONTROL_HEIGHT;
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    });
}

/// Reads the Mac's accent colour; true when it changed.
fn read_accent() -> bool {
    #[cfg(target_os = "macos")]
    if let Some([r, g, b]) = probs_platform_macos::appearance::accent_colour() {
        let new = u32::from_be_bytes([r, g, b, 0]);
        return ACCENT.swap(new, Ordering::Relaxed) != new;
    }
    false
}

/// Once a frame: follows a change of the Mac's accent colour.
pub(crate) fn follow_accent(ctx: &egui::Context) {
    #[derive(Clone, Copy)]
    struct Checked(Instant);
    let id = egui::Id::unique("probs-accent-checked");
    let due = ctx
        .data(|d| d.get_temp::<Checked>(id))
        .is_none_or(|c| c.0.elapsed() >= ACCENT_EVERY);
    if !due {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, Checked(Instant::now())));
    if read_accent() {
        ctx.set_visuals_of(Theme::Dark, visuals());
    }
}

/// The egui visuals for the ProBS dark theme: filled rounded controls
/// without borders, as macOS draws them in dark mode.
pub(crate) fn visuals() -> Visuals {
    let mut v = Visuals::dark();

    v.panel_fill = BG_PANEL;
    v.window_fill = BG_PANEL;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = BG_RAISED;
    v.text_edit_bg_color = Some(BG_RAISED);
    v.faint_bg_color = BG_RAISED;
    v.hyperlink_color = accent();
    v.warn_fg_color = WARN;
    v.error_fg_color = LIVE_TEXT;
    v.selection.bg_fill = mix(BG_PANEL, accent(), 0.55);
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.slider_trailing_fill = true;
    v.button_frame = true;

    let radius = CornerRadius::same(CONTROL_RADIUS);
    let w = &mut v.widgets;

    // Labels, separators and frames.
    w.noninteractive.bg_fill = BG_PANEL;
    w.noninteractive.weak_bg_fill = BG_PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = radius;

    // Buttons and inputs at rest: filled, no border.
    w.inactive.bg_fill = BG_RAISED;
    w.inactive.weak_bg_fill = BG_RAISED;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = radius;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = BG_HOVER;
    w.hovered.weak_bg_fill = BG_HOVER;
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    // Pressed, and a focused field: the accent's ring.
    w.active.bg_fill = mix(BG_HOVER, Color32::WHITE, 0.08);
    w.active.weak_bg_fill = mix(BG_HOVER, Color32::WHITE, 0.08);
    w.active.bg_stroke = Stroke::new(1.5, accent_border());
    w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = BG_HOVER;
    w.open.weak_bg_fill = BG_HOVER;
    w.open.bg_stroke = Stroke::NONE;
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
