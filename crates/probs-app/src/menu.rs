//! The native menu bar (NSMenu on macOS, via `muda`).
//!
//! Standard macOS items (Hide, Services, Minimize, …) are muda's predefined
//! items and are handled by AppKit itself. Our own items have a [`MenuAction`];
//! clicks arrive as [`crate::shell::UserEvent::Menu`] through the winit event
//! loop.
//!
//! There is deliberately no Edit menu: AppKit would claim ⌘C/⌘V/⌘Z as menu
//! shortcuts before egui's text fields see them. Undo (⌘Z) and redo (⇧⌘Z) are
//! handled by the workspace when no text field has focus.

use muda::accelerator::{Accelerator, Code, Modifiers};
use std::cell::Cell;

use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use probs_core::model::Mode;
use winit::event_loop::EventLoopProxy;

use crate::shell::UserEvent;

/// Our own menu items. Each has a stable id so a click can be mapped back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    New,
    Open,
    Save,
    SaveAs,
    /// File → Replace File Paths… (FB-42).
    ReplacePaths,
    /// View → Studio / Direct: the project's mode (FB-12).
    ModeStudio,
    ModeDirect,
    /// View → Scene Bar (FB-53): one scene list left of the screens.
    SceneBar,
    /// View → Previews → Fit / Fill (FB-53).
    PreviewsFit,
    PreviewsFill,
    EngageOutputs,
    DisengageOutputs,
    About,
    Settings,
    CheckForUpdates,
    /// Help → ProBS Manual (M8-04).
    OpenManual,
    OpenWebsite,
    RevealLogs,
    Quit,
}

impl MenuAction {
    pub(crate) const ALL: [Self; 19] = [
        Self::New,
        Self::Open,
        Self::Save,
        Self::SaveAs,
        Self::ReplacePaths,
        Self::ModeStudio,
        Self::ModeDirect,
        Self::SceneBar,
        Self::PreviewsFit,
        Self::PreviewsFill,
        Self::EngageOutputs,
        Self::DisengageOutputs,
        Self::About,
        Self::Settings,
        Self::CheckForUpdates,
        Self::OpenManual,
        Self::OpenWebsite,
        Self::RevealLogs,
        Self::Quit,
    ];

    /// The muda menu id of this action.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::New => "probs.new",
            Self::Open => "probs.open",
            Self::Save => "probs.save",
            Self::SaveAs => "probs.save-as",
            Self::ReplacePaths => "probs.replace-paths",
            Self::ModeStudio => "probs.mode-studio",
            Self::ModeDirect => "probs.mode-direct",
            Self::SceneBar => "probs.scene-bar",
            Self::PreviewsFit => "probs.previews-fit",
            Self::PreviewsFill => "probs.previews-fill",
            Self::EngageOutputs => "probs.engage-outputs",
            Self::DisengageOutputs => "probs.disengage-outputs",
            Self::About => "probs.about",
            Self::Settings => "probs.settings",
            Self::CheckForUpdates => "probs.check-for-updates",
            Self::OpenManual => "probs.open-manual",
            Self::OpenWebsite => "probs.open-website",
            Self::RevealLogs => "probs.reveal-logs",
            Self::Quit => "probs.quit",
        }
    }

    /// The action for a clicked menu id, if it is one of ours.
    pub(crate) fn from_id(id: &MenuId) -> Option<Self> {
        Self::ALL.into_iter().find(|action| id == action.id())
    }

    fn item(self, text: &str, accelerator: Option<Accelerator>) -> MenuItem {
        MenuItem::with_id(self.id(), text, true, accelerator)
    }
}

/// The SF Symbol before each of our menu items (FB-53), by title. macOS
/// draws its own items (Hide, Minimize, …) with symbols already.
#[cfg(target_os = "macos")]
const MENU_SYMBOLS: &[(&str, &str)] = &[
    ("About ProBS", "info.circle"),
    ("Check for Updates…", "arrow.down.circle"),
    ("Settings…", "gearshape"),
    ("Quit ProBS", "power"),
    ("New Project", "doc.badge.plus"),
    ("Open…", "folder"),
    ("Save", "square.and.arrow.down"),
    ("Save As…", "square.and.arrow.down.on.square"),
    ("Replace File Paths…", "arrow.triangle.2.circlepath"),
    ("Studio", "rectangle.split.2x1"),
    ("Direct", "rectangle"),
    ("Scene Bar", "sidebar.left"),
    ("Previews", "rectangle.on.rectangle"),
    ("Engage All Outputs", "play.display"),
    ("Disengage All Outputs", "display"),
    ("ProBS Manual", "book"),
    ("ProBS on GitHub", "globe"),
    ("Reveal Logs in Finder", "doc.text.magnifyingglass"),
];

/// Owns the menu bar. It must stay alive as long as the app runs.
pub(crate) struct AppMenu {
    // Kept only so the NSMenu is not released.
    _menu: Menu,
    studio: CheckMenuItem,
    direct: CheckMenuItem,
    /// The mode the View menu shows; `None` after a click on it (AppKit
    /// toggles a check item by itself, so it is set again).
    shown: Cell<Option<Mode>>,
    scene_bar: CheckMenuItem,
    fit: CheckMenuItem,
    fill: CheckMenuItem,
    /// The view the View menu shows (scene bar, previews fill); `None`
    /// after a click on one.
    shown_view: Cell<Option<(bool, bool)>>,
}

impl AppMenu {
    /// Builds the menu bar and installs it as the app's main menu.
    ///
    /// On macOS this must run on the main thread after the event loop has
    /// started (`StartCause::Init`), otherwise winit's launch sequence replaces it.
    pub(crate) fn install(proxy: EventLoopProxy<UserEvent>) -> muda::Result<Self> {
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            // Fails only when the event loop has already exited.
            let _ = proxy.send_event(UserEvent::Menu(event.id));
        })));

        let separator = PredefinedMenuItem::separator;

        // macOS shows the process name ("ProBS") as the title of the first menu.
        let app_menu = Submenu::with_items(
            "ProBS",
            true,
            &[
                &MenuAction::About.item("About ProBS", None),
                &MenuAction::CheckForUpdates.item("Check for Updates…", None),
                &separator(),
                &MenuAction::Settings.item(
                    "Settings…",
                    Some(Accelerator::new(Modifiers::META, Code::Comma)),
                ),
                &separator(),
                &PredefinedMenuItem::services(None),
                &separator(),
                &PredefinedMenuItem::hide(Some("Hide ProBS")),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &separator(),
                &MenuAction::Quit.item(
                    "Quit ProBS",
                    Some(Accelerator::new(Modifiers::META, Code::KeyQ)),
                ),
            ],
        )?;

        let cmd = |code| Some(Accelerator::new(Modifiers::META, code));
        let file_menu = Submenu::with_items(
            "File",
            true,
            &[
                &MenuAction::New.item("New Project", cmd(Code::KeyN)),
                &MenuAction::Open.item("Open…", cmd(Code::KeyO)),
                &separator(),
                &MenuAction::Save.item("Save", cmd(Code::KeyS)),
                &MenuAction::SaveAs.item(
                    "Save As…",
                    Some(Accelerator::new(
                        Modifiers::META | Modifiers::SHIFT,
                        Code::KeyS,
                    )),
                ),
                &separator(),
                &MenuAction::ReplacePaths.item("Replace File Paths…", None),
            ],
        )?;

        // Studio or Direct for the project (FB-12); a screen can still have
        // its own mode in its settings.
        let studio =
            CheckMenuItem::with_id(MenuAction::ModeStudio.id(), "Studio", true, false, None);
        let direct =
            CheckMenuItem::with_id(MenuAction::ModeDirect.id(), "Direct", true, false, None);
        let scene_bar =
            CheckMenuItem::with_id(MenuAction::SceneBar.id(), "Scene Bar", true, false, None);
        let fit = CheckMenuItem::with_id(MenuAction::PreviewsFit.id(), "Fit", true, true, None);
        let fill = CheckMenuItem::with_id(MenuAction::PreviewsFill.id(), "Fill", true, false, None);
        let previews = Submenu::with_items("Previews", true, &[&fit, &fill])?;
        let view_menu = Submenu::with_items(
            "View",
            true,
            &[&studio, &direct, &separator(), &scene_bar, &previews],
        )?;

        // Also the way back when an output covers the control window.
        let outputs_menu = Submenu::with_items(
            "Outputs",
            true,
            &[
                &MenuAction::EngageOutputs.item("Engage All Outputs", cmd(Code::Digit1)),
                &MenuAction::DisengageOutputs.item("Disengage All Outputs", cmd(Code::Period)),
            ],
        )?;

        let window_menu = Submenu::with_items(
            "Window",
            true,
            &[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::maximize(Some("Zoom")),
                &PredefinedMenuItem::fullscreen(None),
                &separator(),
                &PredefinedMenuItem::bring_all_to_front(None),
            ],
        )?;

        let help_menu = Submenu::with_items(
            "Help",
            true,
            &[
                &MenuAction::OpenManual.item("ProBS Manual", None),
                &MenuAction::OpenWebsite.item("ProBS on GitHub", None),
                &separator(),
                &MenuAction::RevealLogs.item("Reveal Logs in Finder", None),
            ],
        )?;

        let menu = Menu::with_items(&[
            &app_menu,
            &file_menu,
            &view_menu,
            &outputs_menu,
            &window_menu,
            &help_menu,
        ])?;

        #[cfg(target_os = "macos")]
        {
            menu.init_for_nsapp();
            window_menu.set_as_windows_menu_for_nsapp();
            help_menu.set_as_help_menu_for_nsapp();
            probs_platform_macos::appearance::menu_bar_symbols(MENU_SYMBOLS);
        }

        Ok(Self {
            _menu: menu,
            studio,
            direct,
            shown: Cell::new(None),
            scene_bar,
            fit,
            fill,
            shown_view: Cell::new(None),
        })
    }

    /// Checks Studio or Direct in the View menu (cheap when unchanged).
    pub(crate) fn show_mode(&self, mode: Mode) {
        if self.shown.get() == Some(mode) {
            return;
        }
        self.studio.set_checked(mode == Mode::Studio);
        self.direct.set_checked(mode == Mode::Direct);
        self.shown.set(Some(mode));
    }

    /// Checks Scene Bar and Fit or Fill in the View menu (cheap when
    /// unchanged).
    pub(crate) fn show_view(&self, scene_bar: bool, fill: bool) {
        if self.shown_view.get() == Some((scene_bar, fill)) {
            return;
        }
        self.scene_bar.set_checked(scene_bar);
        self.fit.set_checked(!fill);
        self.fill.set_checked(fill);
        self.shown_view.set(Some((scene_bar, fill)));
    }

    /// After a click on a view item: set the checks again next frame.
    pub(crate) fn view_clicked(&self) {
        self.shown_view.set(None);
    }

    /// After a click on Studio or Direct: set both checks again next frame.
    pub(crate) fn mode_clicked(&self) {
        self.shown.set(None);
    }
}

#[cfg(test)]
mod tests {
    use super::MenuAction;
    use muda::MenuId;

    #[test]
    fn every_action_round_trips_through_its_id() {
        for action in MenuAction::ALL {
            assert_eq!(MenuAction::from_id(&MenuId::new(action.id())), Some(action));
        }
    }

    #[test]
    fn foreign_ids_are_ignored() {
        assert_eq!(
            MenuAction::from_id(&MenuId::new("muda.predefined.hide")),
            None
        );
    }
}
