//! Screens & Outputs (M7-09): one window with every screen in column order,
//! what this Mac has (its displays as macOS arranges them, sound outputs,
//! the NDI Runtime), and the chosen screen's settings, outputs and the
//! scenes it skips. A column's gear opens it at that screen.

use egui::{Color32, Rect, RichText, Sense, Stroke, vec2};
use probs_core::Snapshot;
use probs_core::command::{Command, Ref};
use probs_core::ids::ScreenId;
use probs_core::model::Screen;
use probs_core::outputs::OutputTarget;

use super::Workspace;
use super::screen_header::OutputState;
use crate::decklink::Driver;
use crate::i18n::{t, tf};
use crate::theme::palette;

impl Workspace {
    /// The window, while a screen is chosen in it.
    pub(super) fn screens_window(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        let Some(chosen) = self.screen_settings else {
            return;
        };
        // A deleted screen: show the first one instead (none: close).
        let Some(screen) = snap
            .project
            .screen(chosen)
            .or_else(|| snap.project.screens.first())
            .cloned()
        else {
            self.screen_settings = None;
            return;
        };
        self.screen_settings = Some(screen.id);
        let mut open = true;
        egui::Window::new(t("screens-title"))
            .id(egui::Id::unique("screens-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([820.0, 560.0])
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(230.0);
                        self.screen_list(ui, snap, screen.id);
                        ui.add_space(10.0);
                        self.this_mac(ui, snap, screen.id);
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("screen-settings-scroll")
                            .show(ui, |ui| {
                                ui.label(RichText::new(&screen.name).strong().size(16.0));
                                ui.add_space(4.0);
                                self.screen_settings_ui(ui, &screen);
                                ui.add_space(8.0);
                                self.skipped_scenes(ui, snap, &screen);
                            });
                    });
                });
            });
        if !open {
            self.screen_settings = None;
        }
    }

    /// SCREENS: a row per screen (its dot, name and outputs); a click
    /// chooses it. "+ Add screen" adds one and chooses it.
    fn screen_list(&mut self, ui: &mut egui::Ui, snap: &Snapshot, chosen: ScreenId) {
        heading(ui, t("screens-list"));
        for screen in &snap.project.screens {
            let state = self.output_state(snap, screen.id);
            let summary = self.output_summary(snap, screen.id);
            let selected = screen.id == chosen;
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
            let painter = ui.painter();
            if selected {
                painter.rect_filled(rect, 5.0, palette::ACCENT_BG);
            } else if response.hovered() {
                painter.rect_filled(rect, 5.0, palette::BG_HOVER);
            }
            paint_dot(
                painter,
                egui::pos2(rect.left() + 12.0, rect.top() + 13.0),
                state,
            );
            let text = rect.left() + 24.0;
            let width = rect.width() - 30.0;
            let name = painter.layout(
                screen.name.clone(),
                egui::FontId::proportional(14.0),
                if selected {
                    palette::ACCENT
                } else {
                    palette::TEXT
                },
                width,
            );
            painter.galley(egui::pos2(text, rect.top() + 4.0), name, palette::TEXT);
            let line = painter.layout_no_wrap(
                summary,
                egui::FontId::proportional(11.0),
                palette::TEXT_DIM,
            );
            let line_rect = Rect::from_min_size(
                egui::pos2(text, rect.top() + 21.0),
                vec2(width, line.size().y),
            );
            painter
                .with_clip_rect(line_rect)
                .galley(line_rect.min, line, palette::TEXT_DIM);
            if response.clicked() {
                self.screen_settings = Some(screen.id);
            }
        }
        ui.add_space(4.0);
        if ui.button(t("add-screen")).clicked() {
            let n = snap.project.screens.len() + 1;
            let reply = self.run(Command::ScreenCreate {
                name: tf("screen-default-name", &[("n", &n)]),
                width: None,
                height: None,
                fps: None,
            });
            if let Some(id) = reply.and_then(|r| r.created).and_then(|id| id.parse().ok()) {
                self.screen_settings = Some(id);
            }
        }
    }

    /// THIS MAC: the displays as macOS arranges them (the chosen screen's
    /// lit), each with its size, rate and the screens it shows; the sound
    /// outputs; the NDI Runtime.
    fn this_mac(&mut self, ui: &mut egui::Ui, snap: &Snapshot, chosen: ScreenId) {
        heading(ui, t("this-mac"));
        let uses = |uuid: &str| -> Vec<(ScreenId, String)> {
            snap.outputs
                .bindings
                .iter()
                .filter(|b| matches!(&b.target, OutputTarget::Display { uuid: u, .. } if u == uuid))
                .filter_map(|b| snap.project.screen(b.screen))
                .map(|s| (s.id, s.name.clone()))
                .collect()
        };
        if !self.displays.is_empty() {
            let (area, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
            let painter = ui.painter_at(area);
            painter.rect_filled(area, 4.0, palette::BG_APP);
            let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
            for d in &self.displays {
                min = [min[0].min(d.frame[0]), min[1].min(d.frame[1])];
                max = [
                    max[0].max(d.frame[0] + d.frame[2]),
                    max[1].max(d.frame[1] + d.frame[3]),
                ];
            }
            let span = vec2((max[0] - min[0]).max(1.0), (max[1] - min[1]).max(1.0));
            let inner = area.shrink(8.0);
            let scale = (inner.width() / span.x).min(inner.height() / span.y);
            let offset = inner.center() - span * scale / 2.0;
            for (n, d) in self.displays.iter().enumerate() {
                let rect = Rect::from_min_size(
                    offset + vec2(d.frame[0] - min[0], d.frame[1] - min[1]) * scale,
                    vec2(d.frame[2], d.frame[3]) * scale,
                )
                .shrink(1.0);
                let used = uses(&d.uuid);
                let lit = used.iter().any(|(id, _)| *id == chosen);
                let (fill, stroke) = if lit {
                    (palette::ACCENT_BG, Stroke::new(1.5, palette::ACCENT))
                } else if used.is_empty() {
                    (palette::BG_RAISED, Stroke::new(1.0, palette::BORDER))
                } else {
                    (palette::BG_HOVER, Stroke::new(1.0, palette::TEXT_DIM))
                };
                painter.rect(rect, 3.0, fill, stroke, egui::StrokeKind::Inside);
                if d.hosts_control {
                    // The menu bar: ProBS's own window is on this one.
                    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 3.0));
                    painter.rect_filled(bar, 0.0, palette::TEXT_DIM);
                }
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    (n + 1).to_string(),
                    egui::FontId::proportional(13.0),
                    if lit { palette::ACCENT } else { palette::TEXT },
                );
            }
            for (n, d) in self.displays.iter().enumerate() {
                let used = uses(&d.uuid);
                let mut line = format!("{} · {}", n + 1, d.name);
                let mut detail = format!("{}×{}", d.size[0], d.size[1]);
                if let Some(hz) = d.hz {
                    detail.push_str(&format!(" · {hz} Hz"));
                }
                if d.hosts_control {
                    detail.push_str(&format!(" · {}", t("display-has-controls")));
                }
                if !used.is_empty() {
                    let names: Vec<&str> = used.iter().map(|(_, n)| n.as_str()).collect();
                    line.push_str(&format!(" → {}", names.join(", ")));
                }
                ui.add(egui::Label::new(RichText::new(line).small()).truncate());
                ui.label(RichText::new(detail).small().color(palette::TEXT_DIM));
            }
        }
        ui.add_space(4.0);
        let sound = self.audio_devices.len().to_string();
        ui.label(
            RichText::new(tf("this-mac-sound", &[("count", &sound)]))
                .small()
                .color(palette::TEXT_DIM),
        )
        .on_hover_text(
            self.audio_devices
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
        if self.ndi_installed {
            ui.label(
                RichText::new(t("this-mac-ndi"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
        } else {
            super::inputs::ndi_runtime_missing(ui);
        }
        match &self.devices.decklink {
            Driver::Ready { version, devices } => {
                let count = devices.len().to_string();
                let line = tf(
                    "this-mac-decklink",
                    &[("version", version), ("count", &count)],
                );
                let connectors: Vec<String> = devices
                    .iter()
                    .map(|d| {
                        let mut roles = Vec::new();
                        if !d.input_modes.is_empty() {
                            roles.push(t("decklink-role-input"));
                        }
                        if !d.output_modes.is_empty() {
                            roles.push(t("decklink-role-output"));
                        }
                        format!("{} — {}", d.name, roles.join(", "))
                    })
                    .collect();
                ui.label(RichText::new(line).small().color(palette::TEXT_DIM))
                    .on_hover_text(connectors.join("\n"));
            }
            Driver::Unusable(why) => {
                ui.label(RichText::new(why).small().color(palette::WARN));
            }
            Driver::Missing => super::inputs::decklink_missing(ui),
        }
    }

    /// SCENES SKIPPED ON THIS SCREEN: a switch per scene (a linked switch to
    /// a skipped scene leaves this screen as it is).
    fn skipped_scenes(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        ui.separator();
        heading(ui, t("scenes-skipped")).on_hover_text(t("scenes-skipped-hint"));
        ui.horizontal_wrapped(|ui| {
            for scene in &snap.project.scenes {
                let skipped = screen.instances.get(&scene.id).is_none_or(|i| i.excluded);
                let text = RichText::new(&scene.name).color(if skipped {
                    palette::TEXT_DIM
                } else {
                    palette::TEXT
                });
                let text = if skipped { text.strikethrough() } else { text };
                if ui
                    .selectable_label(skipped, text)
                    .on_hover_text(if skipped {
                        t("include-here")
                    } else {
                        t("exclude-here")
                    })
                    .clicked()
                {
                    self.run(Command::SceneSetExcluded {
                        screen: Ref::from(screen.id),
                        scene: Ref::from(scene.id),
                        excluded: !skipped,
                    });
                }
            }
        });
    }
}

fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).small().color(palette::TEXT_DIM))
}

/// The screen's state as in its column header: green on air, amber when a
/// device of it is missing, a red ring when off or a placeholder.
fn paint_dot(painter: &egui::Painter, at: egui::Pos2, state: OutputState) {
    let (fill, ring) = match state {
        OutputState::OnAir => (palette::ON_AIR, Stroke::NONE),
        OutputState::Missing => (palette::WARN, Stroke::NONE),
        OutputState::Off | OutputState::Placeholder => {
            (Color32::BLACK, Stroke::new(1.5, palette::LIVE))
        }
    };
    painter.circle(at, 5.0, fill, ring);
}
