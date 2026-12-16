//! The app side of updates (M0-13): when to check, the background threads,
//! and the state the update dialog shows. `probs-updater` does the work.
//!
//! Rules (REQUIREMENTS §3.10, RELEASING.md):
//! - Check about 30 s after launch, unless outputs are engaged or automatic
//!   checks are off, and whenever the user asks (ProBS → Check for Updates…).
//!   An automatic check that finds something only shows a badge.
//! - Nothing installs while outputs are engaged: "Install & Restart" is
//!   disabled then. "Install on Quit" stays available.
//! - Every download is verified before it can be installed.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use probs_updater::{Channel, Progress, Release, Updater};
use semver::Version;

use crate::settings::Settings;

/// How long after launch the automatic check runs.
const AUTO_CHECK_DELAY: Duration = Duration::from_secs(30);

/// Where the update process is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Phase {
    Idle,
    Checking,
    UpToDate,
    /// [`UpdateController::offer`] holds the release.
    Available,
    Downloading(Progress),
    /// Downloaded and verified: the new bundle, waiting to be installed.
    Ready(PathBuf),
    Installing,
    Failed(String),
}

/// What happens once the download is verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstallWhen {
    Now,
    OnQuit,
}

/// Results sent back by the background threads.
enum Message {
    Checked(Result<Option<Release>, String>),
    Progress(Progress),
    Downloaded(Result<PathBuf, String>),
}

pub(crate) struct UpdateController {
    updater: Arc<Updater>,
    pub(crate) current: Version,
    pub(crate) settings: Settings,
    pub(crate) phase: Phase,
    /// The release on offer, once a check found one.
    pub(crate) offer: Option<Release>,
    pub(crate) install_when: Option<InstallWhen>,
    /// Why this copy cannot update itself (not in a bundle, translocated…).
    pub(crate) not_installable: Option<String>,
    bundle: Option<PathBuf>,
    pub(crate) dialog_open: bool,
    /// The shell quits the app when this is set (after Install & Restart).
    pub(crate) quit_requested: bool,
    /// Whether outputs are engaged, as of the last [`Self::poll`].
    outputs_engaged: bool,
    /// When the last check finished, successfully or not.
    pub(crate) last_checked: Option<Instant>,
    auto_check_at: Option<Instant>,
    repaint: Option<egui::Context>,
    tx: Sender<Message>,
    rx: Receiver<Message>,
}

impl UpdateController {
    pub(crate) fn new(current: Version, settings: Settings) -> Self {
        let bundle = probs_updater::install::current_bundle();
        if let Some(bundle) = &bundle {
            probs_updater::install::clean_up_previous(bundle);
        }
        let (tx, rx) = channel();
        Self {
            updater: Arc::new(Updater::new(current.clone(), Updater::default_cache())),
            current,
            settings,
            phase: Phase::Idle,
            offer: None,
            install_when: None,
            not_installable: probs_updater::install::why_not_installable(bundle.as_deref()),
            bundle,
            dialog_open: false,
            quit_requested: false,
            outputs_engaged: false,
            last_checked: None,
            auto_check_at: None,
            repaint: None,
            tx,
            rx,
        }
    }

    /// Connects the UI, so background threads can wake it, and schedules the
    /// automatic check.
    pub(crate) fn attach(&mut self, ctx: &egui::Context) {
        self.repaint = Some(ctx.clone());
        if self.settings.check_automatically {
            self.auto_check_at = Instant::now().checked_add(AUTO_CHECK_DELAY);
            ctx.request_repaint_after(AUTO_CHECK_DELAY);
        }
    }

    pub(crate) fn channel(&self) -> Channel {
        self.settings.channel(&self.current)
    }

    /// Whether the status bar shows "Update available".
    pub(crate) fn has_update(&self) -> bool {
        self.offer.is_some()
            && matches!(
                self.phase,
                Phase::Available | Phase::Downloading(_) | Phase::Ready(_)
            )
    }

    /// Takes in results from the background threads and runs the automatic
    /// check when it is due. Call every frame.
    pub(crate) fn poll(&mut self, outputs_engaged: bool) {
        self.outputs_engaged = outputs_engaged;
        while let Ok(message) = self.rx.try_recv() {
            self.handle(message);
        }
        if let Some(at) = self.auto_check_at
            && Instant::now() >= at
        {
            self.auto_check_at = None;
            if outputs_engaged {
                tracing::info!("automatic update check skipped: outputs are engaged");
            } else if self.phase == Phase::Idle {
                self.check();
            }
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Checked(Ok(offer)) => {
                self.last_checked = Some(Instant::now());
                self.phase = if offer.is_some() {
                    Phase::Available
                } else {
                    Phase::UpToDate
                };
                self.offer = offer;
            }
            Message::Checked(Err(err)) => {
                self.last_checked = Some(Instant::now());
                tracing::warn!("update check failed: {err}");
                self.phase = Phase::Failed(err);
            }
            Message::Progress(progress) => {
                if matches!(self.phase, Phase::Downloading(_)) {
                    self.phase = Phase::Downloading(progress);
                }
            }
            Message::Downloaded(Ok(app)) => {
                self.phase = Phase::Ready(app);
                if self.install_when == Some(InstallWhen::Now) {
                    self.install_now();
                }
            }
            Message::Downloaded(Err(err)) => {
                tracing::warn!("update download failed: {err}");
                self.install_when = None;
                self.phase = Phase::Failed(err);
            }
        }
    }

    /// Opens the dialog and checks (ProBS → Check for Updates…).
    pub(crate) fn check_from_menu(&mut self) {
        self.dialog_open = true;
        if !matches!(
            self.phase,
            Phase::Downloading(_) | Phase::Ready(_) | Phase::Installing
        ) {
            self.check();
        }
    }

    /// Starts a check on a background thread.
    pub(crate) fn check(&mut self) {
        self.phase = Phase::Checking;
        let updater = Arc::clone(&self.updater);
        let channel = self.channel();
        let skipped = self.settings.skipped();
        self.spawn("probs-update-check", move |tx| {
            let result = updater
                .check(channel, skipped.as_ref())
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Message::Checked(result));
        });
    }

    /// Changes the channel, saves it and checks again.
    pub(crate) fn set_channel(&mut self, channel: Channel) {
        if channel == self.channel() {
            return;
        }
        self.settings.update_channel = Some(channel);
        self.save_settings();
        if !matches!(self.phase, Phase::Downloading(_) | Phase::Installing) {
            self.offer = None;
            self.check();
        }
    }

    /// Changes the API settings and saves them; the caller restarts the API.
    pub(crate) fn set_api(&mut self, api: crate::settings::ApiSettings) {
        self.settings.api = api;
        self.save_settings();
    }

    /// This Mac's media folder (FB-42).
    pub(crate) fn set_media_folder(&mut self, folder: Option<std::path::PathBuf>) {
        self.settings.media_folder = folder;
        self.save_settings();
    }

    /// Settings → Integrations' addresses (FB-49).
    pub(crate) fn set_integrations(&mut self, addresses: crate::integrations::Addresses) {
        self.settings.integrations = addresses;
        self.save_settings();
    }

    pub(crate) fn set_check_automatically(&mut self, on: bool) {
        self.settings.check_automatically = on;
        self.save_settings();
    }

    /// "Skip This Version": never offer this version again.
    pub(crate) fn skip_offer(&mut self) {
        if let Some(offer) = self.offer.take() {
            self.settings.skipped_version = Some(offer.version.to_string());
            self.save_settings();
        }
        self.phase = Phase::Idle;
        self.dialog_open = false;
    }

    /// "Install & Restart" or "Install on Quit": downloads first if needed.
    pub(crate) fn install(&mut self, when: InstallWhen) {
        self.install_when = Some(when);
        match &self.phase {
            Phase::Ready(_) => {
                if when == InstallWhen::Now {
                    self.install_now();
                }
            }
            Phase::Available | Phase::Failed(_) => self.download(),
            _ => {}
        }
    }

    fn download(&mut self) {
        let Some(release) = self.offer.clone() else {
            return;
        };
        self.phase = Phase::Downloading(Progress::default());
        let updater = Arc::clone(&self.updater);
        let repaint = self.repaint.clone();
        self.spawn("probs-update-download", move |tx| {
            let progress_tx = tx.clone();
            let mut last = Instant::now();
            let result = updater
                .download(&release, |p| {
                    // About 10 updates a second is plenty for a progress bar.
                    if last.elapsed() >= Duration::from_millis(100) || p.received == p.total {
                        last = Instant::now();
                        let _ = progress_tx.send(Message::Progress(p));
                        if let Some(ctx) = &repaint {
                            ctx.request_repaint();
                        }
                    }
                })
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Message::Downloaded(result));
        });
    }

    /// Installs the verified update and quits; the new version starts once
    /// this one has exited. Never while outputs are engaged: then the update
    /// waits, downloaded, and the dialog says why.
    fn install_now(&mut self) {
        if self.outputs_engaged {
            tracing::info!("install postponed: outputs are engaged");
            self.install_when = None;
            self.dialog_open = true;
            return;
        }
        let (Phase::Ready(app), Some(bundle)) = (&self.phase, &self.bundle) else {
            return;
        };
        let (app, bundle) = (app.clone(), bundle.clone());
        self.phase = Phase::Installing;
        let result = probs_updater::install::install(&app, &bundle)
            .and_then(|()| probs_updater::install::relaunch_when_exited(&bundle));
        match result {
            Ok(()) => self.quit_requested = true,
            Err(err) => {
                tracing::error!("installing the update failed: {err:#}");
                self.install_when = None;
                self.phase = Phase::Failed(format!("{err:#}"));
            }
        }
    }

    /// Called when the app quits: installs a downloaded update if the user
    /// chose "Install on Quit". No relaunch.
    pub(crate) fn install_on_quit(&mut self) {
        if self.install_when != Some(InstallWhen::OnQuit) {
            return;
        }
        if let (Phase::Ready(app), Some(bundle)) = (&self.phase, &self.bundle) {
            match probs_updater::install::install(app, bundle) {
                Ok(()) => tracing::info!("installed the update on quit"),
                Err(err) => tracing::error!("installing the update on quit failed: {err:#}"),
            }
        }
    }

    fn save_settings(&self) {
        if let Err(err) = self.settings.save() {
            tracing::warn!("could not save the settings: {err:#}");
        }
    }

    fn spawn(&self, name: &str, work: impl FnOnce(Sender<Message>) + Send + 'static) {
        let tx = self.tx.clone();
        let repaint = self.repaint.clone();
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                work(tx);
                if let Some(ctx) = repaint {
                    ctx.request_repaint();
                }
            });
        if let Err(err) = spawned {
            let _ = self.tx.send(Message::Checked(Err(format!(
                "could not start a thread: {err}"
            ))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controller() -> UpdateController {
        UpdateController::new(Version::parse("0.1.0-rc.1").unwrap(), Settings::default())
    }

    #[test]
    fn nothing_installs_while_outputs_are_engaged() {
        let mut updates = controller();
        updates.phase = Phase::Ready(PathBuf::from("/nonexistent/ProBS.app"));
        updates.poll(true);
        updates.install(InstallWhen::Now);
        assert_eq!(
            updates.phase,
            Phase::Ready(PathBuf::from("/nonexistent/ProBS.app"))
        );
        assert!(!updates.quit_requested);
        assert!(updates.dialog_open, "the dialog explains why it waits");
        assert_eq!(updates.install_when, None);
    }

    #[test]
    fn the_automatic_check_waits_until_it_is_due() {
        let mut updates = controller();
        updates.auto_check_at = Instant::now().checked_add(Duration::from_secs(60));
        updates.poll(false);
        assert_eq!(updates.phase, Phase::Idle);
    }

    #[test]
    fn a_due_check_is_skipped_while_outputs_are_engaged() {
        let mut updates = controller();
        updates.auto_check_at = Some(Instant::now());
        updates.poll(true);
        assert_eq!(updates.phase, Phase::Idle);
        assert_eq!(updates.auto_check_at, None, "skipped, not postponed");
    }
}
