//! DeckLink outputs and inputs (M7-01 to M7-03), through Desktop Video.
//!
//! **Outputs.** Every engaged DeckLink output plays its screen's program
//! out of its connector, in its mode: the one that fits the screen (same
//! size and rate) unless the output names another. The render thread reads
//! the program back at the mode's size (scaled on the GPU when it differs,
//! or with Top left, FB-43, placed 1:1 at the top left of the smallest mode
//! that holds it),
//! and the card's scheduled playback takes the newest picture each time it
//! has shown a frame, so the card's clock paces the output. A picture is
//! converted (to BGRA, or 4:2:2 where the card wants that) only when it
//! changed. Fill only: no key and no sound yet (M7-10, M7-11).
//!
//! **Inputs.** A live video element on a DeckLink connector captures what
//! arrives in whatever mode it comes (the card detects it), with the
//! signal's first two sound channels.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use probs_core::Snapshot;
use probs_core::ids::{OutputId, ScreenId};
use probs_core::model::FrameRate;
use probs_core::outputs::{DeckLinkPlacement, OutputTarget};
use probs_decklink_sys::{
    DeckLink, Device, DisplayMode, FrameMut, LoadError, OpenError, Output, PixelFormat, VideoIn,
    convert,
};
use probs_media::audio::LiveVoice;
use probs_media::live::{Capture, FrameSink};
use probs_media::video::VideoFrame;
use probs_render::thread::{RenderMessage, TapFrame};

/// How long a failed output waits before it tries again.
const RETRY: Duration = Duration::from_secs(3);

/// Desktop Video on this Mac, as the UI shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Driver {
    #[default]
    Missing,
    /// Too old or broken: why.
    Unusable(String),
    Ready {
        version: String,
        devices: Vec<Device>,
    },
}

impl Driver {
    /// Looks at the driver and its connectors now.
    pub(crate) fn current() -> Self {
        match DeckLink::load() {
            Ok(api) => Self::Ready {
                version: api.version().to_owned(),
                devices: api.devices(),
            },
            Err(LoadError::Missing) => Self::Missing,
            Err(e) => Self::Unusable(e.to_string()),
        }
    }

    pub(crate) fn devices(&self) -> &[Device] {
        match self {
            Self::Ready { devices, .. } => devices,
            _ => &[],
        }
    }

    pub(crate) fn device(&self, id: &str) -> Option<&Device> {
        self.devices().iter().find(|d| d.id == id)
    }
}

/// The mode an output plays: the one it names, else the one that fits its
/// screen (placed top left: the smallest one that holds it).
pub(crate) fn output_mode<'a>(
    device: &'a Device,
    mode: &str,
    placement: DeckLinkPlacement,
    canvas: [u32; 2],
    rate: FrameRate,
) -> Option<&'a DisplayMode> {
    if mode.is_empty() {
        let (num, den) = rate.ratio();
        let pick = match placement {
            DeckLinkPlacement::Fit => probs_decklink_sys::pick,
            DeckLinkPlacement::TopLeft => probs_decklink_sys::pick_holding,
        };
        pick(
            &device.output_modes,
            canvas[0],
            canvas[1],
            i64::from(num),
            i64::from(den),
        )
    } else {
        let code = probs_decklink_sys::parse_fourcc(mode)?;
        device.output_modes.iter().find(|m| m.code == code)
    }
}

/// What the UI shows about an engaged DeckLink output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeckLinkOutStatus {
    /// Playing in this mode ("1080p50"); frames it showed late or dropped.
    Playing {
        mode: String,
        missed: u64,
    },
    /// No usable Desktop Video: why.
    NoDriver(String),
    NotConnected,
    InUse,
    Failed(String),
}

pub(crate) type DeckLinkOutStatuses = Arc<Mutex<HashMap<OutputId, DeckLinkOutStatus>>>;

/// What an output was started for: when any of it changes, it restarts.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    screen: ScreenId,
    device: String,
    mode: String,
    placement: DeckLinkPlacement,
    canvas: [u32; 2],
    rate: FrameRate,
}

struct Running {
    key: Key,
    output: Result<Output, (DeckLinkOutStatus, Instant)>,
}

impl Running {
    fn status(&self) -> DeckLinkOutStatus {
        match &self.output {
            Ok(output) => {
                let (late, dropped) = output.misses();
                DeckLinkOutStatus::Playing {
                    mode: output.mode().name.clone(),
                    missed: late + dropped,
                }
            }
            Err((status, _)) => status.clone(),
        }
    }
}

/// The DeckLink outputs, followed by the media thread.
pub(crate) struct DeckLinkOutputs {
    render: Sender<RenderMessage>,
    running: HashMap<OutputId, Running>,
    statuses: DeckLinkOutStatuses,
}

impl DeckLinkOutputs {
    pub(crate) fn new(render: Sender<RenderMessage>, statuses: DeckLinkOutStatuses) -> Self {
        Self {
            render,
            running: HashMap::new(),
            statuses,
        }
    }

    /// Starts and stops outputs to match the engaged DeckLink outputs, and
    /// retries the ones that failed. Returns whether a status changed.
    pub(crate) fn follow(&mut self, snap: &Snapshot) -> bool {
        let mut wanted: HashMap<OutputId, Key> = HashMap::new();
        for binding in &snap.outputs.bindings {
            let OutputTarget::DeckLink {
                device,
                mode,
                placement,
                ..
            } = &binding.target
            else {
                continue;
            };
            if !snap.live.engaged.contains(&binding.id) {
                continue;
            }
            let Some(screen) = snap.project.screen(binding.screen) else {
                continue;
            };
            wanted.insert(
                binding.id,
                Key {
                    screen: screen.id,
                    device: device.clone(),
                    mode: mode.clone(),
                    placement: *placement,
                    canvas: [screen.canvas.width, screen.canvas.height],
                    rate: screen.fps,
                },
            );
        }
        let render = self.render.clone();
        self.running.retain(|id, running| {
            let keep = wanted.get(id) == Some(&running.key);
            if !keep {
                let _ = render.send(RenderMessage::Untap(*id));
            }
            keep
        });
        for (id, key) in wanted {
            let retry = self
                .running
                .get(&id)
                .is_none_or(|r| matches!(&r.output, Err((_, tried)) if tried.elapsed() >= RETRY));
            if retry {
                // An output that failed lets go of its connector first.
                self.running.remove(&id);
                let running = self.start(id, key);
                self.running.insert(id, running);
            }
        }
        let statuses: HashMap<OutputId, DeckLinkOutStatus> = self
            .running
            .iter()
            .map(|(id, running)| (*id, running.status()))
            .collect();
        let mut shared = self.statuses.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *shared != statuses;
        *shared = statuses;
        changed
    }

    fn start(&self, id: OutputId, key: Key) -> Running {
        let failed = |status| Running {
            key: key.clone(),
            output: Err((status, Instant::now())),
        };
        let api = match DeckLink::load() {
            Ok(api) => api,
            Err(e) => return failed(DeckLinkOutStatus::NoDriver(e.to_string())),
        };
        let devices = api.devices();
        let Some(device) = devices.iter().find(|d| d.id == key.device) else {
            return failed(DeckLinkOutStatus::NotConnected);
        };
        let Some(mode) = output_mode(device, &key.mode, key.placement, key.canvas, key.rate) else {
            return failed(DeckLinkOutStatus::Failed(format!(
                "{} has no {} mode",
                device.name, key.mode
            )));
        };
        // Two pictures waiting is plenty: the newest one is played.
        let (sink, frames) = crossbeam_channel::bounded::<TapFrame>(2);
        let _ = self.render.send(RenderMessage::Tap {
            output: id,
            screen: key.screen,
            sink,
            size: Some([mode.width, mode.height]),
            top_left: key.placement == DeckLinkPlacement::TopLeft,
        });
        let mut filler = Filler::new(frames);
        let fill = Box::new(move |frame: &mut FrameMut<'_>| filler.fill(frame));
        match api.open_output(&device.id, mode.code, fill) {
            Ok(output) => {
                tracing::info!(
                    device = %device.name,
                    mode = %output.mode().name,
                    format = ?output.format(),
                    "DeckLink output started"
                );
                Running {
                    key,
                    output: Ok(output),
                }
            }
            Err(e) => {
                let _ = self.render.send(RenderMessage::Untap(id));
                tracing::warn!(device = %device.name, error = %e, "DeckLink output failed");
                failed(match e {
                    OpenError::NotConnected => DeckLinkOutStatus::NotConnected,
                    OpenError::InUse => DeckLinkOutStatus::InUse,
                    OpenError::Failed(why) => DeckLinkOutStatus::Failed(why),
                })
            }
        }
    }
}

/// Fills an output's frames with the newest picture, converting it only
/// into the frames that don't hold it yet.
struct Filler {
    frames: Receiver<TapFrame>,
    latest: Option<TapFrame>,
    /// Counts the pictures received.
    picture: u64,
    /// The picture each of the output's frames holds (`u64::MAX`: none).
    holds: Vec<u64>,
}

impl Filler {
    fn new(frames: Receiver<TapFrame>) -> Self {
        Self {
            frames,
            latest: None,
            picture: 0,
            holds: Vec::new(),
        }
    }

    fn fill(&mut self, frame: &mut FrameMut<'_>) {
        while let Ok(picture) = self.frames.try_recv() {
            self.latest = Some(picture);
            self.picture += 1;
        }
        if self.holds.len() <= frame.index {
            self.holds.resize(frame.index + 1, u64::MAX);
        }
        if self.holds[frame.index] == self.picture {
            return;
        }
        self.holds[frame.index] = self.picture;
        let (w, h) = (frame.width as usize, frame.height as usize);
        match &self.latest {
            Some(p) if p.width == frame.width && p.height == frame.height => match frame.format {
                PixelFormat::Bgra => {
                    convert::rgba_into_bgra(&p.rgba, w, h, frame.bytes, frame.row_bytes);
                }
                PixelFormat::Uyvy => {
                    convert::rgba_into_uyvy(&p.rgba, w, h, frame.bytes, frame.row_bytes);
                }
                PixelFormat::Argb => {}
            },
            // Nothing yet (or a picture of another size, briefly): black.
            _ => match frame.format {
                PixelFormat::Uyvy => {
                    for pair in frame.bytes.as_chunks_mut::<4>().0 {
                        *pair = [128, 16, 128, 16];
                    }
                }
                PixelFormat::Bgra | PixelFormat::Argb => frame.bytes.fill(0),
            },
        }
    }
}

/// A DeckLink connector capturing for a live video element.
struct DeckLinkInput {
    _input: probs_decklink_sys::Input,
}

impl Capture for DeckLinkInput {}

/// Starts capturing connector `device` for a live video element.
pub(crate) fn open_input(
    api: &DeckLink,
    device: &str,
    sink: FrameSink,
    voice: Arc<LiveVoice>,
) -> Result<Box<dyn Capture>, probs_media::live::OpenError> {
    let video = Box::new(move |frame: Option<VideoIn<'_>>| {
        let Some(f) = frame else {
            return;
        };
        let (w, h) = (f.width as usize, f.height as usize);
        let bgra = match f.format {
            PixelFormat::Uyvy => convert::uyvy_to_bgra(f.bytes, w, h, f.row_bytes),
            PixelFormat::Bgra => convert::rgb_to_bgra(f.bytes, w, h, f.row_bytes, false),
            PixelFormat::Argb => convert::rgb_to_bgra(f.bytes, w, h, f.row_bytes, true),
        };
        sink(VideoFrame {
            pts_ms: 0,
            width: f.width,
            height: f.height,
            bgra: Arc::new(bgra),
        });
    });
    let mut samples: Vec<f32> = Vec::new();
    let sound = Box::new(move |pcm: &[i16]| {
        // Already 48 kHz stereo: only the scale changes.
        if voice.wanted() {
            samples.clear();
            samples.extend(pcm.iter().map(|&s| f32::from(s) / 32768.0));
            voice.push(&samples);
        }
    });
    let input = api
        .open_input(device, video, Some(sound))
        .map_err(|e| match e {
            OpenError::NotConnected => probs_media::live::OpenError::NotConnected,
            OpenError::InUse => probs_media::live::OpenError::Failed(e.to_string()),
            OpenError::Failed(why) => probs_media::live::OpenError::Failed(why),
        })?;
    tracing::info!(device, mode = %input.mode().name, "DeckLink input started");
    Ok(Box::new(DeckLinkInput { _input: input }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(code: &str, width: u32, height: u32, scale: i64) -> DisplayMode {
        DisplayMode {
            code: probs_decklink_sys::parse_fourcc(code).unwrap_or_default(),
            name: code.to_owned(),
            width,
            height,
            duration: 1000,
            scale,
            progressive: true,
        }
    }

    #[test]
    fn an_output_follows_its_screen_unless_it_names_a_mode() {
        let device = Device {
            id: "1234ABCD-0".into(),
            name: "DeckLink 8K Pro (1)".into(),
            model: "DeckLink 8K Pro".into(),
            output_modes: vec![
                mode("Hp25", 1920, 1080, 25000),
                mode("Hp50", 1920, 1080, 50000),
                mode("4k50", 3840, 2160, 50000),
            ],
            input_modes: Vec::new(),
            detects_input_format: true,
        };
        let code = |mode: &str, canvas, rate| {
            output_mode(&device, mode, DeckLinkPlacement::Fit, canvas, rate)
                .map(DisplayMode::fourcc)
        };
        assert_eq!(
            code("", [1920, 1080], FrameRate::Fps50).as_deref(),
            Some("Hp50")
        );
        assert_eq!(
            code("", [3840, 2160], FrameRate::Fps50).as_deref(),
            Some("4k50")
        );
        assert_eq!(
            code("", [1920, 1080], FrameRate::Fps25).as_deref(),
            Some("Hp25")
        );
        assert_eq!(
            code("4k50", [1920, 1080], FrameRate::Fps50).as_deref(),
            Some("4k50")
        );
        assert_eq!(code("Hp60", [1920, 1080], FrameRate::Fps50), None);
        // FB-43: a 3072×1152 LED wall placed top left plays 2160p50.
        let top_left = output_mode(
            &device,
            "",
            DeckLinkPlacement::TopLeft,
            [3072, 1152],
            FrameRate::Fps50,
        );
        assert_eq!(top_left.map(DisplayMode::fourcc).as_deref(), Some("4k50"));
    }

    #[test]
    fn a_frame_is_converted_only_when_the_picture_changed() {
        let (sink, frames) = crossbeam_channel::bounded(2);
        let mut filler = Filler::new(frames);
        let mut bytes = vec![7_u8; 2 * 2 * 4];
        let fill = |filler: &mut Filler, bytes: &mut [u8], index| {
            filler.fill(&mut FrameMut {
                index,
                width: 2,
                height: 2,
                row_bytes: 8,
                format: PixelFormat::Bgra,
                bytes,
            });
        };
        // No picture yet: black.
        fill(&mut filler, &mut bytes, 0);
        assert!(bytes.iter().all(|&b| b == 0));
        let red = TapFrame {
            width: 2,
            height: 2,
            rgba: Arc::new([255, 0, 0, 255].repeat(4)),
        };
        assert!(sink.try_send(red).is_ok());
        fill(&mut filler, &mut bytes, 0);
        assert_eq!(&bytes[..4], &[0, 0, 255, 255]);
        // The same picture again: frame 0 is left as it is.
        bytes.fill(9);
        fill(&mut filler, &mut bytes, 0);
        assert!(bytes.iter().all(|&b| b == 9));
        // Frame 1 never held it.
        fill(&mut filler, &mut bytes, 1);
        assert_eq!(&bytes[..4], &[0, 0, 255, 255]);
    }
}
