//! Sound (M2-13, M7-08): one CoreAudio stream per engaged audio output, and
//! one decoder per video or audio element on air, playing on the sound
//! outputs and NDI outputs of the screens where it is on air (ARCHITECTURE
//! §9). Live inputs with "Play its sound" on play the same way, from the
//! voice their capture fills.
//!
//! A screen's gain and mute apply to all its buses, whose peaks feed the
//! meters. Preview is silent.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use phos_core::ids::{OutputId, ScreenId, SourceId};
use phos_core::live::sound_on_air_by_screen;
use phos_core::model::SourceKind;
use phos_core::outputs::OutputTarget;
use phos_core::{EngineHandle, Snapshot};
use phos_media::audio::{AudioEvent, AudioOpener, AudioPlayer, Bus, LiveVoice, Peaks};
use phos_platform_macos::audio::{self as mac, AudioDevice, AudioStream};
use winit::event_loop::EventLoopProxy;

use crate::media::{PlayStatus, PlayStatuses, playhead};
use crate::shell::UserEvent;

/// How often the device list is read again (hot-plug).
const RESCAN: Duration = Duration::from_secs(2);
/// An output that could not be opened is tried again after this long.
const RETRY: Duration = Duration::from_secs(3);

/// Each screen's sound buses (its sound outputs and NDI outputs), for the
/// meters.
pub(crate) type Levels = Arc<Mutex<HashMap<ScreenId, Vec<Arc<Bus>>>>>;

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
    levels: Levels,
}

impl Sound {
    pub(crate) fn new(
        engine: EngineHandle,
        statuses: PlayStatuses,
        devices: Arc<Mutex<Vec<AudioDevice>>>,
        levels: Levels,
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
            levels,
        }
    }

    /// `ndi`: the NDI outputs' buses and screens; `voices`: the live inputs'
    /// sound.
    pub(crate) fn follow(
        &mut self,
        snap: &Snapshot,
        ndi: &[(ScreenId, Arc<Bus>)],
        voices: &HashMap<SourceId, Arc<LiveVoice>>,
    ) {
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
        let mut buses: HashMap<ScreenId, Vec<Arc<Bus>>> = HashMap::new();
        for out in self.outputs.values() {
            buses
                .entry(out.screen)
                .or_default()
                .push(Arc::clone(&out.bus));
        }
        for (screen, bus) in ndi {
            bus.set_gain(gain(snap, *screen));
            buses.entry(*screen).or_default().push(Arc::clone(bus));
        }
        self.follow_players(snap, &buses, voices);
        *self.levels.lock().unwrap_or_else(PoisonError::into_inner) = buses;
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
            out.bus.set_gain(gain(snap, out.screen));
        }
    }

    /// Plays every element on air whose sound plays on the buses of its
    /// screens; stops the others.
    fn follow_players(
        &mut self,
        snap: &Snapshot,
        by_screen: &HashMap<ScreenId, Vec<Arc<Bus>>>,
        voices: &HashMap<SourceId, Arc<LiveVoice>>,
    ) {
        let mut wanted: BTreeMap<SourceId, (PathBuf, Vec<Arc<Bus>>)> = BTreeMap::new();
        let mut live: HashMap<SourceId, Vec<Arc<Bus>>> = HashMap::new();
        for (screen, sources) in sound_on_air_by_screen(&snap.project, &snap.live) {
            let Some(buses) = by_screen.get(&screen) else {
                continue;
            };
            for source in sources {
                if let Some(path) = media_path(snap, source) {
                    wanted
                        .entry(source)
                        .or_insert_with(|| (path, Vec::new()))
                        .1
                        .extend(buses.iter().cloned());
                } else if voices.contains_key(&source) {
                    live.entry(source)
                        .or_default()
                        .extend(buses.iter().cloned());
                }
            }
        }
        for (id, voice) in voices {
            voice.set_buses(live.get(id).map_or(&[], Vec::as_slice));
            // Its strip in the Audio tab (L-02).
            if let Some(source) = snap.project.sources.get(id) {
                let sound = &source.sound;
                voice.set_sound(sound.level(), sound.muted, sound.delay_ms);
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
                if let Some(source) = snap.project.sources.get(&id) {
                    player.set_sound(source.sound.level(), source.sound.muted);
                }
            }
        }
    }

    /// Each playing file's meter (L-02).
    pub(crate) fn meters(&self) -> impl Iterator<Item = (SourceId, Arc<dyn Peaks>)> + '_ {
        self.players
            .iter()
            .map(|(id, (_, player))| (*id, player.level() as Arc<dyn Peaks>))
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
        let file = path.clone();
        let sink = Box::new(move |event| {
            let status = match event {
                AudioEvent::Info(info) => PlayStatus::Ready {
                    duration_ms: info.duration_ms,
                },
                AudioEvent::Silent => PlayStatus::Failed("the file has no sound".to_owned()),
                AudioEvent::Failed(why) => {
                    tracing::warn!(%why, path = %file.display(), "cannot play the sound");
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

/// A screen's fader and mute, as a linear gain.
fn gain(snap: &Snapshot, screen: ScreenId) -> f32 {
    snap.project
        .screen(screen)
        .map_or(0.0, |s| s.audio.linear())
}

/// The file whose sound plays: the theme on air's (FB-20).
fn media_path(snap: &Snapshot, source: SourceId) -> Option<PathBuf> {
    let source = snap.project.sources.get(&source)?;
    match source.kind_in(snap.live.theme).as_ref() {
        SourceKind::Video { path, .. } | SourceKind::Audio { path, .. } => Some(path.clone()),
        _ => None,
    }
}
