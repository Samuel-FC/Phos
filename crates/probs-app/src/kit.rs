//! The shared macOS-style widgets (FB-53): one look in every panel.
//!
//! Filled rounded controls without borders; icon buttons with a tooltip;
//! segmented pills with the picked segment in the accent colour; number
//! fields with right-aligned digits; foldable sections under a hairline;
//! the opacity slider; the override dot with its menu; the LIVE and
//! PREVIEW pills.

use std::collections::BTreeMap;

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::text::CCursorRange;
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Margin, Painter, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::fonts;
use crate::i18n::t;
use crate::symbols::{self, Sym, Weight};
use crate::theme::{CONTROL_HEIGHT, CONTROL_RADIUS, palette};

/// The size of a symbol in a button.
pub(crate) const ICON: f32 = 13.0;
/// An icon button's size.
pub(crate) const ICON_BUTTON: Vec2 = vec2(24.0, CONTROL_HEIGHT);

// ── Icons ───────────────────────────────────────────────────────────────

/// A symbol in the flow, not a button.
pub(crate) fn icon(ui: &mut Ui, sym: Sym, size: f32, colour: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size + 4.0, size + 4.0), Sense::hover());
    symbols::paint(ui.ctx(), ui.painter(), rect, sym, size, colour);
    response
}

/// A borderless icon button: the symbol, a fill on hover, a tooltip.
pub(crate) fn icon_button(ui: &mut Ui, sym: Sym, hint: &str) -> Response {
    icon_button_with(ui, sym, hint, IconLook::default())
}

/// An icon button lit in the accent colour while `on`.
pub(crate) fn icon_toggle(ui: &mut Ui, sym: Sym, on: bool, hint: &str) -> Response {
    icon_button_with(
        ui,
        sym,
        hint,
        IconLook {
            colour: on.then(palette::accent),
            ..IconLook::default()
        },
    )
}

/// How an icon button looks.
#[derive(Clone, Copy)]
pub(crate) struct IconLook {
    /// The symbol's colour; the text colour when `None`.
    pub(crate) colour: Option<Color32>,
    /// Filled at rest, like a toolbar button.
    pub(crate) filled: bool,
    pub(crate) enabled: bool,
    pub(crate) size: Vec2,
    pub(crate) weight: Weight,
}

impl Default for IconLook {
    fn default() -> Self {
        Self {
            colour: None,
            filled: false,
            enabled: true,
            size: ICON_BUTTON,
            weight: Weight::Regular,
        }
    }
}

/// An icon button as `look` says.
pub(crate) fn icon_button_with(ui: &mut Ui, sym: Sym, hint: &str, look: IconLook) -> Response {
    let sense = if look.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(look.size, sense);
    if ui.is_rect_visible(rect) {
        let hovered = look.enabled && response.hovered();
        let pressed = look.enabled && response.is_pointer_button_down_on();
        let fill = if pressed {
            palette::mix(palette::BG_HOVER, Color32::WHITE, 0.1)
        } else if hovered {
            palette::BG_HOVER
        } else if look.filled {
            palette::BG_RAISED
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, CONTROL_RADIUS, fill);
        let colour = if !look.enabled {
            palette::TEXT_DIM.gamma_multiply(0.45)
        } else {
            look.colour.unwrap_or(if hovered {
                Color32::WHITE
            } else {
                palette::TEXT
            })
        };
        symbols::paint_weighted(ui.ctx(), ui.painter(), rect, sym, ICON, look.weight, colour);
    }
    response.on_hover_text(hint)
}

/// A filled button with a symbol and a label, e.g. "+ Scene".
pub(crate) fn icon_text_button(ui: &mut Ui, sym: Sym, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        FontId::proportional(13.0),
        palette::TEXT,
    );
    let size = vec2(galley.size().x + ICON + 22.0, CONTROL_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if response.is_pointer_button_down_on() {
            palette::mix(palette::BG_HOVER, Color32::WHITE, 0.1)
        } else if response.hovered() {
            palette::BG_HOVER
        } else {
            palette::BG_RAISED
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CONTROL_RADIUS, fill);
        let icon = Rect::from_min_size(rect.min + vec2(6.0, 0.0), vec2(ICON + 2.0, rect.height()));
        symbols::paint(ui.ctx(), painter, icon, sym, ICON - 1.0, palette::TEXT);
        painter.galley(
            pos2(icon.max.x + 4.0, rect.center().y - galley.size().y / 2.0),
            galley,
            palette::TEXT,
        );
    }
    response
}

/// A borderless icon button that opens a menu of `add_contents`.
pub(crate) fn icon_menu<R>(
    ui: &mut Ui,
    sym: Sym,
    hint: &str,
    look: IconLook,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> (Response, Option<R>) {
    let response = icon_button_with(ui, sym, hint, look);
    let inner = egui::Popup::menu(&response)
        .show(add_contents)
        .map(|r| r.inner);
    (response, inner)
}

// ── Segmented pill ──────────────────────────────────────────────────────

/// One segment of a [`segmented`] pill.
#[derive(Clone, Copy)]
pub(crate) enum Seg<'a> {
    Text(&'a str),
    /// A symbol and its tooltip.
    Icon(Sym, &'a str),
}

/// A segmented pill, macOS style: one grey track, the picked segment in
/// the accent colour. `width` spreads the segments evenly over it; without
/// it each is as wide as the widest label. Returns the segment clicked, if
/// it isn't the current one.
pub(crate) fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: Option<T>,
    options: &[(T, Seg<'_>)],
    width: Option<f32>,
) -> Option<T> {
    let font = FontId::proportional(12.5);
    let n = options.len().max(1) as f32;
    let widest = options
        .iter()
        .map(|(_, seg)| match seg {
            Seg::Text(text) => {
                ui.painter()
                    .layout_no_wrap((*text).to_owned(), font.clone(), palette::TEXT)
                    .size()
                    .x
                    + 18.0
            }
            Seg::Icon(..) => 30.0,
        })
        .fold(28.0_f32, f32::max);
    let total = width.unwrap_or(widest * n);
    let id = ui.next_auto_id();
    let (rect, _) = ui.allocate_exact_size(vec2(total, CONTROL_HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect.expand(1.0));
    painter.rect_filled(rect, CONTROL_RADIUS, palette::BG_RAISED);
    let each = total / n;
    let mut picked = None;
    let picked_index = options
        .iter()
        .position(|(value, _)| Some(*value) == current);
    for (i, (value, seg)) in options.iter().enumerate() {
        let seg_rect = Rect::from_min_size(rect.min + vec2(each * i as f32, 0.0), vec2(each, rect.height()));
        let response = ui.interact(seg_rect, id.with(i), Sense::click());
        let selected = picked_index == Some(i);
        let inner = seg_rect.shrink(2.0);
        let radius = CONTROL_RADIUS.saturating_sub(2);
        if selected {
            painter.rect_filled(inner, radius, palette::accent());
        } else if response.hovered() {
            painter.rect_filled(inner, radius, palette::BG_HOVER);
        }
        // A divider between two segments that are both unpicked.
        if i > 0 && !selected && picked_index != Some(i - 1) {
            let x = seg_rect.left();
            painter.vline(
                x,
                seg_rect.y_range().shrink(6.0),
                Stroke::new(1.0, palette::BORDER),
            );
        }
        let colour = if selected {
            Color32::WHITE
        } else if response.hovered() {
            Color32::WHITE
        } else {
            palette::TEXT
        };
        let response = match seg {
            Seg::Text(text) => {
                painter.text(seg_rect.center(), Align2::CENTER_CENTER, *text, font.clone(), colour);
                response
            }
            Seg::Icon(sym, hint) => {
                symbols::paint(ui.ctx(), &painter, seg_rect, *sym, ICON, colour);
                response.on_hover_text(*hint)
            }
        };
        if response.clicked() && !selected {
            picked = Some(*value);
        }
    }
    picked
}

/// Toggles side by side in one grey track (B I U S), each lit in the
/// accent colour while on. Returns the index of the one clicked.
pub(crate) fn toggles(ui: &mut Ui, toggles: &[(bool, RichText, &str)]) -> Option<usize> {
    let each = 26.0;
    let id = ui.next_auto_id();
    let (rect, _) = ui.allocate_exact_size(
        vec2(each * toggles.len() as f32, CONTROL_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect.expand(1.0));
    painter.rect_filled(rect, CONTROL_RADIUS, palette::BG_RAISED);
    let mut clicked = None;
    for (i, (on, text, hint)) in toggles.iter().enumerate() {
        let cell = Rect::from_min_size(rect.min + vec2(each * i as f32, 0.0), vec2(each, rect.height()));
        let response = ui.interact(cell, id.with(i), Sense::click()).on_hover_text(*hint);
        let inner = cell.shrink(2.0);
        let radius = CONTROL_RADIUS.saturating_sub(2);
        if *on {
            painter.rect_filled(inner, radius, palette::accent());
        } else if response.hovered() {
            painter.rect_filled(inner, radius, palette::BG_HOVER);
        }
        let colour = if *on || response.hovered() {
            Color32::WHITE
        } else {
            palette::TEXT
        };
        let galley = egui::WidgetText::from(text.clone().color(colour)).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Button,
        );
        painter.galley(cell.center() - galley.size() / 2.0, galley, colour);
        if response.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

// ── Sections ────────────────────────────────────────────────────────────

/// Which sections are open, by key; kept in the workspace's prefs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Folds {
    pub(crate) open: BTreeMap<String, bool>,
    /// Set when a section was opened or closed, until the prefs saved it.
    pub(crate) changed: bool,
}

pub(crate) fn folds_id() -> Id {
    Id::unique("probs-folds")
}

/// A section: a hairline across, then a header with a chevron that opens
/// and closes it (remembered by `key`), then `body` while open.
pub(crate) fn section<R>(
    ui: &mut Ui,
    key: &str,
    title: &str,
    open_by_default: bool,
    body: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    section_with(ui, key, title, open_by_default, |_| {}, body)
}

/// [`section`] with something at the right of its header, e.g. a + button.
pub(crate) fn section_with<R>(
    ui: &mut Ui,
    key: &str,
    title: &str,
    open_by_default: bool,
    right: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let open = ui
        .data_mut(|d| d.get_temp_mut_or_default::<Folds>(folds_id()).open.get(key).copied())
        .unwrap_or(open_by_default);
    ui.add_space(4.0);
    hairline(ui);
    ui.add_space(2.0);
    let width = ui.available_width();
    let header = ui
        .horizontal(|ui| {
            ui.set_min_height(22.0);
            let (rect, response) = ui.allocate_exact_size(vec2(width - 60.0, 22.0), Sense::click());
            let colour = if response.hovered() {
                palette::TEXT
            } else {
                palette::TEXT_DIM
            };
            let chevron = Rect::from_min_size(rect.min, vec2(14.0, rect.height()));
            let sym = if open {
                Sym::ChevronDown
            } else {
                Sym::ChevronRight
            };
            symbols::paint_weighted(ui.ctx(), ui.painter(), chevron, sym, 9.0, Weight::Semibold, colour);
            ui.painter().text(
                pos2(chevron.max.x + 3.0, rect.center().y),
                Align2::LEFT_CENTER,
                title.to_uppercase(),
                fonts::semibold(11.0),
                colour,
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), right);
            response
        })
        .inner;
    if header.clicked() {
        ui.data_mut(|d| {
            let folds = d.get_temp_mut_or_default::<Folds>(folds_id());
            folds.open.insert(key.to_owned(), !open);
            folds.changed = true;
        });
    }
    if !open {
        return None;
    }
    ui.add_space(2.0);
    let inner = body(ui);
    ui.add_space(4.0);
    Some(inner)
}

/// A thin line across the available width.
pub(crate) fn hairline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0, palette::BORDER_SUBTLE));
}

/// A label in a form's left column, `width` wide, dim; cut off with "…"
/// (the whole label as its tooltip) when longer.
pub(crate) fn form_label(ui: &mut Ui, text: &str, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), Sense::hover());
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(FontId::proportional(12.5), palette::TEXT_DIM),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width - 4.0);
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    ui.painter().galley(
        pos2(rect.min.x, rect.center().y - galley.size().y / 2.0),
        galley,
        palette::TEXT_DIM,
    );
    if cut {
        response.on_hover_text(text)
    } else {
        response
    }
}

/// A label that changes a number when dragged sideways (as in Photoshop):
/// the points dragged this frame.
pub(crate) fn scrub_label(ui: &mut Ui, text: &str, width: f32) -> (Response, f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), Sense::drag());
    let colour = if response.hovered() || response.dragged() {
        palette::TEXT
    } else {
        palette::TEXT_DIM
    };
    ui.painter().text(
        pos2(rect.min.x, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(12.5),
        colour,
    );
    let dx = if response.dragged() {
        response.drag_delta().x
    } else {
        0.0
    };
    (response.on_hover_cursor(CursorIcon::ResizeHorizontal), dx)
}

// ── Fields ──────────────────────────────────────────────────────────────

/// The frame of a text or number field: filled, and the accent's ring
/// while typing.
pub(crate) fn field_frame(focused: bool) -> egui::Frame {
    egui::Frame::NONE
        .fill(palette::BG_RAISED)
        .corner_radius(CornerRadius::same(CONTROL_RADIUS))
        .inner_margin(Margin::symmetric(6, 3))
        .stroke(if focused {
            Stroke::new(1.5, palette::accent_border())
        } else {
            Stroke::NONE
        })
}

/// How a [`number`] field shows and limits its value.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Num {
    pub(crate) decimals: usize,
    /// After the digits, e.g. " px", "°", " %".
    pub(crate) suffix: &'static str,
    pub(crate) min: f64,
    pub(crate) max: f64,
    /// What ↑ and ↓ add (⇧ ten times as much).
    pub(crate) step: f64,
}

impl Num {
    pub(crate) const fn whole(min: f64, max: f64) -> Self {
        Self {
            decimals: 0,
            suffix: "",
            min,
            max,
            step: 1.0,
        }
    }

    pub(crate) const fn suffix(mut self, suffix: &'static str) -> Self {
        self.suffix = suffix;
        self
    }

    pub(crate) const fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }

    pub(crate) const fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    pub(crate) fn show(&self, value: f64) -> String {
        format!("{:.*}{}", self.decimals, value, self.suffix)
    }

    /// The typed text as a number in range; `None` if it isn't one.
    pub(crate) fn parse(&self, text: &str) -> Option<f64> {
        let digits: String = text
            .trim()
            .trim_end_matches(self.suffix.trim())
            .chars()
            .filter(|c| c.is_ascii_digit() || matches!(c, '-' | '.' | ','))
            .map(|c| if c == ',' { '.' } else { c })
            .collect();
        let value: f64 = digits.parse().ok()?;
        value.is_finite().then(|| value.clamp(self.min, self.max))
    }
}

/// A number field with its digits on the right. Typing changes the value
/// on Return or when the field is left (Escape keeps the old one); ↑ and ↓
/// step it at once. Returns the new value.
pub(crate) fn number(ui: &mut Ui, id: Id, value: f64, num: &Num, width: f32) -> Option<f64> {
    let focused = ui.memory(|m| m.has_focus(id));
    number_core(ui, id, value, num, |ui, edit| {
        ui.add(
            edit.desired_width(width - 12.0)
                .frame(field_frame(focused)),
        )
    })
}

/// A number field with a dim letter in front, e.g. "X": dragging the
/// letter sideways changes the value (as in Figma), typing works as in
/// [`number`].
pub(crate) fn axis_field(
    ui: &mut Ui,
    id: Id,
    letter: &str,
    value: f64,
    num: &Num,
    width: f32,
) -> Option<f64> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), Sense::hover());
    let focused = ui.memory(|m| m.has_focus(id));
    let frame = field_frame(focused);
    ui.painter().rect(
        rect,
        CONTROL_RADIUS,
        frame.fill,
        frame.stroke,
        StrokeKind::Inside,
    );
    let handle = Rect::from_min_size(rect.min, vec2(18.0, rect.height()));
    let scrub = ui
        .interact(handle, id.with("scrub"), Sense::drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let colour = if scrub.hovered() || scrub.dragged() {
        palette::TEXT
    } else {
        palette::TEXT_DIM
    };
    ui.painter().text(
        pos2(handle.min.x + 7.0, handle.center().y),
        Align2::LEFT_CENTER,
        letter,
        FontId::proportional(11.5),
        colour,
    );
    let field = Rect::from_min_max(pos2(handle.max.x, rect.min.y), rect.max);
    let typed = number_core(ui, id, value, num, |ui, edit| {
        ui.put(
            field,
            edit.frame(egui::Frame::NONE.inner_margin(Margin::symmetric(6, 3))),
        )
    });
    if scrub.dragged() && scrub.drag_delta().x != 0.0 {
        let big = if ui.input(|i| i.modifiers.shift) { 10.0 } else { 1.0 };
        let moved = value + f64::from(scrub.drag_delta().x) * num.step * big;
        return Some(moved.clamp(num.min, num.max));
    }
    typed
}

/// The typing, stepping and selecting of a number field; `add` places the
/// text edit.
fn number_core(
    ui: &mut Ui,
    id: Id,
    value: f64,
    num: &Num,
    add: impl FnOnce(&mut Ui, egui::TextEdit<'_>) -> Response,
) -> Option<f64> {
    let buffer_id = id.with("typed");
    let focused = ui.memory(|m| m.has_focus(id));
    let typed = ui.data(|d| d.get_temp::<String>(buffer_id));
    let mut text = match (&typed, focused) {
        (Some(typed), true) => typed.clone(),
        _ => num.show(value),
    };
    let edit = egui::TextEdit::singleline(&mut text)
        .id(id)
        .align(Align2::RIGHT_CENTER)
        .font(FontId::proportional(12.5));
    let response = add(ui, edit);
    let mut new = None;
    if response.gained_focus() {
        // Start with the bare number, all of it selected.
        let bare = format!("{:.*}", num.decimals, value);
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
            state
                .cursor
                .set_char_range(Some(CCursorRange::select_all_str(&bare)));
            state.store(ui.ctx(), id);
        }
        ui.data_mut(|d| d.insert_temp(buffer_id, bare));
    } else if response.has_focus() {
        let step = ui.input(|i| {
            let big = if i.modifiers.shift { 10.0 } else { 1.0 };
            if i.key_pressed(Key::ArrowUp) {
                num.step * big
            } else if i.key_pressed(Key::ArrowDown) {
                -num.step * big
            } else {
                0.0
            }
        });
        if step != 0.0 {
            let stepped = (num.parse(&text).unwrap_or(value) + step).clamp(num.min, num.max);
            text = format!("{:.*}", num.decimals, stepped);
            new = Some(stepped);
        }
        ui.data_mut(|d| d.insert_temp(buffer_id, text.clone()));
    } else if response.lost_focus() {
        let escaped = ui.input(|i| i.key_pressed(Key::Escape));
        if !escaped
            && let Some(typed) = typed
            && let Some(parsed) = num.parse(&typed)
            && (parsed - value).abs() > f64::EPSILON
        {
            new = Some(parsed);
        }
        ui.data_mut(|d| d.remove::<String>(buffer_id));
    }
    new
}

// ── Opacity ─────────────────────────────────────────────────────────────

/// The opacity slider (FB-53): a checkerboard track that white fades in
/// over up to the value, and a round knob. `value` is 0–1.
pub(crate) fn opacity_slider(ui: &mut Ui, value: f32, width: f32) -> Option<f32> {
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), Sense::click_and_drag());
    let knob_r = 7.0;
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - knob_r * 2.0, 8.0));
    let mut new = None;
    if (response.dragged() || response.clicked())
        && let Some(at) = response.interact_pointer_pos()
    {
        let v = ((at.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let v = (v * 100.0).round() / 100.0;
        if (v - value).abs() > f32::EPSILON {
            new = Some(v);
        }
    }
    let shown = new.unwrap_or(value).clamp(0.0, 1.0);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        checkerboard(painter, track);
        let x = track.left() + track.width() * shown;
        let filled = Rect::from_min_max(track.min, pos2(x, track.max.y));
        painter.add(gradient(filled, track.width(), shown));
        painter.rect_stroke(
            track,
            4.0,
            Stroke::new(1.0, palette::BORDER),
            StrokeKind::Outside,
        );
        let knob = pos2(x, rect.center().y);
        painter.circle_filled(knob + vec2(0.0, 0.5), knob_r + 0.5, Color32::from_black_alpha(90));
        painter.circle_filled(knob, knob_r, Color32::WHITE);
    }
    response.on_hover_cursor(CursorIcon::PointingHand);
    new
}

/// Grey and dark squares in `rect`, with no square cut by its round ends.
fn checkerboard(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, 4.0, palette::BG_RAISED);
    let cell = rect.height() / 2.0;
    let columns = (rect.width() / cell).floor() as i32;
    for column in 1..columns - 1 {
        for row in 0..2 {
            if (column + row) % 2 == 0 {
                continue;
            }
            let min = pos2(rect.left() + column as f32 * cell, rect.top() + row as f32 * cell);
            painter.rect_filled(
                Rect::from_min_size(min, vec2(cell, cell)),
                0.0,
                palette::BG_HOVER,
            );
        }
    }
}

/// White fading in from the left of `filled`, reaching `value` at its right.
fn gradient(filled: Rect, track_width: f32, value: f32) -> Mesh {
    let mut mesh = Mesh::default();
    let alpha = |x: f32| {
        let t = ((x - filled.left()) / track_width.max(1.0)).clamp(0.0, 1.0);
        Color32::from_white_alpha((t * 255.0) as u8)
    };
    let left = alpha(filled.left());
    let right = alpha(filled.left() + track_width * value);
    for (pos, colour) in [
        (filled.left_top(), left),
        (filled.right_top(), right),
        (filled.right_bottom(), right),
        (filled.left_bottom(), left),
    ] {
        mesh.vertices.push(Vertex {
            pos,
            uv: WHITE_UV,
            color: colour,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

// ── Overrides ───────────────────────────────────────────────────────────

/// What the override dot's menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DotAction {
    /// Back to the element's value.
    Reset,
    /// Make this layer's value the element's, for every layer.
    UseEverywhere,
}

/// The override dot (FB-53): hollow when the value is inherited, filled in
/// the accent colour when set here. The filled dot is a button. On a layer
/// its menu resets the value to the element's or uses it for every layer;
/// on an element it resets the value to the built-in one.
pub(crate) fn override_dot(ui: &mut Ui, overridden: bool, on_layer: bool) -> Option<DotAction> {
    let sense = if overridden {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(GUTTER, CONTROL_HEIGHT), sense);
    let centre = pos2(rect.min.x + 5.0, rect.center().y);
    if overridden {
        let r = if response.hovered() { 4.5 } else { 3.75 };
        ui.painter().circle_filled(centre, r, palette::accent());
    } else {
        ui.painter().circle_stroke(
            centre,
            3.25,
            Stroke::new(1.0, palette::TEXT_DIM.gamma_multiply(0.6)),
        );
    }
    let hint = match (overridden, on_layer) {
        (true, true) => t("overridden"),
        (true, false) => t("set-on-element"),
        (false, true) => t("inherited"),
        (false, false) => t("built-in"),
    };
    let response = response.on_hover_text(hint);
    if !overridden {
        return None;
    }
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    egui::Popup::menu(&response)
        .show(|ui| {
            if !on_layer {
                return ui
                    .button(t("reset-to-default"))
                    .clicked()
                    .then_some(DotAction::Reset);
            }
            if ui.button(t("reset-to-element")).clicked() {
                return Some(DotAction::Reset);
            }
            if ui
                .button(t("use-everywhere"))
                .on_hover_text(t("use-everywhere-hint"))
                .clicked()
            {
                return Some(DotAction::UseEverywhere);
            }
            None
        })
        .and_then(|r| r.inner)
}

/// The column left of a row's label, where the override dot sits.
pub(crate) const GUTTER: f32 = 14.0;
/// The width of a row's label.
pub(crate) const LABEL: f32 = 80.0;

/// A form row: the override dot (when `dot` says whether the value is set
/// here, and whether on a layer), the label, then `add`'s controls.
pub(crate) fn row<R>(
    ui: &mut Ui,
    dot: Option<(bool, bool)>,
    label: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> (Option<DotAction>, R) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let action = match dot {
            Some((set, on_layer)) => override_dot(ui, set, on_layer),
            None => {
                ui.add_space(GUTTER);
                None
            }
        };
        form_label(ui, label, LABEL);
        ui.spacing_mut().item_spacing.x = 6.0;
        (action, add(ui))
    })
    .inner
}

/// The width left for a row's controls in a panel `width` wide.
pub(crate) fn controls_width(width: f32) -> f32 {
    (width - GUTTER - LABEL).max(60.0)
}

// ── Pills ───────────────────────────────────────────────────────────────

/// A small tag such as LIVE or PREVIEW at `at` (its top left): `label` in
/// bold, then `text`. Returns its rect.
pub(crate) fn pill(painter: &Painter, at: Pos2, label: &str, text: &str, fill: Color32) -> Rect {
    let bold = painter.layout_no_wrap(label.to_owned(), fonts::semibold(9.5), Color32::WHITE);
    let rest = painter.layout_no_wrap(text.to_owned(), FontId::proportional(10.0), Color32::WHITE);
    let gap = if text.is_empty() { 0.0 } else { 4.0 };
    let size = vec2(
        bold.size().x + gap + rest.size().x + 10.0,
        bold.size().y.max(rest.size().y) + 2.0,
    );
    let rect = Rect::from_min_size(at, size);
    painter.rect_filled(rect, size.y / 2.0, fill);
    let y = rect.center().y;
    let x = rect.min.x + 5.0;
    let bold_w = bold.size().x;
    painter.galley(pos2(x, y - bold.size().y / 2.0), bold, Color32::WHITE);
    painter.galley(
        pos2(x + bold_w + gap, y - rest.size().y / 2.0),
        rest,
        Color32::WHITE.gamma_multiply(0.9),
    );
    rect
}

/// A heading text in the dim colour, for small titles inside panels.
pub(crate) fn caption(text: &str) -> RichText {
    RichText::new(text.to_uppercase())
        .font(fonts::semibold(11.0))
        .color(palette::TEXT_DIM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_numbers_are_read_like_people_type_them() {
        let num = Num::whole(0.0, 100.0).suffix(" %");
        assert_eq!(num.parse("50"), Some(50.0));
        assert_eq!(num.parse(" 42 %"), Some(42.0));
        assert_eq!(num.parse("12,5"), Some(12.5));
        assert_eq!(num.parse("250"), Some(100.0), "kept in range");
        assert_eq!(num.parse("abc"), None);
        assert_eq!(num.show(42.0), "42 %");
        let deg = Num::whole(-360.0, 360.0).decimals(1).suffix("°");
        assert_eq!(deg.show(12.25), "12.2°");
        assert_eq!(deg.parse("-45°"), Some(-45.0));
    }
}
