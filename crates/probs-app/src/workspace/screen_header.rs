//! A screen column's header (FB-12): the on-air dot, the name, and the
//! stream, link and settings icons. The icons are drawn as shapes, because
//! the UI font has no such glyphs.
//!
//! L-03 (Samuel's feedback): a screen with a livestream shows a stream icon:
//! grey when off (a click starts it), green while it streams well, orange on
//! a bad connection, red without one; a click on a running stream shows how
//! it is doing, with Stop stream. The on-air dot starts the stream with the
//! outputs and is green while it runs; turning it off while streaming asks
//! first, then stops both.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use egui::containers::{PopupCloseBehavior, SetOpenCommand};
use egui::{Align, Color32, Layout, Painter, Pos2, RichText, Sense, Shape, Stroke, Vec2, vec2};
use probs_core::command::Ref;
use probs_core::ids::ScreenId;
use probs_core::model::Screen;
use probs_core::outputs::OutputTarget;
use probs_core::{Command, Snapshot};

use super::screens::{stream_colour, stream_time};
use super::{Workspace, screen_update};
use crate::fonts;
use crate::i18n::{t, tf};
use crate::stream_out::{StreamHealth, StreamOutStatus};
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
            // A running livestream counts as on air (L-03).
            live |= snap.live.streaming.contains(&binding.id);
        }
        match (any, live, missing) {
            (false, ..) => OutputState::Placeholder,
            (true, false, _) => OutputState::Off,
            (true, true, false) => OutputState::OnAir,
            (true, true, true) => OutputState::Missing,
        }
    }

    /// Dot, name, then the stream, link and settings icons on the right.
    pub(super) fn screen_header(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        let state = self.output_state(snap, screen.id);
        let streams = self.screen_streams(snap, screen.id);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let dot = output_dot(ui, state, &streams);
            #[cfg(test)]
            self.test_rects.insert((screen.id, "dot"), dot.rect);
            let mut ask = false;
            if dot.clicked() {
                ask = self.toggle_outputs(screen.id, state, &streams);
            }
            #[cfg(test)]
            if streams.iter().any(|s| s.running) && std::mem::take(&mut self.stop_both_for_test) {
                ask = true;
            }
            self.stop_both_popup(&dot, screen, ask);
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
                if !streams.is_empty() {
                    self.stream_icon(ui, screen.id, &streams);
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

    /// The screen's livestreams, with how each is doing.
    fn screen_streams(&self, snap: &Snapshot, screen: ScreenId) -> Vec<StreamView> {
        snap.outputs
            .of(screen)
            .filter(|b| matches!(b.target, OutputTarget::Stream { .. }))
            .map(|b| {
                let running = snap.live.streaming.contains(&b.id);
                StreamView {
                    name: b.target.name().to_owned(),
                    running,
                    status: running
                        .then(|| self.stream_status.get(&b.id).cloned())
                        .flatten(),
                }
            })
            .collect()
    }

    /// A click on the dot: on air ⇄ off. A placeholder has nothing to put on
    /// air, so its settings open, where outputs are added. On, it starts the
    /// screen's livestreams too; off while one runs, it asks first (true:
    /// open the question).
    fn toggle_outputs(
        &mut self,
        screen: ScreenId,
        state: OutputState,
        streams: &[StreamView],
    ) -> bool {
        let target = Some(Ref::from(screen));
        match state {
            OutputState::Placeholder => self.screen_settings = Some(screen),
            OutputState::Off => {
                self.run(Command::OutputEngage {
                    screen: target.clone(),
                    output: None,
                });
                if !streams.is_empty() {
                    self.run(Command::StreamStart {
                        screen: target,
                        output: None,
                    });
                }
            }
            OutputState::OnAir | OutputState::Missing => {
                if streams.iter().any(|s| s.running) {
                    return true;
                }
                self.run(Command::OutputDisengage {
                    screen: target,
                    output: None,
                });
            }
        }
        false
    }

    /// "Take Main off air and stop the livestream?" under the dot; its button
    /// takes the outputs off air and stops the stream together.
    fn stop_both_popup(&mut self, dot: &egui::Response, screen: &Screen, open: bool) {
        let popup = egui::Popup::from_response(dot)
            .open_memory(open.then_some(SetOpenCommand::Bool(true)))
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(260.0);
        let mut stop = false;
        popup.show(|ui| {
            ui.label(RichText::new(tf("dot-stop-question", &[("screen", &screen.name)])).strong());
            ui.label(
                RichText::new(t("dot-stop-detail"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
            ui.add_space(4.0);
            let button = egui::Button::new(
                RichText::new(t("dot-stop-confirm"))
                    .color(Color32::WHITE)
                    .strong(),
            )
            .fill(palette::LIVE);
            let response = ui.add(button);
            #[cfg(test)]
            self.test_rects
                .insert((screen.id, "stop-both"), response.rect);
            if response.clicked() {
                stop = true;
                ui.close();
            }
        });
        if stop {
            let target = Some(Ref::from(screen.id));
            self.run(Command::OutputDisengage {
                screen: target.clone(),
                output: None,
            });
            self.run(Command::StreamStop {
                screen: target,
                output: None,
            });
        }
    }

    /// The stream icon: a click starts the screen's livestreams; while they
    /// run it opens how they are doing, with Stop stream.
    fn stream_icon(&mut self, ui: &mut egui::Ui, screen: ScreenId, streams: &[StreamView]) {
        let running = streams.iter().any(|s| s.running);
        // The worst of the running ones; no news yet is connecting.
        let health = streams
            .iter()
            .filter(|s| s.running)
            .map(|s| {
                s.status
                    .as_ref()
                    .map_or(StreamHealth::Starting, StreamOutStatus::health)
            })
            .max();
        if running {
            // The time on air and the colour change by themselves.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        let colour = running.then(|| stream_colour(health));
        let response = stream_button(ui, colour);
        #[cfg(test)]
        self.test_rects.insert((screen, "stream"), response.rect);
        let response = if running {
            response.on_hover_ui(|ui| {
                stream_lines(ui, streams);
                ui.label(
                    RichText::new(t("stream-icon-more"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            })
        } else {
            response.on_hover_text(t("stream-icon-off-hint"))
        };
        if response.clicked() && !running {
            self.run(Command::StreamStart {
                screen: Some(Ref::from(screen)),
                output: None,
            });
        }
        #[cfg(test)]
        let open_for_test = running && std::mem::take(&mut self.stream_popup_for_test);
        #[cfg(not(test))]
        let open_for_test = false;
        let set = if !running {
            Some(SetOpenCommand::Bool(false))
        } else if open_for_test {
            Some(SetOpenCommand::Bool(true))
        } else {
            response.clicked().then_some(SetOpenCommand::Toggle)
        };
        let mut stop = false;
        egui::Popup::from_response(&response)
            .open_memory(set)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(240.0)
            .show(|ui| {
                ui.label(
                    RichText::new(t("stream-icon-heading").to_uppercase())
                        .small()
                        .strong()
                        .color(palette::TEXT_DIM),
                );
                stream_lines(ui, streams);
                ui.separator();
                let button = egui::Button::new(
                    RichText::new(t("stream-stop"))
                        .color(Color32::WHITE)
                        .strong(),
                )
                .fill(palette::LIVE)
                .min_size(vec2(ui.available_width(), 0.0));
                let response = ui.add(button);
                #[cfg(test)]
                self.test_rects
                    .insert((screen, "stop-stream"), response.rect);
                if response.clicked() {
                    stop = true;
                    ui.close();
                }
            });
        if stop {
            self.run(Command::StreamStop {
                screen: Some(Ref::from(screen)),
                output: None,
            });
        }
    }
}

/// A livestream of a screen, as its header shows it.
#[derive(Clone, Debug)]
pub(super) struct StreamView {
    name: String,
    running: bool,
    /// How it is doing, while it runs (none before the first news).
    status: Option<StreamOutStatus>,
}

/// Each stream: its name and state ("Live 12:34", coloured), its bitrate,
/// and what is wrong, if anything.
fn stream_lines(ui: &mut egui::Ui, streams: &[StreamView]) {
    for stream in streams {
        let colour = if stream.running {
            stream_colour(Some(
                stream
                    .status
                    .as_ref()
                    .map_or(StreamHealth::Starting, StreamOutStatus::health),
            ))
        } else {
            palette::TEXT_DIM
        };
        let (state, detail): (String, Option<String>) = match (&stream.status, stream.running) {
            (_, false) => (t("output-off").to_owned(), None),
            (Some(StreamOutStatus::Live { since, kbps, .. }), true) => {
                let time = stream_time(since.elapsed().as_secs());
                let rate = (*kbps > 0).then(|| tf("stream-kbps", &[("kbps", &kbps.to_string())]));
                let poor = colour == palette::ORANGE;
                let detail = match (rate, poor) {
                    (Some(rate), true) => Some(format!("{rate} · {}", t("stream-poor"))),
                    (Some(rate), false) => Some(rate),
                    (None, true) => Some(t("stream-poor").to_owned()),
                    (None, false) => None,
                };
                (tf("stream-live", &[("time", &time)]), detail)
            }
            (Some(StreamOutStatus::Reconnecting(why)), true) => (
                t("stream-reconnecting").to_owned(),
                Some(format!("{} {why}", t("stream-icon-down"))),
            ),
            (Some(StreamOutStatus::NoKey), true) => (
                t("stream-no-key").to_owned(),
                Some(t("stream-icon-no-key").to_owned()),
            ),
            (Some(StreamOutStatus::Failed(why)), true) => (
                t("stream-failed").to_owned(),
                Some(tf("stream-icon-failed", &[("why", why)])),
            ),
            (Some(StreamOutStatus::Connecting) | None, true) => {
                (t("stream-connecting").to_owned(), None)
            }
        };
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, colour);
            ui.label(RichText::new(&stream.name).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(state).strong().color(colour));
            });
        });
        if let Some(detail) = detail {
            ui.label(RichText::new(detail).small().color(palette::TEXT_DIM));
        }
        if colour == palette::ORANGE && matches!(stream.status, Some(StreamOutStatus::Live { .. }))
        {
            ui.label(
                RichText::new(t("stream-poor-hint"))
                    .small()
                    .color(palette::ORANGE),
            );
        }
    }
}

/// The stream icon's button: grey when off (`None`), else its health's
/// colour on a tint of it.
fn stream_button(ui: &mut egui::Ui, colour: Option<Color32>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let painter = ui.painter();
    let hovered = response.hovered();
    let icon = match colour {
        Some(colour) => {
            let tint = if hovered { 0.32 } else { 0.2 };
            painter.rect_filled(rect, 4.0, colour.gamma_multiply(tint));
            colour
        }
        None if hovered => {
            painter.rect_filled(rect, 4.0, palette::BG_HOVER);
            palette::TEXT
        }
        None => palette::TEXT_DIM,
    };
    broadcast(painter, rect.center(), icon);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A broadcast mark: a dot with two arcs on each side, "(( • ))".
fn broadcast(painter: &Painter, c: Pos2, colour: Color32) {
    painter.circle_filled(c, 2.0, colour);
    let stroke = Stroke::new(1.5, colour);
    for radius in [4.8, 8.0] {
        for side in [0.0, PI] {
            let points = (0..=8)
                .map(|i| c + Vec2::angled(side - FRAC_PI_4 + FRAC_PI_2 * i as f32 / 8.0) * radius)
                .collect();
            painter.add(Shape::line(points, stroke));
        }
    }
}

/// Green when on air; a red ring with a black middle when off (placeholders
/// too); amber when a display of it is missing.
fn output_dot(ui: &mut egui::Ui, state: OutputState, streams: &[StreamView]) -> egui::Response {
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
    let streaming = streams.iter().any(|s| s.running);
    let hint = match state {
        OutputState::Placeholder => t("output-dot-placeholder-hint"),
        OutputState::Off if !streams.is_empty() => t("output-dot-off-stream-hint"),
        OutputState::Off => t("output-dot-off-hint"),
        OutputState::OnAir if streaming => t("output-dot-on-stream-hint"),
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
    /// A round arrow: import a playlist (FB-49).
    Refresh,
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
        Icon::Refresh => {
            // Most of a circle, clockwise from the top right, with an arrow
            // head where it ends.
            let radius = 6.0;
            let (from, to) = (-FRAC_PI_4, -FRAC_PI_4 + 1.6 * PI);
            let points: Vec<Pos2> = (0..=24)
                .map(|i| c + Vec2::angled(from + (to - from) * i as f32 / 24.0) * radius)
                .collect();
            painter.add(Shape::line(points, Stroke::new(1.6, color)));
            let tip = c + Vec2::angled(to) * radius;
            let along = Vec2::angled(to + FRAC_PI_2);
            let out = Vec2::angled(to);
            painter.add(Shape::convex_polygon(
                vec![
                    tip + along * 3.2,
                    tip - along * 1.2 + out * 3.0,
                    tip - along * 1.2 - out * 3.0,
                ],
                color,
                Stroke::NONE,
            ));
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
