//! Live sound elements (FB-41): sound from a Mac sound input, such as Dante
//! Virtual Soundcard, a USB interface or a microphone. They have no
//! picture.
//!
//! Each input is recorded once for every element on it. The recording's
//! callback picks each element's channels into that element's voice. The
//! sound side then places the voice on the buses of the screens where the
//! element is on air.
//!
//! An element is recorded whenever it is in the project, not only on air.
//! So its meter moves in the Inspector, and its sound is there at once when
//! its scene is taken.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use probs_core::Snapshot;
use probs_core::ids::SourceId;
use probs_core::model::{SourceKind, SourceSound};
use probs_media::audio::{LiveVoice, Resampler};
use probs_platform_macos::audio::{self as mac_audio, AudioDevice, InputStream};
use probs_platform_macos::permissions::{self, Permission, Status};

use crate::inputs::{SoundIn, SoundStatuses};

/// How often the list of sound inputs is read again (plugging, unplugging).
const REFRESH: Duration = Duration::from_secs(2);
/// An input that failed to open is tried again after this long.
const RETRY: Duration = Duration::from_secs(3);

/// One element's channels on a recording.
struct Tap {
    source: SourceId,
    voice: Arc<LiveVoice>,
    pair: [usize; 2],
    resampler: Resampler,
}

type Taps = Arc<Mutex<Vec<Tap>>>;

/// Hands one chunk of a recording to every element on it, each with its
/// own channels. Called on CoreAudio's realtime thread: it never waits, and
/// skips the chunk while the elements change.
fn fan_out(taps: &Mutex<Vec<Tap>>, data: &[f32], channels: usize, rate: u32) {
    let Ok(mut taps) = taps.try_lock() else {
        return;
    };
    for tap in taps.iter_mut() {
        let Tap {
            voice,
            pair,
            resampler,
            ..
        } = tap;
        voice.push(resampler.pick(data, channels, *pair, rate));
    }
}

/// One sound input's recording, shared by the elements on it.
struct Recording {
    name: String,
    taps: Taps,
    stream: Result<InputStream, (String, Instant)>,
}

/// What one element wants: its input's id and name, and its channels.
struct Wanted {
    input: String,
    name: String,
    pair: [usize; 2],
    sound: SourceSound,
}

/// The Live sound elements, followed by the media thread.
pub(crate) struct LiveSounds {
    voices: HashMap<SourceId, Arc<LiveVoice>>,
    recordings: HashMap<String, Recording>,
    statuses: SoundStatuses,
    inputs: Option<(Instant, Vec<AudioDevice>)>,
    asked: bool,
}

impl LiveSounds {
    pub(crate) fn new(statuses: SoundStatuses) -> Self {
        Self {
            voices: HashMap::new(),
            recordings: HashMap::new(),
            statuses,
            inputs: None,
            asked: false,
        }
    }

    /// Every element's sound, for the sound side to place (and the meters).
    pub(crate) fn voices(&self) -> &HashMap<SourceId, Arc<LiveVoice>> {
        &self.voices
    }

    /// Records the inputs of the project's Live sound elements and stops
    /// the others. Returns whether a status changed.
    pub(crate) fn follow(&mut self, snap: &Snapshot) -> bool {
        let wanted: HashMap<SourceId, Wanted> = snap
            .project
            .sources
            .values()
            .filter_map(|source| match &source.kind {
                SourceKind::LiveSound {
                    input,
                    name,
                    channels,
                } => Some((
                    source.id,
                    Wanted {
                        input: input.clone(),
                        name: name.clone(),
                        pair: channels.map(usize::from),
                        sound: source.sound,
                    },
                )),
                _ => None,
            })
            .collect();
        self.voices.retain(|id, _| wanted.contains_key(id));
        for (id, w) in &wanted {
            let voice = self.voices.entry(*id).or_insert_with(LiveVoice::new);
            voice.set_sound(w.sound.level(), w.sound.muted, w.sound.delay_ms);
        }
        let mut statuses: HashMap<SourceId, SoundIn> = HashMap::new();
        let chosen = wanted
            .values()
            .any(|w| !w.input.is_empty() || !w.name.is_empty());
        let inputs = if chosen {
            self.inputs(Instant::now())
        } else {
            Vec::new()
        };
        // The elements on each input, by the input's id on this Mac.
        let mut on: HashMap<String, Vec<(SourceId, [usize; 2])>> = HashMap::new();
        for (id, w) in &wanted {
            match find(&inputs, &w.input, &w.name) {
                Some(device) => on
                    .entry(device.uid.clone())
                    .or_default()
                    .push((*id, w.pair)),
                None => {
                    statuses.insert(*id, SoundIn::NoInput);
                }
            }
        }
        if !on.is_empty() && !self.permitted() {
            self.recordings.clear();
            for (id, _) in on.values().flatten() {
                statuses.insert(*id, SoundIn::NeedsPermission);
            }
            on.clear();
        }
        self.recordings.retain(|uid, _| on.contains_key(uid));
        for (uid, elements) in on {
            let name = inputs
                .iter()
                .find(|d| d.uid == uid)
                .map_or_else(|| uid.clone(), |d| d.name.clone());
            let retry = self
                .recordings
                .get(&uid)
                .is_none_or(|r| matches!(&r.stream, Err((_, at)) if at.elapsed() >= RETRY));
            if retry {
                let taps: Taps = Arc::default();
                let sink = Arc::clone(&taps);
                let stream = mac_audio::record_with(&uid, move |data, channels, rate| {
                    fan_out(&sink, data, channels, rate);
                });
                match &stream {
                    Ok(_) => tracing::info!(input = %name, "recording live sound"),
                    Err(why) => {
                        tracing::warn!(input = %name, %why, "cannot record the sound input");
                    }
                }
                let stream = stream.map_err(|why| (why, Instant::now()));
                self.recordings.insert(
                    uid.clone(),
                    Recording {
                        name: name.clone(),
                        taps,
                        stream,
                    },
                );
            }
            let Some(recording) = self.recordings.get(&uid) else {
                continue;
            };
            set_taps(&recording.taps, &elements, &self.voices);
            for (id, _) in &elements {
                let status = match &recording.stream {
                    Ok(_) => SoundIn::Recording(recording.name.clone()),
                    Err((why, _)) => SoundIn::Failed(why.clone()),
                };
                statuses.insert(*id, status);
            }
        }
        let mut shared = self.statuses.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *shared != statuses;
        *shared = statuses;
        changed
    }

    /// The sound inputs, read again when older than [`REFRESH`].
    fn inputs(&mut self, now: Instant) -> Vec<AudioDevice> {
        if self
            .inputs
            .as_ref()
            .is_none_or(|(at, _)| now.duration_since(*at) >= REFRESH)
        {
            self.inputs = Some((now, mac_audio::input_devices()));
        }
        self.inputs
            .as_ref()
            .map(|(_, list)| list.clone())
            .unwrap_or_default()
    }

    /// Whether recording is allowed; asks once a run.
    fn permitted(&mut self) -> bool {
        match permissions::status(Permission::Microphone) {
            Status::Granted => true,
            Status::NotDetermined | Status::Denied => {
                if !self.asked {
                    self.asked = true;
                    permissions::request(Permission::Microphone);
                }
                false
            }
            Status::Restricted => false,
        }
    }
}

/// The input an element names: by its id on this Mac, else by its name
/// (the project came from another Mac).
fn find<'a>(inputs: &'a [AudioDevice], uid: &str, name: &str) -> Option<&'a AudioDevice> {
    inputs
        .iter()
        .find(|d| !uid.is_empty() && d.uid == uid)
        .or_else(|| inputs.iter().find(|d| !name.is_empty() && d.name == name))
}

/// Puts these elements on a recording, keeping the resampler of each one
/// that stays on the same channels.
fn set_taps(
    taps: &Mutex<Vec<Tap>>,
    elements: &[(SourceId, [usize; 2])],
    voices: &HashMap<SourceId, Arc<LiveVoice>>,
) {
    let mut taps = taps.lock().unwrap_or_else(PoisonError::into_inner);
    let same = taps.len() == elements.len()
        && taps
            .iter()
            .zip(elements)
            .all(|(t, (id, pair))| t.source == *id && t.pair == *pair);
    if same {
        return;
    }
    let mut old: Vec<Tap> = std::mem::take(&mut *taps);
    for (id, pair) in elements {
        let Some(voice) = voices.get(id) else {
            continue;
        };
        let kept = old
            .iter()
            .position(|t| t.source == *id && t.pair == *pair)
            .map(|i| old.swap_remove(i));
        taps.push(kept.unwrap_or_else(|| Tap {
            source: *id,
            voice: Arc::clone(voice),
            pair: *pair,
            resampler: Resampler::new(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use probs_media::audio::{Bus, CHANNELS, SAMPLE_RATE};

    /// FB-41: one recording of a four-channel input feeds two elements,
    /// each with its own channels, at its own level.
    #[test]
    fn one_recording_feeds_each_element_its_channels() {
        let (a, b) = (SourceId::new(), SourceId::new());
        let voices = HashMap::from([(a, LiveVoice::new()), (b, LiveVoice::new())]);
        voices[&b].set_sound(0.5, false, 0);
        let (bus_a, bus_b) = (Bus::new(), Bus::new());
        voices[&a].set_buses(&[Arc::clone(&bus_a)]);
        voices[&b].set_buses(&[Arc::clone(&bus_b)]);
        let taps: Taps = Arc::default();
        // A: channels 1–2. B: channel 4 on both sides.
        set_taps(&taps, &[(a, [0, 1]), (b, [3, 3])], &voices);
        // 100 ms of four channels at 48 kHz: 0.1, 0.2, 0.3, 0.4.
        let chunk = [0.1f32, 0.2, 0.3, 0.4].repeat(4800);
        fan_out(&taps, &chunk, 4, SAMPLE_RATE);
        let mut out = vec![0.0f32; 480 * CHANNELS];
        bus_a.fill(&mut out, CHANNELS);
        assert_eq!(&out[..4], [0.1, 0.2, 0.1, 0.2]);
        bus_b.fill(&mut out, CHANNELS);
        assert_eq!(&out[..4], [0.2, 0.2, 0.2, 0.2]);
        assert_eq!(voices[&b].take_peaks(), [0.2, 0.2]);
        // A moved to channels 3–4: its tap changes, B's stays.
        set_taps(&taps, &[(a, [2, 3]), (b, [3, 3])], &voices);
        let pairs: Vec<[usize; 2]> = taps.lock().unwrap().iter().map(|t| t.pair).collect();
        assert_eq!(pairs, [[2, 3], [3, 3]]);
        // B removed: only A is fed.
        set_taps(&taps, &[(a, [2, 3])], &voices);
        assert_eq!(taps.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_input_is_found_by_id_then_by_name() {
        let device = |uid: &str, name: &str| AudioDevice {
            uid: uid.into(),
            name: name.into(),
            channels: 64,
        };
        let inputs = [
            device("dvs-here", "Dante Virtual Soundcard"),
            device("mic", "MacBook Pro Microphone"),
        ];
        let uid = |input: &str, name: &str| find(&inputs, input, name).map(|d| d.uid.clone());
        assert_eq!(uid("mic", "").as_deref(), Some("mic"));
        // Another Mac's id: found by name.
        assert_eq!(
            uid("dvs-elsewhere", "Dante Virtual Soundcard").as_deref(),
            Some("dvs-here")
        );
        assert_eq!(uid("gone", "Gone"), None);
        assert_eq!(uid("", ""), None, "not chosen yet");
    }
}
