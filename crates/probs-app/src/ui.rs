//! The control window's egui UI.
//!
//! The status bar, the About, Licences, Settings and update dialogs, and the
//! operator workspace ([`crate::workspace`]) in between.
//!
//! State here is view state only (which dialog is open). Project and live state
//! come from the engine snapshot, and changes go out as commands.

use egui::{Align, Layout, Margin, RichText};

use crate::fonts;
use crate::i18n::{t, tf};
use crate::theme::palette;
use crate::update::UpdateController;
use crate::update_dialog;

pub(crate) const REPO_URL: &str = "https://github.com/Samuel-FC/ProBS";
/// The user manual (M8-04): `docs/manual/` on the release branch.
pub(crate) const MANUAL_URL: &str =
    "https://github.com/Samuel-FC/ProBS/blob/main/docs/manual/README.md";

/// Facts about this build and machine, shown in the UI.
pub(crate) struct AppInfo {
    pub(crate) version: &'static str,
    pub(crate) gpu: String,
}

/// The app icon (rendered from `packaging/icon/AppIcon.svg` by `cargo xtask icon`).
const ICON_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

/// Which dialogs are open, plus textures the UI loads once.
#[derive(Default)]
pub(crate) struct UiState {
    pub(crate) about_open: bool,
    pub(crate) licences_open: bool,
    pub(crate) settings_open: bool,
    /// The Settings tab shown (FB-12).
    pub(crate) settings_tab: SettingsTab,
    /// Whether any physical output is engaged. Outputs arrive in M2 (M2-15);
    /// until then this is false, except for testing the update guard with
    /// `PROBS_SIMULATE_ENGAGED=1` in debug builds.
    pub(crate) outputs_engaged: bool,
    /// The app icon texture, loaded the first time it is shown.
    pub(crate) icon: Option<egui::TextureHandle>,
    /// The operator workspace. `None` shows a placeholder (some tests).
    pub(crate) workspace: Option<crate::workspace::Workspace>,
    /// What the status bar says about the API, e.g. "API on port 7070".
    pub(crate) api_status: Option<String>,
    /// Settings → Remote control.
    pub(crate) api: crate::api_ui::ApiView,
    /// This Mac's media folder, shared with the engine (FB-42).
    pub(crate) media_folder: probs_core::engine::MediaFolder,
    /// Where Voordienst and Vertaling are (FB-49), shared with the
    /// workspace's import windows.
    pub(crate) addresses: crate::integrations::SharedAddresses,
}

/// The tabs of the Settings dialog, in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    RemoteControl,
    Media,
    Integrations,
    Updates,
    #[cfg(target_os = "macos")]
    Permissions,
}

impl SettingsTab {
    pub(crate) const ALL: &[Self] = &[
        Self::RemoteControl,
        Self::Media,
        Self::Integrations,
        Self::Updates,
        #[cfg(target_os = "macos")]
        Self::Permissions,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::RemoteControl => t("remote-control"),
            Self::Media => t("media"),
            Self::Integrations => t("integrations"),
            Self::Updates => t("updates"),
            #[cfg(target_os = "macos")]
            Self::Permissions => t("permissions"),
        }
    }
}

impl UiState {
    pub(crate) fn new() -> Self {
        Self {
            outputs_engaged: cfg!(debug_assertions)
                && std::env::var_os("PROBS_SIMULATE_ENGAGED").is_some(),
            ..Self::default()
        }
    }
}

/// Draws one frame of the control window.
pub(crate) fn show(
    ui: &mut egui::Ui,
    state: &mut UiState,
    info: &AppInfo,
    updates: &mut UpdateController,
) {
    updates.poll(state.outputs_engaged);
    crate::theme::follow_accent(ui.ctx());
    let notice = state
        .workspace
        .as_mut()
        .and_then(|w| w.current_notice().map(str::to_owned));
    let inspector = state
        .workspace
        .as_ref()
        .map(crate::workspace::Workspace::inspector_shown);
    let toggle_inspector = status_bar(
        ui,
        info,
        updates,
        notice.as_deref(),
        state.api_status.as_deref(),
        inspector,
    );
    if toggle_inspector && let Some(workspace) = &mut state.workspace {
        workspace.toggle_inspector_now();
    }
    match &mut state.workspace {
        Some(workspace) => workspace.show(ui),
        None => placeholder(ui, info),
    }

    if state.about_open {
        let icon = app_icon(ui.ctx(), &mut state.icon);
        let (keep_open, show_licences) = about_dialog(ui.ctx(), info, icon.as_ref());
        state.about_open = keep_open;
        state.licences_open |= show_licences;
    }
    if state.licences_open {
        state.licences_open = crate::licences::dialog(ui.ctx());
    }
    if state.settings_open {
        state.settings_open = settings_dialog(
            ui.ctx(),
            updates,
            &mut state.api,
            &mut state.settings_tab,
            &state.media_folder,
            &state.addresses,
        );
        if !state.settings_open {
            state.api.closed();
        }
    }
    update_dialog::dialog(ui.ctx(), updates, state.outputs_engaged);
}

/// The Settings dialog (ProBS → Settings…), one tab at a time. Returns whether
/// it stays open.
fn settings_dialog(
    ctx: &egui::Context,
    updates: &mut UpdateController,
    api: &mut crate::api_ui::ApiView,
    tab: &mut SettingsTab,
    media_folder: &probs_core::engine::MediaFolder,
    addresses: &crate::integrations::SharedAddresses,
) -> bool {
    let mut keep_open = true;
    let response = egui::Modal::new(egui::Id::unique("probs.settings")).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading(t("settings"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for &each in SettingsTab::ALL {
                if ui
                    .selectable_label(*tab == each, RichText::new(each.label()).strong())
                    .clicked()
                {
                    *tab = each;
                }
            }
        });
        ui.separator();
        ui.add_space(6.0);
        // One height for every tab, so the tab row stays under the mouse
        // (the dialog is centred).
        ui.vertical(|ui| {
            ui.set_min_height(180.0);
            match *tab {
                SettingsTab::RemoteControl => crate::api_ui::section(ui, updates, api),
                SettingsTab::Media => media_section(ui, updates, media_folder),
                SettingsTab::Integrations => {
                    crate::integrations_ui::section(ui, updates, addresses);
                }
                SettingsTab::Updates => update_dialog::settings_section(ui, updates),
                #[cfg(target_os = "macos")]
                SettingsTab::Permissions => {
                    crate::permissions_ui::section(ui);
                    // The answer arrives without an event: look again now and then.
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs(1));
                }
            }
        });
        ui.add_space(12.0);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 30.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                if ui.button(t("close")).clicked() {
                    keep_open = false;
                }
            },
        );
    });
    keep_open && !response.should_close()
}

/// Settings → Media (FB-42): this Mac's media folder.
fn media_section(
    ui: &mut egui::Ui,
    updates: &mut UpdateController,
    shared: &probs_core::engine::MediaFolder,
) {
    ui.label(RichText::new(t("media-folder")).strong());
    let current = updates.settings.media_folder.clone();
    ui.horizontal(|ui| match &current {
        Some(folder) => {
            ui.label(RichText::new(folder.display().to_string()).monospace())
                .on_hover_text(folder.display().to_string());
        }
        None => {
            ui.label(RichText::new(t("media-folder-none")).color(palette::TEXT_DIM));
        }
    });
    let mut chosen: Option<Option<std::path::PathBuf>> = None;
    ui.horizontal(|ui| {
        if ui.button(t("media-folder-choose")).clicked()
            && let Some(folder) = rfd::FileDialog::new()
                .set_title(t("media-folder"))
                .pick_folder()
        {
            chosen = Some(Some(folder));
        }
        if current.is_some() && ui.button(t("media-folder-clear")).clicked() {
            chosen = Some(None);
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new(t("media-folder-hint")).color(palette::TEXT_DIM));
    if let Some(folder) = chosen {
        *shared
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = folder.clone();
        updates.set_media_folder(folder);
    }
}

fn status_bar(
    ui: &mut egui::Ui,
    info: &AppInfo,
    updates: &mut UpdateController,
    notice: Option<&str>,
    api: Option<&str>,
    inspector: Option<bool>,
) -> bool {
    let mut toggle_inspector = false;
    egui::Panel::bottom("status-bar")
        .resizable(false)
        .frame(
            egui::Frame::NONE
                .fill(palette::BG_APP)
                .inner_margin(Margin::symmetric(10, 4)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                match notice {
                    Some(notice) => {
                        status_dot(ui, palette::WARN);
                        ui.label(RichText::new(notice).color(palette::WARN).small());
                    }
                    None => {
                        status_dot(ui, palette::PREVIEW);
                        ui.label(RichText::new(t("ready")).color(palette::TEXT_DIM).small());
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("ProBS {}", info.version))
                            .color(palette::TEXT_DIM)
                            .font(fonts::mono(11.0)),
                    );
                    ui.label(RichText::new(&info.gpu).color(palette::TEXT_DIM).small());
                    // Show or hide the inspector (FB-05); also ⌥⌘I.
                    if let Some(shown) = inspector {
                        let toggle = egui::Button::selectable(
                            shown,
                            RichText::new(t("inspector-toggle")).small(),
                        );
                        toggle_inspector = ui
                            .add(toggle)
                            .on_hover_text(t("inspector-toggle-hint"))
                            .clicked();
                    }
                    if let Some(api) = api {
                        ui.label(RichText::new(api).color(palette::TEXT_DIM).small());
                    }
                    if updates.has_update()
                        && let Some(offer) = &updates.offer
                    {
                        let badge = egui::Button::new(
                            RichText::new(tf("update-badge", &[("version", &offer.version)]))
                                .color(palette::accent())
                                .small(),
                        )
                        .fill(palette::accent_bg())
                        .small();
                        if ui.add(badge).clicked() {
                            updates.dialog_open = true;
                        }
                    }
                });
            });
        });
    toggle_inspector
}

/// A small filled circle. Drawn rather than typed: the UI font has no "●".
fn status_dot(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

fn placeholder(ui: &mut egui::Ui, info: &AppInfo) {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(palette::BG_PANEL))
        .show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.add_space((ui.available_height() / 2.0 - 60.0).max(0.0));
                ui.label(RichText::new("ProBS").font(fonts::semibold(48.0)));
                ui.label(
                    RichText::new(tf("version", &[("version", &info.version)]))
                        .color(palette::TEXT_DIM),
                );
                ui.add_space(12.0);
                ui.label(RichText::new(t("early-build")).color(palette::TEXT_DIM));
            });
        });
}

/// The app icon as a texture, decoded and uploaded on first use.
fn app_icon(
    ctx: &egui::Context,
    slot: &mut Option<egui::TextureHandle>,
) -> Option<egui::TextureHandle> {
    if slot.is_none() {
        *slot = decode_png(ICON_PNG)
            .map(|image| ctx.load_texture("probs.app-icon", image, egui::TextureOptions::LINEAR));
    }
    slot.clone()
}

/// Decodes an 8-bit RGBA PNG. Other formats return `None`.
fn decode_png(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    if frame.color_type != png::ColorType::Rgba || frame.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let size = [
        usize::try_from(frame.width).ok()?,
        usize::try_from(frame.height).ok()?,
    ];
    Some(egui::ColorImage::from_rgba_unmultiplied(
        size,
        buffer.get(..frame.buffer_size())?,
    ))
}

/// The About dialog. Returns whether it stays open, and whether the user
/// asked for the licences.
fn about_dialog(
    ctx: &egui::Context,
    info: &AppInfo,
    icon: Option<&egui::TextureHandle>,
) -> (bool, bool) {
    let mut keep_open = true;
    let mut licences = false;
    let response = egui::Modal::new(egui::Id::unique("probs.about")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.vertical_centered(|ui| {
            if let Some(icon) = icon {
                ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(96.0, 96.0)));
            }
            ui.label(RichText::new("ProBS").font(fonts::semibold(28.0)));
            ui.label(
                RichText::new(tf("version", &[("version", &info.version)]))
                    .color(palette::TEXT_DIM),
            );
            ui.add_space(8.0);
            ui.label(t("about-tagline"));
            ui.add_space(8.0);
            ui.label(
                RichText::new(t("about-licence"))
                    .color(palette::TEXT_DIM)
                    .small(),
            );
            ui.hyperlink_to("github.com/Samuel-FC/ProBS", REPO_URL);
            ui.hyperlink_to(
                RichText::new(t("about-ndi"))
                    .color(palette::TEXT_DIM)
                    .small(),
                "https://ndi.video",
            );
            ui.add_space(4.0);
            ui.label(RichText::new(&info.gpu).color(palette::TEXT_DIM).small());
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                // Centre the two buttons: egui cannot centre a horizontal row itself.
                let width = 150.0;
                ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                if ui.button(t("licences-button")).clicked() {
                    licences = true;
                }
                if ui.button(t("close")).clicked() {
                    keep_open = false;
                }
            });
        });
    });
    (keep_open && !response.should_close(), licences)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_app_icon_decodes() {
        let icon = super::decode_png(super::ICON_PNG).expect("icon-256.png is an RGBA PNG");
        assert_eq!(icon.resolution(), [256, 256]);
    }
}
