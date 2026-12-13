//! Settings → Remote control: the API's port and token (M6-02). Companion
//! and the web remote connect to this port; with "Require token" on they
//! need the token shown here.

use std::net::SocketAddr;

use egui::RichText;

use crate::fonts;
use crate::i18n::{t, tf};
use crate::settings::ApiSettings;
use crate::theme::palette;
use crate::update::UpdateController;

/// What the section shows besides the settings, and what it asks for.
#[derive(Default)]
pub(crate) struct ApiView {
    /// Where the API listens, when it runs.
    pub(crate) addr: Option<SocketAddr>,
    /// Why it does not run.
    pub(crate) error: Option<String>,
    /// The port being typed, until Apply.
    pub(crate) port: Option<u16>,
    /// The settings changed: the shell restarts the API after this frame.
    pub(crate) restart: bool,
}

pub(crate) fn section(ui: &mut egui::Ui, updates: &mut UpdateController, view: &mut ApiView) {
    ui.label(RichText::new(t("remote-control")).font(fonts::semibold(15.0)));
    ui.add_space(4.0);
    if let Some(addr) = view.addr {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(tf("api-settings-listening", &[("port", &addr.port())]))
                    .color(palette::TEXT_DIM),
            );
            ui.hyperlink_to(
                t("api-open-docs"),
                format!("http://127.0.0.1:{}/api/docs", addr.port()),
            );
        });
    } else if let Some(error) = &view.error {
        ui.label(RichText::new(error).color(palette::WARN));
    }
    ui.add_space(6.0);

    let saved = updates.settings.api.clone();
    let mut port = view.port.unwrap_or(saved.port);
    let apply = ui
        .horizontal(|ui| {
            ui.label(t("api-port"));
            ui.add(
                egui::DragValue::new(&mut port)
                    .range(1024..=65535)
                    .speed(0.0),
            );
            port != saved.port && ui.button(t("apply")).clicked()
        })
        .inner;
    view.port = Some(port);
    if apply {
        change(updates, view, |api| api.port = port);
    }
    ui.add_space(6.0);

    let mut require = saved.require_token;
    if ui.checkbox(&mut require, t("api-require-token")).changed() {
        change(updates, view, |api| {
            api.require_token = require;
            if require && api.token.is_empty() {
                api.token = ApiSettings::new_token();
            }
        });
    }
    let hint = if saved.require_token {
        t("api-require-token-on")
    } else {
        t("api-require-token-off")
    };
    ui.label(RichText::new(hint).small().color(palette::TEXT_DIM));
    if saved.require_token {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(RichText::new(&saved.token).monospace().color(palette::TEXT))
                    .selectable(true),
            );
            if ui.button(t("copy")).clicked() {
                ui.ctx().copy_text(saved.token.clone());
            }
            if ui
                .button(t("api-new-token"))
                .on_hover_text(t("api-new-token-hint"))
                .clicked()
            {
                change(updates, view, |api| api.token = ApiSettings::new_token());
            }
        });
    }
}

/// Changes the API settings, saves them and restarts the API.
fn change(updates: &mut UpdateController, view: &mut ApiView, f: impl FnOnce(&mut ApiSettings)) {
    let mut api = updates.settings.api.clone();
    f(&mut api);
    view.port = Some(api.port);
    updates.set_api(api);
    view.restart = true;
}
