//! Settings → Integrations (FB-49): where Voordienst and Vertaling are, and
//! their API keys. The addresses are this Mac's settings; the keys go into
//! the Keychain and are never shown again. Test asks the app for its list.

use std::sync::{Arc, Mutex, PoisonError};

use egui::RichText;

use crate::i18n::{t, tf};
use crate::integrations::{self, App, Failure, SharedAddresses};
use crate::theme::palette;
use crate::update::UpdateController;

/// How a Test went.
#[derive(Clone, Debug)]
enum Test {
    Running,
    Found(usize),
    Failed(Failure),
}

type TestSlot = Arc<Mutex<Test>>;

pub(crate) fn section(ui: &mut egui::Ui, updates: &mut UpdateController, shared: &SharedAddresses) {
    for app in App::ALL {
        let (title, hint) = match app {
            App::Voordienst => (
                t("integrations-voordienst"),
                t("integrations-voordienst-hint"),
            ),
            App::Vertaling => (
                t("integrations-vertaling"),
                t("integrations-vertaling-hint"),
            ),
        };
        ui.label(RichText::new(title).strong());
        egui::Grid::new(("integration", app.account()))
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label(t("integrations-address"));
                address_field(ui, app, updates, shared);
                ui.end_row();
                ui.label(t("integrations-key"));
                ui.horizontal(|ui| {
                    key_field(ui, app);
                    test_button(ui, app, shared);
                });
                ui.end_row();
            });
        test_result(ui, app);
        ui.label(RichText::new(hint).small().color(palette::TEXT_DIM));
        ui.add_space(12.0);
    }
}

/// The address: saved when the field loses focus, if it is one.
fn address_field(
    ui: &mut egui::Ui,
    app: App,
    updates: &mut UpdateController,
    shared: &SharedAddresses,
) {
    let id = egui::Id::unique(("integration-address", app.account()));
    let invalid_id = id.with("invalid");
    let current = app.address(&updates.settings.integrations);
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.clone());
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(300.0),
    );
    if response.lost_focus() {
        match integrations::clean_address(&text) {
            Some(address) => {
                ui.data_mut(|d| d.remove::<bool>(invalid_id));
                if address != current {
                    let mut addresses = updates.settings.integrations.clone();
                    app.set_address(&mut addresses, address);
                    *shared.write().unwrap_or_else(PoisonError::into_inner) = addresses.clone();
                    updates.set_integrations(addresses);
                }
            }
            None => {
                ui.data_mut(|d| d.insert_temp(invalid_id, true));
            }
        }
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if ui.data(|d| d.get_temp::<bool>(invalid_id)).unwrap_or(false) {
        ui.end_row();
        ui.label("");
        ui.label(
            RichText::new(t("integrations-address-invalid"))
                .small()
                .color(palette::WARN),
        );
    }
}

/// The API key: a hidden field that saves to the Keychain when it loses
/// focus, a ✓ when one is saved, and Remove.
fn key_field(ui: &mut egui::Ui, app: App) {
    let id = egui::Id::unique(("integration-key", app.account()));
    let saved_id = id.with("saved");
    // Read from the Keychain once, not every frame.
    let saved = ui
        .data(|d| d.get_temp::<bool>(saved_id))
        .unwrap_or_else(|| {
            let saved = app.token().is_some();
            ui.data_mut(|d| d.insert_temp(saved_id, saved));
            saved
        });
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
    let hint = if saved {
        t("integrations-key-saved")
    } else {
        t("integrations-key-paste")
    };
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .password(true)
            .hint_text(hint)
            .desired_width(200.0),
    );
    if response.lost_focus() && !text.trim().is_empty() {
        match probs_platform_macos::keychain::set_integration_token(app.account(), &text) {
            Ok(()) => ui.data_mut(|d| {
                d.insert_temp(saved_id, true);
                d.remove::<TestSlot>(test_id(app));
            }),
            Err(why) => tracing::warn!(%why, "the {} key was not saved", app.name()),
        }
        text.clear();
    }
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if saved {
        ui.label(RichText::new("✓").color(palette::PREVIEW))
            .on_hover_text(t("integrations-key-saved-hint"));
        if ui
            .small_button(t("integrations-key-forget"))
            .on_hover_text(t("integrations-key-forget-hint"))
            .clicked()
        {
            probs_platform_macos::keychain::forget_integration_token(app.account());
            ui.data_mut(|d| {
                d.insert_temp(saved_id, false);
                d.remove::<TestSlot>(test_id(app));
            });
        }
    }
}

fn test_id(app: App) -> egui::Id {
    egui::Id::unique(("integration-test", app.account()))
}

/// Test: asks the app for its setlists or services on its own thread.
fn test_button(ui: &mut egui::Ui, app: App, shared: &SharedAddresses) {
    let running = ui
        .data(|d| d.get_temp::<TestSlot>(test_id(app)))
        .is_some_and(|slot| {
            matches!(
                *slot.lock().unwrap_or_else(PoisonError::into_inner),
                Test::Running
            )
        });
    if !ui
        .add_enabled(!running, egui::Button::new(t("integrations-test")).small())
        .clicked()
    {
        return;
    }
    let slot: TestSlot = Arc::new(Mutex::new(Test::Running));
    ui.data_mut(|d| d.insert_temp(test_id(app), Arc::clone(&slot)));
    let shared = Arc::clone(shared);
    let ctx = ui.ctx().clone();
    let _ = std::thread::Builder::new()
        .name("probs-integration-test".into())
        .spawn(move || {
            let found = app.connection(&shared).and_then(|connection| match app {
                App::Voordienst => integrations::setlists(&connection).map(|l| l.len()),
                App::Vertaling => integrations::services(&connection).map(|s| s.len()),
            });
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = match found {
                Ok(count) => Test::Found(count),
                Err(failure) => Test::Failed(failure),
            };
            ctx.request_repaint();
        });
}

fn test_result(ui: &mut egui::Ui, app: App) {
    let Some(slot) = ui.data(|d| d.get_temp::<TestSlot>(test_id(app))) else {
        return;
    };
    let test = slot.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let name: &dyn std::fmt::Display = &app.name();
    let (text, colour) = match test {
        Test::Running => (t("integrations-testing").to_owned(), palette::TEXT_DIM),
        Test::Found(count) => (
            tf("integrations-test-ok", &[("count", &count)]),
            palette::PREVIEW,
        ),
        Test::Failed(Failure::NoToken) => (tf("import-no-token", &[("app", name)]), palette::WARN),
        Test::Failed(Failure::Refused) => (tf("import-refused", &[("app", name)]), palette::WARN),
        Test::Failed(Failure::Other(why)) => (
            tf("import-failed", &[("app", name), ("why", &why)]),
            palette::WARN,
        ),
    };
    ui.label(RichText::new(text).small().color(colour));
}
