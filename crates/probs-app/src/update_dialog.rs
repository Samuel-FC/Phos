//! The update dialog and the Updates section of Settings (M0-13), following
//! the Update board of the mockup canvas (`mockups/canvas/Update.dc.html`).

use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, Stroke};
use probs_updater::{Channel, Release};

use crate::fonts;
use crate::i18n::{t, tf};
use crate::theme::palette;
use crate::update::{InstallWhen, Phase, UpdateController};

const RELEASES_URL: &str = "https://github.com/Samuel-FC/ProBS/releases";

/// Mockup colours that only the update dialog uses.
mod colors {
    use egui::Color32;
    /// Primary button.
    pub(super) const PRIMARY: Color32 = Color32::from_rgb(0x2f, 0x6f, 0xb2);
    /// Disabled primary button and its text.
    pub(super) const DISABLED_BG: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x38);
    pub(super) const DISABLED_TEXT: Color32 = Color32::from_rgb(0x7d, 0x87, 0x94);
    /// Selected channel card border.
    pub(super) const SELECTED_BORDER: Color32 = Color32::from_rgb(0x2c, 0x4a, 0x6e);
    /// Note chips.
    pub(super) const NEW: Color32 = Color32::from_rgb(0x2f, 0x6f, 0xb2);
    pub(super) const FIX: Color32 = Color32::from_rgb(0x1f, 0x7a, 0x4d);
    pub(super) const PERF: Color32 = Color32::from_rgb(0x6e, 0x3f, 0xb5);
    pub(super) const OTHER: Color32 = Color32::from_rgb(0x4a, 0x52, 0x60);
    /// The live-guard banner.
    pub(super) const LIVE_TINT: Color32 = Color32::from_rgb(0x3a, 0x14, 0x16);
}

/// Draws the update dialog while it is open.
pub(crate) fn dialog(ctx: &egui::Context, updates: &mut UpdateController, engaged: bool) {
    if !updates.dialog_open {
        return;
    }
    let response = egui::Modal::new(egui::Id::unique("probs.updates")).show(ctx, |ui| {
        ui.set_width(540.0);
        match (updates.phase.clone(), updates.offer.clone()) {
            (Phase::Idle, _) => {
                header(ui, t("update-title"), &version_line(updates, None));
                channel_cards(ui, updates);
                buttons(ui, |ui| {
                    if ui.button(t("check-now")).clicked() {
                        updates.check();
                    }
                    close_button(ui, updates);
                });
            }
            (Phase::Checking, _) => {
                header(ui, t("update-checking"), &version_line(updates, None));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(t("update-asking")).color(palette::TEXT_DIM));
                });
                ui.add_space(8.0);
                buttons(ui, |ui| close_button(ui, updates));
            }
            (Phase::UpToDate, _) => {
                header(
                    ui,
                    &tf("update-up-to-date", &[("version", &updates.current)]),
                    &version_line(updates, None),
                );
                channel_cards(ui, updates);
                buttons(ui, |ui| close_button(ui, updates));
            }
            (Phase::Failed(message), offer) => {
                let title = if offer.is_some() {
                    t("update-install-failed")
                } else {
                    t("update-check-failed")
                };
                header(ui, title, &version_line(updates, offer.as_ref()));
                ui.add_space(6.0);
                ui.label(RichText::new(message).color(palette::WARN));
                ui.add_space(6.0);
                if offer.is_none() {
                    channel_cards(ui, updates);
                }
                buttons(ui, |ui| {
                    if ui.button(t("try-again")).clicked() {
                        match offer {
                            // Back to the offer, to choose again.
                            Some(_) => updates.phase = Phase::Available,
                            None => updates.check(),
                        }
                    }
                    close_button(ui, updates);
                });
            }
            (phase, Some(release)) => offer_view(ui, updates, &release, &phase, engaged),
            (_, None) => {
                header(ui, t("update-title"), &version_line(updates, None));
                buttons(ui, |ui| close_button(ui, updates));
            }
        }
        ui.add_space(10.0);
        ui.label(
            RichText::new(t("update-verified-note"))
                .small()
                .color(palette::TEXT_DIM),
        );
    });
    if response.should_close() {
        updates.dialog_open = false;
    }
}

/// An update is available, downloading, ready or installing.
fn offer_view(
    ui: &mut egui::Ui,
    updates: &mut UpdateController,
    release: &Release,
    phase: &Phase,
    engaged: bool,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tf(
                "update-available-title",
                &[("version", &release.version)],
            ))
            .font(fonts::semibold(18.0)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (text, color) = if release.prerelease {
                (t("chip-prerelease"), colors::PERF)
            } else {
                (t("chip-latest"), colors::FIX)
            };
            chip(ui, text, color);
        });
    });
    ui.label(RichText::new(version_line(updates, Some(release))).color(palette::TEXT_DIM));
    ui.add_space(10.0);

    let busy = matches!(phase, Phase::Downloading(_) | Phase::Installing);
    ui.add_enabled_ui(!busy, |ui| channel_cards(ui, updates));
    ui.add_space(12.0);

    ui.label(
        RichText::new(t("whats-new"))
            .font(fonts::semibold(11.0))
            .color(palette::TEXT_DIM),
    );
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .max_height(200.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            notes(ui, probs_updater::notes_body(&release.notes))
        });
    ui.add_space(10.0);

    if engaged {
        egui::Frame::NONE
            .fill(colors::LIVE_TINT)
            .stroke(Stroke::new(1.0, palette::LIVE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(t("update-engaged-banner")).color(palette::LIVE_TEXT));
            });
        ui.add_space(10.0);
    }

    match phase {
        Phase::Downloading(progress) => {
            let fraction = if progress.total > 0 {
                progress.received as f32 / progress.total as f32
            } else {
                0.0
            };
            ui.add(
                egui::ProgressBar::new(fraction)
                    .text(tf(
                        "update-downloading",
                        &[
                            ("received", &format!("{:.1}", mb(progress.received))),
                            ("total", &format!("{:.1}", mb(progress.total))),
                        ],
                    ))
                    .fill(colors::PRIMARY),
            );
            buttons(ui, |ui| {
                if ui.button(t("hide")).clicked() {
                    updates.dialog_open = false;
                }
            });
        }
        Phase::Installing => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("installing"));
            });
        }
        _ => {
            if let Some(reason) = updates.not_installable.clone() {
                ui.label(RichText::new(reason).color(palette::WARN));
                ui.hyperlink_to(t("update-download-manually"), &release.page);
                buttons(ui, |ui| close_button(ui, updates));
                return;
            }
            if matches!(phase, Phase::Ready(_)) && updates.install_when == Some(InstallWhen::OnQuit)
            {
                ui.label(
                    RichText::new(tf("update-on-quit", &[("version", &release.version)]))
                        .color(palette::PREVIEW),
                );
                ui.add_space(6.0);
            }
            buttons(ui, |ui| {
                // Right to left: the primary action comes first.
                let install = primary_button(ui, t("install-restart"), !engaged);
                if install.clicked() {
                    updates.install(InstallWhen::Now);
                }
                if engaged {
                    install.on_disabled_hover_text(t("disengage-first"));
                }
                let on_quit_chosen = updates.install_when == Some(InstallWhen::OnQuit);
                if !on_quit_chosen && ui.button(t("install-on-quit")).clicked() {
                    updates.install(InstallWhen::OnQuit);
                }
                if ui.button(t("later")).clicked() {
                    updates.dialog_open = false;
                }
                if !on_quit_chosen && ui.button(t("skip-version")).clicked() {
                    updates.skip_offer();
                }
            });
        }
    }
}

/// The release notes: `### Section` headings become chips, `- ` lines rows.
fn notes(ui: &mut egui::Ui, markdown: &str) {
    let mut section = ("NEW", colors::NEW);
    let mut any = false;
    for line in markdown.lines() {
        let line = line.trim();
        if let Some(title) = line.strip_prefix("### ") {
            section = match title {
                "New" => ("NEW", colors::NEW),
                "Fixes" => ("FIX", colors::FIX),
                "Performance" => ("PERF", colors::PERF),
                _ => ("MISC", colors::OTHER),
            };
        } else if let Some(item) = line.strip_prefix("- ") {
            any = true;
            ui.horizontal_top(|ui| {
                ui.add_sized([44.0, 18.0], |ui: &mut egui::Ui| {
                    chip(ui, section.0, section.1)
                });
                ui.add(egui::Label::new(clean_item(item)).wrap());
            });
            ui.add_space(2.0);
        }
    }
    if !any {
        ui.label(RichText::new(t("no-release-notes")).color(palette::TEXT_DIM));
    }
}

/// Drops the trailing commit hash and Markdown emphasis from a notes line.
fn clean_item(item: &str) -> String {
    let item = match item.rfind(" (") {
        Some(i)
            if item.ends_with(')')
                && item[i + 2..item.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_hexdigit()) =>
        {
            &item[..i]
        }
        _ => item,
    };
    item.replace("**", "")
}

fn header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(fonts::semibold(18.0)));
    ui.label(RichText::new(subtitle).color(palette::TEXT_DIM));
    ui.add_space(8.0);
}

fn version_line(updates: &UpdateController, release: Option<&Release>) -> String {
    let mut line = tf(
        "update-version-line",
        &[
            ("version", &updates.current),
            ("channel", &updates.channel().label()),
        ],
    );
    if let Some(date) = release.and_then(|r| r.published_at.get(..10)) {
        line.push_str(" · ");
        line.push_str(&tf("update-published", &[("date", &date)]));
    }
    line
}

/// The Stable / Release Candidate cards of the mockup.
fn channel_cards(ui: &mut egui::Ui, updates: &mut UpdateController) {
    let current = updates.channel();
    let mut picked = None;
    ui.columns(2, |cols| {
        for (col, (channel, subtitle)) in cols.iter_mut().zip([
            (Channel::Stable, t("channel-stable-hint")),
            (Channel::ReleaseCandidate, t("channel-rc-hint")),
        ]) {
            let selected = channel == current;
            let frame = egui::Frame::NONE
                .fill(if selected {
                    palette::ACCENT_BG
                } else {
                    palette::BG_APP
                })
                .stroke(Stroke::new(
                    1.0,
                    if selected {
                        colors::SELECTED_BORDER
                    } else {
                        palette::BORDER
                    },
                ))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 10));
            let response = frame
                .show(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(channel.label()).font(fonts::semibold(13.0)));
                    ui.label(RichText::new(subtitle).small().color(palette::TEXT_DIM));
                })
                .response
                .interact(egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                picked = Some(channel);
            }
        }
    });
    if let Some(channel) = picked {
        updates.set_channel(channel);
    }
}

/// A row of buttons, right-aligned, laid out right to left.
fn buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(6.0);
    // A fixed height: a right-to-left layout would otherwise centre itself in
    // all the space left in the dialog.
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 30.0),
        Layout::right_to_left(Align::Center),
        add,
    );
}

fn close_button(ui: &mut egui::Ui, updates: &mut UpdateController) {
    if ui.button(t("close")).clicked() {
        updates.dialog_open = false;
    }
}

fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let (fill, color) = if enabled {
        (colors::PRIMARY, Color32::WHITE)
    } else {
        (colors::DISABLED_BG, colors::DISABLED_TEXT)
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).font(fonts::semibold(13.0)).color(color))
            .fill(fill)
            .min_size(egui::vec2(0.0, 28.0)),
    )
}

/// A small coloured label, like the mockup's FEAT/FIX chips.
fn chip(ui: &mut egui::Ui, text: &str, fill: Color32) -> egui::Response {
    egui::Frame::NONE
        .fill(fill)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(fonts::semibold(10.0))
                    .color(Color32::WHITE),
            );
        })
        .response
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000.0
}

/// The Updates section of the Settings dialog.
pub(crate) fn settings_section(ui: &mut egui::Ui, updates: &mut UpdateController) {
    ui.label(
        RichText::new(tf("update-you-have", &[("version", &updates.current)]))
            .color(palette::TEXT_DIM),
    );
    ui.add_space(8.0);
    channel_cards(ui, updates);
    ui.add_space(8.0);
    let mut automatic = updates.settings.check_automatically;
    if ui
        .checkbox(&mut automatic, t("check-automatically"))
        .changed()
    {
        updates.set_check_automatically(automatic);
    }
    ui.label(
        RichText::new(t("check-automatically-hint"))
            .small()
            .color(palette::TEXT_DIM),
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(t("check-now")).clicked() {
            updates.check_from_menu();
        }
        ui.hyperlink_to(t("all-releases"), RELEASES_URL);
    });
    if let Some(status) = check_status(updates) {
        ui.label(RichText::new(status).small().color(palette::TEXT_DIM));
    }
}

/// "Last checked 5 min ago: up to date", or `None` before the first check.
fn check_status(updates: &UpdateController) -> Option<String> {
    if updates.phase == Phase::Checking {
        return Some(t("update-checking-short").to_owned());
    }
    let ago = ago(updates.last_checked?.elapsed().as_secs());
    let result = match (&updates.phase, &updates.offer) {
        (Phase::Failed(_), _) => t("update-check-failed-short").to_owned(),
        (_, Some(offer)) => tf("update-available-title", &[("version", &offer.version)]),
        _ => t("update-up-to-date-short").to_owned(),
    };
    Some(tf(
        "update-last-checked",
        &[("ago", &ago), ("result", &result)],
    ))
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => t("ago-just-now").to_owned(),
        60..3600 => tf("ago-minutes", &[("n", &(seconds / 60))]),
        _ => tf("ago-hours", &[("n", &(seconds / 3600))]),
    }
}

#[cfg(test)]
mod tests {
    use super::{ago, clean_item};

    #[test]
    fn ages_read_naturally() {
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(150), "2 min ago");
        assert_eq!(ago(7300), "2 h ago");
    }

    #[test]
    fn note_items_lose_their_hash_and_emphasis() {
        assert_eq!(clean_item("Bundle the fonts (abc1234)"), "Bundle the fonts");
        assert_eq!(
            clean_item("**Breaking:** Api: rename (1111111)"),
            "Breaking: Api: rename"
        );
        assert_eq!(clean_item("Keep (this part)"), "Keep (this part)");
    }
}
