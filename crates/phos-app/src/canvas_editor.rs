//! The canvas editor (M2-11): one scene of one screen (or, FB-10, one slide
//! of a slideshow), large, with handles to
//! move, resize and rotate its layers, snapping to the canvas and to the
//! other layers, and safe-area guides.
//!
//! It only reads the scene and returns [`EditorAction`]s. The workspace turns
//! them into commands, so every edit goes through the engine (which merges
//! the many small updates of one drag into one undo step).

use egui::{Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use phos_core::ids::ItemId;
use phos_core::model::{SceneItem, Transform};
use phos_render::thread::EditTarget;

use crate::theme::palette;

/// Handles this close to the pointer (points) are grabbed.
const GRAB: f32 = 7.0;
/// Snapping reaches this far (points on screen).
const SNAP: f32 = 8.0;
/// The rotation handle sits this far above the top edge (points).
const ROTATE_OFFSET: f32 = 24.0;
/// The smallest size a layer can be resized to (canvas pixels).
const MIN_SIZE: f32 = 4.0;
/// Room around the canvas for handles (points).
const MARGIN: f32 = 32.0;
const GUIDE: Color32 = Color32::from_rgb(0xff, 0x4f, 0xc8);
/// Corners first, so they win over edges on small layers.
const HANDLES: [(i8, i8); 8] = [
    (-1, -1),
    (1, -1),
    (1, 1),
    (-1, 1),
    (0, -1),
    (1, 0),
    (0, 1),
    (-1, 0),
];
/// Action safe (93 %) and title safe (90 %), as insets per side.
const SAFE_AREAS: [f32; 2] = [0.035, 0.05];

pub(crate) struct CanvasEditor {
    /// The scene or slide it edits.
    pub(crate) target: EditTarget,
    pub(crate) safe_areas: bool,
    pub(crate) snapping: bool,
    /// The scene's canvas Edit Slideshow was opened from: Done and Esc go
    /// back to it (FB-57).
    pub(crate) back_to: Option<EditTarget>,
    drag: Option<Drag>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Handle {
    Move,
    /// A corner or an edge: -1, 0 or 1 along each axis of the layer.
    Resize(i8, i8),
    Rotate,
}

struct Drag {
    item: ItemId,
    handle: Handle,
    /// Where the pointer went down, in canvas pixels.
    start: Pos2,
    from: Transform,
    last: Transform,
    /// Other picked layers moving with it, from where they were (FB-18).
    others: Vec<(ItemId, Transform)>,
    /// The guides the layer snapped to (x, y), drawn while dragging.
    guides: (Option<f32>, Option<f32>),
    /// The part of the canvas plane shown when it started (FB-31): kept
    /// while dragging, so the view doesn't zoom under the pointer.
    fit: Rect,
}

/// What the operator did in the editor.
#[derive(Debug, PartialEq)]
pub(crate) enum EditorAction {
    Select(Option<ItemId>),
    Update(ItemId, Transform),
}

/// Maps canvas pixels to points on screen.
#[derive(Clone, Copy)]
struct View {
    origin: Pos2,
    scale: f32,
}

impl View {
    fn to_screen(self, p: Pos2) -> Pos2 {
        self.origin + p.to_vec2() * self.scale
    }

    fn to_canvas(self, p: Pos2) -> Pos2 {
        ((p - self.origin) / self.scale).to_pos2()
    }
}

impl CanvasEditor {
    pub(crate) fn new(target: EditTarget) -> Self {
        Self {
            target,
            safe_areas: false,
            snapping: true,
            back_to: None,
            drag: None,
        }
    }

    /// Whether a layer is being dragged.
    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Draws the canvas in `area` with the layers' outlines and handles, and
    /// returns what the operator did. `items` are bottom first; `others`
    /// are the other picked layers, which move with the selected one.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        canvas: [u32; 2],
        items: &[SceneItem],
        texture: Option<egui::TextureId>,
        selected: Option<ItemId>,
        others: &[ItemId],
    ) -> Vec<EditorAction> {
        let response = ui.allocate_rect(area, Sense::click_and_drag());
        let painter = ui.painter_at(area);
        let (cw, ch) = (canvas[0].max(1) as f32, canvas[1].max(1) as f32);
        // FB-31: zoomed out to show the layers off the canvas too.
        let fit = match &self.drag {
            Some(drag) => drag.fit,
            None => fit_box(canvas, items),
        };
        let scale = ((area.width() - 2.0 * MARGIN) / fit.width())
            .min((area.height() - 2.0 * MARGIN) / fit.height())
            .max(0.0001);
        let view = View {
            origin: area.center() - fit.center().to_vec2() * scale,
            scale,
        };
        let image = Rect::from_min_max(view.to_screen(Pos2::ZERO), view.to_screen(pos2(cw, ch)));
        let modifiers = ui.input(|i| i.modifiers);
        let selected_item = selected.and_then(|id| items.iter().find(|i| i.id == id && i.visible));
        let editable = selected_item.filter(|i| !i.locked);
        // FB-31: the selected layer is grabbed first, as if it were on top.
        let pick = |p: Pos2| {
            editable
                .filter(|i| contains(&i.transform, p))
                .or_else(|| hit(items, p))
        };
        let mut actions = Vec::new();

        // Press: grab a handle of the selected layer, or the layer under the
        // pointer, or clear the selection.
        if response.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
        {
            let p = view.to_canvas(press);
            let grabbed = editable
                .and_then(|i| handle_at(&i.transform, view, press).map(|h| (i, h)))
                .or_else(|| pick(p).map(|i| (i, Handle::Move)));
            match grabbed {
                Some((item, handle)) => {
                    // A picked layer moves all of them, one alone itself.
                    let in_group = Some(item.id) == selected || others.contains(&item.id);
                    if !in_group {
                        actions.push(EditorAction::Select(Some(item.id)));
                    }
                    let group: Vec<(ItemId, Transform)> = if in_group && handle == Handle::Move {
                        items
                            .iter()
                            .filter(|i| {
                                i.id != item.id
                                    && !i.locked
                                    && (Some(i.id) == selected || others.contains(&i.id))
                            })
                            .map(|i| (i.id, i.transform))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    if !item.locked {
                        self.drag = Some(Drag {
                            item: item.id,
                            handle,
                            start: p,
                            from: item.transform,
                            last: item.transform,
                            others: group,
                            guides: (None, None),
                            fit,
                        });
                    }
                }
                None if selected.is_some() => actions.push(EditorAction::Select(None)),
                None => {}
            }
        }
        if response.dragged()
            && let (Some(drag), Some(pos)) = (self.drag.as_mut(), response.interact_pointer_pos())
        {
            let pointer = view.to_canvas(pos);
            let reach = (self.snapping && !modifiers.command).then_some(SNAP / scale);
            let guides = Guides::new(canvas, items, drag.item, self.safe_areas);
            let (t, snapped) = match drag.handle {
                Handle::Move => {
                    let delta = (pointer - drag.start).round();
                    snap_move(moved(&drag.from, delta), &guides, reach)
                }
                Handle::Resize(hx, hy) => {
                    let t = resized(&drag.from, hx, hy, pointer.round(), modifiers.shift);
                    if modifiers.shift {
                        (t, (None, None))
                    } else {
                        snap_resize(t, hx, hy, &guides, reach)
                    }
                }
                Handle::Rotate => {
                    let step = if modifiers.shift {
                        Some(15.0)
                    } else {
                        reach.map(|_| 90.0)
                    };
                    let t = rotated(&drag.from, drag.start, pointer, step, !modifiers.shift);
                    (t, (None, None))
                }
            };
            drag.guides = snapped;
            if t != drag.last {
                drag.last = t;
                actions.push(EditorAction::Update(drag.item, t));
                let delta = vec2(t.x - drag.from.x, t.y - drag.from.y);
                for (id, from) in &drag.others {
                    actions.push(EditorAction::Update(*id, moved(from, delta)));
                }
            }
        }
        if response.drag_stopped() {
            self.drag = None;
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let on_handle = editable.is_some_and(|i| handle_at(&i.transform, view, pos).is_some());
            let id = pick(view.to_canvas(pos)).map(|i| i.id);
            if !on_handle && id != selected {
                actions.push(EditorAction::Select(id));
            }
        }

        // Arrow keys nudge the selected layer (⇧: 10 px).
        if let Some(item) = editable
            && self.drag.is_none()
            && !ui.ctx().egui_wants_keyboard_input()
        {
            let step = if modifiers.shift { 10.0 } else { 1.0 };
            let delta = ui.input(|i| {
                let mut d = Vec2::ZERO;
                for (key, dir) in [
                    (egui::Key::ArrowLeft, vec2(-1.0, 0.0)),
                    (egui::Key::ArrowRight, vec2(1.0, 0.0)),
                    (egui::Key::ArrowUp, vec2(0.0, -1.0)),
                    (egui::Key::ArrowDown, vec2(0.0, 1.0)),
                ] {
                    if i.key_pressed(key) {
                        d += dir * step;
                    }
                }
                d
            });
            if delta != Vec2::ZERO {
                actions.push(EditorAction::Update(item.id, moved(&item.transform, delta)));
                for other in items
                    .iter()
                    .filter(|i| others.contains(&i.id) && !i.locked && i.visible)
                {
                    actions.push(EditorAction::Update(
                        other.id,
                        moved(&other.transform, delta),
                    ));
                }
            }
        }

        // Cursor.
        if let Some(hover) = response.hover_pos() {
            let handle = match &self.drag {
                Some(drag) => Some(drag.handle),
                None => editable
                    .and_then(|i| handle_at(&i.transform, view, hover))
                    .or_else(|| pick(view.to_canvas(hover)).map(|_| Handle::Move)),
            };
            if let Some(handle) = handle {
                ui.ctx()
                    .set_cursor_icon(cursor(handle, self.drag.is_some()));
            }
        }

        // Drawing: the canvas, safe areas, outlines, handles, guides.
        painter.rect_filled(area, 0.0, palette::BG_APP);
        match texture {
            Some(texture) => painter.image(
                texture,
                image,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            ),
            None => painter.rect_filled(image, 0.0, Color32::BLACK),
        };
        painter.rect_stroke(
            image,
            0.0,
            Stroke::new(1.0, palette::BORDER),
            StrokeKind::Outside,
        );
        if self.safe_areas {
            for (inset, alpha) in SAFE_AREAS.into_iter().zip([110, 170]) {
                let margin = image.size() * inset;
                painter.rect_stroke(
                    Rect::from_min_max(image.min + margin, image.max - margin),
                    0.0,
                    Stroke::new(1.0, Color32::from_white_alpha(alpha)),
                    StrokeKind::Inside,
                );
            }
            let c = image.center();
            let stroke = Stroke::new(1.0, Color32::from_white_alpha(170));
            painter.line_segment([c - vec2(12.0, 0.0), c + vec2(12.0, 0.0)], stroke);
            painter.line_segment([c - vec2(0.0, 12.0), c + vec2(0.0, 12.0)], stroke);
        }
        let hovered = response
            .hover_pos()
            .and_then(|h| pick(view.to_canvas(h)))
            .map(|i| i.id);
        for item in items.iter().filter(|i| i.visible) {
            if Some(item.id) == selected {
                continue;
            }
            if others.contains(&item.id) {
                outline(
                    &painter,
                    &item.transform,
                    view,
                    Stroke::new(1.5, palette::accent()),
                );
                continue;
            }
            let colour = if Some(item.id) == hovered {
                palette::accent().gamma_multiply(0.7)
            } else {
                Color32::from_white_alpha(36)
            };
            outline(&painter, &item.transform, view, Stroke::new(1.0, colour));
        }
        if let Some(item) = selected_item {
            let colour = if item.locked {
                palette::TEXT_DIM
            } else {
                palette::accent()
            };
            outline(&painter, &item.transform, view, Stroke::new(1.5, colour));
            if !item.locked {
                let t = &item.transform;
                let top = view.to_screen(handle_point(t, 0, -1));
                let knob = view.to_screen(rotate_handle(t, ROTATE_OFFSET / scale));
                painter.line_segment([top, knob], Stroke::new(1.0, colour));
                painter.circle(knob, 5.0, palette::BG_PANEL, Stroke::new(1.5, colour));
                for (hx, hy) in HANDLES {
                    let p = view.to_screen(handle_point(t, hx, hy));
                    let r = Rect::from_center_size(p, vec2(8.0, 8.0));
                    painter.rect_filled(r, 1.0, Color32::WHITE);
                    painter.rect_stroke(r, 1.0, Stroke::new(1.0, colour), StrokeKind::Outside);
                }
            }
        }
        if let Some(drag) = &self.drag {
            let stroke = Stroke::new(1.0, GUIDE);
            if let Some(x) = drag.guides.0 {
                let x = view.to_screen(pos2(x, 0.0)).x;
                painter.line_segment([pos2(x, image.min.y), pos2(x, image.max.y)], stroke);
            }
            if let Some(y) = drag.guides.1 {
                let y = view.to_screen(pos2(0.0, y)).y;
                painter.line_segment([pos2(image.min.x, y), pos2(image.max.x, y)], stroke);
            }
        }
        actions
    }
}

fn cursor(handle: Handle, dragging: bool) -> CursorIcon {
    match handle {
        Handle::Move if dragging => CursorIcon::Grabbing,
        Handle::Move => CursorIcon::Move,
        Handle::Rotate => CursorIcon::Alias,
        Handle::Resize(0, _) => CursorIcon::ResizeVertical,
        Handle::Resize(_, 0) => CursorIcon::ResizeHorizontal,
        Handle::Resize(hx, hy) if hx == hy => CursorIcon::ResizeNwSe,
        Handle::Resize(..) => CursorIcon::ResizeNeSw,
    }
}

fn outline(painter: &egui::Painter, t: &Transform, view: View, stroke: Stroke) {
    let points = corners(t).map(|p| view.to_screen(p)).to_vec();
    painter.add(Shape::closed_line(points, stroke));
}

/// The topmost visible layer at `p` (canvas pixels) that isn't locked: a
/// locked layer is only selected in the Layers pane (FB-31).
fn hit(items: &[SceneItem], p: Pos2) -> Option<&SceneItem> {
    items
        .iter()
        .rev()
        .filter(|i| i.visible && !i.locked)
        .find(|i| contains(&i.transform, p))
}

/// The part of the canvas plane to show (canvas pixels): the canvas, and
/// every visible layer, also where it is off the canvas (FB-31).
fn fit_box(canvas: [u32; 2], items: &[SceneItem]) -> Rect {
    let size = vec2(canvas[0].max(1) as f32, canvas[1].max(1) as f32);
    items
        .iter()
        .filter(|i| i.visible)
        .map(|i| bounds(&i.transform))
        .filter(|b| b.is_finite())
        .fold(Rect::from_min_size(Pos2::ZERO, size), Rect::union)
}

/// The handle of `t` under the pointer (`pointer` in screen points).
fn handle_at(t: &Transform, view: View, pointer: Pos2) -> Option<Handle> {
    let knob = view.to_screen(rotate_handle(t, ROTATE_OFFSET / view.scale));
    if knob.distance(pointer) <= GRAB + 2.0 {
        return Some(Handle::Rotate);
    }
    HANDLES
        .into_iter()
        .find(|&(hx, hy)| view.to_screen(handle_point(t, hx, hy)).distance(pointer) <= GRAB)
        .map(|(hx, hy)| Handle::Resize(hx, hy))
}

fn center(t: &Transform) -> Pos2 {
    pos2(t.x + t.width / 2.0, t.y + t.height / 2.0)
}

/// Rotates `v` clockwise on screen (y points down) by `degrees`.
fn rotate(v: Vec2, degrees: f32) -> Vec2 {
    let (s, c) = degrees.to_radians().sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// A point given in the layer's own axes (pixels from its centre).
fn local_point(t: &Transform, x: f32, y: f32) -> Pos2 {
    center(t) + rotate(vec2(x, y), t.rotation)
}

fn handle_point(t: &Transform, hx: i8, hy: i8) -> Pos2 {
    local_point(
        t,
        f32::from(hx) * t.width / 2.0,
        f32::from(hy) * t.height / 2.0,
    )
}

fn rotate_handle(t: &Transform, offset: f32) -> Pos2 {
    local_point(t, 0.0, -t.height / 2.0 - offset)
}

fn corners(t: &Transform) -> [Pos2; 4] {
    [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(hx, hy)| handle_point(t, hx, hy))
}

fn contains(t: &Transform, p: Pos2) -> bool {
    let local = rotate(p - center(t), -t.rotation);
    local.x.abs() <= t.width / 2.0 && local.y.abs() <= t.height / 2.0
}

/// The axis-aligned box around a (possibly rotated) layer.
pub(crate) fn bounds(t: &Transform) -> Rect {
    Rect::from_points(&corners(t))
}

fn moved(from: &Transform, delta: Vec2) -> Transform {
    Transform {
        x: from.x + delta.x,
        y: from.y + delta.y,
        ..*from
    }
}

/// Drags handle (`hx`, `hy`) to `pointer`: the opposite corner or edge stays
/// where it is, also for a rotated layer. `keep_aspect` (⇧ on a corner)
/// keeps the proportions.
fn resized(from: &Transform, hx: i8, hy: i8, pointer: Pos2, keep_aspect: bool) -> Transform {
    let (fx, fy) = (f32::from(hx), f32::from(hy));
    let anchor = local_point(from, -fx * from.width / 2.0, -fy * from.height / 2.0);
    let d = rotate(pointer - anchor, -from.rotation);
    let mut width = if hx == 0 {
        from.width
    } else {
        (d.x * fx).max(MIN_SIZE)
    };
    let mut height = if hy == 0 {
        from.height
    } else {
        (d.y * fy).max(MIN_SIZE)
    };
    if keep_aspect && hx != 0 && hy != 0 && from.width > 0.0 && from.height > 0.0 {
        let s = (width / from.width).max(height / from.height);
        width = (from.width * s).max(MIN_SIZE);
        height = (from.height * s).max(MIN_SIZE);
    }
    let c = anchor + rotate(vec2(fx * width / 2.0, fy * height / 2.0), from.rotation);
    Transform {
        x: c.x - width / 2.0,
        y: c.y - height / 2.0,
        width,
        height,
        ..*from
    }
}

/// Turns the layer around its centre by the angle the pointer moved through.
/// `step` rounds the angle (⇧: 15°); with `near` it only snaps when within
/// 3° of a step (to straighten a layer without forcing steps).
fn rotated(
    from: &Transform,
    start: Pos2,
    pointer: Pos2,
    step: Option<f32>,
    near: bool,
) -> Transform {
    let c = center(from);
    let turn = ((pointer - c).angle() - (start - c).angle()).to_degrees();
    let mut degrees = normalise(from.rotation + turn);
    if let Some(step) = step {
        let rounded = normalise((degrees / step).round() * step);
        if !near || (rounded - degrees).abs() <= 3.0 {
            degrees = rounded;
        }
    }
    Transform {
        rotation: (degrees * 10.0).round() / 10.0,
        ..*from
    }
}

/// An angle in (-180, 180].
fn normalise(degrees: f32) -> f32 {
    let d = degrees.rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// Lines a moving layer snaps to: the canvas edges and centre, the
/// safe-area borders while they show (FB-11), and the edges and centres of
/// the other visible layers.
struct Guides {
    x: Vec<f32>,
    y: Vec<f32>,
}

impl Guides {
    fn new(canvas: [u32; 2], items: &[SceneItem], moving: ItemId, safe_areas: bool) -> Self {
        let (w, h) = (canvas[0] as f32, canvas[1] as f32);
        let mut x = vec![0.0, w / 2.0, w];
        let mut y = vec![0.0, h / 2.0, h];
        if safe_areas {
            for inset in SAFE_AREAS {
                x.extend([w * inset, w * (1.0 - inset)]);
                y.extend([h * inset, h * (1.0 - inset)]);
            }
        }
        for item in items.iter().filter(|i| i.visible && i.id != moving) {
            let b = bounds(&item.transform);
            x.extend([b.min.x, b.center().x, b.max.x]);
            y.extend([b.min.y, b.center().y, b.max.y]);
        }
        Self { x, y }
    }
}

/// The smallest shift that puts one of `edges` on a guide within `reach`,
/// and that guide.
fn nearest(edges: &[f32], guides: &[f32], reach: f32) -> Option<(f32, f32)> {
    edges
        .iter()
        .flat_map(|e| guides.iter().map(move |g| (g - e, *g)))
        .filter(|(d, _)| d.abs() <= reach)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

type Snapped = (Option<f32>, Option<f32>);

/// Snaps a moved layer's box (left, centre, right; top, middle, bottom).
fn snap_move(mut t: Transform, guides: &Guides, reach: Option<f32>) -> (Transform, Snapped) {
    let Some(reach) = reach else {
        return (t, (None, None));
    };
    let b = bounds(&t);
    let gx = nearest(&[b.min.x, b.center().x, b.max.x], &guides.x, reach).map(|(d, g)| {
        t.x += d;
        g
    });
    let gy = nearest(&[b.min.y, b.center().y, b.max.y], &guides.y, reach).map(|(d, g)| {
        t.y += d;
        g
    });
    (t, (gx, gy))
}

/// Snaps the edges a resize moves (unrotated layers only).
fn snap_resize(
    mut t: Transform,
    hx: i8,
    hy: i8,
    guides: &Guides,
    reach: Option<f32>,
) -> (Transform, Snapped) {
    let Some(reach) = reach.filter(|_| t.rotation == 0.0) else {
        return (t, (None, None));
    };
    let mut gx = None;
    let mut gy = None;
    match hx {
        1 => {
            if let Some((d, g)) = nearest(&[t.x + t.width], &guides.x, reach)
                && t.width + d >= MIN_SIZE
            {
                t.width += d;
                gx = Some(g);
            }
        }
        -1 => {
            if let Some((d, g)) = nearest(&[t.x], &guides.x, reach)
                && t.width - d >= MIN_SIZE
            {
                t.x += d;
                t.width -= d;
                gx = Some(g);
            }
        }
        _ => {}
    }
    match hy {
        1 => {
            if let Some((d, g)) = nearest(&[t.y + t.height], &guides.y, reach)
                && t.height + d >= MIN_SIZE
            {
                t.height += d;
                gy = Some(g);
            }
        }
        -1 => {
            if let Some((d, g)) = nearest(&[t.y], &guides.y, reach)
                && t.height - d >= MIN_SIZE
            {
                t.y += d;
                t.height -= d;
                gy = Some(g);
            }
        }
        _ => {}
    }
    (t, (gx, gy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Transform {
        Transform {
            x,
            y,
            width,
            height,
            ..Transform::default()
        }
    }

    fn close(a: Transform, b: Transform) -> bool {
        (a.x - b.x).abs() < 0.01
            && (a.y - b.y).abs() < 0.01
            && (a.width - b.width).abs() < 0.01
            && (a.height - b.height).abs() < 0.01
            && (a.rotation - b.rotation).abs() < 0.01
    }

    #[test]
    fn resizing_keeps_the_opposite_corner() {
        let t = rect(100.0, 100.0, 200.0, 100.0);
        // Bottom-right corner dragged out by 50 × 20.
        let r = resized(&t, 1, 1, pos2(350.0, 220.0), false);
        assert!(close(r, rect(100.0, 100.0, 250.0, 120.0)), "{r:?}");
        // Top-left corner dragged in.
        let r = resized(&t, -1, -1, pos2(150.0, 110.0), false);
        assert!(close(r, rect(150.0, 110.0, 150.0, 90.0)), "{r:?}");
        // The left edge changes only the width.
        let r = resized(&t, -1, 0, pos2(50.0, 999.0), false);
        assert!(close(r, rect(50.0, 100.0, 250.0, 100.0)), "{r:?}");
        // ⇧ keeps 2:1.
        let r = resized(&t, 1, 1, pos2(500.0, 150.0), true);
        assert!(close(r, rect(100.0, 100.0, 400.0, 200.0)), "{r:?}");
        // Never smaller than the minimum, even when dragged past the anchor.
        let r = resized(&t, 1, 1, pos2(0.0, 0.0), false);
        assert_eq!((r.width, r.height), (MIN_SIZE, MIN_SIZE));
    }

    #[test]
    fn resizing_a_rotated_layer_keeps_its_anchor_on_screen() {
        let mut t = rect(0.0, 0.0, 200.0, 100.0);
        t.rotation = 90.0;
        let anchor = handle_point(&t, -1, -1);
        let corner = handle_point(&t, 1, 1);
        // Drag the opposite corner 30 px further along the layer's width
        // axis, which points down on screen after 90°.
        let r = resized(&t, 1, 1, corner + vec2(0.0, 30.0), false);
        assert!((r.width - 230.0).abs() < 0.01 && (r.height - 100.0).abs() < 0.01);
        let moved_anchor = handle_point(&r, -1, -1);
        assert!(
            moved_anchor.distance(anchor) < 0.01,
            "{moved_anchor:?} vs {anchor:?}"
        );
    }

    #[test]
    fn hit_testing_follows_rotation_and_stacking() {
        let mut t = rect(0.0, 0.0, 200.0, 20.0);
        t.rotation = 90.0;
        // A 200 × 20 bar turned upright around its centre (100, 10).
        assert!(contains(&t, pos2(100.0, 90.0)));
        assert!(!contains(&t, pos2(180.0, 10.0)));
        let item = |id: ItemId, visible| SceneItem {
            id,
            source: phos_core::ids::SourceId::new(),
            name: None,
            transform: rect(0.0, 0.0, 100.0, 100.0),
            opacity: 1.0,
            visible,
            locked: false,
            blend: Default::default(),
            overrides: Default::default(),
            hide_after: None,
        };
        let (bottom, top, hidden) = (ItemId::new(), ItemId::new(), ItemId::new());
        let items = [item(bottom, true), item(top, true), item(hidden, false)];
        assert_eq!(hit(&items, pos2(50.0, 50.0)).map(|i| i.id), Some(top));
        assert_eq!(hit(&items, pos2(150.0, 50.0)).map(|i| i.id), None);
    }

    #[test]
    fn moving_snaps_to_the_canvas_and_other_layers() {
        let guides = Guides {
            x: vec![0.0, 960.0, 1920.0, 500.0],
            y: vec![0.0, 540.0, 1080.0],
        };
        // Centre 3 px off the canvas centre: snapped onto it.
        let (t, g) = snap_move(rect(757.0, 300.0, 400.0, 100.0), &guides, Some(8.0));
        assert_eq!((t.x, g.0), (760.0, Some(960.0)));
        // Nothing near on y.
        assert_eq!((t.y, g.1), (300.0, None));
        // Left edge 6 px from another layer's edge.
        let (t, g) = snap_move(rect(506.0, 1.0, 100.0, 100.0), &guides, Some(8.0));
        assert_eq!((t.x, t.y, g), (500.0, 0.0, (Some(500.0), Some(0.0))));
        // Snapping off (⌘): unchanged.
        let (t, g) = snap_move(rect(506.0, 1.0, 100.0, 100.0), &guides, None);
        assert_eq!((t.x, t.y, g), (506.0, 1.0, (None, None)));
    }

    #[test]
    fn safe_area_borders_are_guides_while_shown() {
        let item = layer(rect(0.0, 0.0, 10.0, 10.0));
        let hidden = Guides::new([1920, 1080], &[], item.id, false);
        assert_eq!(hidden.x, [0.0, 960.0, 1920.0]);
        let shown = Guides::new([1920, 1080], &[], item.id, true);
        // Action safe 3.5 % and title safe 5 % in from each edge.
        for x in [67.2, 1852.8, 96.0, 1824.0] {
            assert!(
                shown.x.iter().any(|g| (g - x).abs() < 0.01),
                "{x} in {:?}",
                shown.x
            );
        }
        for y in [37.8, 1042.2, 54.0, 1026.0] {
            assert!(
                shown.y.iter().any(|g| (g - y).abs() < 0.01),
                "{y} in {:?}",
                shown.y
            );
        }
        // A title dragged 4 px past title safe lands on it.
        let (t, g) = snap_move(rect(100.0, 50.0, 400.0, 100.0), &shown, Some(8.0));
        assert_eq!((t.x, t.y), (96.0, 54.0));
        assert_eq!(g, (Some(96.0), Some(54.0)));
    }

    #[test]
    fn resizing_snaps_the_moving_edge() {
        let guides = Guides {
            x: vec![0.0, 960.0, 1920.0],
            y: vec![0.0, 540.0, 1080.0],
        };
        let (t, g) = snap_resize(rect(100.0, 100.0, 1815.0, 100.0), 1, 0, &guides, Some(8.0));
        assert_eq!((t.x, t.width, g.0), (100.0, 1820.0, Some(1920.0)));
        let (t, _) = snap_resize(rect(4.0, 100.0, 200.0, 100.0), -1, 0, &guides, Some(8.0));
        assert_eq!((t.x, t.width), (0.0, 204.0));
    }

    /// Drives the real widget with pointer events: press on a layer, drag,
    /// release. Returns every action, in order.
    fn drag_in_editor(
        items: &[SceneItem],
        from: Pos2,
        to: Pos2,
        modifiers: egui::Modifiers,
    ) -> Vec<EditorAction> {
        drag_with_selection(items, None, from, to, modifiers)
    }

    /// As [`drag_in_editor`], with a layer selected (in the Layers pane) first.
    fn drag_with_selection(
        items: &[SceneItem],
        mut selected: Option<ItemId>,
        from: Pos2,
        to: Pos2,
        modifiers: egui::Modifiers,
    ) -> Vec<EditorAction> {
        let ctx = egui::Context::default();
        let mut editor = CanvasEditor::new(EditTarget::Scene(
            phos_core::ids::ScreenId::new(),
            phos_core::ids::SceneId::new(),
        ));
        // 1920 × 1080 at half size, plus the margin: the canvas starts at
        // (32, 32), unless layers off the canvas zoom it out.
        let area =
            Rect::from_min_size(Pos2::ZERO, vec2(960.0 + 2.0 * MARGIN, 540.0 + 2.0 * MARGIN));
        let fit = fit_box([1920, 1080], items);
        let scale = ((area.width() - 2.0 * MARGIN) / fit.width())
            .min((area.height() - 2.0 * MARGIN) / fit.height());
        let origin = area.center() - fit.center().to_vec2() * scale;
        let screen = |p: Pos2| origin + p.to_vec2() * scale;
        let (from, to) = (screen(from), screen(to));
        let mut frames: Vec<Vec<egui::Event>> = vec![vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(from),
        ]];
        frames.push(vec![egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers,
        }]);
        for step in 1..=10 {
            frames.push(vec![egui::Event::PointerMoved(
                from + (to - from) * (step as f32 / 10.0),
            )]);
        }
        frames.push(vec![egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers,
        }]);
        frames.push(Vec::new());
        let mut actions = Vec::new();
        for (n, events) in frames.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(area),
                time: Some(n as f64 * 0.016),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                for action in editor.show(ui, area, [1920, 1080], items, None, selected, &[]) {
                    if let EditorAction::Select(id) = action {
                        selected = id;
                    }
                    actions.push(action);
                }
            });
            // Nothing paints here: drop the font atlas upload on purpose.
            output.textures_delta.clear();
        }
        actions
    }

    fn layer(transform: Transform) -> SceneItem {
        SceneItem {
            id: ItemId::new(),
            source: phos_core::ids::SourceId::new(),
            name: None,
            transform,
            opacity: 1.0,
            visible: true,
            locked: false,
            blend: Default::default(),
            overrides: Default::default(),
            hide_after: None,
        }
    }

    #[test]
    fn dragging_a_layer_selects_moves_and_snaps_it() {
        let item = layer(rect(100.0, 100.0, 200.0, 100.0));
        let id = item.id;
        // Grab it in the middle and drag 757 px right: its centre lands 3 px
        // from the canvas centre (960), so it snaps there.
        let actions = drag_in_editor(
            std::slice::from_ref(&item),
            pos2(200.0, 150.0),
            pos2(957.0, 150.0),
            egui::Modifiers::NONE,
        );
        assert_eq!(actions.first(), Some(&EditorAction::Select(Some(id))));
        let Some(EditorAction::Update(updated, last)) = actions.last() else {
            panic!("no update: {actions:?}");
        };
        assert_eq!(*updated, id);
        assert_eq!((last.x, last.y), (860.0, 100.0));
        // ⌘ places it freely.
        let actions = drag_in_editor(
            &[item],
            pos2(200.0, 150.0),
            pos2(957.0, 150.0),
            egui::Modifiers::COMMAND,
        );
        let Some(EditorAction::Update(_, last)) = actions.last() else {
            panic!("no update: {actions:?}");
        };
        assert_eq!((last.x, last.y), (857.0, 100.0));
    }

    /// FB-31: a locked layer is only selected in the Layers pane; the canvas
    /// reaches through it to the layer below.
    #[test]
    fn locked_layers_are_not_picked_in_the_canvas() {
        let mut item = layer(rect(100.0, 100.0, 200.0, 100.0));
        item.locked = true;
        let actions = drag_in_editor(
            std::slice::from_ref(&item),
            pos2(200.0, 150.0),
            pos2(600.0, 400.0),
            egui::Modifiers::NONE,
        );
        assert_eq!(actions, Vec::new());
        // Selected in the Layers pane, it still doesn't move.
        let actions = drag_with_selection(
            std::slice::from_ref(&item),
            Some(item.id),
            pos2(200.0, 150.0),
            pos2(600.0, 400.0),
            egui::Modifiers::NONE,
        );
        assert_eq!(actions, vec![EditorAction::Select(None)]);
        let below = layer(rect(0.0, 0.0, 1920.0, 1080.0));
        let actions = drag_in_editor(
            &[below.clone(), item],
            pos2(200.0, 150.0),
            pos2(300.0, 150.0),
            egui::Modifiers::COMMAND,
        );
        assert_eq!(actions.first(), Some(&EditorAction::Select(Some(below.id))));
        assert!(matches!(actions.last(), Some(EditorAction::Update(id, _)) if *id == below.id));
    }

    /// FB-31: the layer selected in the Layers pane is grabbed before a
    /// layer on top of it (a PNG with transparency over the whole canvas).
    #[test]
    fn the_selected_layer_is_grabbed_before_the_one_on_top() {
        let text = layer(rect(100.0, 100.0, 400.0, 200.0));
        let png = layer(rect(0.0, 0.0, 1920.0, 1080.0));
        let items = [text.clone(), png.clone()];
        let actions = drag_with_selection(
            &items,
            Some(text.id),
            pos2(300.0, 200.0),
            pos2(500.0, 300.0),
            egui::Modifiers::COMMAND,
        );
        assert!(
            !actions.contains(&EditorAction::Select(Some(png.id))),
            "{actions:?}"
        );
        let Some(EditorAction::Update(id, last)) = actions.last() else {
            panic!("no update: {actions:?}");
        };
        assert_eq!((*id, last.x, last.y), (text.id, 300.0, 200.0));
        // Without a selection the top layer is grabbed, as before.
        let actions = drag_in_editor(
            &items,
            pos2(300.0, 200.0),
            pos2(500.0, 300.0),
            egui::Modifiers::COMMAND,
        );
        assert_eq!(actions.first(), Some(&EditorAction::Select(Some(png.id))));
    }

    /// FB-31: a layer off the canvas is shown (zoomed out) and can be
    /// dragged back.
    #[test]
    fn layers_off_the_canvas_can_be_dragged_back() {
        let lost = layer(rect(2400.0, -300.0, 200.0, 100.0));
        let fit = fit_box([1920, 1080], std::slice::from_ref(&lost));
        assert_eq!(
            fit,
            Rect::from_min_max(pos2(0.0, -300.0), pos2(2600.0, 1080.0))
        );
        assert_eq!(
            fit_box([1920, 1080], &[layer(rect(10.0, 10.0, 50.0, 50.0))]),
            Rect::from_min_max(Pos2::ZERO, pos2(1920.0, 1080.0)),
            "inside the canvas: the canvas"
        );
        let actions = drag_in_editor(
            std::slice::from_ref(&lost),
            pos2(2500.0, -250.0),
            pos2(1500.0, 250.0),
            egui::Modifiers::COMMAND,
        );
        assert_eq!(actions.first(), Some(&EditorAction::Select(Some(lost.id))));
        let Some(EditorAction::Update(_, last)) = actions.last() else {
            panic!("no update: {actions:?}");
        };
        assert_eq!((last.x, last.y), (1400.0, 200.0));
    }

    #[test]
    fn rotation_steps_and_straightens() {
        let t = rect(0.0, 0.0, 100.0, 100.0);
        let c = pos2(50.0, 50.0);
        let start = c + vec2(100.0, 0.0);
        // A quarter turn clockwise on screen.
        let r = rotated(&t, start, c + vec2(0.0, 100.0), None, false);
        assert!((r.rotation - 90.0).abs() < 0.05, "{}", r.rotation);
        // 2° off straight snaps back with snapping on (step 90, near).
        let p = c + rotate(vec2(100.0, 0.0), 2.0);
        assert_eq!(rotated(&t, start, p, Some(90.0), true).rotation, 0.0);
        // 20° does not.
        let p = c + rotate(vec2(100.0, 0.0), 20.0);
        assert!((rotated(&t, start, p, Some(90.0), true).rotation - 20.0).abs() < 0.05);
        // ⇧: 15° steps always.
        assert_eq!(rotated(&t, start, p, Some(15.0), false).rotation, 15.0);
        assert_eq!(normalise(270.0), -90.0);
        assert_eq!(normalise(-180.0), 180.0);
    }
}
