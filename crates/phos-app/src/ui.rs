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

pub(crate) const REPO_URL: &str = "https://github.com/Samuel-FC/Phos";
/// The user manual (M8-04): `docs/manual/` on the release branch.
pub(crate) const MANUAL_URL: &str =
    "https://github.com/Samuel-FC/Phos/blob/main/docs/manual/README.md";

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
    /// `PHOS_SIMULATE_ENGAGED=1` in debug builds.
    pub(crate) outputs_engaged: bool,
    /// The app icon texture, loaded the first time it is shown.
    pub(crate) icon: Option<egui::TextureHandle>,
    /// The operator workspace. `None` shows a placeholder (some tests).
    pub(crate) workspace: Option<crate::workspace::Workspace>,
    /// A notice from the app itself (the API could not start), shown as a
    /// toast like the workspace's (FB-55).
    pub(crate) app_notice: Option<(String, std::time::Instant)>,
    /// Settings → Remote control.
    pub(crate) api: crate::api_ui::ApiView,
    /// This Mac's media folder, shared with the engine (FB-42).
    pub(crate) media_folder: phos_core::engine::MediaFolder,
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

    /// Its icon in the sidebar, on a coloured tile like System Settings.
    fn symbol(self) -> (crate::symbols::Sym, egui::Color32) {
        use crate::symbols::Sym;
        match self {
            Self::RemoteControl => (Sym::Antenna, egui::Color32::from_rgb(0x0a, 0x84, 0xff)),
            Self::Media => (Sym::Folder, egui::Color32::from_rgb(0x30, 0xb0, 0xc7)),
            Self::Integrations => (Sym::Puzzle, egui::Color32::from_rgb(0xbf, 0x5a, 0xf2)),
            Self::Updates => (Sym::Download, egui::Color32::from_rgb(0x8e, 0x8e, 0x93)),
            #[cfg(target_os = "macos")]
            Self::Permissions => (Sym::Hand, egui::Color32::from_rgb(0x34, 0xc7, 0x59)),
        }
    }
}

/// One entry of the Settings sidebar (FB-53): a coloured tile with a
/// white symbol, then the name; the open page lit in the accent colour.
fn settings_entry(ui: &mut egui::Ui, tab: SettingsTab, open: bool) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
    let painter = ui.painter();
    if open {
        painter.rect_filled(rect, 6.0, palette::accent());
    } else if response.hovered() {
        painter.rect_filled(rect, 6.0, palette::BG_HOVER);
    }
    let (sym, tile) = tab.symbol();
    let tile_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        egui::vec2(20.0, 20.0),
    );
    painter.rect_filled(tile_rect, 5.0, tile);
    crate::symbols::paint(
        ui.ctx(),
        painter,
        tile_rect,
        sym,
        11.0,
        egui::Color32::WHITE,
    );
    painter.text(
        egui::pos2(rect.left() + 36.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        tab.label(),
        egui::FontId::proportional(13.0),
        if open {
            egui::Color32::WHITE
        } else {
            palette::TEXT
        },
    );
    response.clicked()
}

impl UiState {
    pub(crate) fn new() -> Self {
        Self {
            outputs_engaged: cfg!(debug_assertions)
                && std::env::var_os("PHOS_SIMULATE_ENGAGED").is_some(),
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
        .and_then(|w| w.current_notice().map(str::to_owned))
        .or_else(|| {
            state
                .app_notice
                .as_ref()
                .filter(|(_, at)| at.elapsed() < std::time::Duration::from_secs(10))
                .map(|(text, _)| text.clone())
        });
    // FB-55: no status bar. The update badge is in the toolbar, notices
    // are a toast, the Inspector is toggled with ⌥⌘I or the View menu.
    let badge = updates
        .offer
        .as_ref()
        .filter(|_| updates.has_update())
        .map(|offer| offer.version.to_string());
    match &mut state.workspace {
        Some(workspace) => {
            workspace.update_badge = badge;
            workspace.show(ui);
            if std::mem::take(&mut workspace.update_badge_clicked) {
                updates.dialog_open = true;
            }
        }
        None => {
            if placeholder(ui, info, badge.as_deref()) {
                updates.dialog_open = true;
            }
        }
    }
    if let Some(notice) = notice {
        toast(ui.ctx(), &notice);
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
            state.workspace.as_mut().map(|w| &mut w.prefs),
        );
        if !state.settings_open {
            state.api.closed();
        }
    }
    update_dialog::dialog(ui.ctx(), updates, state.outputs_engaged);
}

/// The Settings dialog (Phos → Settings…), one tab at a time. Returns whether
/// it stays open.
fn settings_dialog(
    ctx: &egui::Context,
    updates: &mut UpdateController,
    api: &mut crate::api_ui::ApiView,
    tab: &mut SettingsTab,
    media_folder: &phos_core::engine::MediaFolder,
    addresses: &crate::integrations::SharedAddresses,
    prefs: Option<&mut crate::workspace::WorkspacePrefs>,
) -> bool {
    let mut keep_open = true;
    let response = egui::Modal::new(egui::Id::unique("phos.settings")).show(ctx, |ui| {
        ui.set_width(700.0);
        // FB-53: a sidebar with an icon per page, like System Settings.
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(170.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(t("settings")).font(crate::fonts::semibold(15.0)));
                ui.add_space(8.0);
                for &each in SettingsTab::ALL {
                    if settings_entry(ui, each, *tab == each) {
                        *tab = each;
                    }
                }
            });
            ui.add_space(8.0);
            let top = ui.cursor().top();
            ui.painter().vline(
                ui.cursor().left(),
                top..=top + 340.0,
                egui::Stroke::new(1.0, palette::BORDER_SUBTLE),
            );
            ui.add_space(12.0);
            // One height for every page, so the dialog stays put (it is
            // centred).
            ui.vertical(|ui| {
                ui.set_min_height(340.0);
                ui.label(RichText::new(tab.label()).font(crate::fonts::semibold(15.0)));
                ui.add_space(8.0);
                match *tab {
                    SettingsTab::RemoteControl => crate::api_ui::section(ui, updates, api),
                    SettingsTab::Media => {
                        media_section(ui, updates, media_folder);
                        if let Some(prefs) = prefs {
                            ignored_missing_section(ui, prefs);
                        }
                    }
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
    shared: &phos_core::engine::MediaFolder,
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

/// Settings → Media (FB-60): the missing files this Mac doesn't warn about,
/// each with Warn Again.
fn ignored_missing_section(ui: &mut egui::Ui, prefs: &mut crate::workspace::WorkspacePrefs) {
    ui.add_space(16.0);
    ui.label(RichText::new(t("missing-ignored")).strong());
    let mut warn_again: Option<std::path::PathBuf> = None;
    if prefs.ignored_missing.is_empty() {
        ui.label(RichText::new(t("missing-ignored-none")).color(palette::TEXT_DIM));
    } else {
        egui::ScrollArea::vertical()
            .id_salt("ignored-missing")
            .max_height(110.0)
            .show(ui, |ui| {
                for path in &prefs.ignored_missing {
                    ui.horizontal(|ui| {
                        crate::workspace::path_labels(ui, path, 230.0, 130.0);
                        if ui.button(t("missing-warn-again")).clicked() {
                            warn_again = Some(path.clone());
                        }
                    });
                }
            });
    }
    ui.add_space(6.0);
    ui.label(RichText::new(t("missing-ignored-hint")).color(palette::TEXT_DIM));
    if let Some(path) = warn_again {
        prefs.ignored_missing.remove(&path);
        prefs.save();
    }
}

/// A short message floating at the bottom centre (FB-55): errors and
/// confirmations that used to be in the status bar.
fn toast(ctx: &egui::Context, notice: &str) {
    egui::Area::new(egui::Id::unique("phos.toast"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -16.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(palette::BG_RAISED)
                .stroke(egui::Stroke::new(1.0, palette::BORDER))
                .corner_radius(egui::CornerRadius::same(8))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 4],
                    blur: 16,
                    spread: 0,
                    color: egui::Color32::from_black_alpha(120),
                })
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        status_dot(ui, palette::WARN);
                        ui.label(RichText::new(notice).color(palette::TEXT));
                    });
                });
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
}

/// A small filled circle. Drawn rather than typed: the UI font has no "●".
fn status_dot(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

/// The start screen; true when its update badge was clicked.
fn placeholder(ui: &mut egui::Ui, info: &AppInfo, badge: Option<&str>) -> bool {
    let mut clicked = false;
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(palette::BG_PANEL))
        .show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.add_space((ui.available_height() / 2.0 - 60.0).max(0.0));
                ui.label(RichText::new("Phos").font(fonts::semibold(48.0)));
                ui.label(
                    RichText::new(tf("version", &[("version", &info.version)]))
                        .color(palette::TEXT_DIM),
                );
                ui.add_space(12.0);
                ui.label(RichText::new(t("early-build")).color(palette::TEXT_DIM));
                if let Some(version) = badge {
                    ui.add_space(12.0);
                    clicked = crate::workspace::update_badge(ui, version).clicked();
                }
            });
        });
    clicked
}

/// The app icon as a texture, decoded and uploaded on first use.
fn app_icon(
    ctx: &egui::Context,
    slot: &mut Option<egui::TextureHandle>,
) -> Option<egui::TextureHandle> {
    if slot.is_none() {
        *slot = decode_png(ICON_PNG)
            .map(|image| ctx.load_texture("phos.app-icon", image, egui::TextureOptions::LINEAR));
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
    let response = egui::Modal::new(egui::Id::unique("phos.about")).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.vertical_centered(|ui| {
            if let Some(icon) = icon {
                ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(96.0, 96.0)));
            }
            ui.label(RichText::new("Phos").font(fonts::semibold(28.0)));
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
            ui.hyperlink_to("github.com/Samuel-FC/Phos", REPO_URL);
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
