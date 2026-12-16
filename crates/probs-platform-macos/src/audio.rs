//! Sound on macOS (M2-13): AVFoundation decodes the sound of a video or an
//! audio file into 48 kHz stereo floats, and CoreAudio (through cpal) plays
//! a [`Bus`] on an output device.
//!
//! An output stream asks for 48 kHz, so CoreAudio sets the device to it if
//! it can (as a DAW does); the mix needs no resampling.

use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;

use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use objc2::AnyThread as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{AVAssetReader, AVAssetReaderTrackOutput, AVMediaTypeAudio, AVURLAsset};
use objc2_core_media::{CMTime, CMTimeRange, kCMTimePositiveInfinity};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use probs_media::audio::{
    AudioChunk, AudioInfo, AudioOpener, AudioReader, Bus, CHANNELS, LiveVoice, Resampler,
    SAMPLE_RATE,
};

/// `kAudioFormatLinearPCM` ('lpcm').
const LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");

/// Opens the sound of media files with AVFoundation.
pub struct AvAudio;

struct AvAudioReader {
    output: Retained<AVAssetReaderTrackOutput>,
    // Keeps reading while the output is used.
    _reader: Retained<AVAssetReader>,
    info: AudioInfo,
}

impl AudioOpener for AvAudio {
    fn open(&self, path: &Path, start_ms: u64) -> Result<Option<Box<dyn AudioReader>>, String> {
        let path_str = path.to_str().ok_or("the path is not valid UTF-8")?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        // SAFETY: a file URL and no options.
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        // SAFETY: AVMediaTypeAudio is a constant of AVFoundation.
        let audio = unsafe { AVMediaTypeAudio }.ok_or("AVMediaTypeAudio is missing")?;
        // SAFETY: a local file asset; the synchronous track list is fine on
        // a background thread.
        #[allow(deprecated)]
        let tracks = unsafe { asset.tracksWithMediaType(audio) };
        let Some(track) = tracks.firstObject() else {
            if !path.exists() {
                return Err("the file is missing".to_owned());
            }
            return Ok(None);
        };
        // SAFETY: a plain property read of a loaded asset.
        let duration = unsafe { asset.duration().seconds() };
        let info = AudioInfo {
            duration_ms: if duration.is_finite() && duration > 0.0 {
                (duration * 1000.0) as u64
            } else {
                0
            },
        };

        // SAFETY: the asset is a valid AVAsset.
        let reader = unsafe { AVAssetReader::assetReaderWithAsset_error(&asset) }
            .map_err(|e| e.localizedDescription().to_string())?;
        let keys = [
            "AVFormatIDKey",
            "AVSampleRateKey",
            "AVNumberOfChannelsKey",
            "AVLinearPCMBitDepthKey",
            "AVLinearPCMIsFloatKey",
            "AVLinearPCMIsBigEndianKey",
            "AVLinearPCMIsNonInterleaved",
        ]
        .map(NSString::from_str);
        let values = [
            NSNumber::numberWithUnsignedInt(LINEAR_PCM),
            NSNumber::numberWithDouble(f64::from(SAMPLE_RATE)),
            NSNumber::numberWithUnsignedInt(CHANNELS as u32),
            NSNumber::numberWithUnsignedInt(32),
            NSNumber::numberWithBool(true),
            NSNumber::numberWithBool(false),
            NSNumber::numberWithBool(false),
        ];
        let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
        let value_refs: Vec<&AnyObject> = values.iter().map(|v| v.as_ref()).collect();
        let settings: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&key_refs, &value_refs);
        // SAFETY: the track belongs to the reader's asset; the settings ask
        // for interleaved 32-bit float PCM at 48 kHz in stereo.
        let output = unsafe {
            AVAssetReaderTrackOutput::initWithTrack_outputSettings(
                AVAssetReaderTrackOutput::alloc(),
                &track,
                Some(&settings),
            )
        };
        // SAFETY: configuring the output and reader before reading starts.
        unsafe {
            output.setAlwaysCopiesSampleData(false);
            reader.addOutput(&output);
            if start_ms > 0 {
                reader.setTimeRange(CMTimeRange {
                    start: CMTime::with_seconds(start_ms as f64 / 1000.0, 48_000),
                    duration: kCMTimePositiveInfinity,
                });
            }
            if !reader.startReading() {
                let why = reader.error().map_or_else(
                    || "cannot read the file".to_owned(),
                    |e| e.localizedDescription().to_string(),
                );
                return Err(why);
            }
        }
        Ok(Some(Box::new(AvAudioReader {
            output,
            _reader: reader,
            info,
        })))
    }
}

impl AudioReader for AvAudioReader {
    fn info(&self) -> AudioInfo {
        self.info
    }

    fn next_chunk(&mut self) -> Option<AudioChunk> {
        loop {
            // SAFETY: the reader is reading and owns this output.
            let sample = unsafe { self.output.copyNextSampleBuffer() }?;
            // SAFETY: a valid sample buffer from the reader.
            let (pts, data) = unsafe { (sample.presentation_time_stamp(), sample.data_buffer()) };
            let Some(data) = data else { continue };
            // SAFETY: a valid block buffer.
            let bytes = unsafe { data.data_length() };
            let mut samples = vec![0.0f32; bytes / size_of::<f32>()];
            if samples.is_empty() {
                continue;
            }
            let Some(destination) = NonNull::new(samples.as_mut_ptr().cast()) else {
                continue;
            };
            // SAFETY: `samples` has room for `bytes` bytes (rounded down to
            // whole floats, which is all the buffer holds).
            let status =
                unsafe { data.copy_data_bytes(0, samples.len() * size_of::<f32>(), destination) };
            if status != 0 {
                continue;
            }
            // SAFETY: CMTimeGetSeconds on a valid time.
            let seconds = unsafe { pts.seconds() };
            let pts_ms = if seconds.is_finite() && seconds > 0.0 {
                (seconds * 1000.0).round() as u64
            } else {
                0
            };
            return Some(AudioChunk { pts_ms, samples });
        }
    }
}

/// A sound device of this Mac.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioDevice {
    /// CoreAudio's stable identifier (survives replugging and restarts).
    pub uid: String,
    pub name: String,
    /// Its channels (an input's: up to 64 on a Dante Virtual Soundcard).
    pub channels: u16,
}

/// The sound output devices connected now.
pub fn output_devices() -> Vec<AudioDevice> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|device| {
            let uid = device.id().ok()?.to_string();
            let name = device
                .description()
                .map_or_else(|_| device.to_string(), |d| d.name().to_owned());
            let channels = device.default_output_config().map_or(2, |c| c.channels());
            Some(AudioDevice {
                uid,
                name,
                channels,
            })
        })
        .collect()
}

/// The sound inputs connected now: microphones, the sound of capture cards
/// and cameras (M7-08), and multi-channel inputs such as Dante Virtual
/// Soundcard (FB-41).
pub fn input_devices() -> Vec<AudioDevice> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|device| {
            let uid = device.id().ok()?.to_string();
            let name = device
                .description()
                .map_or_else(|_| device.to_string(), |d| d.name().to_owned());
            let channels = input_config(&device).map_or(0, |(channels, _)| channels);
            Some(AudioDevice {
                uid,
                name,
                channels,
            })
        })
        .collect()
}

/// The channels and rate an input records at: every channel it has (a
/// device with several streams counts them all), at its own rate.
fn input_config(device: &cpal::Device) -> Option<(u16, u32)> {
    let default = device.default_input_config().ok()?;
    let rate = default.sample_rate();
    let most = device
        .supported_input_configs()
        .ok()
        .into_iter()
        .flatten()
        .filter(|c| c.min_sample_rate() <= rate && rate <= c.max_sample_rate())
        .map(|c| c.channels())
        .max()
        .unwrap_or(0);
    Some((most.max(default.channels()).max(1), rate))
}

/// Sound recorded from an input; dropping it stops recording.
pub struct InputStream {
    _stream: cpal::Stream,
}

/// Records the input `uid` into `voice`, as 48 kHz stereo (its first two
/// channels), while the voice plays somewhere. Needs the Microphone
/// permission.
pub fn record(uid: &str, voice: Arc<LiveVoice>) -> Result<InputStream, String> {
    let mut resampler = Resampler::new();
    record_with(uid, move |data, channels, rate| {
        if voice.wanted() {
            voice.push(resampler.interleaved(data, channels, rate));
        }
    })
}

/// Records every channel of the input `uid`: `sink` gets the interleaved
/// samples, the channel count and the rate, on CoreAudio's realtime thread
/// (it must not wait). Needs the Microphone permission.
pub fn record_with(
    uid: &str,
    mut sink: impl FnMut(&[f32], usize, u32) + Send + 'static,
) -> Result<InputStream, String> {
    let host = cpal::default_host();
    let id: cpal::DeviceId = uid.parse().map_err(|_| "unknown device".to_owned())?;
    let device = host
        .device_by_id(&id)
        .ok_or("the sound input is not connected")?;
    let (channels, rate) = input_config(&device).ok_or("the sound input has no usable format")?;
    let config = cpal::StreamConfig {
        channels,
        sample_rate: rate,
        buffer_size: cpal::BufferSize::Default,
    };
    let name = uid.to_owned();
    let stream = device
        .build_input_stream::<f32, _, _>(
            config,
            move |data, _| sink(data, usize::from(channels), rate),
            move |error| tracing::warn!(device = %name, %error, "sound input"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(InputStream { _stream: stream })
}

/// A bus playing on a device; dropping it stops the sound.
pub struct AudioStream {
    _stream: cpal::Stream,
}

/// Plays `bus` on the device `uid` (see [`output_devices`]).
pub fn play(uid: &str, bus: Arc<Bus>) -> Result<AudioStream, String> {
    let host = cpal::default_host();
    let id: cpal::DeviceId = uid.parse().map_err(|_| "unknown device".to_owned())?;
    let device = host
        .device_by_id(&id)
        .ok_or("the device is not connected")?;
    let default = device.default_output_config().map_err(|e| e.to_string())?;
    let channels = default.channels().clamp(1, CHANNELS as u16);
    let config = cpal::StreamConfig {
        channels,
        sample_rate: SAMPLE_RATE,
        buffer_size: cpal::BufferSize::Default,
    };
    let name = uid.to_owned();
    let stream = device
        .build_output_stream::<f32, _, _>(
            config,
            move |data, _| bus.fill(data, usize::from(channels)),
            move |error| tracing::warn!(device = %name, %error, "audio output"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(AudioStream { _stream: stream })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs ffmpeg to make the test file; skipped without it.
    #[test]
    fn decodes_48k_stereo_and_opens_at_a_time_and_lists_devices() {
        let dir = std::env::temp_dir().join(format!("probs-audio-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("tone.m4a");
        let made = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("sine=frequency=440:sample_rate=44100:duration=3")
            .args(["-ac", "1", "-c:a", "aac"])
            .arg(&file)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("skipped: ffmpeg is not available");
            return;
        }
        let mut reader = AvAudio.open(&file, 0).expect("opens").expect("has sound");
        assert!(
            reader.info().duration_ms.abs_diff(3000) < 100,
            "{:?}",
            reader.info()
        );
        let mut total = 0;
        let mut peak = 0.0f32;
        while let Some(chunk) = reader.next_chunk() {
            total += chunk.samples.len();
            peak = chunk.samples.iter().fold(peak, |p, s| p.max(s.abs()));
        }
        // Three seconds at 48 kHz, two channels (resampled and upmixed).
        let seconds = total as f32 / (SAMPLE_RATE as f32 * CHANNELS as f32);
        assert!((seconds - 3.0).abs() < 0.1, "{seconds} s");
        assert!(peak > 0.1 && peak <= 1.01, "peak {peak}");

        let mut later = AvAudio
            .open(&file, 2000)
            .expect("opens")
            .expect("has sound");
        let first = later.next_chunk().expect("sound");
        assert!(
            first.pts_ms.abs_diff(2000) < 50,
            "starts at {}",
            first.pts_ms
        );

        let silent = dir.join("silent.txt");
        std::fs::write(&silent, b"not media").expect("write");
        assert!(
            AvAudio.open(&silent, 0).is_err()
                || AvAudio.open(&silent, 0).is_ok_and(|r| r.is_none())
        );
        assert!(AvAudio.open(&dir.join("gone.m4a"), 0).is_err());
        let _ = std::fs::remove_dir_all(&dir);

        // Every Mac lists at least one output (or none on a headless CI).
        for device in output_devices() {
            assert!(!device.uid.is_empty() && !device.name.is_empty());
        }
    }
}
