//! A screen column's header (FB-12): the on-air dot, the name, and the link
//! and settings icons. The icons are drawn as shapes, because the UI font has
//! no such glyphs.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use egui::{Align, Color32, Layout, Pos2, RichText, Sense, Shape, Stroke, Vec2, vec2};
use probs_core::command::Ref;
use probs_core::ids::ScreenId;
use probs_core::model::Screen;
use probs_core::{Command, Snapshot};

use super::{Workspace, screen_update};
use crate::fonts;
use crate::i18n::t;
use crate::theme::palette;

/// What a screen's outputs do, as its dot shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutputState {
    /// No outputs: the screen exists on the monitors only.
    Placeholder,
    Off,
    OnAir,
    /// On air, but a display or sound device of it is not connected.
    Missing,
}

impl Workspace {
    pub(super) fn output_state(&self, snap: &Snapshot, screen: ScreenId) -> OutputState {
        let mut any = false;
        let mut live = false;
        let mut missing = false;
        for binding in snap.outputs.of(screen) {
            any = true;
            if snap.live.engaged.contains(&binding.id) {
                live = true;
                missing |= !self.display_connected(&binding.target);
            }
        }
        match (any, live, missing) {
            (false, ..) => OutputState::Placeholder,
            (true, false, _) => OutputState::Off,
            (true, true, false) => OutputState::OnAir,
            (true, true, true) => OutputState::Missing,
        }
    }

    /// Dot, name, then the link and settings icons on the right.
    pub(super) fn screen_header(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        let state = self.output_state(snap, screen.id);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if output_dot(ui, state).clicked() {
                self.toggle_outputs(screen.id, state);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Gear, false)
                    .on_hover_text(t("screen-settings"))
                    .clicked()
                {
                    self.screen_settings = Some(screen.id);
                }
                let hint = if screen.linked {
                    t("linked-on-hint")
                } else {
                    t("linked-off-hint")
                };
                if icon_button(ui, Icon::Link, screen.linked)
                    .on_hover_text(hint)
                    .clicked()
                {
                    let linked = !screen.linked;
                    self.run(screen_update(screen.id, |u| {
                        if let Command::ScreenUpdate { linked: l, .. } = u {
                            *l = Some(linked);
                        }
                    }));
                }
                if state == OutputState::Missing {
                    ui.label(
                        RichText::new(t("output-not-connected"))
                            .small()
                            .color(palette::WARN),
                    )
                    .on_hover_text(t("output-missing-hint"));
                }
                // The name takes what is left, cut off if long.
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&screen.name).font(fonts::semibold(14.0)))
                            .truncate(),
                    )
                    .on_hover_text(&screen.name);
                });
            });
        });
    }

    /// A click on the dot: on air ⇄ off. A placeholder has nothing to put on
    /// air, so its settings open, where outputs are added.
    fn toggle_outputs(&mut self, screen: ScreenId, state: OutputState) {
        let target = Some(Ref::from(screen));
        match state {
            OutputState::Placeholder => self.screen_settings = Some(screen),
            OutputState::Off => {
                self.run(Command::OutputEngage {
                    screen: target,
                    output: None,
                });
            }
            OutputState::OnAir | OutputState::Missing => {
                self.run(Command::OutputDisengage {
                    screen: target,
                    output: None,
                });
            }
        }
    }
}

/// Green when on air; a red ring with a black middle when off (placeholders
/// too); amber when a display of it is missing.
fn output_dot(ui: &mut egui::Ui, state: OutputState) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
    let painter = ui.painter();
    let c = rect.center();
    if response.hovered() {
        painter.circle_filled(c, 9.0, palette::BG_HOVER);
    }
    let (fill, ring) = match state {
        OutputState::OnAir => (palette::ON_AIR, Stroke::NONE),
        OutputState::Missing => (palette::WARN, Stroke::NONE),
        OutputState::Off | OutputState::Placeholder => {
            (Color32::BLACK, Stroke::new(1.5, palette::LIVE))
        }
    };
    painter.circle(c, 5.0, fill, ring);
    let hint = match state {
        OutputState::Placeholder => t("output-dot-placeholder-hint"),
        OutputState::Off => t("output-dot-off-hint"),
        OutputState::OnAir => t("output-dot-on-hint"),
        OutputState::Missing => t("output-dot-missing-hint"),
    };
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
}

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Link,
    Gear,
}

/// A small square button with a drawn icon; `active` fills it with the accent.
pub(super) fn icon_button(ui: &mut egui::Ui, icon: Icon, active: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let painter = ui.painter();
    let background = if active {
        palette::ACCENT_BG
    } else if response.hovered() {
        palette::BG_HOVER
    } else {
        palette::BG_PANEL
    };
    if background != palette::BG_PANEL {
        painter.rect_filled(rect, 4.0, background);
    }
    let color = if active {
        palette::ACCENT
    } else if response.hovered() {
        palette::TEXT
    } else {
        palette::TEXT_DIM
    };
    let c = rect.center();
    match icon {
        Icon::Link => {
            // Two links of a chain, slanting up to the right.
            let along = vec2(1.0, -1.0).normalized();
            let stroke = Stroke::new(1.5, color);
            for side in [-1.0, 1.0] {
                let points = capsule(c + along * (2.6 * side), along, 2.0, 2.6);
                painter.add(Shape::closed_line(points, stroke));
            }
        }
        Icon::Gear => {
            for k in 0..8 {
                let angle = k as f32 * FRAC_PI_4;
                let out = Vec2::angled(angle);
                let across = vec2(-out.y, out.x) * 1.4;
                painter.add(Shape::convex_polygon(
                    vec![
                        c + out * 4.0 - across,
                        c + out * 7.0 - across,
                        c + out * 7.0 + across,
                        c + out * 4.0 + across,
                    ],
                    color,
                    Stroke::NONE,
                ));
            }
            painter.circle_filled(c, 5.2, color);
            painter.circle_filled(c, 2.1, background);
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The outline of a stadium (a rectangle with round ends) around `center`,
/// its straight part `2 × half` long along `along`.
fn capsule(center: Pos2, along: Vec2, half: f32, radius: f32) -> Vec<Pos2> {
    let across = vec2(-along.y, along.x);
    let mut points = Vec::with_capacity(26);
    for (end, sign) in [(center + along * half, 1.0), (center - along * half, -1.0)] {
        for i in 0..=12 {
            let angle = -FRAC_PI_2 + PI * i as f32 / 12.0;
            let direction = (along * angle.cos() + across * angle.sin()) * sign;
            points.push(end + direction * radius);
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capsule_is_closed_and_round_at_the_ends() {
        let c = Pos2::new(10.0, 10.0);
        let points = capsule(c, vec2(1.0, 0.0), 2.0, 3.0);
        // The far ends lie on the axis, `half + radius` from the middle.
        let far = points.iter().map(|p| (p.x - c.x).abs()).fold(0.0, f32::max);
        assert!((far - 5.0).abs() < 1e-4, "{far}");
        // Every point is `radius` from the straight part.
        for p in &points {
            let x = (p.x - c.x).clamp(-2.0, 2.0) + c.x;
            let d = p.distance(Pos2::new(x, c.y));
            assert!((d - 3.0).abs() < 1e-3, "{p:?} is {d} away");
        }
    }
}
