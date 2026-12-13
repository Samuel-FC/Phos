//! Settings → Remote control: the API's port and token (M6-02), and the web
//! remote's address (M6-05). Companion and the web remote connect to this
//! port; with "Require token" on they need the token shown here.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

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
    /// The Mac's network address, and when it was looked up.
    lan: Option<(Instant, Option<IpAddr>)>,
}

/// How often the network address is looked up again while Settings is open
/// (the Mac may join another network).
const LAN_REFRESH: Duration = Duration::from_secs(5);

pub(crate) fn section(ui: &mut egui::Ui, updates: &mut UpdateController, view: &mut ApiView) {
    let saved = updates.settings.api.clone();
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
        ui.add_space(4.0);
        web_remote(ui, view, addr.port(), saved.token());
    } else if let Some(error) = &view.error {
        ui.label(RichText::new(error).color(palette::WARN));
    }
    ui.add_space(6.0);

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

/// The web remote's address for a phone, with Copy and Open. Both carry the
/// token when one is required (`#token=…`, which the remote keeps and takes
/// out of the address bar), so the link connects at once.
fn web_remote(ui: &mut egui::Ui, view: &mut ApiView, port: u16, token: Option<String>) {
    let host = lan_ip(view).map_or_else(|| "127.0.0.1".to_owned(), |ip| ip.to_string());
    let url = format!("http://{host}:{port}/remote/");
    let link = match &token {
        Some(token) => format!("{url}#token={token}"),
        None => url.clone(),
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(t("api-web-remote"));
        ui.add(
            egui::Label::new(RichText::new(&url).monospace().color(palette::TEXT)).selectable(true),
        );
        let copy_hint = if token.is_some() {
            t("api-web-remote-copy-token")
        } else {
            t("api-web-remote-copy")
        };
        if ui.button(t("copy")).on_hover_text(copy_hint).clicked() {
            ui.ctx().copy_text(link.clone());
        }
        if ui.button(t("api-web-remote-open")).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(link));
        }
    });
    ui.label(
        RichText::new(t("api-web-remote-hint"))
            .small()
            .color(palette::TEXT_DIM),
    );
}

fn lan_ip(view: &mut ApiView) -> Option<IpAddr> {
    if let Some((at, ip)) = view.lan
        && at.elapsed() < LAN_REFRESH
    {
        return ip;
    }
    let ip = find_lan_ip();
    view.lan = Some((Instant::now(), ip));
    ip
}

/// The Mac's IPv4 address on the local network: Wi-Fi or Ethernet (`en…`)
/// first, then any other that is not loopback or link-local.
fn find_lan_ip() -> Option<IpAddr> {
    let addrs = if_addrs::get_if_addrs().ok()?;
    addrs
        .iter()
        .filter(|a| !a.is_loopback())
        .filter_map(|a| match a.ip() {
            IpAddr::V4(ip) if !ip.is_link_local() => Some((a.name.starts_with("en"), ip)),
            _ => None,
        })
        // `max_by_key` keeps the last of equals: reverse to keep the first.
        .rev()
        .max_by_key(|(wired_or_wifi, _)| *wired_or_wifi)
        .map(|(_, ip)| IpAddr::V4(ip))
}

/// Changes the API settings, saves them and restarts the API.
fn change(updates: &mut UpdateController, view: &mut ApiView, f: impl FnOnce(&mut ApiSettings)) {
    let mut api = updates.settings.api.clone();
    f(&mut api);
    view.port = Some(api.port);
    updates.set_api(api);
    view.restart = true;
}
