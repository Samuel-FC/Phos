//! Live input elements in the workspace (M7-05, M7-06, M7-07): Camera,
//! Screen capture and NDI source in the new-element menus, and in the
//! Inspector the device, format or target, and how the input is doing.

use egui::RichText;
use probs_core::Command;
use probs_core::command::Ref;
use probs_core::model::{CaptureFormat, CaptureWindow, Source, SourceKind};
use probs_media::live::CaptureMode;
use probs_platform_macos::permissions::{self, Permission};

use super::{Workspace, section};
use crate::i18n::t;
use crate::inputs::InputStatus;
use crate::theme::palette;

impl Workspace {
    /// Camera ▸, Screen capture ▸ and NDI source ▸ for the new-element
    /// menus. Returns the element to make: its name and kind.
    pub(super) fn input_menus(&mut self, ui: &mut egui::Ui) -> Option<(String, SourceKind)> {
        let devices = std::sync::Arc::clone(&self.devices);
        let mut chosen = None;
        ui.menu_button(t("kind-camera"), |ui| {
            if devices.cameras.is_empty() {
                dim(ui, t("no-cameras"));
            }
            for camera in &devices.cameras {
                if ui.button(&camera.name).clicked() {
                    ui.close();
                    chosen = Some((
                        camera.name.clone(),
                        SourceKind::Camera {
                            device_uid: camera.uid.clone(),
                            name: camera.name.clone(),
                            format: None,
                            sound: false,
                            sound_input: String::new(),
                        },
                    ));
                }
            }
        });
        ui.menu_button(t("kind-screen-capture"), |ui| {
            for display in &self.displays {
                if ui.button(&display.name).clicked() {
                    ui.close();
                    chosen = Some((
                        display.name.clone(),
                        SourceKind::ScreenCapture {
                            display_uuid: display.uuid.clone(),
                            window: None,
                            cursor: true,
                            sound: false,
                        },
                    ));
                }
            }
            ui.menu_button(t("capture-window"), |ui| {
                self.wants_windows = true;
                match &devices.windows {
                    None => waiting(ui),
                    Some(Err(_)) => screen_permission(ui),
                    Some(Ok(windows)) if windows.is_empty() => dim(ui, t("no-windows")),
                    Some(Ok(windows)) => {
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .show(ui, |ui| {
                                for window in windows {
                                    let label = format!("{} — {}", window.app_name, window.title);
                                    if ui.button(label).clicked() {
                                        ui.close();
                                        chosen = Some((
                                            window.app_name.clone(),
                                            SourceKind::ScreenCapture {
                                                display_uuid: String::new(),
                                                window: Some(CaptureWindow {
                                                    app: window.app.clone(),
                                                    title: window.title.clone(),
                                                }),
                                                cursor: false,
                                                sound: false,
                                            },
                                        ));
                                    }
                                }
                            });
                    }
                }
            });
        });
        ui.menu_button(t("kind-ndi"), |ui| match &devices.ndi_sources {
            None => ndi_runtime_missing(ui),
            Some(sources) if sources.is_empty() => dim(ui, t("ndi-none-found")),
            Some(sources) => {
                for name in sources {
                    if ui.button(name).clicked() {
                        ui.close();
                        chosen = Some((
                            name.clone(),
                            SourceKind::NdiIn {
                                name: name.clone(),
                                sound: false,
                            },
                        ));
                    }
                }
            }
        });
        chosen
    }

    /// An input element's device, format or target, and how it is doing.
    pub(super) fn live_input(&mut self, ui: &mut egui::Ui, source: &Source) {
        if !crate::inputs::is_input(&source.kind) {
            return;
        }
        section(ui, t("input"));
        match &source.kind {
            SourceKind::Camera {
                device_uid,
                name,
                format,
                ..
            } => self.camera_settings(ui, source, device_uid, name, *format),
            SourceKind::ScreenCapture {
                display_uuid,
                window,
                cursor,
                ..
            } => self.capture_settings(ui, source, display_uuid, window.as_ref(), *cursor),
            SourceKind::NdiIn { name, .. } => self.ndi_settings(ui, source, name),
            _ => {}
        }
        let status = self.input_status.get(&source.id).cloned();
        if let Some(status) = status {
            input_status(ui, &status);
        }
        self.input_sound(ui, source);
        ui.add_space(10.0);
    }

    fn camera_settings(
        &mut self,
        ui: &mut egui::Ui,
        source: &Source,
        uid: &str,
        name: &str,
        format: Option<CaptureFormat>,
    ) {
        let devices = std::sync::Arc::clone(&self.devices);
        let current = devices.cameras.iter().find(|c| c.uid == uid);
        let shown = current.map_or(name, |c| c.name.as_str());
        let mut kind = None;
        egui::ComboBox::from_id_salt(("camera-of", source.id))
            .selected_text(if shown.is_empty() { uid } else { shown })
            .width(220.0)
            .show_ui(ui, |ui| {
                for camera in &devices.cameras {
                    if ui
                        .selectable_label(camera.uid == uid, &camera.name)
                        .clicked()
                    {
                        kind = Some((
                            camera.name.clone(),
                            camera_with(&source.kind, &camera.uid, &camera.name, None),
                        ));
                    }
                }
            });
        let mode = format.map(|f| CaptureMode {
            width: f.width,
            height: f.height,
            fps: f.fps,
        });
        let modes = current.map(|c| c.modes.as_slice()).unwrap_or_default();
        egui::ComboBox::from_id_salt(("camera-format", source.id))
            .selected_text(mode.map_or_else(|| t("format-device").to_owned(), |m| m.label()))
            .width(220.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(mode.is_none(), t("format-device"))
                    .clicked()
                {
                    kind = Some((name.to_owned(), camera_with(&source.kind, uid, name, None)));
                }
                for m in modes {
                    if ui.selectable_label(mode == Some(*m), m.label()).clicked() {
                        let format = CaptureFormat {
                            width: m.width,
                            height: m.height,
                            fps: m.fps,
                        };
                        kind = Some((
                            name.to_owned(),
                            camera_with(&source.kind, uid, name, Some(format)),
                        ));
                    }
                }
            })
            .response
            .on_hover_text(t("format-hint"));
        if let Some((new_name, kind)) = kind {
            self.update_input(source, name, new_name, kind);
        }
    }

    fn capture_settings(
        &mut self,
        ui: &mut egui::Ui,
        source: &Source,
        uuid: &str,
        window: Option<&CaptureWindow>,
        cursor: bool,
    ) {
        let devices = std::sync::Arc::clone(&self.devices);
        let current = match window {
            Some(w) => format!("{} — {}", app_label(&devices, &w.app), w.title),
            None => self
                .displays
                .iter()
                .find(|d| d.uuid == uuid)
                .map_or_else(|| t("display-missing").to_owned(), |d| d.name.clone()),
        };
        let old_name = match window {
            Some(w) => app_label(&devices, &w.app),
            None => current.clone(),
        };
        let mut kind = None;
        let combo = egui::ComboBox::from_id_salt(("capture-of", source.id))
            .selected_text(&current)
            .width(260.0)
            .show_ui(ui, |ui| {
                self.wants_windows = true;
                for display in &self.displays {
                    let selected = window.is_none() && display.uuid == uuid;
                    if ui.selectable_label(selected, &display.name).clicked() {
                        kind = Some((
                            display.name.clone(),
                            capture_with(&source.kind, &display.uuid, None, cursor),
                        ));
                    }
                }
                ui.separator();
                match &devices.windows {
                    None => waiting(ui),
                    Some(Err(_)) => screen_permission(ui),
                    Some(Ok(windows)) => {
                        for w in windows {
                            let selected =
                                window.is_some_and(|c| c.app == w.app && c.title == w.title);
                            let label = format!("{} — {}", w.app_name, w.title);
                            if ui.selectable_label(selected, label).clicked() {
                                let window = CaptureWindow {
                                    app: w.app.clone(),
                                    title: w.title.clone(),
                                };
                                kind = Some((
                                    w.app_name.clone(),
                                    capture_with(&source.kind, "", Some(window), cursor),
                                ));
                            }
                        }
                    }
                }
            });
        if combo.response.clicked() {
            self.wants_windows = true;
        }
        let mut show = cursor;
        if ui.checkbox(&mut show, t("capture-cursor")).changed() {
            kind = Some((
                old_name.clone(),
                capture_with(&source.kind, uuid, window.cloned(), show),
            ));
        }
        if let Some((new_name, kind)) = kind {
            self.update_input(source, &old_name, new_name, kind);
        }
    }

    fn ndi_settings(&mut self, ui: &mut egui::Ui, source: &Source, name: &str) {
        let devices = std::sync::Arc::clone(&self.devices);
        let mut chosen = None;
        egui::ComboBox::from_id_salt(("ndi-of", source.id))
            .selected_text(name)
            .width(260.0)
            .show_ui(ui, |ui| match &devices.ndi_sources {
                None => ndi_runtime_missing(ui),
                Some(sources) if sources.is_empty() => dim(ui, t("ndi-none-found")),
                Some(sources) => {
                    for other in sources {
                        if ui.selectable_label(other == name, other).clicked() {
                            chosen = Some(other.clone());
                        }
                    }
                }
            });
        if let Some(new) = chosen {
            let mut kind = source.kind.clone();
            if let SourceKind::NdiIn { name, .. } = &mut kind {
                name.clone_from(&new);
            }
            self.update_input(source, name, new, kind);
        }
    }

    /// Points an input element at another device; an element still named
    /// after its old device takes the new one's name.
    fn update_input(&mut self, source: &Source, old: &str, new: String, kind: SourceKind) {
        let rename = (source.name == old && new != old).then_some(new);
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

/// `kind` (a screen capture) pointed at another display or window.
fn capture_with(
    kind: &SourceKind,
    uuid: &str,
    window: Option<CaptureWindow>,
    cursor: bool,
) -> SourceKind {
    let mut kind = kind.clone();
    if let SourceKind::ScreenCapture {
        display_uuid,
        window: w,
        cursor: c,
        ..
    } = &mut kind
    {
        *display_uuid = uuid.to_owned();
        *w = window;
        *c = cursor;
    }
    kind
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
