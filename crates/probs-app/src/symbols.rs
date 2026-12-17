//! Icons (FB-53, ADR-030): SF Symbols, drawn by macOS at the size and
//! screen scale they are shown at, kept as white textures and tinted per
//! use. Where a symbol can't be drawn (a Windows build later), its text
//! fallback is drawn instead.

use std::collections::HashMap;

use egui::{Color32, ColorImage, Context, Painter, Rect, TextureHandle, TextureOptions, Vec2};

/// Every icon the UI uses, by what it means.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Sym {
    Plus,
    Close,
    Gear,
    Link,
    Undo,
    Redo,
    Eye,
    EyeSlash,
    Lock,
    LockOpen,
    Warning,
    ChevronRight,
    ChevronDown,
    Play,
    Pause,
    Reset,
    Restart,
    Repeat,
    Refresh,
    More,
    AlignLeft,
    AlignCentre,
    AlignRight,
    AlignTop,
    AlignMiddle,
    AlignBottom,
    TextLeft,
    TextCentre,
    TextRight,
    Transition,
    Theme,
    Back60,
    Forward60,
    Antenna,
    Folder,
    Puzzle,
    Download,
    Hand,
    // Kinds of element (dock tiles, layer rows, the elements filter).
    Elements,
    Text,
    Image,
    Video,
    Audio,
    Slideshow,
    Colour,
    Timer,
    Clock,
    Camera,
    Display,
    Network,
    Cable,
    Lyrics,
    Bible,
    Message,
    Microphone,
    Hourglass,
    NoVideo,
    Stream,
    Pencil,
    ChevronLeft,
    ChevronUp,
    Previous,
    Next,
    MarkIn,
    MarkOut,
}

impl Sym {
    /// Every symbol, for the test that this Mac has each.
    #[cfg(test)]
    pub(crate) const ALL: &[Self] = &[
        Self::Plus,
        Self::Close,
        Self::Restart,
        Self::Repeat,
        Self::Gear,
        Self::Link,
        Self::Undo,
        Self::Redo,
        Self::Eye,
        Self::EyeSlash,
        Self::Lock,
        Self::LockOpen,
        Self::Warning,
        Self::ChevronRight,
        Self::ChevronDown,
        Self::Play,
        Self::Pause,
        Self::Reset,
        Self::Refresh,
        Self::More,
        Self::AlignLeft,
        Self::AlignCentre,
        Self::AlignRight,
        Self::AlignTop,
        Self::AlignMiddle,
        Self::AlignBottom,
        Self::TextLeft,
        Self::TextCentre,
        Self::TextRight,
        Self::Transition,
        Self::Theme,
        Self::Back60,
        Self::Forward60,
        Self::Antenna,
        Self::Folder,
        Self::Puzzle,
        Self::Download,
        Self::Hand,
        Self::Elements,
        Self::Text,
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Slideshow,
        Self::Colour,
        Self::Timer,
        Self::Clock,
        Self::Camera,
        Self::Display,
        Self::Network,
        Self::Cable,
        Self::Lyrics,
        Self::Bible,
        Self::Message,
        Self::Microphone,
        Self::Hourglass,
        Self::NoVideo,
        Self::Stream,
        Self::Pencil,
        Self::ChevronLeft,
        Self::ChevronUp,
        Self::Previous,
        Self::Next,
        Self::MarkIn,
        Self::MarkOut,
    ];

    /// Its name in SF Symbols.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Plus => "plus",
            Self::Close => "xmark",
            Self::Gear => "gearshape",
            Self::Link => "link",
            Self::Undo => "arrow.uturn.backward",
            Self::Redo => "arrow.uturn.forward",
            Self::Eye => "eye",
            Self::EyeSlash => "eye.slash",
            Self::Lock => "lock.fill",
            Self::LockOpen => "lock.open",
            Self::Warning => "exclamationmark.triangle.fill",
            Self::ChevronRight => "chevron.right",
            Self::ChevronDown => "chevron.down",
            Self::Play => "play.fill",
            Self::Pause => "pause.fill",
            Self::Reset => "arrow.counterclockwise",
            Self::Restart => "backward.end",
            Self::Repeat => "repeat",
            Self::Refresh => "arrow.clockwise",
            Self::More => "ellipsis",
            Self::AlignLeft => "align.horizontal.left",
            Self::AlignCentre => "align.horizontal.center",
            Self::AlignRight => "align.horizontal.right",
            Self::AlignTop => "align.vertical.top",
            Self::AlignMiddle => "align.vertical.center",
            Self::AlignBottom => "align.vertical.bottom",
            Self::TextLeft => "text.alignleft",
            Self::TextCentre => "text.aligncenter",
            Self::TextRight => "text.alignright",
            Self::Transition => "rectangle.righthalf.inset.filled.arrow.right",
            Self::Theme => "paintpalette",
            Self::Back60 => "gobackward.60",
            Self::Forward60 => "goforward.60",
            Self::Antenna => "antenna.radiowaves.left.and.right",
            Self::Folder => "folder",
            Self::Puzzle => "puzzlepiece.extension",
            Self::Download => "arrow.down.circle",
            Self::Hand => "hand.raised",
            Self::Elements => "square.grid.2x2",
            Self::Text => "textformat",
            Self::Image => "photo",
            Self::Video => "film",
            Self::Audio => "speaker.wave.2",
            Self::Slideshow => "photo.stack",
            Self::Colour => "paintbrush",
            Self::Timer => "timer",
            Self::Clock => "clock",
            Self::Camera => "video",
            Self::Display => "display",
            Self::Network => "dot.radiowaves.left.and.right",
            Self::Cable => "cable.connector",
            Self::Lyrics => "music.note.list",
            Self::Bible => "book",
            Self::Message => "text.bubble",
            Self::Microphone => "mic",
            Self::Hourglass => "hourglass",
            Self::NoVideo => "video.slash",
            Self::Stream => "dot.radiowaves.up.forward",
            Self::Pencil => "pencil",
            Self::ChevronLeft => "chevron.left",
            Self::ChevronUp => "chevron.up",
            Self::Previous => "backward.fill",
            Self::Next => "forward.fill",
            Self::MarkIn => "arrow.right.to.line",
            Self::MarkOut => "arrow.left.to.line",
        }
    }

    /// Drawn in its place where the symbol can't be.
    fn fallback(self) -> &'static str {
        match self {
            Self::Plus => "+",
            Self::AlignMiddle => "−",
            Self::Close => "×",
            Self::Undo | Self::Reset | Self::Repeat | Self::Back60 => "↺",
            Self::Restart => "⏮",
            Self::Redo | Self::Forward60 => "↻",
            Self::ChevronRight => "▸",
            Self::ChevronDown => "▾",
            Self::ChevronLeft => "◂",
            Self::ChevronUp => "▴",
            Self::Previous => "⏪",
            Self::Next => "⏩",
            Self::Pencil => "✎",
            Self::Play => "▶",
            Self::Pause => "⏸",
            Self::More => "…",
            Self::Warning => "⚠",
            Self::AlignLeft => "⇤",
            Self::AlignRight => "⇥",
            Self::AlignCentre => "↔",
            Self::AlignTop => "⤒",
            Self::AlignBottom => "⤓",
            _ => "•",
        }
    }
}

/// The icon of an element of `kind`: on its tile, its layer rows and the
/// Elements filter (FB-53).
pub(crate) fn of_kind(kind: &probs_core::model::SourceKind) -> Sym {
    use probs_core::model::SourceKind as K;
    match kind {
        K::Color => Sym::Colour,
        K::Image { .. } => Sym::Image,
        K::Video { .. } => Sym::Video,
        K::Audio { .. } => Sym::Audio,
        K::Slideshow(_) => Sym::Slideshow,
        K::Text => Sym::Text,
        K::Timer { .. } => Sym::Timer,
        K::VideoCountdown { .. } => Sym::Hourglass,
        K::Clock => Sym::Clock,
        K::StageMessage => Sym::Message,
        K::LyricsCurrent | K::LyricsNext => Sym::Lyrics,
        K::BibleVerse | K::BibleReference => Sym::Bible,
        K::Camera { .. } => Sym::Camera,
        K::DeckLinkIn { .. } => Sym::Cable,
        K::NdiIn { .. } => Sym::Network,
        K::ScreenCapture { .. } => Sym::Display,
        K::NoInput { .. } => Sym::NoVideo,
        K::LiveSound { .. } => Sym::Microphone,
    }
}

/// How heavy a symbol is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) enum Weight {
    #[default]
    Regular,
    Semibold,
}

impl Weight {
    /// AppKit's font weight.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn appkit(self) -> f64 {
        match self {
            Self::Regular => 0.0,
            Self::Semibold => 0.3,
        }
    }
}

/// A drawn symbol and its size in points; `None` when it can't be drawn.
type Drawn = Option<(TextureHandle, Vec2)>;

/// Symbols drawn so far, by symbol, size (quarter points), scale and weight.
#[derive(Clone, Default)]
struct Cache(HashMap<(Sym, u32, u32, Weight), Drawn>);

fn cache_id() -> egui::Id {
    egui::Id::unique("probs-symbols")
}

/// The texture of `sym` at `size` points, drawn the first time it is asked.
fn texture(ctx: &Context, sym: Sym, size: f32, weight: Weight) -> Drawn {
    let ppp = ctx.pixels_per_point();
    let key = (
        sym,
        (size * 4.0).round() as u32,
        (ppp * 100.0).round() as u32,
        weight,
    );
    if let Some(hit) = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Cache>(cache_id())
            .0
            .get(&key)
            .cloned()
    }) {
        return hit;
    }
    let drawn = draw(ctx, sym, size, weight, ppp);
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Cache>(cache_id())
            .0
            .insert(key, drawn.clone());
    });
    drawn
}

#[cfg(target_os = "macos")]
fn draw(ctx: &Context, sym: Sym, size: f32, weight: Weight, ppp: f32) -> Drawn {
    let image = probs_platform_macos::appearance::symbol(
        sym.name(),
        f64::from(size),
        weight.appkit(),
        f64::from(ppp),
    )?;
    let pixels = [image.width as usize, image.height as usize];
    let texture = ctx.load_texture(
        format!("symbol-{}", sym.name()),
        ColorImage::from_rgba_unmultiplied(pixels, &image.rgba),
        TextureOptions::LINEAR,
    );
    let points = Vec2::new(image.width as f32, image.height as f32) / ppp;
    Some((texture, points))
}

#[cfg(not(target_os = "macos"))]
fn draw(_: &Context, _: Sym, _: f32, _: Weight, _: f32) -> Drawn {
    None
}

/// Draws `sym` centred in `rect`, `size` points, in `colour`.
pub(crate) fn paint(
    ctx: &Context,
    painter: &Painter,
    rect: Rect,
    sym: Sym,
    size: f32,
    colour: Color32,
) {
    paint_weighted(ctx, painter, rect, sym, size, Weight::Regular, colour);
}

/// [`paint`] at another weight.
pub(crate) fn paint_weighted(
    ctx: &Context,
    painter: &Painter,
    rect: Rect,
    sym: Sym,
    size: f32,
    weight: Weight,
    colour: Color32,
) {
    match texture(ctx, sym, size, weight) {
        Some((texture, points)) => {
            // Snap to whole pixels, so the symbol stays crisp.
            let ppp = ctx.pixels_per_point();
            let min = ((rect.center().to_vec2() - points / 2.0) * ppp).round() / ppp;
            painter.image(
                texture.id(),
                Rect::from_min_size(min.to_pos2(), points),
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                colour,
            );
        }
        None => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                sym.fallback(),
                egui::FontId::proportional(size),
                colour,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_has_every_symbol() {
        let missing: Vec<&str> = Sym::ALL
            .iter()
            .filter(|s| {
                probs_platform_macos::appearance::symbol(s.name(), 13.0, 0.0, 2.0).is_none()
            })
            .map(|s| s.name())
            .collect();
        assert!(missing.is_empty(), "missing SF Symbols: {missing:?}");
    }

    #[test]
    fn a_symbol_is_drawn_once_per_size() {
        let ctx = Context::default();
        // The frame's textures (the font atlas) must be taken, as an app would.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let first = texture(&ctx, Sym::Plus, 13.0, Weight::Regular);
        let again = texture(&ctx, Sym::Plus, 13.0, Weight::Regular);
        assert_eq!(
            first.as_ref().map(|(t, _)| t.id()),
            again.as_ref().map(|(t, _)| t.id())
        );
    }
}
