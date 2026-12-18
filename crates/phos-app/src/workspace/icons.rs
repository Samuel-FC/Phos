//! Small icons (SF Symbols since FB-53): the eye and the lock of a layer
//! row (FB-23), and the warning sign of a file that is not found (FB-50).
//!
//! The usual state of each (visible, unlocked) is dim and the exception
//! stands out: a struck-through eye for a hidden layer, an amber closed
//! lock for a locked one. Hovering brightens an icon, to show it is a
//! button.

use egui::{Painter, Rect, Response, Sense, vec2};

use crate::symbols::{self, Sym};
use crate::theme::palette;

/// The size of an icon button.
const SIZE: f32 = 18.0;

/// A clickable icon with a tooltip; `paint` draws it into its square.
pub(super) fn toggle(
    ui: &mut egui::Ui,
    hint: &str,
    paint: impl FnOnce(&Painter, Rect, bool),
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(SIZE, SIZE), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 3.0, palette::BG_HOVER);
    }
    paint(ui.painter(), rect, hovered);
    response.on_hover_text(hint)
}

/// An eye: open and dim when visible, struck through and bright when hidden.
pub(super) fn eye(painter: &Painter, rect: Rect, visible: bool, hovered: bool) {
    let colour = match (visible, hovered) {
        (true, false) => palette::TEXT_DIM.gamma_multiply(0.55),
        (true, true) => palette::TEXT_DIM,
        (false, _) => palette::TEXT,
    };
    let sym = if visible { Sym::Eye } else { Sym::EyeSlash };
    symbols::paint(painter.ctx(), painter, rect, sym, 11.0, colour);
}

/// A padlock: closed and amber when locked, open and almost transparent
/// when not.
pub(super) fn lock(painter: &Painter, rect: Rect, locked: bool, hovered: bool) {
    let colour = match (locked, hovered) {
        (true, _) => palette::WARN,
        (false, false) => palette::TEXT_DIM.gamma_multiply(0.25),
        (false, true) => palette::TEXT_DIM,
    };
    let sym = if locked { Sym::Lock } else { Sym::LockOpen };
    symbols::paint(painter.ctx(), painter, rect, sym, 11.0, colour);
}

/// A warning sign with a tooltip that explains it (FB-50): not a button.
pub(super) fn warning(ui: &mut egui::Ui, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(SIZE, SIZE), Sense::hover());
    symbols::paint(
        ui.ctx(),
        ui.painter(),
        rect,
        Sym::Warning,
        12.0,
        palette::WARN,
    );
    response.on_hover_text(hint)
}
