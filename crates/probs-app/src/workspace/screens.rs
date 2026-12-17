//! Screens & Outputs (M7-09): one window with every screen in column order,
//! what this Mac has (its displays as macOS arranges them, sound outputs,
//! the NDI Runtime, Desktop Video), and the chosen screen's settings,
//! outputs and the scenes it skips. A column's gear opens it at that screen.
//!
//! Laid out like the Settings board of the mockup (Samuel, 2026-12-15):
//! cards for SCREENS and THIS MAC on the left; on the right, one card with
//! the chosen screen's fields in a row, its OUTPUTS as rows with a kind
//! badge, device, detail and state, + buttons per kind, then AUDIO and the
//! SCENES SKIPPED side by side.

use std::collections::HashMap;

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Rect, RichText, Sense, Stroke,
    pos2, vec2,
};
use probs_core::Snapshot;
use probs_core::command::{Command, Ref};
use probs_core::ids::{OutputId, ScreenId, SourceId};
use probs_core::model::{FrameRate, Mode, ModeOverride, Screen, SourceKind};
use probs_core::outputs::{DeckLinkPlacement, OutputBinding, OutputTarget, YOUTUBE_RTMPS};
use probs_platform_macos::audio::AudioDevice;

use super::screen_header::OutputState;
use super::{
    DisplayChoice, Workspace, inputs, render_stats, screen_update, text_field, text_field_wide,
    transition_editor,
};
use crate::decklink::{self, DeckLinkOutStatus, Driver};
use crate::i18n::{t, tf};
use crate::ndi_out::NdiOutStatus;
use crate::stream_out::{StreamHealth, StreamOutStatus};
use crate::theme::palette;

/// The width of the left column (SCREENS and THIS MAC).
const LEFT: f32 = 300.0;
/// Room kept on an output row for its detail, state and buttons.
const ROW_RIGHT: f32 = 430.0;
/// The longest scene name a chip under SCENES SKIPPED shows whole.
const CHIP_CHARS: usize = 28;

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
        let frame = egui::Frame::window(&ctx.global_style())
            .fill(palette::BG_APP)
            .inner_margin(Margin::same(16));
        egui::Window::new(t("screens-title"))
            .id(egui::Id::unique("screens-window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .frame(frame)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .default_size([1120.0, 700.0])
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(LEFT);
                        card(ui, |ui| self.screen_list(ui, snap, screen.id));
                        ui.add_space(14.0);
                        card(ui, |ui| self.this_mac(ui, snap, screen.id));
                    });
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("screen-settings-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                card(ui, |ui| self.screen_panel(ui, snap, &screen));
                            });
                    });
                });
            });
        if !open {
            self.screen_settings = None;
        }
    }

    /// SCREENS: a row per screen (its dot, name and outputs); a click
    /// chooses it. "+ Screen" adds one and chooses it.
    fn screen_list(&mut self, ui: &mut egui::Ui, snap: &Snapshot, chosen: ScreenId) {
        heading(ui, t("screens-list"));
        ui.spacing_mut().item_spacing.y = 4.0;
        for screen in &snap.project.screens {
            let state = self.output_state(snap, screen.id);
            let summary = self.output_summary(snap, screen.id);
            let selected = screen.id == chosen;
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
            let painter = ui.painter();
            if selected {
                painter.rect(
                    rect,
                    6.0,
                    palette::accent_bg(),
                    Stroke::new(1.0, palette::accent_border()),
                    egui::StrokeKind::Inside,
                );
            } else if response.hovered() {
                painter.rect_filled(rect, 6.0, palette::BG_HOVER);
            }
            paint_dot(painter, pos2(rect.left() + 14.0, rect.top() + 14.0), state);
            let text = rect.left() + 28.0;
            let width = rect.width() - 36.0;
            let name = one_line(
                ui,
                &screen.name,
                FontId::proportional(13.5),
                palette::TEXT,
                width,
            );
            painter.galley(pos2(text, rect.top() + 6.0), name, palette::TEXT);
            let line = one_line(
                ui,
                &summary,
                FontId::proportional(11.0),
                palette::TEXT_DIM,
                width,
            );
            painter.galley(pos2(text, rect.top() + 23.0), line, palette::TEXT_DIM);
            if response.clicked() {
                self.screen_settings = Some(screen.id);
            }
        }
        ui.add_space(4.0);
        if dashed_button(ui, t("add-screen")).clicked() {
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
    /// outputs, the NDI Runtime and Desktop Video.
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
                ui.allocate_exact_size(vec2(ui.available_width(), 110.0), Sense::hover());
            let painter = ui.painter_at(area);
            painter.rect_filled(area, 6.0, palette::BG_APP);
            let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
            for d in &self.displays {
                min = [min[0].min(d.frame[0]), min[1].min(d.frame[1])];
                max = [
                    max[0].max(d.frame[0] + d.frame[2]),
                    max[1].max(d.frame[1] + d.frame[3]),
                ];
            }
            let span = vec2((max[0] - min[0]).max(1.0), (max[1] - min[1]).max(1.0));
            let inner = area.shrink(10.0);
            let scale = (inner.width() / span.x).min(inner.height() / span.y);
            let offset = inner.center() - span * scale / 2.0;
            for (n, d) in self.displays.iter().enumerate() {
                let rect = Rect::from_min_size(
                    offset + vec2(d.frame[0] - min[0], d.frame[1] - min[1]) * scale,
                    vec2(d.frame[2], d.frame[3]) * scale,
                )
                .shrink(1.5);
                let used = uses(&d.uuid);
                let lit = used.iter().any(|(id, _)| *id == chosen);
                let (fill, stroke) = if lit {
                    (palette::accent_bg(), Stroke::new(1.5, palette::accent()))
                } else if used.is_empty() {
                    (palette::BG_PANEL, Stroke::new(1.0, palette::BORDER))
                } else {
                    (
                        palette::accent_bg(),
                        Stroke::new(1.0, palette::accent_border()),
                    )
                };
                painter.rect(rect, 4.0, fill, stroke, egui::StrokeKind::Inside);
                if d.hosts_control {
                    // The menu bar: ProBS's own window is on this one.
                    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 3.0));
                    painter.rect_filled(bar, 0.0, palette::TEXT_DIM);
                }
                // "2 · LED wall": the number, and the screen it shows.
                let mut label = (n + 1).to_string();
                if let Some((_, name)) = used.first() {
                    label.push_str(" · ");
                    label.push_str(name);
                }
                let colour = if lit {
                    palette::accent()
                } else {
                    palette::TEXT
                };
                let galley = one_line(
                    ui,
                    &label,
                    FontId::proportional(11.0),
                    colour,
                    rect.width() - 6.0,
                );
                painter.galley(rect.center() - galley.size() / 2.0, galley, colour);
            }
            ui.add_space(6.0);
            for (n, d) in self.displays.iter().enumerate() {
                let used = uses(&d.uuid);
                let mut name = format!("{} · {}", n + 1, d.name);
                let mut detail = format!("{}×{}", d.size[0], d.size[1]);
                if let Some(hz) = d.hz {
                    detail.push_str(&format!(" · {hz} Hz"));
                }
                if d.hosts_control {
                    name.push_str(&format!(" · {}", t("display-has-controls")));
                }
                let row = value_row(ui, &name, &detail, palette::TEXT_DIM);
                if !used.is_empty() {
                    let names: Vec<&str> = used.iter().map(|(_, n)| n.as_str()).collect();
                    row.on_hover_text(names.join(", "));
                }
            }
            ui.add_space(4.0);
            ui.separator();
        }
        let sound = self.audio_devices.len().to_string();
        value_row(ui, t("this-mac-sound"), &sound, palette::TEXT_DIM).on_hover_text(
            self.audio_devices
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
        if self.ndi_installed {
            value_row(
                ui,
                t("this-mac-ndi"),
                t("this-mac-installed"),
                palette::PREVIEW,
            );
        } else {
            inputs::ndi_runtime_missing(ui);
        }
        match &self.devices.decklink {
            Driver::Ready { version, devices } => {
                let count = devices.len().to_string();
                let value = tf(
                    "this-mac-decklink-value",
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
                value_row(ui, t("this-mac-decklink"), &value, palette::TEXT_DIM)
                    .on_hover_text(connectors.join("\n"));
            }
            Driver::Unusable(why) => {
                value_row(ui, t("this-mac-decklink"), "", palette::TEXT_DIM);
                ui.label(RichText::new(why).small().color(palette::WARN));
            }
            Driver::Missing => inputs::decklink_missing(ui),
        }
    }

    /// The chosen screen: its name and place, its settings, outputs, sound,
    /// the scenes it skips and its details.
    fn screen_panel(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        let mut commands = Vec::new();
        let mut deleted = false;
        // The header: state, name and outputs; moving and deleting it.
        ui.horizontal(|ui| {
            let state = self.output_state(snap, screen.id);
            let (dot, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover());
            paint_dot(ui.painter(), dot.center(), state);
            ui.label(RichText::new(&screen.name).size(18.0).strong());
            ui.label(
                RichText::new(self.output_summary(snap, screen.id))
                    .small()
                    .color(palette::TEXT_DIM),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let delete =
                    egui::Button::new(RichText::new(t("delete-screen")).color(palette::LIVE_TEXT));
                if ui.add(delete).clicked() {
                    commands.push(Command::ScreenDelete {
                        screen: Ref::from(screen.id),
                    });
                    deleted = true;
                }
                let index = snap.project.screens.iter().position(|s| s.id == screen.id);
                if let Some(index) = index {
                    let last = index + 1 >= snap.project.screens.len();
                    if ui
                        .add_enabled(!last, egui::Button::new(t("move-right")))
                        .clicked()
                    {
                        commands.push(Command::ScreenMove {
                            screen: Ref::from(screen.id),
                            index: index + 1,
                        });
                    }
                    if ui
                        .add_enabled(index > 0, egui::Button::new(t("move-left")))
                        .clicked()
                    {
                        commands.push(Command::ScreenMove {
                            screen: Ref::from(screen.id),
                            index: index - 1,
                        });
                    }
                }
            });
        });
        ui.add_space(14.0);
        self.screen_fields(ui, snap, screen, &mut commands);
        ui.add_space(18.0);

        heading(ui, t("outputs"));
        let choices = OutputChoices {
            displays: &self.displays,
            audio_devices: &self.audio_devices,
            ndi_installed: self.ndi_installed,
            ndi_status: &self.ndi_status,
            decklink: &self.devices.decklink,
            decklink_status: &self.decklink_status,
            stream_status: &self.stream_status,
        };
        outputs_editor(ui, snap, screen.id, &choices, &mut commands);
        ui.add_space(18.0);

        ui.columns(2, |columns| {
            audio_section(&mut columns[0], screen, &mut commands);
            skipped_scenes(&mut columns[1], snap, screen, &mut commands);
        });
        ui.add_space(18.0);

        // What the column header showed before FB-12.
        heading(ui, t("screen-details"));
        let mode = match snap.project.mode_of(screen) {
            Mode::Studio => t("mode-studio"),
            Mode::Direct => t("mode-direct"),
        };
        ui.label(
            RichText::new(format!(
                "{} · {}×{} · {} fps · {}",
                self.output_summary(snap, screen.id),
                screen.canvas.width,
                screen.canvas.height,
                screen.fps.label(),
                mode
            ))
            .small()
            .color(palette::TEXT_DIM),
        );
        let stats = self
            .render_stats
            .get(&screen.id)
            .map_or_else(|| t("render-none").to_owned(), render_stats);
        ui.label(RichText::new(stats).small().color(palette::TEXT_DIM));

        for command in commands {
            self.run(command);
        }
        if deleted {
            self.screen_settings = None;
        }
    }

    /// Name, canvas, frame rate and mode in one row; transition and logo in
    /// the next. Each field has its label above it.
    fn screen_fields(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        screen: &Screen,
        commands: &mut Vec<Command>,
    ) {
        let mut update = screen_update(screen.id, |_| {});
        let mut changed = false;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            field(ui, t("name"), |ui| {
                let key = egui::Id::unique(("screen-name", screen.id));
                if let Some(name) = text_field(ui, key, &screen.name, false)
                    && let Command::ScreenUpdate { name: n, .. } = &mut update
                {
                    *n = Some(name);
                    changed = true;
                }
            });
            field(ui, t("canvas"), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (mut w, mut h) = (screen.canvas.width, screen.canvas.height);
                ui.horizontal(|ui| {
                    let a = ui
                        .add(egui::DragValue::new(&mut w).range(16..=16_384))
                        .changed();
                    ui.label(RichText::new("×").color(palette::TEXT_DIM));
                    let b = ui
                        .add(egui::DragValue::new(&mut h).range(16..=16_384))
                        .changed();
                    if (a || b)
                        && let Command::ScreenUpdate { width, height, .. } = &mut update
                    {
                        *width = Some(w);
                        *height = Some(h);
                        changed = true;
                    }
                });
            });
            field(ui, t("frame-rate"), |ui| {
                let mut fps = screen.fps;
                egui::ComboBox::from_id_salt("fps")
                    .width(80.0)
                    .selected_text(fps.label())
                    .show_ui(ui, |ui| {
                        for rate in FrameRate::ALL {
                            ui.selectable_value(&mut fps, rate, rate.label());
                        }
                    });
                if fps != screen.fps
                    && let Command::ScreenUpdate { fps: f, .. } = &mut update
                {
                    *f = Some(fps);
                    changed = true;
                }
            });
            field(ui, t("mode"), |ui| {
                let options = [
                    (ModeOverride::Inherit, t("mode-inherit")),
                    (ModeOverride::Studio, t("mode-studio")),
                    (ModeOverride::Direct, t("mode-direct")),
                ];
                if let Some(mode) = segmented(ui, screen.mode, &options)
                    && let Command::ScreenUpdate { mode: m, .. } = &mut update
                {
                    *m = Some(mode);
                    changed = true;
                }
            });
        });
        ui.add_space(12.0);
        let mut reset_transition = false;
        let mut logo: Option<Option<SourceId>> = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            field(ui, t("transition"), |ui| {
                let own = screen.transition.is_some();
                let options = [
                    (false, t("transition-inherit")),
                    (true, t("transition-custom")),
                ];
                match segmented(ui, own, &options) {
                    Some(false) => reset_transition = true,
                    Some(true) => {
                        if let Command::ScreenUpdate { transition, .. } = &mut update {
                            *transition = Some(snap.project.settings.default_transition);
                            changed = true;
                        }
                    }
                    None => {}
                }
                if let Some(mut spec) = screen.transition
                    && transition_editor(ui, &mut spec)
                    && let Command::ScreenUpdate { transition, .. } = &mut update
                {
                    *transition = Some(spec);
                    changed = true;
                }
            });
            field(ui, t("logo"), |ui| {
                let images: Vec<(SourceId, &str)> = snap
                    .project
                    .sources
                    .values()
                    .filter(|s| matches!(s.kind, SourceKind::Image { .. }))
                    .map(|s| (s.id, s.name.as_str()))
                    .collect();
                let name_of = |id: Option<SourceId>| {
                    id.and_then(|id| images.iter().find(|(i, _)| *i == id))
                        .map_or_else(|| t("logo-none").to_owned(), |(_, n)| (*n).to_owned())
                };
                let mut picked = screen.logo;
                egui::ComboBox::from_id_salt("logo")
                    .width(160.0)
                    .selected_text(name_of(picked))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut picked, None, t("logo-none"));
                        for (id, name) in &images {
                            ui.selectable_value(&mut picked, Some(*id), *name);
                        }
                    })
                    .response
                    .on_hover_text(t("logo-hint"));
                if picked != screen.logo {
                    logo = Some(picked);
                }
            });
        });
        if changed {
            commands.push(update);
        }
        if reset_transition {
            commands.push(Command::ScreenResetTransition {
                screen: Ref::from(screen.id),
            });
        }
        if let Some(logo) = logo {
            commands.push(Command::ScreenSetLogo {
                screen: Ref::from(screen.id),
                source: logo.map(Ref::from),
            });
        }
    }
}

/// AUDIO: the screen's level and mute, for its sound outputs and NDI.
fn audio_section(ui: &mut egui::Ui, screen: &Screen, commands: &mut Vec<Command>) {
    heading(ui, t("audio")).on_hover_text(t("audio-hint"));
    ui.horizontal(|ui| {
        // The theme draws a slider's rail in the panel colour.
        ui.visuals_mut().widgets.inactive.bg_fill = palette::BORDER;
        ui.spacing_mut().slider_width = 150.0;
        let mut gain = screen.audio.gain_db;
        let slider = ui.add_enabled(
            !screen.audio.muted,
            egui::Slider::new(&mut gain, -60.0..=12.0)
                .suffix(" dB")
                .fixed_decimals(1),
        );
        if slider.changed() {
            commands.push(Command::ScreenSetAudio {
                screen: Ref::from(screen.id),
                gain_db: Some(gain),
                muted: None,
            });
        }
        if slider.double_clicked() {
            commands.push(Command::ScreenSetAudio {
                screen: Ref::from(screen.id),
                gain_db: Some(0.0),
                muted: None,
            });
        }
        let mut muted = screen.audio.muted;
        if ui.checkbox(&mut muted, t("audio-mute")).changed() {
            commands.push(Command::ScreenSetAudio {
                screen: Ref::from(screen.id),
                gain_db: None,
                muted: Some(muted),
            });
        }
    });
}

/// SCENES SKIPPED ON THIS SCREEN: a chip per scene; a click skips it or
/// takes it back (a linked switch to a skipped scene leaves this screen as
/// it is).
fn skipped_scenes(
    ui: &mut egui::Ui,
    snap: &Snapshot,
    screen: &Screen,
    commands: &mut Vec<Command>,
) {
    heading(ui, t("scenes-skipped")).on_hover_text(t("scenes-skipped-hint"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for scene in &snap.project.scenes {
            let skipped = screen.instances.get(&scene.id).is_none_or(|i| i.excluded);
            // A long name is cut off; hover shows it whole.
            let long = scene.name.chars().count() > CHIP_CHARS;
            let label: String = if long {
                let mut cut: String = scene.name.chars().take(CHIP_CHARS - 1).collect();
                cut.push('…');
                cut
            } else {
                scene.name.clone()
            };
            let text = RichText::new(label).size(12.0);
            let (text, fill, border) = if skipped {
                (
                    text.color(palette::TEXT_DIM).strikethrough(),
                    Color32::TRANSPARENT,
                    palette::BORDER_SUBTLE,
                )
            } else {
                (
                    text.color(palette::TEXT),
                    palette::BG_RAISED,
                    palette::BORDER,
                )
            };
            let chip = egui::Button::new(text)
                .fill(fill)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(12);
            let hint = if skipped {
                t("include-here")
            } else {
                t("exclude-here")
            };
            let hint = if long {
                format!("{}\n{hint}", scene.name)
            } else {
                hint.to_owned()
            };
            if ui.add(chip).on_hover_text(hint).clicked() {
                commands.push(Command::SceneSetExcluded {
                    screen: Ref::from(screen.id),
                    scene: Ref::from(scene.id),
                    excluded: !skipped,
                });
            }
        }
    });
}

/// What a screen's outputs can be: the connected displays and sound
/// devices, NDI, and DeckLink connectors.
struct OutputChoices<'a> {
    displays: &'a [DisplayChoice],
    audio_devices: &'a [AudioDevice],
    ndi_installed: bool,
    ndi_status: &'a HashMap<OutputId, NdiOutStatus>,
    decklink: &'a Driver,
    decklink_status: &'a HashMap<OutputId, DeckLinkOutStatus>,
    stream_status: &'a HashMap<OutputId, StreamOutStatus>,
}

/// OUTPUTS: a row per output (or "Placeholder" when there are none), then
/// a button per kind to add one.
fn outputs_editor(
    ui: &mut egui::Ui,
    snap: &Snapshot,
    screen: ScreenId,
    choices: &OutputChoices<'_>,
    commands: &mut Vec<Command>,
) {
    let bindings: Vec<&OutputBinding> = snap.outputs.of(screen).collect();
    ui.spacing_mut().item_spacing.y = 6.0;
    if bindings.is_empty() {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        dashed_rect(ui.painter(), rect);
        let painter = ui.painter();
        painter.text(
            pos2(rect.left() + 14.0, rect.center().y),
            Align2::LEFT_CENTER,
            t("placeholder"),
            FontId::proportional(13.0),
            palette::TEXT,
        );
        painter.text(
            pos2(rect.left() + 110.0, rect.center().y),
            Align2::LEFT_CENTER,
            t("outputs-none"),
            FontId::proportional(12.0),
            palette::TEXT_DIM,
        );
        response.on_hover_text(t("output-none-hint"));
    }
    for binding in &bindings {
        output_row(ui, snap, screen, binding, choices, commands);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        add_buttons(ui, snap, screen, &bindings, choices, commands);
    });
}

/// One output: its kind, device, detail (a DeckLink output's mode), state,
/// Engage or Disengage, and ×.
fn output_row(
    ui: &mut egui::Ui,
    snap: &Snapshot,
    screen: ScreenId,
    binding: &OutputBinding,
    choices: &OutputChoices<'_>,
    commands: &mut Vec<Command>,
) {
    let Some(screen) = snap.project.screen(screen) else {
        return;
    };
    let engaged = snap.live.engaged.contains(&binding.id);
    let (kind, name, detail, connected) = match &binding.target {
        OutputTarget::Display { uuid, name } => {
            let display = choices.displays.iter().find(|d| d.uuid == *uuid);
            let detail = display.map(|d| {
                let mut detail = format!("{}×{}", d.size[0], d.size[1]);
                if let Some(hz) = d.hz {
                    detail.push_str(&format!(" · {hz} Hz"));
                }
                detail
            });
            (
                t("output-kind-display"),
                name.clone(),
                detail,
                display.is_some(),
            )
        }
        OutputTarget::AudioDevice { uid, name } => (
            t("output-kind-sound"),
            name.clone(),
            None,
            choices.audio_devices.iter().any(|d| d.uid == *uid),
        ),
        OutputTarget::Ndi { .. } => (
            t("output-kind-ndi"),
            binding.target.ndi_name(&screen.name).unwrap_or_default(),
            Some(format!(
                "{}×{} · {} fps",
                screen.canvas.width,
                screen.canvas.height,
                screen.fps.label()
            )),
            choices.ndi_installed,
        ),
        OutputTarget::DeckLink { device, name, .. } => (
            t("output-kind-decklink"),
            name.clone(),
            None,
            choices.decklink.device(device).is_some(),
        ),
        OutputTarget::Stream {
            width,
            height,
            video_kbps,
            ..
        } => (
            t("output-kind-stream"),
            binding.target.name().to_owned(),
            Some(format!("{width}×{height} · {video_kbps} kbps")),
            true,
        ),
    };
    let stream = matches!(binding.target, OutputTarget::Stream { .. });
    let streaming = snap.live.streaming.contains(&binding.id);
    egui::Frame::NONE
        .fill(palette::BG_APP)
        .stroke(Stroke::new(1.0, palette::BORDER))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                badge(ui, kind);
                let room = (ui.available_width() - ROW_RIGHT).max(80.0);
                ui.allocate_ui_with_layout(
                    vec2(room, 22.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&name).size(13.0).strong()).truncate(),
                        )
                        .on_hover_text(&name);
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add_enabled(!streaming, egui::Button::new("×").small())
                        .on_hover_text(t("remove"))
                        .on_disabled_hover_text(t("stream-remove-running"))
                        .clicked()
                    {
                        if stream {
                            probs_platform_macos::keychain::forget_stream_key(
                                &binding.id.to_string(),
                            );
                        }
                        commands.push(Command::OutputRemove { output: binding.id });
                    }
                    if stream {
                        stream_toggle(ui, binding.id, streaming, commands);
                        stream_state(ui, binding.id, streaming, choices);
                        if let Some(detail) = &detail {
                            ui.label(
                                RichText::new(detail)
                                    .monospace()
                                    .size(11.5)
                                    .color(palette::TEXT_DIM),
                            );
                        }
                        return;
                    }
                    let toggle = if engaged {
                        t("output-disengage")
                    } else {
                        t("output-engage")
                    };
                    if ui.button(toggle).clicked() {
                        let output = Some(binding.id);
                        commands.push(if engaged {
                            Command::OutputDisengage {
                                screen: None,
                                output,
                            }
                        } else {
                            Command::OutputEngage {
                                screen: None,
                                output,
                            }
                        });
                    }
                    output_state(ui, binding, engaged, connected, choices);
                    if let OutputTarget::DeckLink { device, .. } = &binding.target
                        && let Some(connector) = choices.decklink.device(device)
                    {
                        decklink_mode(ui, binding, connector, screen, commands);
                    } else if let Some(detail) = &detail {
                        ui.label(
                            RichText::new(detail)
                                .monospace()
                                .size(11.5)
                                .color(palette::TEXT_DIM),
                        );
                    }
                });
            });
            if stream {
                stream_settings(ui, binding, streaming, commands);
            }
        });
}

/// Start stream, or Stop stream behind a confirm (viewers see it end).
fn stream_toggle(
    ui: &mut egui::Ui,
    output: OutputId,
    streaming: bool,
    commands: &mut Vec<Command>,
) {
    if !streaming {
        if ui
            .button(t("stream-start"))
            .on_hover_text(t("stream-start-hint"))
            .clicked()
        {
            commands.push(Command::StreamStart {
                screen: None,
                output: Some(output),
            });
        }
        return;
    }
    ui.menu_button(t("stream-stop"), |ui| {
        ui.label(RichText::new(t("stream-stop-question")).strong());
        let stop = egui::Button::new(
            RichText::new(t("stream-stop-confirm"))
                .color(Color32::WHITE)
                .strong(),
        )
        .fill(palette::LIVE);
        if ui.add(stop).clicked() {
            commands.push(Command::StreamStop {
                screen: None,
                output: Some(output),
            });
            ui.close();
        }
    });
}

/// "Off", "No stream key", "Connecting…", "Live 0:12:34 · 6012 kbps" or
/// "Reconnecting", right to left, coloured as the screen's stream icon:
/// green when it streams well, orange on a bad connection, red without one.
fn stream_state(ui: &mut egui::Ui, output: OutputId, streaming: bool, choices: &OutputChoices<'_>) {
    if !streaming {
        state_label(ui, t("output-off"), palette::TEXT_DIM);
        return;
    }
    let status = choices.stream_status.get(&output);
    let colour = stream_colour(status.map(StreamOutStatus::health));
    match status {
        Some(StreamOutStatus::Live { since, kbps, .. }) => {
            if *kbps > 0 {
                ui.label(
                    RichText::new(tf("stream-kbps", &[("kbps", &kbps.to_string())]))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            let time = stream_time(since.elapsed().as_secs());
            let live = tf("stream-live", &[("time", &time)]);
            state_label(ui, &live, colour);
            if colour == palette::ORANGE {
                ui.label(RichText::new(t("stream-poor")).small().color(colour))
                    .on_hover_text(t("stream-poor-hint"));
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        Some(StreamOutStatus::Reconnecting(why)) => {
            ui.label(
                RichText::new(t("stream-reconnecting"))
                    .size(12.0)
                    .strong()
                    .color(colour),
            )
            .on_hover_text(why);
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, colour);
        }
        Some(StreamOutStatus::NoKey) => state_label(ui, t("stream-no-key"), colour),
        Some(StreamOutStatus::Failed(why)) => state_label(ui, why, colour),
        Some(StreamOutStatus::Connecting) | None => {
            state_label(ui, t("stream-connecting"), colour);
        }
    }
}

/// A started stream's colour by its health; `None` (no news yet) is
/// connecting.
pub(super) fn stream_colour(health: Option<StreamHealth>) -> Color32 {
    match health {
        Some(StreamHealth::Good) => palette::ON_AIR,
        Some(StreamHealth::Starting | StreamHealth::Poor) | None => palette::ORANGE,
        Some(StreamHealth::Down) => palette::ALERT,
    }
}

/// "12:34" or "1:02:03".
pub(super) fn stream_time(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The sizes a livestream offers.
const STREAM_SIZES: [(u32, u32); 3] = [(1280, 720), (1920, 1080), (3840, 2160)];

/// A livestream's settings under its row: name, server, key (kept in the
/// Keychain, never sent as a command), size and bitrates. The server, size
/// and bitrates are fixed while it runs.
fn stream_settings(
    ui: &mut egui::Ui,
    binding: &OutputBinding,
    streaming: bool,
    commands: &mut Vec<Command>,
) {
    let OutputTarget::Stream {
        name,
        server,
        width,
        height,
        video_kbps,
        audio_kbps,
    } = &binding.target
    else {
        return;
    };
    let update = |target: OutputTarget| Command::OutputUpdate {
        output: binding.id,
        target,
    };
    let current = binding.target.clone();
    let dim = |text: &str| RichText::new(text).size(12.0).color(palette::TEXT_DIM);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(dim(t("stream-name")));
        let id = egui::Id::unique(("stream-name", binding.id));
        if let Some(new) = text_field(ui, id, name, true) {
            let mut target = current.clone();
            if let OutputTarget::Stream { name, .. } = &mut target {
                *name = new;
            }
            commands.push(update(target));
        }
        ui.label(dim(t("stream-server")))
            .on_hover_text(t("stream-server-hint"));
        ui.add_enabled_ui(!streaming, |ui| {
            let id = egui::Id::unique(("stream-server", binding.id));
            if let Some(new) = text_field_wide(ui, id, server, false, 300.0) {
                let mut target = current.clone();
                if let OutputTarget::Stream { server, .. } = &mut target {
                    *server = new.trim().to_owned();
                }
                commands.push(update(target));
            }
        });
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(dim(t("stream-key")))
            .on_hover_text(t("stream-key-hint"));
        stream_key_field(ui, binding.id);
        ui.add_space(8.0);
        ui.add_enabled_ui(!streaming, |ui| {
            ui.label(dim(t("stream-size")));
            let mut size = (*width, *height);
            egui::ComboBox::from_id_salt(("stream-size", binding.id))
                .width(110.0)
                .selected_text(format!("{}×{}", size.0, size.1))
                .show_ui(ui, |ui| {
                    for choice in STREAM_SIZES {
                        ui.selectable_value(
                            &mut size,
                            choice,
                            format!("{}×{}", choice.0, choice.1),
                        );
                    }
                });
            let mut video = *video_kbps;
            ui.label(dim(t("stream-video")));
            ui.add(
                egui::DragValue::new(&mut video)
                    .range(1000..=51_000)
                    .speed(50.0)
                    .suffix(" kbps"),
            )
            .on_hover_text(t("stream-video-hint"));
            let mut audio = *audio_kbps;
            ui.label(dim(t("stream-audio")));
            egui::ComboBox::from_id_salt(("stream-audio", binding.id))
                .width(90.0)
                .selected_text(format!("{audio} kbps"))
                .show_ui(ui, |ui| {
                    for choice in [96, 128, 160, 192, 256, 320] {
                        ui.selectable_value(&mut audio, choice, format!("{choice} kbps"));
                    }
                });
            if (size, video, audio) != ((*width, *height), *video_kbps, *audio_kbps) {
                commands.push(update(OutputTarget::Stream {
                    name: name.clone(),
                    server: server.clone(),
                    width: size.0,
                    height: size.1,
                    video_kbps: video,
                    audio_kbps: audio,
                }));
            }
        });
    });
}

/// The stream key: a hidden field that saves to the Keychain on Enter or
/// when it loses focus, and says whether a key is saved. The key never
/// leaves this Mac's Keychain except to the stream's server.
fn stream_key_field(ui: &mut egui::Ui, output: OutputId) {
    let id = egui::Id::unique(("stream-key", output));
    let saved_id = id.with("saved");
    let account = output.to_string();
    // Whether a key is saved, read once (the Keychain is not read every
    // frame).
    let saved = ui
        .data(|d| d.get_temp::<bool>(saved_id))
        .unwrap_or_else(|| {
            let saved = probs_platform_macos::keychain::stream_key(&account).is_some();
            ui.data_mut(|d| d.insert_temp(saved_id, saved));
            saved
        });
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    let hint = if saved {
        t("stream-key-saved")
    } else {
        t("stream-key-paste")
    };
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .password(true)
            .hint_text(hint)
            .desired_width(200.0),
    );
    let enter = response.lost_focus();
    if enter && !text.trim().is_empty() {
        match probs_platform_macos::keychain::set_stream_key(&account, &text) {
            Ok(()) => {
                ui.data_mut(|d| d.insert_temp(saved_id, true));
            }
            Err(why) => tracing::warn!(%why, "the stream key was not saved"),
        }
        text.clear();
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if saved {
        ui.label(RichText::new("✓").color(palette::PREVIEW))
            .on_hover_text(t("stream-key-saved-hint"));
    }
}

/// The state of an output on its row: a dot and "On air" (with an NDI
/// output's watchers or a DeckLink output's mode and missed frames),
/// "Off", or what is wrong. Drawn right to left.
fn output_state(
    ui: &mut egui::Ui,
    binding: &OutputBinding,
    engaged: bool,
    connected: bool,
    choices: &OutputChoices<'_>,
) {
    let ndi = matches!(binding.target, OutputTarget::Ndi { .. });
    let decklink = matches!(binding.target, OutputTarget::DeckLink { .. });
    if ndi && !connected {
        inputs::ndi_runtime_missing(ui);
        return;
    }
    if decklink && !connected {
        match choices.decklink {
            Driver::Missing => inputs::decklink_missing(ui),
            Driver::Unusable(why) => state_label(ui, why, palette::WARN),
            Driver::Ready { .. } => state_label(ui, t("output-not-connected"), palette::WARN),
        }
        return;
    }
    if !connected {
        state_label(ui, t("output-not-connected"), palette::WARN);
        return;
    }
    if !engaged {
        state_label(ui, t("output-off"), palette::TEXT_DIM);
        return;
    }
    if let Some(status) = choices.decklink_status.get(&binding.id) {
        match status {
            DeckLinkOutStatus::Playing { mode, missed } => {
                // Right to left: the missed frames go right of "On air".
                if *missed > 0 {
                    let count = missed.to_string();
                    ui.label(
                        RichText::new(tf("decklink-missed", &[("count", &count)]))
                            .small()
                            .color(palette::WARN),
                    )
                    .on_hover_text(t("decklink-missed-hint"));
                }
                let mut shown = tf("decklink-playing", &[("mode", mode)]);
                if matches!(
                    binding.target,
                    OutputTarget::DeckLink {
                        placement: DeckLinkPlacement::TopLeft,
                        ..
                    }
                ) {
                    shown = tf("decklink-playing-top-left", &[("playing", &shown)]);
                }
                state_label(ui, &shown, palette::PREVIEW);
            }
            DeckLinkOutStatus::NoDriver(why) | DeckLinkOutStatus::Failed(why) => {
                state_label(ui, why, palette::WARN);
            }
            DeckLinkOutStatus::NotConnected => {
                state_label(ui, t("output-not-connected"), palette::WARN);
            }
            DeckLinkOutStatus::InUse => state_label(ui, t("decklink-in-use"), palette::WARN),
        }
        return;
    }
    match choices.ndi_status.get(&binding.id) {
        Some(NdiOutStatus::Sending { watching }) => {
            if *watching > 0 {
                let count = watching.to_string();
                ui.label(
                    RichText::new(tf("ndi-watching", &[("count", &count)]))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            state_label(ui, t("output-on-air"), palette::PREVIEW);
        }
        Some(NdiOutStatus::NoRuntime) => inputs::ndi_runtime_missing(ui),
        Some(NdiOutStatus::Failed(why)) => state_label(ui, why, palette::WARN),
        None => state_label(ui, t("output-on-air"), palette::PREVIEW),
    }
}

/// A dot and a state ("● On air", "○ Off" or a warning), right to left.
fn state_label(ui: &mut egui::Ui, text: &str, colour: Color32) {
    ui.label(RichText::new(text).size(12.0).strong().color(colour));
    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    if colour == palette::TEXT_DIM {
        ui.painter()
            .circle_stroke(dot.center(), 3.5, Stroke::new(1.0, colour));
    } else {
        ui.painter().circle_filled(dot.center(), 4.0, colour);
    }
}

/// + Display, + DeckLink, + NDI, + Stream and + Sound Output.
fn add_buttons(
    ui: &mut egui::Ui,
    snap: &Snapshot,
    screen: ScreenId,
    bindings: &[&OutputBinding],
    choices: &OutputChoices<'_>,
    commands: &mut Vec<Command>,
) {
    let screen_name = snap.project.screen(screen).map_or("", |s| s.name.as_str());
    let unused: Vec<&DisplayChoice> = choices
        .displays
        .iter()
        .filter(|d| {
            !bindings
                .iter()
                .any(|b| matches!(&b.target, OutputTarget::Display { uuid, .. } if *uuid == d.uuid))
        })
        .collect();
    egui::containers::menu::MenuButton::from_button(add_button(t("output-add-display"))).ui(
        ui,
        |ui| {
            if unused.is_empty() {
                ui.label(RichText::new(t("output-no-displays")).color(palette::TEXT_DIM));
            }
            for display in unused {
                let mut label =
                    format!("{} · {}×{}", display.name, display.size[0], display.size[1]);
                if display.hosts_control {
                    label = tf("output-display-control", &[("display", &label)]);
                }
                if ui.button(label).clicked() {
                    commands.push(Command::OutputAdd {
                        screen: Ref::from(screen),
                        target: OutputTarget::Display {
                            uuid: display.uuid.clone(),
                            name: display.name.clone(),
                        },
                    });
                    ui.close();
                }
            }
        },
    );
    egui::containers::menu::MenuButton::from_button(add_button(t("output-add-decklink"))).ui(
        ui,
        |ui| {
            let free: Vec<&probs_decklink_sys::Device> = choices
                .decklink
                .devices()
                .iter()
                .filter(|d| {
                    !d.output_modes.is_empty()
                        && !snap.outputs.bindings.iter().any(|b| {
                            matches!(&b.target, OutputTarget::DeckLink { device, .. } if *device == d.id)
                        })
                })
                .collect();
            match choices.decklink {
                Driver::Missing => inputs::decklink_missing(ui),
                Driver::Unusable(why) => {
                    ui.label(RichText::new(why).color(palette::WARN));
                }
                Driver::Ready { .. } if free.is_empty() => {
                    ui.label(RichText::new(t("decklink-no-outputs")).color(palette::TEXT_DIM))
                        .on_hover_text(t("decklink-no-outputs-hint"));
                }
                Driver::Ready { .. } => {}
            }
            for connector in free {
                if ui.button(&connector.name).clicked() {
                    commands.push(Command::OutputAdd {
                        screen: Ref::from(screen),
                        target: OutputTarget::DeckLink {
                            device: connector.id.clone(),
                            name: connector.name.clone(),
                            mode: String::new(),
                            placement: DeckLinkPlacement::Fit,
                        },
                    });
                    ui.close();
                }
            }
        },
    );
    let has_ndi = bindings
        .iter()
        .any(|b| matches!(b.target, OutputTarget::Ndi { .. }));
    let ndi_hint = tf("output-add-ndi-hint", &[("name", &screen_name)]);
    if ui
        .add_enabled(!has_ndi, add_button(t("output-add-ndi")))
        .on_hover_text(&ndi_hint)
        .on_disabled_hover_text(&ndi_hint)
        .clicked()
    {
        commands.push(Command::OutputAdd {
            screen: Ref::from(screen),
            target: OutputTarget::Ndi {
                name: String::new(),
            },
        });
    }
    if ui
        .add(add_button(t("output-add-stream")))
        .on_hover_text(t("output-add-stream-hint"))
        .clicked()
    {
        commands.push(Command::OutputAdd {
            screen: Ref::from(screen),
            target: OutputTarget::Stream {
                name: "YouTube".to_owned(),
                server: YOUTUBE_RTMPS.to_owned(),
                width: 1920,
                height: 1080,
                video_kbps: 6000,
                audio_kbps: 160,
            },
        });
    }
    let unused: Vec<&AudioDevice> = choices
        .audio_devices
        .iter()
        .filter(|d| {
            !bindings.iter().any(
                |b| matches!(&b.target, OutputTarget::AudioDevice { uid, .. } if *uid == d.uid),
            )
        })
        .collect();
    egui::containers::menu::MenuButton::from_button(add_button(t("output-add-sound-button"))).ui(
        ui,
        |ui| {
            if unused.is_empty() {
                ui.label(RichText::new(t("output-no-sound")).color(palette::TEXT_DIM));
            }
            for device in unused {
                if ui.button(&device.name).clicked() {
                    commands.push(Command::OutputAdd {
                        screen: Ref::from(screen),
                        target: OutputTarget::AudioDevice {
                            uid: device.uid.clone(),
                            name: device.name.clone(),
                        },
                    });
                    ui.close();
                }
            }
        },
    );
}

/// A DeckLink output's video mode and placement, on its row: the screen's
/// mode (the one that fits its canvas and frame rate, or with Top left the
/// smallest that holds it) or one the connector offers; the screen scaled
/// to fit, or 1:1 at the top left (FB-43).
fn decklink_mode(
    ui: &mut egui::Ui,
    binding: &OutputBinding,
    connector: &probs_decklink_sys::Device,
    screen: &Screen,
    commands: &mut Vec<Command>,
) {
    let OutputTarget::DeckLink {
        device,
        name,
        mode,
        placement,
    } = &binding.target
    else {
        return;
    };
    let canvas = [screen.canvas.width, screen.canvas.height];
    let fitting = decklink::output_mode(connector, "", *placement, canvas, screen.fps);
    let fitting = match fitting {
        Some(m) => m.name.as_str(),
        None => t("decklink-mode-none"),
    };
    let screens = tf("decklink-mode-screen", &[("mode", &fitting)]);
    let playing = decklink::output_mode(connector, mode, *placement, canvas, screen.fps);
    let selected = if mode.is_empty() {
        screens.clone()
    } else {
        playing.map_or_else(|| mode.clone(), |m| m.name.clone())
    };
    // Right to left: the placement goes left of the mode.
    let mut chosen: Option<String> = None;
    egui::ComboBox::from_id_salt(("decklink-mode", binding.id))
        .width(150.0)
        .selected_text(selected)
        .height(360.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(mode.is_empty(), &screens).clicked() {
                chosen = Some(String::new());
            }
            for m in &connector.output_modes {
                let code = m.fourcc();
                if ui.selectable_label(*mode == code, &m.name).clicked() {
                    chosen = Some(code);
                }
            }
        })
        .response
        .on_hover_text(t("decklink-mode-hint"));
    let mut placed = *placement;
    let label = |p: DeckLinkPlacement| match p {
        DeckLinkPlacement::Fit => t("decklink-place-fit"),
        DeckLinkPlacement::TopLeft => t("decklink-place-top-left"),
    };
    egui::ComboBox::from_id_salt(("decklink-place", binding.id))
        .width(110.0)
        .selected_text(label(placed))
        .show_ui(ui, |ui| {
            for p in [DeckLinkPlacement::Fit, DeckLinkPlacement::TopLeft] {
                ui.selectable_value(&mut placed, p, label(p));
            }
        })
        .response
        .on_hover_text(t("decklink-place-hint"));
    if *placement == DeckLinkPlacement::TopLeft
        && let Some(m) = playing
        && (canvas[0] > m.width || canvas[1] > m.height)
    {
        ui.label(
            RichText::new(t("decklink-cut-off"))
                .small()
                .color(palette::WARN),
        )
        .on_hover_text(tf(
            "decklink-cut-off-hint",
            &[
                ("screen", &format!("{}×{}", canvas[0], canvas[1])),
                ("mode", &m.name),
            ],
        ));
    }
    let new_mode = chosen.unwrap_or_else(|| mode.clone());
    if new_mode != *mode || placed != *placement {
        commands.push(Command::OutputUpdate {
            output: binding.id,
            target: OutputTarget::DeckLink {
                device: device.clone(),
                name: name.clone(),
                mode: new_mode,
                placement: placed,
            },
        });
    }
}

/// A panel of the window: rounded, on the panel colour, with a border.
fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(palette::BG_PANEL)
        .stroke(Stroke::new(1.0, palette::BORDER_SUBTLE))
        .corner_radius(10)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A section's small capital heading. Its response takes a tooltip.
fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let response = ui.label(
        RichText::new(text.to_uppercase())
            .size(10.5)
            .strong()
            .color(palette::TEXT_DIM),
    );
    ui.add_space(4.0);
    response
}

/// A field with its label above it.
fn field<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new(label).size(11.0).color(palette::TEXT_DIM));
        add(ui)
    })
    .inner
}

/// Joined buttons of which one is on; returns the one clicked when it
/// wasn't on yet.
fn segmented<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    current: T,
    options: &[(T, &str)],
) -> Option<T> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let last = options.len().saturating_sub(1);
        for (i, (value, label)) in options.iter().enumerate() {
            let on = *value == current;
            let text = RichText::new(*label).size(12.0).strong().color(if on {
                Color32::WHITE
            } else {
                palette::TEXT_DIM
            });
            let left = if i == 0 { 6 } else { 0 };
            let right = if i == last { 6 } else { 0 };
            let button = egui::Button::new(text)
                .fill(if on {
                    palette::accent_border()
                } else {
                    palette::BG_RAISED
                })
                .stroke(Stroke::new(1.0, palette::BORDER))
                .corner_radius(CornerRadius {
                    nw: left,
                    sw: left,
                    ne: right,
                    se: right,
                })
                .min_size(vec2(0.0, 26.0));
            if ui.add(button).clicked() && !on {
                picked = Some(*value);
            }
        }
    });
    picked
}

/// A small badge with an output's kind ("DISPLAY").
fn badge(ui: &mut egui::Ui, text: &str) {
    egui::Frame::NONE
        .fill(palette::BG_HOVER)
        .corner_radius(4)
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(palette::TEXT));
        });
}

/// A + button under OUTPUTS.
fn add_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(12.0))
        .fill(palette::BG_RAISED)
        .stroke(Stroke::new(1.0, palette::BORDER))
        .corner_radius(6)
        .min_size(vec2(0.0, 28.0))
}

/// A row with a name on the left and its value on the right.
fn value_row(ui: &mut egui::Ui, name: &str, value: &str, colour: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let value = one_line(
        ui,
        value,
        FontId::proportional(12.0),
        colour,
        rect.width() / 2.0,
    );
    let room = (rect.width() - value.size().x - 10.0).max(0.0);
    let name = one_line(ui, name, FontId::proportional(12.0), palette::TEXT, room);
    let painter = ui.painter();
    painter.galley(
        pos2(rect.left(), rect.center().y - name.size().y / 2.0),
        name,
        palette::TEXT,
    );
    painter.galley(
        pos2(
            rect.right() - value.size().x,
            rect.center().y - value.size().y / 2.0,
        ),
        value,
        colour,
    );
    response
}

/// Text on one line, cut off with "…" at `width`.
fn one_line(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    colour: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, colour);
    job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// "+ Screen" under SCREENS: a dashed outline.
fn dashed_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    dashed_rect(ui.painter(), rect);
    let colour = if response.hovered() {
        palette::TEXT
    } else {
        palette::TEXT_DIM
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.0),
        colour,
    );
    response
}

/// A dashed outline: an empty place, or something to add.
fn dashed_rect(painter: &egui::Painter, rect: Rect) {
    let r = rect.shrink(0.5);
    let points = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    painter.extend(egui::Shape::dashed_line(
        &points,
        Stroke::new(1.0, palette::BORDER),
        4.0,
        3.0,
    ));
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
