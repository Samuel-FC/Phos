//! The winit application shell: event loop, the control window, menu wiring and
//! repaint scheduling.
//!
//! We use our own shell instead of eframe so that output windows and frame
//! pacing stay under our control (ADR-001).

use std::collections::HashMap;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Theme, Window, WindowId};

use phos_api::{ApiConfig, ApiHost, ApiServer};
use phos_core::ids::ScreenId;
use phos_core::model::Project;
use phos_core::persist::{self, Recovery};
use phos_core::{Engine, EngineConfig, EngineHandle, FileOp};
use phos_render::thread::{RenderMessage, RenderThread};

use crate::gpu::{Acquired, Canvas, EditorCanvas, EguiFrame, EguiPainter, Gpu, WindowSurface};
use crate::i18n::{t, tf};
use crate::media::Media;
use crate::menu::{AppMenu, MenuAction};
use crate::outputs::OutputWindows;
use crate::settings::Settings;
use crate::update::UpdateController;
use crate::workspace::{DisplayChoice, FileAction, Workspace, WorkspacePrefs};
use crate::{theme, ui};

/// Events sent into the event loop from other places (menu, egui, later the engine).
#[derive(Debug)]
pub(crate) enum UserEvent {
    /// A menu item was clicked.
    Menu(muda::MenuId),
    /// egui wants a repaint after this delay (possibly sent from another thread).
    Repaint(Duration),
}

/// Runs the app until the user quits.
pub(crate) fn run() -> Result<()> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::EventLoopBuilderExtMacOS as _;
        // We install our own menu bar (menu.rs).
        builder.with_default_menu(false);
    }
    let event_loop = builder.build().context("could not start the event loop")?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = App::new(event_loop.create_proxy());
    event_loop
        .run_app(&mut app)
        .context("the event loop failed")?;
    app.fatal.map_or(Ok(()), Err)
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    menu: Option<AppMenu>,
    window: Option<ControlWindow>,
    ui: ui::UiState,
    updates: UpdateController,
    /// The engine; taken on exit so it saves recovery data before the process ends.
    engine: Option<Engine>,
    api: Option<ApiServer>,
    /// What the API reads besides the engine, kept to restart it.
    api_host: Arc<dyn ApiHost>,
    /// The render thread for the API's thumbnails, while the window is open.
    render_slot: crate::api_host::RenderSlot,
    /// The slides the remote asks pictures of (FB-47), for the media
    /// thread.
    wanted_slides: crate::api_host::WantedSlides,
    /// When egui wants the next repaint, if it asked for one in the future.
    next_repaint: Option<Instant>,
    /// An error that stopped the app, returned from [`run`].
    fatal: Option<anyhow::Error>,
}

/// The main control window and everything needed to draw it.
struct ControlWindow {
    window: Arc<Window>,
    /// Keeps the project's images decoded and current.
    media: Option<Media>,
    /// Fetches text elements' URLs (FB-38).
    _feeds: Option<crate::feeds::Feeds>,
    /// Draws every screen's canvases; stopped before the engine.
    render: Option<RenderThread>,
    /// The windows of engaged display outputs.
    outputs: OutputWindows,
    canvases: HashMap<ScreenId, Canvas>,
    editor: Option<EditorCanvas>,
    /// The scene the render thread was last asked to draw for the editor.
    editor_sent: Option<phos_render::thread::EditTarget>,
    /// The slide tiles' textures (FB-10b), and the slideshow last asked for.
    slide_tiles: crate::gpu::SlideTiles,
    slide_tiles_sent: Option<crate::media::SlideTilesFor>,
    gpu: Gpu,
    surface: WindowSurface,
    painter: EguiPainter,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    info: ui::AppInfo,
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        let prefs = WorkspacePrefs::load();
        let support = Settings::path()
            .parent()
            .map_or_else(std::env::temp_dir, std::path::Path::to_path_buf);
        // Songs are kept per Mac, not in the project (REQUIREMENTS §2).
        let library = match phos_lyrics::Library::open(&support.join("Songs.sqlite")) {
            Ok(library) => Some(Arc::new(library)),
            Err(e) => {
                tracing::error!("could not open the song library: {e}");
                None
            }
        };
        let bibles = crate::workspace::open_bibles(&support.join("Bibles.sqlite"));
        let settings = Settings::load();
        let media_folder: phos_core::engine::MediaFolder =
            Arc::new(std::sync::RwLock::new(settings.media_folder.clone()));
        let config = EngineConfig {
            recovery_dir: Some(phos_core::engine::recovery_dir(&support)),
            // Which displays show which screens is stored per Mac (ADR-009).
            outputs_file: Some(support.join("outputs.json")),
            library: library
                .clone()
                .map(|l| l as Arc<dyn phos_core::songs::SongLibrary>),
            bibles: bibles
                .clone()
                .map(|b| b as Arc<dyn phos_core::bible::BibleLibrary>),
            media_folder: Arc::clone(&media_folder),
        };
        let (engine, notice) = start_engine(&prefs, config);
        let handle = engine.handle();

        // Engine changes (from the API too) repaint the window.
        let events = handle.subscribe();
        let repaint = proxy.clone();
        let _ = std::thread::Builder::new()
            .name("phos-ui-events".into())
            .spawn(move || {
                while events.recv().is_ok() {
                    if repaint
                        .send_event(UserEvent::Repaint(Duration::ZERO))
                        .is_err()
                    {
                        break;
                    }
                }
            });

        let render_slot = crate::api_host::RenderSlot::default();
        let wanted_slides = crate::api_host::WantedSlides::default();
        let api_host: Arc<dyn ApiHost> = Arc::new(crate::api_host::AppHost {
            songs: library.clone(),
            bibles: bibles.clone(),
            render: Arc::clone(&render_slot),
            slides: Arc::clone(&wanted_slides),
        });
        let mut ui = ui::UiState::new();
        ui.media_folder = media_folder;
        let addresses: crate::integrations::SharedAddresses =
            Arc::new(std::sync::RwLock::new(settings.integrations.clone()));
        ui.addresses = Arc::clone(&addresses);
        let api = start_api(&handle, &api_host, &settings.api, &mut ui);
        let mut workspace = Workspace::new(handle, prefs, library, bibles);
        workspace.addresses = addresses;
        workspace.dialog = notice;
        workspace.check_missing_files();
        ui.workspace = Some(workspace);
        Self {
            proxy,
            menu: None,
            window: None,
            engine: Some(engine),
            api,
            api_host,
            render_slot,
            wanted_slides,
            ui,
            updates: UpdateController::new(
                semver::Version::parse(phos_core::VERSION)
                    .unwrap_or_else(|_| semver::Version::new(0, 0, 0)),
                settings,
            ),
            next_repaint: None,
            fatal: None,
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: anyhow::Error) {
        self.fatal = Some(error);
        event_loop.exit();
    }

    fn schedule_repaint(&mut self, delay: Duration) {
        if delay.is_zero() {
            if let Some(window) = &self.window {
                window.window.request_redraw();
            }
        } else if let Some(at) = Instant::now().checked_add(delay) {
            // `Duration::MAX` means "no repaint needed" and overflows: skipped.
            self.next_repaint = Some(self.next_repaint.map_or(at, |next| next.min(at)));
        }
    }

    fn handle_menu(&mut self, event_loop: &ActiveEventLoop, action: MenuAction) {
        match action {
            MenuAction::New => self.file_action(FileAction::New),
            MenuAction::Open => self.file_action(FileAction::Open),
            MenuAction::Save => self.file_action(FileAction::Save),
            MenuAction::SaveAs => self.file_action(FileAction::SaveAs),
            MenuAction::ReplacePaths => {
                if let Some(workspace) = &mut self.ui.workspace {
                    workspace.open_replace_paths();
                }
                self.schedule_repaint(Duration::ZERO);
            }
            MenuAction::ModeStudio | MenuAction::ModeDirect => {
                let mode = if action == MenuAction::ModeStudio {
                    phos_core::model::Mode::Studio
                } else {
                    phos_core::model::Mode::Direct
                };
                if let Some(workspace) = &self.ui.workspace {
                    workspace.engine().send(
                        phos_core::Command::ProjectUpdate {
                            mode: Some(mode),
                            transition: None,
                        },
                        phos_core::Origin::Ui,
                    );
                }
                if let Some(menu) = &self.menu {
                    menu.mode_clicked();
                }
            }
            MenuAction::SceneBar | MenuAction::PreviewsFit | MenuAction::PreviewsFill => {
                if let Some(workspace) = &mut self.ui.workspace {
                    match action {
                        MenuAction::SceneBar => {
                            workspace.prefs.scene_bar = !workspace.prefs.scene_bar;
                        }
                        MenuAction::PreviewsFit => workspace.prefs.previews_fill = false,
                        _ => workspace.prefs.previews_fill = true,
                    }
                }
                if let Some(menu) = &self.menu {
                    menu.view_clicked();
                }
                self.schedule_repaint(Duration::ZERO);
            }
            MenuAction::EngageOutputs | MenuAction::DisengageOutputs => {
                if let Some(workspace) = &self.ui.workspace {
                    let command = if action == MenuAction::EngageOutputs {
                        phos_core::Command::OutputEngage {
                            screen: None,
                            output: None,
                        }
                    } else {
                        phos_core::Command::OutputDisengage {
                            screen: None,
                            output: None,
                        }
                    };
                    workspace.engine().send(command, phos_core::Origin::Ui);
                }
            }
            MenuAction::About => self.ui.about_open = true,
            MenuAction::Settings => self.ui.settings_open = true,
            MenuAction::CheckForUpdates => self.updates.check_from_menu(),
            MenuAction::OpenManual => {
                if let Some(window) = &self.window {
                    window
                        .egui_ctx
                        .open_url(egui::OpenUrl::new_tab(ui::MANUAL_URL));
                }
            }
            MenuAction::OpenWebsite => {
                if let Some(window) = &self.window {
                    window
                        .egui_ctx
                        .open_url(egui::OpenUrl::new_tab(ui::REPO_URL));
                }
            }
            MenuAction::RevealLogs => {
                crate::logging::reveal_in_file_manager(&crate::logging::logs_dir());
            }
            MenuAction::Quit => {
                event_loop.exit();
                return;
            }
        }
        self.schedule_repaint(Duration::ZERO);
    }

    /// New, Open, Save and Save As, with native dialogs.
    fn file_action(&mut self, action: FileAction) {
        let Some(workspace) = &mut self.ui.workspace else {
            return;
        };
        let engine = workspace.engine().clone();
        let snap = engine.snapshot();
        // Open also takes `.probs` files from before the rename (FB-59).
        let filter = |dialog: rfd::FileDialog, open: bool| {
            let extensions: &[&str] = if open {
                &[persist::EXTENSION, persist::LEGACY_EXTENSION]
            } else {
                &[persist::EXTENSION]
            };
            dialog.add_filter(t("project-file"), extensions)
        };
        let result = match action {
            FileAction::New | FileAction::Open => {
                if snap.edited && !self.confirm_discard() {
                    return;
                }
                if action == FileAction::New {
                    engine.file(FileOp::New(Box::new(Project::starter())))
                } else if let Some(path) = filter(rfd::FileDialog::new(), true).pick_file() {
                    engine.file(FileOp::Open(path))
                } else {
                    return;
                }
            }
            FileAction::Save if snap.path.is_some() => engine.file(FileOp::Save(None)),
            FileAction::Save | FileAction::SaveAs => {
                let name = format!(
                    "{}.{}",
                    Workspace::title(&snap)
                        .split(" — ")
                        .next()
                        .unwrap_or_default(),
                    persist::EXTENSION
                );
                match filter(rfd::FileDialog::new(), false)
                    .set_file_name(name)
                    .save_file()
                {
                    Some(path) => engine.file(FileOp::Save(Some(path))),
                    None => return,
                }
            }
        };
        let Some(workspace) = &mut self.ui.workspace else {
            return;
        };
        match result {
            Ok(()) => {
                workspace.prefs.last_project = engine.snapshot().path.clone();
                workspace.prefs.save();
                // FB-42: files that aren't on this Mac open the Missing
                // files window.
                if action == FileAction::Open {
                    workspace.check_missing_files();
                }
            }
            Err(error) => {
                let key = if matches!(action, FileAction::Open) {
                    "open-failed"
                } else {
                    "save-failed"
                };
                workspace.dialog = Some(tf(key, &[("error", &error)]));
            }
        }
        self.schedule_repaint(Duration::ZERO);
    }

    /// Asks whether to save unsaved changes first. `false`: cancelled.
    fn confirm_discard(&mut self) -> bool {
        let Some(workspace) = &self.ui.workspace else {
            return true;
        };
        let snap = workspace.engine().snapshot();
        let name = Workspace::title(&snap)
            .split(" — ")
            .next()
            .unwrap_or_default()
            .to_owned();
        let answer = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(tf("unsaved-title", &[("name", &name)]))
            .set_description(t("unsaved-body"))
            .set_buttons(rfd::MessageButtons::YesNoCancelCustom(
                t("save").to_owned(),
                t("dont-save").to_owned(),
                t("cancel").to_owned(),
            ))
            .show();
        match answer {
            rfd::MessageDialogResult::Custom(label) if label == t("save") => {
                self.file_action(FileAction::Save);
                self.ui
                    .workspace
                    .as_ref()
                    .is_some_and(|w| !w.engine().snapshot().edited)
            }
            rfd::MessageDialogResult::Custom(label) => label == t("dont-save"),
            rfd::MessageDialogResult::Yes => true,
            _ => false,
        }
    }

    fn redraw(&mut self) {
        if let Some(action) = self
            .ui
            .workspace
            .as_mut()
            .and_then(|w| w.file_request.take())
        {
            self.file_action(action);
        }
        let Some(w) = &mut self.window else { return };
        if let Some(workspace) = &self.ui.workspace {
            let snap = workspace.engine().snapshot();
            if let Some(menu) = &self.menu {
                menu.show_mode(snap.project.settings.mode);
                menu.show_view(workspace.prefs.scene_bar, workspace.prefs.previews_fill);
            }
            let title = format!("{} — Phos", Workspace::title(&snap));
            if w.window.title() != title {
                w.window.set_title(&title);
            }
            // FB-53: the close button's dot shows unsaved changes.
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::WindowExtMacOS;
                if w.window.is_document_edited() != snap.edited {
                    w.window.set_document_edited(snap.edited);
                }
            }
        }

        if let (Some(render), Some(workspace)) = (&w.render, &mut self.ui.workspace) {
            let monitors = render
                .monitors
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            w.painter.sync_canvases(&w.gpu, &monitors, &mut w.canvases);
            workspace.canvases = w
                .canvases
                .iter()
                .map(|(id, c)| (*id, [c.program, c.preview]))
                .collect();
            let editor = render
                .editor
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            w.painter
                .sync_editor(&w.gpu, editor.as_ref(), &mut w.editor);
            workspace.editor_canvas = w.editor.map(|e| (e.target, e.texture));
            let tiles = render
                .slide_thumbs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            w.painter
                .sync_slide_tiles(&w.gpu, tiles.as_ref(), &mut w.slide_tiles);
            workspace.slide_tiles = w
                .slide_tiles
                .source
                .map(|source| (source, w.slide_tiles.textures.clone()));
            workspace.render_stats = render
                .stats
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(media) = &w.media {
                workspace.media_status = media.statuses();
                if workspace.shapes.is_none() {
                    workspace.shapes = Some(media.shapes());
                }
                workspace.video_status = media.play_statuses();
                workspace.audio_devices = media.audio_devices();
                workspace.input_status = media.input_statuses();
                workspace.ndi_status = media.ndi_statuses();
                workspace.decklink_status = media.decklink_statuses();
                workspace.stream_status = media.stream_statuses();
                workspace.meters.feed(media.take_levels());
                workspace.source_meters.feed(media.take_source_levels());
                workspace.input_sound = media.input_sounds();
                workspace.devices = media.devices();
                workspace.ndi_installed = phos_ndi_sys::Ndi::installed();
                if std::mem::take(&mut workspace.wants_windows) {
                    media.want_windows();
                }
            }
            workspace.displays = w
                .outputs
                .displays()
                .iter()
                .map(|d| DisplayChoice {
                    uuid: d.uuid.clone(),
                    name: d.name.clone(),
                    size: d.size,
                    hosts_control: d.hosts_control,
                    frame: d.frame,
                    hz: d.hz,
                })
                .collect();
        }
        if let Some(workspace) = &self.ui.workspace {
            let snap = workspace.engine().snapshot();
            let simulated =
                cfg!(debug_assertions) && std::env::var_os("PHOS_SIMULATE_ENGAGED").is_some();
            self.ui.outputs_engaged =
                simulated || snap.outputs.any_engaged(&snap.project, &snap.live);
        }

        let mut raw_input = w.egui_state.take_egui_input(&w.window);
        // FB-27: while files from Finder hover or drop, AppKit sends the
        // window no mouse moves; put egui's pointer where the mouse is, so
        // the target under it lights up and gets the drop.
        let dragging_files = !raw_input.hovered_files.is_empty();
        if (dragging_files || !raw_input.dropped_files.is_empty())
            && let Some((x, y)) = phos_platform_macos::displays::mouse_in_window(w.window.as_ref())
        {
            let zoom = w.egui_ctx.zoom_factor();
            raw_input.events.push(egui::Event::PointerMoved(egui::pos2(
                x as f32 / zoom,
                y as f32 / zoom,
            )));
        }
        let ui_state = &mut self.ui;
        let updates = &mut self.updates;
        let info = &w.info;
        let output = w
            .egui_ctx
            .run_ui(raw_input, |root| ui::show(root, ui_state, info, updates));
        w.egui_state
            .handle_platform_output(&w.window, output.platform_output);
        if dragging_files {
            // No events arrive during the drag: keep drawing so the
            // highlight follows the mouse.
            w.window.request_redraw();
        }
        if std::mem::take(&mut self.ui.api.restart)
            && let Some(engine) = &self.engine
        {
            // The old server lets go of the port first.
            self.api = None;
            let settings = &self.updates.settings.api;
            self.api = start_api(&engine.handle(), &self.api_host, settings, &mut self.ui);
        }
        if let (Some(render), Some(workspace)) = (&w.render, &self.ui.workspace) {
            let wanted = workspace.editor_target();
            if wanted != w.editor_sent {
                w.editor_sent = wanted;
                let _ = render.sender().send(RenderMessage::Editor(wanted));
            }
            let tiles = workspace.slide_tiles_target();
            if tiles != w.slide_tiles_sent {
                let source = tiles.map(|(source, _)| source);
                if source != w.slide_tiles_sent.map(|(source, _)| source) {
                    let _ = render.sender().send(RenderMessage::SlideThumbs(source));
                }
                w.slide_tiles_sent = tiles;
                if let Some(media) = &w.media {
                    media.set_slide_tiles(tiles);
                }
            }
        }

        let primitives = w
            .egui_ctx
            .tessellate(output.shapes, output.pixels_per_point);
        let frame = EguiFrame {
            primitives: &primitives,
            textures: output.textures_delta,
            pixels_per_point: output.pixels_per_point,
        };

        match w.surface.acquire(&w.gpu) {
            Acquired::Frame(surface_texture) => {
                let view = surface_texture
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                w.painter
                    .paint(&w.gpu, Some((&view, w.surface.size_in_pixels())), frame);
                w.surface.present(&w.gpu, surface_texture);
            }
            Acquired::Retry => {
                // Keep the texture uploads, and draw again right away.
                w.painter.paint(&w.gpu, None, frame);
                w.window.request_redraw();
            }
            Acquired::Skip => w.painter.paint(&w.gpu, None, frame),
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        // The menu must be installed after AppKit finished launching (menu.rs).
        if cause == StartCause::Init && self.menu.is_none() {
            match AppMenu::install(self.proxy.clone()) {
                Ok(menu) => self.menu = Some(menu),
                Err(err) => self.fail(event_loop, anyhow::Error::new(err).context("menu bar")),
            }
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let engine = self.engine.as_ref().map(Engine::handle);
        match ControlWindow::open(
            event_loop,
            self.proxy.clone(),
            engine,
            Arc::clone(&self.wanted_slides),
        ) {
            Ok(window) => {
                self.updates.attach(&window.egui_ctx);
                *self
                    .render_slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    window.render.as_ref().map(RenderThread::sender);
                self.window = Some(window);
            }
            Err(err) => self.fail(event_loop, err),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Menu(id) => {
                if let Some(action) = MenuAction::from_id(&id) {
                    self.handle_menu(event_loop, action);
                }
            }
            UserEvent::Repaint(delay) => self.schedule_repaint(delay),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // Output windows: only resizes matter; focus goes back to the
        // control window so shortcuts keep working.
        if let Some(w) = &self.window
            && let Some(output) = w.outputs.owns(id)
        {
            match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    if let Some(render) = &w.render {
                        w.outputs.resized(output, render);
                    }
                }
                WindowEvent::Focused(true) => w.window.focus_window(),
                _ => {}
            }
            return;
        }
        if event == WindowEvent::RedrawRequested {
            // Not passed to egui: egui-winit answers it with "repaint", which
            // would request the next frame from every frame, forever.
            self.redraw();
            if self.updates.quit_requested {
                // Install & Restart: the new version starts once we have exited.
                event_loop.exit();
            }
            return;
        }
        let Some(w) = &mut self.window else { return };

        let response = w.egui_state.on_window_event(&w.window, &event);
        if response.repaint {
            w.window.request_redraw();
        }

        match event {
            // One window for now: closing it quits. Later this must ask for
            // confirmation while outputs are live.
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                w.surface.resize(&w.gpu, size);
                w.window.request_redraw();
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // Quit from the Dock ends the process right after this returns, without
        // returning from `run`, so everything that must happen on quit is here.
        if let Some(workspace) = &self.ui.workspace {
            workspace.prefs.save();
        }
        if let Some(w) = &mut self.window {
            w.media = None;
            // The render thread lets go of the output surfaces before their
            // windows close (on this thread).
            *self
                .render_slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            w.render = None;
            w.outputs.close_all();
        }
        // Stop the API, then the engine, which writes unsaved changes to the
        // recovery file so the next launch can restore them.
        self.api = None;
        self.ui.workspace = None;
        self.engine = None;
        self.updates.install_on_quit();
        // An error that stopped the app is still to be reported by `main`,
        // which ends the process the same way.
        if self.fatal.is_none() {
            crate::logging::shutdown();
            phos_platform_macos::process::end(0);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Output windows follow the engaged outputs and connected displays.
        let mut next_scan = None;
        if let (Some(w), Some(workspace)) = (&mut self.window, &self.ui.workspace)
            && let Some(render) = &w.render
        {
            let snap = workspace.engine().snapshot();
            w.outputs.sync(event_loop, &snap, &w.gpu, render, &w.window);
            next_scan = Some(w.outputs.next_scan());
        }
        let wake = match self.next_repaint {
            Some(at) if at <= Instant::now() => {
                self.next_repaint = None;
                if let Some(w) = &self.window {
                    w.window.request_redraw();
                }
                None
            }
            other => other,
        };
        match wake.into_iter().chain(next_scan).min() {
            Some(at) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

impl ControlWindow {
    fn open(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<UserEvent>,
        engine: Option<EngineHandle>,
        wanted_slides: crate::api_host::WantedSlides,
    ) -> Result<Self> {
        let attributes = Window::default_attributes()
            .with_title("Phos")
            .with_inner_size(LogicalSize::new(1440.0, 900.0))
            .with_min_inner_size(LogicalSize::new(960.0, 600.0))
            .with_theme(Some(Theme::Dark));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .context("could not open the main window")?,
        );

        let (gpu, surface) = Gpu::for_window(Arc::clone(&window))?;
        let painter = EguiPainter::new(&gpu, surface.format());

        // New frames of the canvases repaint the monitors.
        let render = engine.clone().map(|engine| {
            let repaint = proxy.clone();
            RenderThread::start(
                gpu.device.clone(),
                gpu.queue.clone(),
                engine,
                Box::new(move || {
                    let _ = repaint.send_event(UserEvent::Repaint(Duration::ZERO));
                }),
            )
        });
        let media = engine
            .as_ref()
            .zip(render.as_ref())
            .map(|(engine, render)| {
                Media::start(
                    engine,
                    render.sender(),
                    Arc::clone(&render.editor),
                    proxy.clone(),
                    wanted_slides,
                )
            });

        let feeds = engine.clone().map(crate::feeds::Feeds::start);

        let egui_ctx = egui::Context::default();
        theme::apply(&egui_ctx);
        egui_ctx.set_request_repaint_callback(move |info| {
            // Fails only when the event loop has already exited.
            let _ = proxy.send_event(UserEvent::Repaint(info.delay));
        });

        let max_texture_side = usize::try_from(gpu.device.limits().max_texture_dimension_2d).ok();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            max_texture_side,
        );

        let info = ui::AppInfo {
            version: phos_core::VERSION,
            gpu: gpu.description(),
        };

        window.request_redraw();
        Ok(Self {
            window,
            media,
            _feeds: feeds,
            render,
            outputs: OutputWindows::default(),
            canvases: HashMap::new(),
            editor: None,
            editor_sent: None,
            slide_tiles: crate::gpu::SlideTiles::default(),
            slide_tiles_sent: None,
            gpu,
            surface,
            painter,
            egui_ctx,
            egui_state,
            info,
        })
    }
}

/// Starts the engine with what to work on: unsaved changes from the last
/// session, else the last project, else a new one. Returns a notice to show.
fn start_engine(prefs: &WorkspacePrefs, config: EngineConfig) -> (Engine, Option<String>) {
    if let Some(dir) = &config.recovery_dir
        && let Some(recovery) = Recovery::find(dir)
    {
        tracing::info!("restoring unsaved changes from the last session");
        return (
            Engine::start_recovered(recovery, config),
            Some(t("recovered-notice").to_owned()),
        );
    }
    if let Some(path) = prefs.last_project.as_ref().filter(|p| p.exists()) {
        let folder = config
            .media_folder
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        match persist::load_on_this_mac(path, folder.as_deref()) {
            Ok(project) => return (Engine::start(project, Some(path.clone()), config), None),
            Err(e) => {
                tracing::warn!("could not open the last project: {e}");
                let notice = tf("open-failed", &[("error", &e)]);
                return (
                    Engine::start(Project::starter(), None, config),
                    Some(notice),
                );
            }
        }
    }
    (Engine::start(Project::starter(), None, config), None)
}

/// Starts the API with this Mac's settings, and says how it went in the
/// status bar and Settings. `PHOS_API_BIND` (e.g. 127.0.0.1:7071) runs a
/// second copy beside an installed one, for development.
fn start_api(
    engine: &phos_core::EngineHandle,
    host: &Arc<dyn ApiHost>,
    settings: &crate::settings::ApiSettings,
    ui: &mut ui::UiState,
) -> Option<ApiServer> {
    let bind = std::env::var("PHOS_API_BIND")
        .ok()
        .and_then(|b| b.parse().ok())
        .unwrap_or_else(|| std::net::SocketAddr::from(([0, 0, 0, 0], settings.port)));
    let config = ApiConfig {
        bind,
        token: settings.token(),
        host: Arc::clone(host),
        advertise: true,
    };
    match ApiServer::start(engine.clone(), config) {
        Ok(api) => {
            ui.api.addr = Some(api.addr());
            ui.api.error = None;
            Some(api)
        }
        Err(e) => {
            tracing::warn!(%bind, error = %e, "the API could not start");
            ui.api.addr = None;
            let args: [(&str, &dyn std::fmt::Display); 2] = [("port", &bind.port()), ("error", &e)];
            // FB-55: no status bar to say "API off": a toast says why.
            ui.app_notice = Some((tf("api-failed-toast", &args), std::time::Instant::now()));
            ui.api.error = Some(tf("api-failed", &args));
            None
        }
    }
}
