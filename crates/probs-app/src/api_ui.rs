//! Settings → Remote control: the API's port and token (M6-02), the web
//! remote's address (M6-05), where to get the Companion module (M6-04) and
//! the MCP server's address for AI assistants (L-01).
//! Companion and the web remote connect to this port; with "Require token"
//! on they need the token shown here.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use egui::RichText;

use crate::i18n::t;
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
    /// The token being typed after Edit (M6-02), until Save or Cancel.
    editing_token: Option<String>,
    /// Put the cursor in the token field (once, after Edit).
    focus_token: bool,
    /// The Mac's network address, and when it was looked up.
    lan: Option<(Instant, Option<IpAddr>)>,
}

impl ApiView {
    /// Settings closed: a token being typed is dropped.
    pub(crate) fn closed(&mut self) {
        self.editing_token = None;
    }
}

/// How often the network address is looked up again while Settings is open
/// (the Mac may join another network).
const LAN_REFRESH: Duration = Duration::from_secs(5);

/// Settings → Remote Control. Explanations are tooltips (FB-12).
pub(crate) fn section(ui: &mut egui::Ui, updates: &mut UpdateController, view: &mut ApiView) {
    let saved = updates.settings.api.clone();
    if let Some(addr) = view.addr {
        web_remote(ui, view, addr.port(), saved.token());
        companion(ui, &updates.current);
        mcp(ui, view, addr.port());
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
            let apply = port != saved.port && ui.button(t("apply")).clicked();
            if let Some(addr) = view.addr {
                ui.add_space(8.0);
                ui.hyperlink_to(
                    t("api-open-docs"),
                    format!("http://127.0.0.1:{}/api/docs", addr.port()),
                );
            }
            apply
        })
        .inner;
    view.port = Some(port);
    if apply {
        change(updates, view, |api| api.port = port);
    }
    ui.add_space(6.0);

    let mut require = saved.require_token;
    let hint = if saved.require_token {
        t("api-require-token-on")
    } else {
        t("api-require-token-off")
    };
    if ui
        .checkbox(&mut require, t("api-require-token"))
        .on_hover_text(hint)
        .changed()
    {
        view.editing_token = None;
        change(updates, view, |api| {
            api.require_token = require;
            if require && api.token.is_empty() {
                api.token = ApiSettings::new_token();
            }
        });
    }
    if saved.require_token {
        ui.add_space(4.0);
        token_row(ui, updates, view, &saved.token);
    }
}

/// The token with Copy, Edit and New Token; after Edit, a field to type
/// one's own (an easy password is fine, M6-02) with Save and Cancel.
fn token_row(ui: &mut egui::Ui, updates: &mut UpdateController, view: &mut ApiView, token: &str) {
    if let Some(mut typed) = view.editing_token.take() {
        let mut done = false;
        let mut problem = None;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut typed)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(240.0),
            );
            if std::mem::take(&mut view.focus_token) {
                field.request_focus();
            }
            let valid = ApiSettings::valid_token(&typed);
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let save = ui
                .add_enabled(valid.is_ok(), egui::Button::new(t("save")))
                .clicked();
            match valid {
                Ok(new) if save || enter => {
                    if new != token {
                        change(updates, view, |api| api.token = new);
                    }
                    done = true;
                }
                Ok(_) => {}
                Err(key) => problem = Some(key),
            }
            if ui.button(t("cancel")).clicked() {
                done = true;
            }
        });
        if let Some(key) = problem {
            ui.label(RichText::new(t(key)).small().color(palette::WARN));
        }
        if !done {
            view.editing_token = Some(typed);
        }
        return;
    }
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(RichText::new(token).monospace().color(palette::TEXT))
                .selectable(true),
        );
        if ui.button(t("copy")).clicked() {
            ui.ctx().copy_text(token.to_owned());
        }
        if ui
            .button(t("api-edit-token"))
            .on_hover_text(t("api-edit-token-hint"))
            .clicked()
        {
            view.editing_token = Some(token.to_owned());
            view.focus_token = true;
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

/// The web remote's address for a phone, with Copy and Open. Both carry the
/// token when one is required (`#token=…`, which the remote keeps and takes
/// out of the address bar), so the link connects at once.
fn web_remote(ui: &mut egui::Ui, view: &mut ApiView, port: u16, token: Option<String>) {
    let host = lan_ip(view).map_or_else(|| "127.0.0.1".to_owned(), |ip| ip.to_string());
    let url = format!("http://{host}:{port}/remote/");
    let link = match &token {
        Some(token) => format!("{url}#token={}", percent_encode(token)),
        None => url.clone(),
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(t("api-web-remote"));
        ui.add(
            egui::Label::new(RichText::new(&url).monospace().color(palette::TEXT)).selectable(true),
        )
        .on_hover_text(t("api-web-remote-hint"));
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
}

/// The MCP server's address (L-01), for an AI assistant such as Claude: on
/// this Mac or another one on the network (with the token as a bearer
/// token when one is required).
fn mcp(ui: &mut egui::Ui, view: &mut ApiView, port: u16) {
    let host = lan_ip(view).map_or_else(|| "127.0.0.1".to_owned(), |ip| ip.to_string());
    let url = format!("http://{host}:{port}/mcp");
    ui.horizontal_wrapped(|ui| {
        ui.label(t("api-mcp"));
        ui.add(
            egui::Label::new(RichText::new(&url).monospace().color(palette::TEXT)).selectable(true),
        )
        .on_hover_text(t("api-mcp-hint"));
        if ui
            .button(t("copy"))
            .on_hover_text(t("api-mcp-copy"))
            .clicked()
        {
            ui.ctx().copy_text(url.clone());
        }
    });
}

/// Where to get the Companion module (M6-04): the package attached to this
/// version's release on GitHub (every release has one since v0.7.0).
fn companion(ui: &mut egui::Ui, current: &semver::Version) {
    ui.horizontal_wrapped(|ui| {
        ui.label(t("api-companion"));
        let package = format!("companion-probs-{current}.tgz");
        let url = if current.major == 0 && current.minor == 0 {
            // A development build has no release of its own.
            format!("{}/releases", crate::ui::REPO_URL)
        } else {
            format!(
                "{}/releases/download/v{current}/{package}",
                crate::ui::REPO_URL
            )
        };
        ui.label(RichText::new(&package).monospace().color(palette::TEXT));
        if ui
            .button(t("api-companion-download"))
            .on_hover_text(t("api-companion-hint"))
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    });
}

/// `text` for a URL: letters, digits and `-._~` as they are, the rest as
/// `%XX` (a typed token may hold `#`, `&` or `%`).
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::percent_encode;

    #[test]
    fn a_token_is_safe_in_a_link() {
        assert_eq!(percent_encode("5f0c2e9a"), "5f0c2e9a");
        assert_eq!(percent_encode("Kerk#1&2%"), "Kerk%231%262%25");
    }
}
