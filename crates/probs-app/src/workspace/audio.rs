//! Sound in the workspace (M7-08): the Audio tab with a strip per screen
//! (meter, fader, mute, its sound outputs) and, beside them, a strip per
//! element with sound (L-02: meter, level, mute, delay), the thin meter
//! beside each LIVE monitor, and an input's "Play its sound" in the
//! Inspector.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Align, Color32, Layout, Rect, RichText, Sense, vec2};
use probs_core::Snapshot;
use probs_core::command::{Command, Ref};
use probs_core::ids::ScreenId;
use probs_core::model::{Screen, Source, SourceKind, SourceSound};
use probs_core::outputs::OutputTarget;

use super::{Workspace, section};
use crate::i18n::{t, tf};
use crate::inputs::SoundIn;
use crate::theme::palette;
use probs_platform_macos::permissions::{self, Permission};

/// The quietest level a meter shows.
const FLOOR_DB: f32 = -60.0;
/// How fast a meter falls back (a peak meter's usual release).
const FALL_DB_PER_S: f32 = 24.0;
/// Above this the meter turns yellow, then red.
const WARN_DB: f32 = -12.0;
const HOT_DB: f32 = -3.0;

/// The meters' shown levels, in dB, per screen (left, right), or per Live
/// sound element (FB-41).
pub(crate) struct Meters<K = ScreenId> {
    shown: HashMap<K, [f32; 2]>,
    /// The screens that have a sound bus (an output to measure).
    measured: Vec<K>,
    at: Option<Instant>,
}

impl<K> Default for Meters<K> {
    fn default() -> Self {
        Self {
            shown: HashMap::new(),
            measured: Vec::new(),
            at: None,
        }
    }
}

impl<K: Copy + Eq + std::hash::Hash> Meters<K> {
    /// Takes the peaks since the last frame and lets the meters fall.
    pub(crate) fn feed(&mut self, peaks: HashMap<K, [f32; 2]>) {
        let now = Instant::now();
        let dt = self
            .at
            .map_or(0.0, |at| now.duration_since(at).as_secs_f32())
            .min(0.5);
        self.at = Some(now);
        self.measured = peaks.keys().copied().collect();
        self.shown.retain(|screen, _| peaks.contains_key(screen));
        for (screen, peak) in peaks {
            let shown = self.shown.entry(screen).or_insert([FLOOR_DB; 2]);
            for (level, linear) in shown.iter_mut().zip(peak) {
                let db = if linear > 0.0 {
                    20.0 * linear.log10()
                } else {
                    FLOOR_DB
                };
                *level = db.max(*level - FALL_DB_PER_S * dt).max(FLOOR_DB);
            }
        }
    }

    /// Whether the meters still move (the UI keeps repainting then).
    pub(crate) fn moving(&self) -> bool {
        self.shown.values().flatten().any(|db| *db > FLOOR_DB)
    }

    /// When the UI should look at the meters again: often while they move,
    /// now and then while a screen has a sound output (sound may start).
    pub(crate) fn next_look(&self) -> Option<Duration> {
        if self.moving() {
            Some(METER_FRAME)
        } else if self.measured.is_empty() {
            None
        } else {
            Some(Duration::from_millis(250))
        }
    }

    fn level(&self, key: K) -> Option<[f32; 2]> {
        self.measured
            .contains(&key)
            .then(|| self.shown.get(&key).copied().unwrap_or([FLOOR_DB; 2]))
    }
}

fn colour(db: f32) -> Color32 {
    if db >= HOT_DB {
        palette::LIVE
    } else if db >= WARN_DB {
        palette::WARN
    } else {
        palette::ON_AIR
    }
}

/// The fader's range, in dB.
const FADER_MIN_DB: f32 = -60.0;
const FADER_MAX_DB: f32 = 12.0;

/// A vertical fader for a gain in dB; returns the new gain when dragged
/// (near 0 dB it snaps to 0), or 0 on a double-click.
fn fader(ui: &mut egui::Ui, gain_db: f32, height: f32, enabled: bool) -> Option<f32> {
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, height), sense);
    let response = response.on_hover_text(t("audio-fader-hint"));
    let inner = rect.shrink2(vec2(0.0, 5.0));
    let y_of = |db: f32| {
        let f =
            (db.clamp(FADER_MIN_DB, FADER_MAX_DB) - FADER_MIN_DB) / (FADER_MAX_DB - FADER_MIN_DB);
        inner.bottom() - inner.height() * f
    };
    let painter = ui.painter();
    let track = Rect::from_center_size(
        egui::pos2(rect.center().x, inner.center().y),
        vec2(4.0, inner.height()),
    );
    painter.rect_filled(track, 2.0, palette::BORDER);
    let zero = y_of(0.0);
    painter.line_segment(
        [
            egui::pos2(rect.left() + 2.0, zero),
            egui::pos2(rect.right() - 2.0, zero),
        ],
        egui::Stroke::new(1.0, palette::TEXT_DIM),
    );
    let handle =
        Rect::from_center_size(egui::pos2(rect.center().x, y_of(gain_db)), vec2(20.0, 9.0));
    let fill = if !enabled {
        palette::BORDER
    } else if response.dragged() || response.hovered() {
        palette::accent()
    } else {
        palette::TEXT
    };
    painter.rect_filled(handle, 2.0, fill);
    if response.double_clicked() {
        return Some(0.0);
    }
    if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let f = ((inner.bottom() - pointer.y) / inner.height()).clamp(0.0, 1.0);
        let db = FADER_MIN_DB + f * (FADER_MAX_DB - FADER_MIN_DB);
        let db = if db.abs() < 0.75 {
            0.0
        } else {
            (db * 10.0).round() / 10.0
        };
        return (db != gain_db).then_some(db);
    }
    None
}

/// Paints a two-channel meter in `rect`, filling to the right: left channel
/// above, right below.
fn paint_meter_across(painter: &egui::Painter, rect: Rect, level: [f32; 2]) {
    painter.rect_filled(rect, 1.0, Color32::from_black_alpha(180));
    let gap = 1.0;
    let bar = (rect.height() - gap * 3.0) / 2.0;
    for (i, db) in level.into_iter().enumerate() {
        let y = rect.top() + gap + i as f32 * (bar + gap);
        let fraction = ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0);
        if fraction <= 0.0 {
            continue;
        }
        let right = rect.left() + gap + (rect.width() - gap * 2.0) * fraction;
        let full = Rect::from_min_max(egui::pos2(rect.left() + gap, y), egui::pos2(right, y + bar));
        painter.rect_filled(full, 0.0, colour(db));
    }
}

/// A channel choice as shown: "3–4", or "5 (mono)" for one channel on both
/// sides.
fn channels_label([left, right]: [u16; 2]) -> String {
    if left == right {
        let n = (left + 1).to_string();
        tf("sound-channel-mono", &[("n", &n)])
    } else {
        format!("{}–{}", left + 1, right + 1)
    }
}

/// The channel choices of an input with `count` channels: the pairs, then
/// each channel alone.
fn channel_choices(count: u16) -> Vec<[u16; 2]> {
    let count = count.max(1);
    let pairs = (0..count / 2).map(|i| [i * 2, i * 2 + 1]);
    let singles = (0..count).map(|c| [c, c]);
    pairs.chain(singles).collect()
}

/// Paints a two-channel meter in `rect`, filling upwards.
fn paint_meter(painter: &egui::Painter, rect: Rect, level: [f32; 2]) {
    painter.rect_filled(rect, 1.0, Color32::from_black_alpha(180));
    let gap = 1.0;
    let bar = (rect.width() - gap * 3.0) / 2.0;
    for (i, db) in level.into_iter().enumerate() {
        let x = rect.left() + gap + i as f32 * (bar + gap);
        let fraction = ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0);
        if fraction <= 0.0 {
            continue;
        }
        let top = rect.bottom() - gap - (rect.height() - gap * 2.0) * fraction;
        let full = Rect::from_min_max(egui::pos2(x, top), egui::pos2(x + bar, rect.bottom() - gap));
        painter.rect_filled(full, 0.0, colour(db));
    }
}

impl Workspace {
    /// The thin meter on the right edge of a screen's LIVE monitor, when it
    /// has a sound output.
    pub(super) fn mini_meter(&self, ui: &egui::Ui, screen: ScreenId, monitor: Rect) {
        let Some(level) = self.meters.level(screen) else {
            return;
        };
        let rect = Rect::from_min_max(
            egui::pos2(monitor.right() - 9.0, monitor.top() + 3.0),
            egui::pos2(monitor.right() - 3.0, monitor.bottom() - 3.0),
        );
        paint_meter(ui.painter(), rect, level);
    }

    /// The Audio tab: a strip per screen, in column order, then a strip per
    /// element with sound, in library order (L-02).
    pub(super) fn audio_tab(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let mut sounding: Vec<&Source> = snap
            .project
            .sources
            .values()
            .filter(|s| s.kind.plays_sound())
            .collect();
        // A–Z (FB-45).
        sounding.sort_by(|a, b| super::by_name(&a.name, &b.name));
        egui::ScrollArea::horizontal()
            .id_salt("audio-strips")
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for screen in &snap.project.screens {
                        egui::Frame::NONE
                            .fill(palette::BG_RAISED)
                            .corner_radius(6)
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(150.0);
                                    self.audio_strip(ui, snap, screen);
                                });
                            });
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);
                    if sounding.is_empty() {
                        ui.vertical(|ui| {
                            ui.set_width(220.0);
                            ui.label(
                                RichText::new(t("audio-sources-none"))
                                    .small()
                                    .color(palette::TEXT_DIM),
                            );
                        });
                    }
                    for source in sounding {
                        egui::Frame::NONE
                            .fill(palette::BG_PANEL)
                            .stroke(egui::Stroke::new(1.0, palette::BORDER))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(112.0);
                                    self.source_strip(ui, source);
                                });
                            });
                    }
                });
            });
        if let Some(after) = self.source_meters.next_look() {
            ui.ctx().request_repaint_after(after);
        }
    }

    /// An element's strip (L-02): name and kind, meter, level fader, mute,
    /// and for live sound its delay (a file plays in step with its picture).
    fn source_strip(&mut self, ui: &mut egui::Ui, source: &Source) {
        let sound = source.sound;
        let set = |gain_db, muted, delay_ms| Command::SourceSetSound {
            source: Ref::from(source.id),
            gain_db,
            muted,
            delay_ms,
        };
        ui.add(egui::Label::new(RichText::new(&source.name).strong()).truncate())
            .on_hover_text(&source.name);
        let level = self.source_meters.level(source.id);
        ui.label(
            RichText::new(if level.is_some() {
                tf("audio-source-playing", &[("kind", &source.kind.label())])
            } else {
                source.kind.label().to_owned()
            })
            .small()
            .color(palette::TEXT_DIM),
        );
        let height = (ui.available_height() - 74.0).clamp(60.0, 200.0);
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(12.0, height), Sense::hover());
            paint_meter(ui.painter(), rect, level.unwrap_or([FLOOR_DB; 2]));
            if let Some(gain) = fader(ui, sound.gain_db, height, !sound.muted) {
                self.run(set(Some(gain), None, None));
            }
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("{:+.1} dB", sound.gain_db))
                        .small()
                        .color(palette::TEXT_DIM),
                );
                let muted = sound.muted;
                let mute = egui::Button::new(RichText::new(t("audio-mute")).color(if muted {
                    Color32::WHITE
                } else {
                    palette::TEXT
                }))
                .wrap_mode(egui::TextWrapMode::Extend)
                .fill(if muted {
                    palette::LIVE
                } else {
                    palette::BG_HOVER
                });
                if ui.add(mute).clicked() {
                    self.run(set(None, Some(!muted), None));
                }
            });
        });
        let live = !matches!(
            source.kind,
            SourceKind::Video { .. } | SourceKind::Audio { .. }
        );
        if live {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("sound-delay"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
                let mut delay = sound.delay_ms;
                if ui
                    .add(
                        egui::DragValue::new(&mut delay)
                            .range(0..=SourceSound::MAX_DELAY_MS)
                            .suffix(" ms")
                            .speed(1.0),
                    )
                    .on_hover_text(t("sound-delay-hint"))
                    .changed()
                {
                    self.run(set(None, None, Some(delay)));
                }
            });
        }
    }

    fn audio_strip(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        ui.add(egui::Label::new(RichText::new(&screen.name).strong()).truncate());
        let level = self.meters.level(screen.id);
        let height = (ui.available_height() - 70.0).clamp(60.0, 220.0);
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(14.0, height), Sense::hover());
            paint_meter(ui.painter(), rect, level.unwrap_or([FLOOR_DB; 2]));
            if let Some(gain) = fader(ui, screen.audio.gain_db, height, !screen.audio.muted) {
                self.run(Command::ScreenSetAudio {
                    screen: Ref::from(screen.id),
                    gain_db: Some(gain),
                    muted: None,
                });
            }
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("{:+.1} dB", screen.audio.gain_db))
                        .small()
                        .color(palette::TEXT_DIM),
                );
                let muted = screen.audio.muted;
                let mute = egui::Button::new(RichText::new(t("audio-mute")).color(if muted {
                    Color32::WHITE
                } else {
                    palette::TEXT
                }))
                .wrap_mode(egui::TextWrapMode::Extend)
                .fill(if muted {
                    palette::LIVE
                } else {
                    palette::BG_HOVER
                });
                if ui.add(mute).clicked() {
                    self.run(Command::ScreenSetAudio {
                        screen: Ref::from(screen.id),
                        gain_db: None,
                        muted: Some(!muted),
                    });
                }
            });
        });
        self.strip_outputs(ui, snap, screen);
    }

    /// The screen's sound outputs (devices and NDI), and + to add a device.
    fn strip_outputs(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: &Screen) {
        let mut any = false;
        for binding in snap.outputs.of(screen.id) {
            let name = match &binding.target {
                OutputTarget::AudioDevice { name, .. } => name.clone(),
                OutputTarget::Ndi { .. } => format!(
                    "NDI · {}",
                    binding.target.ndi_name(&screen.name).unwrap_or_default()
                ),
                OutputTarget::Stream { .. } => {
                    format!("{} · {}", t("output-kind-stream"), binding.target.name())
                }
                // No sound over SDI yet (M7-11).
                OutputTarget::Display { .. } | OutputTarget::DeckLink { .. } => continue,
            };
            any = true;
            let engaged = snap.live.engaged.contains(&binding.id)
                || snap.live.streaming.contains(&binding.id);
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                let fill = if engaged {
                    palette::ON_AIR
                } else {
                    palette::TEXT_DIM
                };
                ui.painter().circle_filled(dot.center(), 3.5, fill);
                ui.add(egui::Label::new(RichText::new(name).small()).truncate())
                    .on_hover_text(if engaged {
                        t("output-on-air")
                    } else {
                        t("output-off")
                    });
            });
        }
        ui.horizontal(|ui| {
            if !any {
                ui.label(
                    RichText::new(t("audio-no-output"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new("+").strong(), |ui| {
                    let used: Vec<&str> = snap
                        .outputs
                        .of(screen.id)
                        .filter_map(|b| match &b.target {
                            OutputTarget::AudioDevice { uid, .. } => Some(uid.as_str()),
                            _ => None,
                        })
                        .collect();
                    let devices: Vec<_> = self
                        .audio_devices
                        .iter()
                        .filter(|d| !used.contains(&d.uid.as_str()))
                        .cloned()
                        .collect();
                    if devices.is_empty() {
                        ui.label(RichText::new(t("output-no-sound")).color(palette::TEXT_DIM));
                    }
                    for device in devices {
                        if ui.button(&device.name).clicked() {
                            ui.close();
                            self.run(Command::OutputAdd {
                                screen: Ref::from(screen.id),
                                target: OutputTarget::AudioDevice {
                                    uid: device.uid.clone(),
                                    name: device.name.clone(),
                                },
                            });
                        }
                    }
                })
                .response
                .on_hover_text(t("output-add-sound"));
            });
        });
    }

    /// Inspector → Input: "Play its sound", and for a camera the sound
    /// input it comes from.
    pub(super) fn input_sound(&mut self, ui: &mut egui::Ui, source: &Source) {
        let mut kind = source.kind.clone();
        let Some(sound) = kind.sound_switch() else {
            return;
        };
        let mut on = *sound;
        // FB-56: rows of the Inspector's INPUT section.
        let (_, toggled) = crate::kit::row(ui, None, t("input-sound-label"), |ui| {
            ui.checkbox(&mut on, t("input-sound"))
                .on_hover_text(t("input-sound-hint"))
                .changed()
        });
        if toggled {
            *sound = on;
            self.run(Command::SourceUpdate {
                source: Ref::from(source.id),
                name: None,
                kind: Some(kind.clone()),
            });
        }
        let SourceKind::Camera {
            name,
            sound: true,
            sound_input,
            ..
        } = &source.kind
        else {
            return;
        };
        let inputs = self.devices.sound_inputs.clone();
        let matching = inputs
            .iter()
            .find(|d| d.name.trim().eq_ignore_ascii_case(name.trim()))
            .map(|d| d.name.clone());
        let by_name = tf(
            "input-sound-matching",
            &[("input", &matching.as_deref().unwrap_or("—"))],
        );
        let shown = if sound_input.is_empty() {
            by_name.clone()
        } else {
            inputs
                .iter()
                .find(|d| d.uid == *sound_input)
                .map_or_else(|| t("input-sound-gone").to_owned(), |d| d.name.clone())
        };
        let mut chosen = None;
        crate::kit::row(ui, None, "", |ui| {
            egui::ComboBox::from_id_salt(("sound-input", source.id))
                .selected_text(shown)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(sound_input.is_empty(), &by_name)
                        .clicked()
                    {
                        chosen = Some(String::new());
                    }
                    for input in &inputs {
                        if ui
                            .selectable_label(input.uid == *sound_input, &input.name)
                            .clicked()
                        {
                            chosen = Some(input.uid.clone());
                        }
                    }
                })
                .response
                .on_hover_text(t("input-sound-input-hint"));
        });
        if let Some(uid) = chosen {
            let mut kind = source.kind.clone();
            if let SourceKind::Camera { sound_input, .. } = &mut kind {
                *sound_input = uid;
            }
            self.run(Command::SourceUpdate {
                source: Ref::from(source.id),
                name: None,
                kind: Some(kind),
            });
        }
        match self.input_sound.get(&source.id) {
            Some(SoundIn::Recording(_)) | None => {}
            Some(SoundIn::NoInput) => {
                ui.label(
                    RichText::new(t("input-sound-none"))
                        .small()
                        .color(palette::WARN),
                );
            }
            Some(SoundIn::NeedsPermission) => {
                ui.label(
                    RichText::new(t("input-microphone-access"))
                        .small()
                        .color(palette::WARN),
                );
                if ui.small_button(t("open-system-settings")).clicked() {
                    permissions::open_settings(Permission::Microphone);
                }
            }
            Some(SoundIn::Failed(why)) => {
                ui.label(RichText::new(why).small().color(palette::WARN));
            }
        }
    }
}

impl Workspace {
    /// Inspector → Sound input (FB-41): a Live sound element's input and
    /// channels, how it is doing, its meter, level, mute and delay.
    pub(super) fn live_sound(&mut self, ui: &mut egui::Ui, source: &Source) {
        let SourceKind::LiveSound {
            input,
            name,
            channels,
        } = &source.kind
        else {
            return;
        };
        section(ui, t("sound-input"));
        let inputs = self.devices.sound_inputs.clone();
        let current = inputs
            .iter()
            .find(|d| !input.is_empty() && d.uid == *input)
            .or_else(|| inputs.iter().find(|d| !name.is_empty() && d.name == *name));
        let shown = match current {
            Some(d) => d.name.clone(),
            None if input.is_empty() && name.is_empty() => t("sound-input-choose").to_owned(),
            None => tf("sound-input-gone", &[("input", name)]),
        };
        let mut chosen = None;
        egui::ComboBox::from_id_salt(("live-sound-input", source.id))
            .selected_text(shown)
            .width(220.0)
            .show_ui(ui, |ui| {
                if inputs.is_empty() {
                    ui.label(RichText::new(t("sound-input-none")).color(palette::TEXT_DIM));
                }
                for device in &inputs {
                    let on = current.is_some_and(|c| c.uid == device.uid);
                    if ui.selectable_label(on, &device.name).clicked() {
                        chosen = Some(device.clone());
                    }
                }
            })
            .response
            .on_hover_text(t("sound-input-hint"));
        if let Some(device) = chosen {
            // Channels the new input lacks go back to 1–2.
            let fits = channels.iter().all(|c| *c < device.channels.max(1));
            self.run(Command::SourceUpdate {
                source: Ref::from(source.id),
                name: None,
                kind: Some(SourceKind::LiveSound {
                    input: device.uid.clone(),
                    name: device.name.clone(),
                    channels: if fits { *channels } else { [0, 1] },
                }),
            });
        }
        let count = current.map_or(2, |d| d.channels.max(1));
        ui.horizontal(|ui| {
            ui.label(t("sound-channels"));
            let mut picked = None;
            egui::ComboBox::from_id_salt(("live-sound-channels", source.id))
                .selected_text(channels_label(*channels))
                .height(320.0)
                .show_ui(ui, |ui| {
                    for choice in channel_choices(count) {
                        if ui
                            .selectable_label(choice == *channels, channels_label(choice))
                            .clicked()
                        {
                            picked = Some(choice);
                        }
                    }
                })
                .response
                .on_hover_text(t("sound-channels-hint"));
            if let Some(pair) = picked
                && pair != *channels
            {
                self.run(Command::SourceUpdate {
                    source: Ref::from(source.id),
                    name: None,
                    kind: Some(SourceKind::LiveSound {
                        input: input.clone(),
                        name: name.clone(),
                        channels: pair,
                    }),
                });
            }
        });
        self.sound_status(ui, source);
        let level = self.source_meters.level(source.id);
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width().min(240.0), 9.0), Sense::hover());
        let level = level.unwrap_or([FLOOR_DB; 2]);
        paint_meter_across(ui.painter(), rect, level);
        let moving = level.iter().any(|db| *db > FLOOR_DB);
        ui.ctx().request_repaint_after(if moving {
            METER_FRAME
        } else {
            Duration::from_millis(250)
        });
        ui.add_space(4.0);
        self.sound_controls(ui, source);
    }

    /// How a Live sound element's input is doing, when not recording.
    fn sound_status(&mut self, ui: &mut egui::Ui, source: &Source) {
        let warn = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).small().color(palette::WARN));
        };
        match self.input_sound.get(&source.id) {
            Some(SoundIn::Recording(_)) => {}
            None => {}
            Some(SoundIn::NoInput) => {
                if let SourceKind::LiveSound { input, name, .. } = &source.kind
                    && (!input.is_empty() || !name.is_empty())
                {
                    warn(ui, t("sound-input-missing"));
                }
            }
            Some(SoundIn::NeedsPermission) => {
                warn(ui, t("input-microphone-access"));
                if ui.small_button(t("open-system-settings")).clicked() {
                    permissions::open_settings(Permission::Microphone);
                }
            }
            Some(SoundIn::Failed(why)) => warn(ui, &why.clone()),
        }
    }

    /// An element's level, mute and delay (FB-41).
    fn sound_controls(&mut self, ui: &mut egui::Ui, source: &Source) {
        let sound = source.sound;
        let set = |gain_db, muted, delay_ms| Command::SourceSetSound {
            source: Ref::from(source.id),
            gain_db,
            muted,
            delay_ms,
        };
        ui.horizontal(|ui| {
            ui.label(t("sound-level"));
            let mut gain = sound.gain_db;
            let slider = egui::Slider::new(&mut gain, FADER_MIN_DB..=FADER_MAX_DB)
                .suffix(" dB")
                .step_by(0.5)
                .fixed_decimals(1);
            if ui
                .add_enabled(!sound.muted, slider)
                .on_hover_text(t("sound-level-hint"))
                .changed()
            {
                self.run(set(Some(gain), None, None));
            }
            let muted = sound.muted;
            let mute = egui::Button::new(RichText::new(t("audio-mute")).color(if muted {
                Color32::WHITE
            } else {
                palette::TEXT
            }))
            .fill(if muted {
                palette::LIVE
            } else {
                palette::BG_HOVER
            });
            if ui.add(mute).clicked() {
                self.run(set(None, Some(!muted), None));
            }
        });
        ui.horizontal(|ui| {
            ui.label(t("sound-delay"));
            let mut delay = sound.delay_ms;
            if ui
                .add(
                    egui::DragValue::new(&mut delay)
                        .range(0..=SourceSound::MAX_DELAY_MS)
                        .suffix(" ms")
                        .speed(1.0),
                )
                .on_hover_text(t("sound-delay-hint"))
                .changed()
            {
                self.run(set(None, None, Some(delay)));
            }
        });
    }
}

/// How often the meters redraw while they move.
pub(crate) const METER_FRAME: Duration = Duration::from_millis(33);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_offered_in_pairs_then_alone() {
        assert_eq!(
            channel_choices(4),
            [[0, 1], [2, 3], [0, 0], [1, 1], [2, 2], [3, 3]]
        );
        assert_eq!(channel_choices(1), [[0, 0]], "a mono input");
        assert_eq!(
            channel_choices(64).len(),
            32 + 64,
            "a Dante Virtual Soundcard"
        );
        assert_eq!(channels_label([2, 3]), "3–4");
        assert!(channels_label([4, 4]).starts_with('5'));
    }

    #[test]
    fn meters_rise_at_once_and_fall_slowly() {
        let screen = ScreenId::new();
        let mut meters = Meters::default();
        meters.feed(HashMap::from([(screen, [1.0, 0.1])]));
        let level = meters.level(screen).unwrap_or_default();
        assert!(level[0].abs() < 0.01 && (level[1] + 20.0).abs() < 0.01);
        meters.at = Some(Instant::now() - Duration::from_millis(500));
        meters.feed(HashMap::from([(screen, [0.0, 0.0])]));
        let level = meters.level(screen).unwrap_or_default();
        assert!((level[0] + 12.0).abs() < 0.5, "{level:?}");
        assert!(meters.moving());
        meters.feed(HashMap::new());
        assert_eq!(meters.level(screen), None, "no output, no meter");
    }
}
