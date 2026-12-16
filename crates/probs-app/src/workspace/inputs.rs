//! Live video elements in the workspace (M7-05, M7-06, M7-07, FB-21):
//! "Live video" in the new-element menus, and in the Inspector one Input
//! picker for every camera, display, window and NDI source, the format or
//! pointer, and how the input is doing.

use egui::RichText;
use probs_core::Command;
use probs_core::command::Ref;
use probs_core::model::{CaptureFormat, CaptureWindow, Source, SourceKind};
use probs_media::live::CaptureMode;
use probs_platform_macos::permissions::{self, Permission};

use super::{Workspace, section};
use crate::decklink::Driver;
use crate::i18n::t;
use crate::inputs::InputStatus;
use crate::theme::palette;

impl Workspace {
    /// "Live video" for the new-element menus (FB-21): an element without
    /// its input yet, chosen afterwards in the Inspector. Returns the
    /// element to make: its name and kind.
    pub(super) fn input_menus(&mut self, ui: &mut egui::Ui) -> Option<(String, SourceKind)> {
        let video = ui
            .button(t("kind-live-video"))
            .on_hover_text(t("live-video-element-hint"))
            .clicked()
            .then(|| {
                (
                    t("kind-live-video").to_owned(),
                    SourceKind::NoInput { sound: false },
                )
            });
        // FB-41: sound from a Mac sound input (Dante Virtual Soundcard).
        let sound = ui
            .button(t("kind-live-sound"))
            .on_hover_text(t("live-sound-element-hint"))
            .clicked()
            .then(|| {
                (
                    t("kind-live-sound").to_owned(),
                    SourceKind::LiveSound {
                        input: String::new(),
                        name: String::new(),
                        channels: [0, 1],
                    },
                )
            });
        let made = video.or(sound);
        if made.is_some() {
            ui.close();
        }
        made
    }

    /// A live video element's input (one picker for every kind), its
    /// format or pointer, and how it is doing.
    pub(super) fn live_input(&mut self, ui: &mut egui::Ui, source: &Source) {
        if !crate::inputs::is_input(&source.kind) {
            return;
        }
        section(ui, t("input"));
        self.input_picker(ui, source);
        match &source.kind {
            SourceKind::Camera {
                device_uid,
                name,
                format,
                ..
            } => self.camera_format(ui, source, device_uid, name, *format),
            SourceKind::ScreenCapture { cursor, .. } => {
                let mut show = *cursor;
                if ui.checkbox(&mut show, t("capture-cursor")).changed() {
                    let mut kind = source.kind.clone();
                    if let SourceKind::ScreenCapture { cursor, .. } = &mut kind {
                        *cursor = show;
                    }
                    self.run(Command::SourceUpdate {
                        source: Ref::from(source.id),
                        name: None,
                        kind: Some(kind),
                    });
                }
            }
            _ => {}
        }
        let status = self.input_status.get(&source.id).cloned();
        if let Some(status) = status {
            input_status(ui, &status);
        }
        self.input_sound(ui, source);
        ui.add_space(10.0);
    }

    /// What the element shows: no input, a camera, a display, a window, an
    /// NDI source or a DeckLink connector, all in one list.
    fn input_picker(&mut self, ui: &mut egui::Ui, source: &Source) {
        let devices = std::sync::Arc::clone(&self.devices);
        let current = self.input_name(&source.kind);
        let sound = source.kind.plays_sound();
        let mut chosen: Option<(String, SourceKind)> = None;
        let combo = egui::ComboBox::from_id_salt(("input-of", source.id))
            .selected_text(
                current
                    .clone()
                    .unwrap_or_else(|| t("input-none").to_owned()),
            )
            .width(260.0)
            .height(420.0)
            .show_ui(ui, |ui| {
                self.wants_windows = true;
                let none = matches!(source.kind, SourceKind::NoInput { .. });
                if ui.selectable_label(none, t("input-none")).clicked() {
                    chosen = Some((String::new(), SourceKind::NoInput { sound }));
                }
                group(ui, t("input-group-cameras"));
                if devices.cameras.is_empty() {
                    dim(ui, t("no-cameras"));
                }
                for camera in &devices.cameras {
                    let selected = matches!(&source.kind,
                        SourceKind::Camera { device_uid, .. } if *device_uid == camera.uid);
                    if ui.selectable_label(selected, &camera.name).clicked() {
                        let sound_input = match &source.kind {
                            SourceKind::Camera { sound_input, .. } => sound_input.clone(),
                            _ => String::new(),
                        };
                        chosen = Some((
                            camera.name.clone(),
                            SourceKind::Camera {
                                device_uid: camera.uid.clone(),
                                name: camera.name.clone(),
                                format: None,
                                sound,
                                sound_input,
                            },
                        ));
                    }
                }
                let cursor = match &source.kind {
                    SourceKind::ScreenCapture { cursor, .. } => Some(*cursor),
                    _ => None,
                };
                group(ui, t("input-group-displays"));
                for display in &self.displays {
                    let selected = matches!(&source.kind,
                        SourceKind::ScreenCapture { display_uuid, window: None, .. }
                            if *display_uuid == display.uuid);
                    if ui.selectable_label(selected, &display.name).clicked() {
                        chosen = Some((
                            display.name.clone(),
                            SourceKind::ScreenCapture {
                                display_uuid: display.uuid.clone(),
                                window: None,
                                cursor: cursor.unwrap_or(true),
                                sound,
                            },
                        ));
                    }
                }
                group(ui, t("input-group-windows"));
                match &devices.windows {
                    None => waiting(ui),
                    Some(Err(_)) => screen_permission(ui),
                    Some(Ok(windows)) if windows.is_empty() => dim(ui, t("no-windows")),
                    Some(Ok(windows)) => {
                        for w in windows {
                            let selected = matches!(&source.kind,
                                SourceKind::ScreenCapture { window: Some(c), .. }
                                    if c.app == w.app && c.title == w.title);
                            let label = format!("{} — {}", w.app_name, w.title);
                            if ui.selectable_label(selected, label).clicked() {
                                chosen = Some((
                                    w.app_name.clone(),
                                    SourceKind::ScreenCapture {
                                        display_uuid: String::new(),
                                        window: Some(CaptureWindow {
                                            app: w.app.clone(),
                                            title: w.title.clone(),
                                        }),
                                        cursor: cursor.unwrap_or(false),
                                        sound,
                                    },
                                ));
                            }
                        }
                    }
                }
                group(ui, t("input-group-ndi"));
                match &devices.ndi_sources {
                    None => ndi_runtime_missing(ui),
                    Some(sources) if sources.is_empty() => dim(ui, t("ndi-none-found")),
                    Some(sources) => {
                        for name in sources {
                            let selected = matches!(&source.kind,
                                SourceKind::NdiIn { name: n, .. } if n == name);
                            if ui.selectable_label(selected, name).clicked() {
                                chosen = Some((
                                    name.clone(),
                                    SourceKind::NdiIn {
                                        name: name.clone(),
                                        sound,
                                    },
                                ));
                            }
                        }
                    }
                }
                group(ui, t("input-group-decklink"));
                let connectors: Vec<&probs_decklink_sys::Device> = devices
                    .decklink
                    .devices()
                    .iter()
                    .filter(|d| !d.input_modes.is_empty())
                    .collect();
                match &devices.decklink {
                    Driver::Missing => decklink_missing(ui),
                    Driver::Unusable(why) => warn(ui, why),
                    Driver::Ready { .. } if connectors.is_empty() => {
                        dim(ui, t("decklink-no-inputs"));
                    }
                    Driver::Ready { .. } => {}
                }
                for connector in connectors {
                    let selected = matches!(&source.kind,
                        SourceKind::DeckLinkIn { device, .. } if *device == connector.id);
                    if ui.selectable_label(selected, &connector.name).clicked() {
                        chosen = Some((
                            connector.name.clone(),
                            SourceKind::DeckLinkIn {
                                device: connector.id.clone(),
                                name: connector.name.clone(),
                                sound,
                            },
                        ));
                    }
                }
            });
        let combo_response = combo.response.on_hover_text(t("input-picker-hint"));
        if combo_response.clicked() {
            self.wants_windows = true;
        }
        if let Some((new_name, kind)) = chosen
            && kind != source.kind
        {
            let old = self.device_name(&source.kind).unwrap_or_default();
            self.update_input(source, &old, new_name, kind);
        }
    }

    /// A live video tile's second line (FB-21): a LIVE badge, then its
    /// input and device, or what is wrong with it.
    pub(super) fn live_tile_detail(&self, ui: &mut egui::Ui, source: &Source) {
        let status = self.input_status.get(&source.id);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add(
                egui::Label::new(
                    RichText::new(t("live-badge"))
                        .small()
                        .strong()
                        .color(palette::LIVE_TEXT),
                )
                .selectable(false),
            );
            let problem = match status {
                Some(InputStatus::NoSignal) => Some(t("input-no-signal")),
                Some(InputStatus::NotConnected) => Some(t("input-not-connected")),
                Some(InputStatus::NeedsPermission(Permission::Camera)) => {
                    Some(t("input-camera-access"))
                }
                Some(InputStatus::NeedsPermission(Permission::ScreenRecording)) => {
                    Some(t("input-screen-access"))
                }
                Some(InputStatus::NeedsPermission(Permission::Microphone)) => {
                    Some(t("input-microphone-access"))
                }
                Some(InputStatus::NoNdiRuntime) => Some(t("ndi-runtime-missing")),
                Some(InputStatus::Failed(why)) => Some(why.as_str()),
                _ => None,
            };
            let text = match problem {
                Some(problem) => RichText::new(problem).small().color(palette::WARN),
                None => {
                    if matches!(status, Some(InputStatus::Live { .. })) {
                        ui.label(RichText::new("●").small().color(palette::ON_AIR));
                    }
                    let name = self
                        .input_name(&source.kind)
                        .unwrap_or_else(|| t("input-none").to_owned());
                    RichText::new(name).small().color(palette::TEXT_DIM)
                }
            };
            ui.add(egui::Label::new(text).truncate().selectable(false));
        });
    }

    /// "Camera · FaceTime HD Camera": the input's type and device; `None`
    /// when it has none yet.
    pub(super) fn input_name(&self, kind: &SourceKind) -> Option<String> {
        let device = self.device_name(kind)?;
        let device = if device.is_empty() {
            t("display-missing").to_owned()
        } else {
            device
        };
        let label = match kind {
            // "DeckLink 8K Pro (3)" says what it is.
            SourceKind::DeckLinkIn { .. } => return Some(device),
            SourceKind::ScreenCapture {
                window: Some(_), ..
            } => t("input-window"),
            SourceKind::ScreenCapture { .. } => t("input-display"),
            other => other.label(),
        };
        Some(format!("{label} · {device}"))
    }

    /// The name of the device an input element shows; `None` without one.
    fn device_name(&self, kind: &SourceKind) -> Option<String> {
        match kind {
            SourceKind::Camera {
                device_uid, name, ..
            } => Some(
                self.devices
                    .cameras
                    .iter()
                    .find(|c| c.uid == *device_uid)
                    .map_or_else(|| name.clone(), |c| c.name.clone()),
            ),
            SourceKind::ScreenCapture {
                window: Some(w), ..
            } => Some(app_label(&self.devices, &w.app)),
            SourceKind::ScreenCapture { display_uuid, .. } => Some(
                self.displays
                    .iter()
                    .find(|d| d.uuid == *display_uuid)
                    .map(|d| d.name.clone())
                    .unwrap_or_default(),
            ),
            SourceKind::NdiIn { name, .. } => Some(name.clone()),
            SourceKind::DeckLinkIn { device, name, .. } => Some(
                self.devices
                    .decklink
                    .device(device)
                    .map_or_else(|| name.clone(), |d| d.name.clone()),
            ),
            _ => None,
        }
    }

    /// A camera's picture format: the device's own, or one it offers.
    fn camera_format(
        &mut self,
        ui: &mut egui::Ui,
        source: &Source,
        uid: &str,
        name: &str,
        format: Option<CaptureFormat>,
    ) {
        let devices = std::sync::Arc::clone(&self.devices);
        let current = devices.cameras.iter().find(|c| c.uid == uid);
        let mode = format.map(|f| CaptureMode {
            width: f.width,
            height: f.height,
            fps: f.fps,
        });
        let modes = current.map(|c| c.modes.as_slice()).unwrap_or_default();
        let mut kind = None;
        egui::ComboBox::from_id_salt(("camera-format", source.id))
            .selected_text(mode.map_or_else(|| t("format-device").to_owned(), |m| m.label()))
            .width(260.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(mode.is_none(), t("format-device"))
                    .clicked()
                {
                    kind = Some(camera_with(&source.kind, uid, name, None));
                }
                for m in modes {
                    if ui.selectable_label(mode == Some(*m), m.label()).clicked() {
                        let format = CaptureFormat {
                            width: m.width,
                            height: m.height,
                            fps: m.fps,
                        };
                        kind = Some(camera_with(&source.kind, uid, name, Some(format)));
                    }
                }
            })
            .response
            .on_hover_text(t("format-hint"));
        if let Some(kind) = kind {
            self.run(Command::SourceUpdate {
                source: Ref::from(source.id),
                name: None,
                kind: Some(kind),
            });
        }
    }

    /// Points an input element at another input. The element keeps the
    /// name it was given; one still named after its old device takes the
    /// new one's name.
    fn update_input(&mut self, source: &Source, old: &str, new: String, kind: SourceKind) {
        let rename =
            (!old.is_empty() && source.name == old && !new.is_empty() && new != old).then_some(new);
        self.run(Command::SourceUpdate {
            source: Ref::from(source.id),
            name: rename,
            kind: Some(kind),
        });
    }
}

/// `kind` (a camera) pointed at another device or format; its sound
/// settings stay.
fn camera_with(
    kind: &SourceKind,
    uid: &str,
    name: &str,
    format: Option<CaptureFormat>,
) -> SourceKind {
    let mut kind = kind.clone();
    if let SourceKind::Camera {
        device_uid,
        name: n,
        format: f,
        ..
    } = &mut kind
    {
        *device_uid = uid.to_owned();
        *n = name.to_owned();
        *f = format;
    }
    kind
}

/// A heading inside the input picker.
fn group(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).small().color(palette::TEXT_DIM));
}

/// How an input is doing: its picture size when live, else what is wrong
/// (and, where the user can fix it, a button).
fn input_status(ui: &mut egui::Ui, status: &InputStatus) {
    ui.horizontal_wrapped(|ui| match status {
        InputStatus::Starting => dim(ui, t("input-starting")),
        InputStatus::Live { width, height } => {
            ui.label(RichText::new("●").color(palette::ON_AIR));
            ui.label(format!("{width}×{height}"));
        }
        // The picker above says "No input".
        InputStatus::NoInput => {}
        InputStatus::Unused => {
            ui.label(RichText::new(t("input-unused")).color(palette::TEXT_DIM))
                .on_hover_text(t("input-unused-hint"));
        }
        InputStatus::NoSignal => warn(ui, t("input-no-signal")),
        InputStatus::NotConnected => warn(ui, t("input-not-connected")),
        InputStatus::NeedsPermission(permission) => {
            let text = match permission {
                Permission::Camera => t("input-camera-access"),
                Permission::ScreenRecording => t("input-screen-access"),
                Permission::Microphone => t("input-microphone-access"),
            };
            warn(ui, text);
            if ui.small_button(t("open-system-settings")).clicked() {
                permissions::open_settings(*permission);
            }
        }
        InputStatus::NoNdiRuntime => ndi_runtime_missing(ui),
        InputStatus::Failed(why) => warn(ui, why),
    });
}

/// The NDI Runtime is missing: say so, with its download.
pub(super) fn ndi_runtime_missing(ui: &mut egui::Ui) {
    warn(ui, t("ndi-runtime-missing"));
    if ui
        .small_button(t("ndi-runtime-download"))
        .on_hover_text(probs_ndi_sys::RUNTIME_DOWNLOAD)
        .clicked()
    {
        ui.ctx()
            .open_url(egui::OpenUrl::new_tab(probs_ndi_sys::RUNTIME_DOWNLOAD));
    }
}

/// "Desktop Video is not installed", with a link to Blackmagic's downloads.
pub(super) fn decklink_missing(ui: &mut egui::Ui) {
    dim(ui, t("decklink-missing"));
    if ui
        .small_button(t("decklink-download"))
        .on_hover_text(probs_decklink_sys::DRIVER_DOWNLOAD)
        .clicked()
    {
        ui.ctx()
            .open_url(egui::OpenUrl::new_tab(probs_decklink_sys::DRIVER_DOWNLOAD));
    }
}

fn screen_permission(ui: &mut egui::Ui) {
    warn(ui, t("input-screen-access"));
    if ui.small_button(t("open-system-settings")).clicked() {
        permissions::request(Permission::ScreenRecording);
        permissions::open_settings(Permission::ScreenRecording);
    }
}

/// The name of the app with this bundle ID, if one of its windows is listed.
fn app_label(devices: &crate::inputs::Devices, app: &str) -> String {
    devices
        .windows
        .as_ref()
        .and_then(|w| w.as_ref().ok())
        .and_then(|list| list.iter().find(|w| w.app == app))
        .map_or_else(|| app.to_owned(), |w| w.app_name.clone())
}

/// The list is on its way: show that, and look again soon.
fn waiting(ui: &mut egui::Ui) {
    dim(ui, "…");
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(500));
}

fn dim(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).color(palette::TEXT_DIM));
}

fn warn(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).color(palette::WARN));
}
