//! Small icons drawn with the painter, so they need no icon font (FB-23):
//! the eye and the lock of a layer row, and the warning sign of a file
//! that is not found (FB-50).
//!
//! The usual state of each (visible, unlocked) is dim and the exception
//! stands out: a struck-through eye for a hidden layer, an amber closed
//! lock for a locked one. Hovering brightens an icon, to show it is a
//! button.

use std::f32::consts::PI;

use egui::{Painter, Rect, Response, Sense, Shape, Stroke, pos2, vec2};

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
    let c = rect.center();
    let (w, h) = (6.5, 4.0);
    let steps = 12;
    let mut top = Vec::with_capacity(steps + 1);
    let mut bottom = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let x = -w + 2.0 * w * i as f32 / steps as f32;
        let k = 1.0 - (x / w).powi(2);
        top.push(pos2(c.x + x, c.y - h * k));
        bottom.push(pos2(c.x + x, c.y + h * k));
    }
    let stroke = Stroke::new(1.3, colour);
    painter.add(Shape::line(top, stroke));
    painter.add(Shape::line(bottom, stroke));
    painter.circle_filled(c, 1.8, colour);
    if !visible {
        painter.line_segment(
            [pos2(c.x - 6.0, c.y + 5.5), pos2(c.x + 6.0, c.y - 5.5)],
            Stroke::new(1.5, colour),
        );
    }
}

/// A padlock: closed and amber when locked, open and almost transparent
/// when not.
pub(super) fn lock(painter: &Painter, rect: Rect, locked: bool, hovered: bool) {
    let colour = match (locked, hovered) {
        (true, _) => palette::WARN,
        (false, false) => palette::TEXT_DIM.gamma_multiply(0.25),
        (false, true) => palette::TEXT_DIM,
    };
    let c = rect.center();
    let body = Rect::from_center_size(pos2(c.x, c.y + 2.5), vec2(10.0, 7.5));
    if locked {
        painter.rect_filled(body, 1.5, colour);
    } else {
        painter.rect_stroke(
            body,
            1.5,
            Stroke::new(1.2, colour),
            egui::StrokeKind::Inside,
        );
    }
    // The shackle: a half circle on two legs. Open, it is lifted and its
    // left leg is free.
    let r = 3.0;
    let lift = if locked { 0.0 } else { 2.5 };
    let base = body.top() - 1.0 - lift;
    let mut path = Vec::with_capacity(14);
    path.push(if locked {
        pos2(c.x - r, body.top())
    } else {
        pos2(c.x - r, base)
    });
    for i in 0..=10 {
        let a = PI * i as f32 / 10.0;
        path.push(pos2(c.x - r * a.cos(), base - r * a.sin()));
    }
    path.push(pos2(c.x + r, body.top()));
    painter.add(Shape::line(path, Stroke::new(1.3, colour)));
}

/// A warning sign with a tooltip that explains it (FB-50): not a button.
pub(super) fn warning(ui: &mut egui::Ui, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(SIZE, SIZE), Sense::hover());
    let painter = ui.painter();
    let c = rect.center();
    // A rounded-off triangle, filled amber, with a dark "!" in it.
    let (top, left, right) = (
        pos2(c.x, c.y - 6.5),
        pos2(c.x - 7.0, c.y + 5.5),
        pos2(c.x + 7.0, c.y + 5.5),
    );
    painter.add(Shape::convex_polygon(
        vec![top, right, left],
        palette::WARN,
        Stroke::new(1.5, palette::WARN),
    ));
    let mark = egui::Color32::from_rgb(0x1c, 0x1c, 0x1e);
    painter.line_segment(
        [pos2(c.x, c.y - 2.5), pos2(c.x, c.y + 1.5)],
        Stroke::new(1.6, mark),
    );
    painter.circle_filled(pos2(c.x, c.y + 3.6), 0.9, mark);
    response.on_hover_text(hint)
}
