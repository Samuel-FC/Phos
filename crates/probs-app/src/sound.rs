//! Sound (M2-13): one CoreAudio stream per engaged audio output, and one
//! decoder per video or audio element on air, playing on the audio outputs
//! of the screens where it is on air (ARCHITECTURE §9).
//!
//! A screen's gain and mute apply to its outputs. Preview is silent.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use probs_core::ids::{OutputId, ScreenId, SourceId};
use probs_core::live::media_on_air_by_screen;
use probs_core::model::SourceKind;
use probs_core::outputs::OutputTarget;
use probs_core::{EngineHandle, Snapshot};
use probs_media::audio::{AudioEvent, AudioOpener, AudioPlayer, Bus};
use probs_platform_macos::audio::{self as mac, AudioDevice, AudioStream};
use winit::event_loop::EventLoopProxy;

use crate::media::{PlayStatus, PlayStatuses, playhead};
use crate::shell::UserEvent;

/// How often the device list is read again (hot-plug).
const RESCAN: Duration = Duration::from_secs(2);
/// An output that could not be opened is tried again after this long.
const RETRY: Duration = Duration::from_secs(3);

struct Output {
    screen: ScreenId,
    uid: String,
    bus: Arc<Bus>,
    _stream: AudioStream,
}

pub(crate) struct Sound {
    opener: Arc<dyn AudioOpener>,
    engine: EngineHandle,
    statuses: PlayStatuses,
    devices: Arc<Mutex<Vec<AudioDevice>>>,
    repaint: EventLoopProxy<UserEvent>,
    scanned: Option<Instant>,
    outputs: HashMap<OutputId, Output>,
    failed: HashMap<OutputId, Instant>,
    players: HashMap<SourceId, (PathBuf, AudioPlayer)>,
}

impl Sound {
    pub(crate) fn new(
        engine: EngineHandle,
        statuses: PlayStatuses,
        devices: Arc<Mutex<Vec<AudioDevice>>>,
        repaint: EventLoopProxy<UserEvent>,
    ) -> Self {
        Self {
            opener: Arc::new(mac::AvAudio),
            engine,
            statuses,
            devices,
            repaint,
            scanned: None,
            outputs: HashMap::new(),
            failed: HashMap::new(),
            players: HashMap::new(),
        }
    }

    pub(crate) fn follow(&mut self, snap: &Snapshot) {
        if self.scanned.is_none_or(|at| at.elapsed() >= RESCAN) {
            let devices = mac::output_devices();
            let mut known = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
            if *known != devices {
                for device in devices.iter().filter(|d| !known.contains(d)) {
                    tracing::info!(device = %device.name, uid = %device.uid, "audio device connected");
                }
                *known = devices;
                let _ = self.repaint.send_event(UserEvent::Repaint(Duration::ZERO));
            }
            self.scanned = Some(Instant::now());
        }
        self.follow_outputs(snap);
        self.follow_players(snap);
    }

    /// Opens the engaged audio outputs whose device is connected, closes the
    /// others, and sets their screens' gain.
    fn follow_outputs(&mut self, snap: &Snapshot) {
        let devices = self
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut wanted: HashMap<OutputId, (ScreenId, String)> = HashMap::new();
        for binding in &snap.outputs.bindings {
            let OutputTarget::AudioDevice { uid, .. } = &binding.target else {
                continue;
            };
            if snap.live.engaged.contains(&binding.id)
                && snap.project.screen(binding.screen).is_some()
                && devices.iter().any(|d| d.uid == *uid)
            {
                wanted.insert(binding.id, (binding.screen, uid.clone()));
            }
        }
        self.outputs.retain(|id, out| {
            wanted
                .get(id)
                .is_some_and(|(screen, uid)| *screen == out.screen && *uid == out.uid)
        });
        self.failed.retain(|id, _| wanted.contains_key(id));
        for (id, (screen, uid)) in wanted {
            if self.outputs.contains_key(&id)
                || self.failed.get(&id).is_some_and(|at| at.elapsed() < RETRY)
            {
                continue;
            }
            let bus = Bus::new();
            match mac::play(&uid, Arc::clone(&bus)) {
                Ok(stream) => {
                    tracing::info!(device = %uid, "audio output on");
                    self.failed.remove(&id);
                    self.outputs.insert(
                        id,
                        Output {
                            screen,
                            uid,
                            bus,
                            _stream: stream,
                        },
                    );
                }
                Err(error) => {
                    tracing::warn!(device = %uid, %error, "cannot open the audio output");
                    self.failed.insert(id, Instant::now());
                }
            }
        }
        for out in self.outputs.values() {
            let gain = snap
                .project
                .screen(out.screen)
                .map_or(0.0, |s| s.audio.linear());
            out.bus.set_gain(gain);
        }
    }

    /// Plays every video and audio element on air on the outputs of its
    /// screens; stops the others.
    fn follow_players(&mut self, snap: &Snapshot) {
        let mut wanted: BTreeMap<SourceId, (PathBuf, Vec<Arc<Bus>>)> = BTreeMap::new();
        for (screen, sources) in media_on_air_by_screen(&snap.project, &snap.live) {
            let buses: Vec<Arc<Bus>> = self
                .outputs
                .values()
                .filter(|o| o.screen == screen)
                .map(|o| Arc::clone(&o.bus))
                .collect();
            if buses.is_empty() {
                continue;
            }
            for source in sources {
                let Some(path) = media_path(snap, source) else {
                    continue;
                };
                wanted
                    .entry(source)
                    .or_insert_with(|| (path, Vec::new()))
                    .1
                    .extend(buses.iter().cloned());
            }
        }
        self.players
            .retain(|id, (path, _)| wanted.get(id).is_some_and(|(p, _)| p == path));
        for (id, (path, buses)) in wanted {
            if !self.players.contains_key(&id) {
                let player = self.start(snap, id, path.clone());
                self.players.insert(id, (path, player));
            }
            if let Some((_, player)) = self.players.get(&id) {
                player.set_buses(&buses);
            }
        }
    }

    fn start(&self, snap: &Snapshot, id: SourceId, path: PathBuf) -> AudioPlayer {
        // An audio element shows its own status; a video's comes from its
        // picture.
        let audio_only = matches!(
            snap.project.sources.get(&id).map(|s| &s.kind),
            Some(SourceKind::Audio { .. })
        );
        let statuses = Arc::clone(&self.statuses);
        let repaint = self.repaint.clone();
        let sink = Box::new(move |event| {
            let status = match event {
                AudioEvent::Info(info) => PlayStatus::Ready {
                    duration_ms: info.duration_ms,
                },
                AudioEvent::Silent => PlayStatus::Failed("the file has no sound".to_owned()),
                AudioEvent::Failed(why) => {
                    tracing::warn!(%why, "cannot play the sound");
                    PlayStatus::Failed(why)
                }
            };
            if audio_only {
                statuses
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(id, status);
                let _ = repaint.send_event(UserEvent::Repaint(Duration::ZERO));
            }
        });
        AudioPlayer::start(
            Arc::clone(&self.opener),
            path,
            playhead(self.engine.clone(), id),
            sink,
        )
    }
}

/// The file whose sound plays: the theme on air's (FB-20).
fn media_path(snap: &Snapshot, source: SourceId) -> Option<PathBuf> {
    let source = snap.project.sources.get(&source)?;
    match source.kind_in(snap.live.theme).as_ref() {
        SourceKind::Video { path, .. } | SourceKind::Audio { path, .. } => Some(path.clone()),
        _ => None,
    }
}
