//! Settings → Permissions: the macOS privacy permissions ProBS uses, with a
//! button to ask for each. The M0-16 exit test uses it to check that an update
//! keeps them.

use egui::RichText;
use probs_platform_macos::permissions::{self, Permission, Status};

use crate::i18n::t;
use crate::theme::palette;

pub(crate) fn section(ui: &mut egui::Ui) {
    // Outside a bundle (cargo run) macOS would attribute the request to the
    // terminal, or stop the process for lacking a usage description.
    let in_bundle = probs_updater::install::current_bundle().is_some();
    egui::Grid::new("probs.permissions")
        .num_columns(3)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            for permission in Permission::ALL {
                let status = permissions::status(permission);
                ui.label(permission.label());
                let (text, color) = match status {
                    Status::Granted => (t("perm-allowed"), palette::PREVIEW),
                    Status::NotDetermined => (t("perm-not-asked"), palette::TEXT_DIM),
                    Status::Denied => (t("perm-denied"), palette::WARN),
                    Status::Restricted => (t("perm-restricted"), palette::WARN),
                };
                ui.label(RichText::new(text).color(color));
                match status {
                    Status::NotDetermined if in_bundle => {
                        if ui.button(t("perm-ask")).clicked() {
                            permissions::request(permission);
                        }
                    }
                    Status::Denied if permission == Permission::ScreenRecording && in_bundle => {
                        // Never asked and refused look the same here: asking
                        // adds ProBS to the list in System Settings.
                        ui.horizontal(|ui| {
                            if ui.button(t("perm-ask")).clicked() {
                                permissions::request(permission);
                            }
                            if ui.button(t("open-system-settings")).clicked() {
                                permissions::open_settings(permission);
                            }
                        });
                    }
                    Status::Denied | Status::Restricted => {
                        if ui.button(t("open-system-settings")).clicked() {
                            permissions::open_settings(permission);
                        }
                    }
                    _ => {
                        ui.label("");
                    }
                }
                ui.end_row();
            }
        });
    ui.label(
        RichText::new(t("permissions-note"))
            .small()
            .color(palette::TEXT_DIM),
    );
}
