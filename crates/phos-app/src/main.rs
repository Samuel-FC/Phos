//! The Phos application.
//!
//! Wires every subsystem together: the winit/AppKit event loop and the egui
//! control window on the main thread, the engine actor, the render thread,
//! media workers, the audio thread and the API runtime.
//!
//! Design: `docs/ARCHITECTURE.md` §6.

mod api_host;
mod api_ui;
mod canvas_editor;
mod decklink;
mod feeds;
mod fonts;
mod gpu;
mod i18n;
mod inputs;
mod integrations;
mod integrations_ui;
mod kit;
mod licences;
mod live_sound;
mod logging;
mod media;
mod menu;
mod ndi_out;
mod outputs;
#[cfg(target_os = "macos")]
mod permissions_ui;
mod secrets;
mod settings;
mod shell;
mod sound;
mod stream_out;
mod symbols;
mod theme;
mod ui;
mod update;
mod update_dialog;
mod workspace;

use std::process::ExitCode;

fn main() -> ExitCode {
    // For scripts and the CI smoke test: print the version without starting the UI.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("Phos {}", phos_core::VERSION);
        return ExitCode::SUCCESS;
    }
    if let Err(err) = logging::init() {
        // Not fatal: the app still works, it only lacks a log file.
        eprintln!("Phos: logging to a file is off: {err:#}");
    }
    // Before anything reads the settings or the libraries (FB-59).
    settings::migrate_from_probs();
    let result = shell::run();
    let code = match &result {
        Ok(()) => 0,
        Err(err) => {
            logging::report_fatal_error(err);
            eprintln!("Error: {err:#}");
            1
        }
    };
    logging::shutdown();
    phos_platform_macos::process::end(code)
}
