//! Video decoding with AVFoundation (M2-06, ADR-005): `AVAssetReader` reads
//! the first video track and VideoToolbox decodes it in hardware into sRGB
//! BGRA frames (it applies the file's colour matrix and range).
//!
//! The frames are copied out of their pixel buffers once. Importing the
//! IOSurfaces into wgpu without a copy is a later optimisation
//! (ARCHITECTURE §6).

use std::path::Path;
use std::sync::Arc;

use objc2::AnyThread as _;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVMediaTypeVideo, AVURLAsset,
};
use objc2_core_media::{CMTime, CMTimeRange, kCMTimePositiveInfinity};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use probs_media::video::{VideoFrame, VideoInfo, VideoOpener, VideoReader};

/// Opens video files with AVFoundation.
pub struct AvFoundation;

struct AvReader {
    output: Retained<AVAssetReaderTrackOutput>,
    reader: Retained<AVAssetReader>,
    info: VideoInfo,
}

impl VideoOpener for AvFoundation {
    fn open(&self, path: &Path, start_ms: u64) -> Result<Box<dyn VideoReader>, String> {
        let path_str = path.to_str().ok_or("the path is not valid UTF-8")?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        // SAFETY: a file URL and no options.
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        // SAFETY: AVMediaTypeVideo is a constant of AVFoundation.
        let video = unsafe { AVMediaTypeVideo }.ok_or("AVMediaTypeVideo is missing")?;
        // SAFETY: a local file asset; the synchronous track list is fine on
        // a background thread.
        #[allow(deprecated)]
        let tracks = unsafe { asset.tracksWithMediaType(video) };
        let track = tracks.firstObject().ok_or("the file has no video track")?;
        // SAFETY: plain property reads of a loaded asset and track.
        let (size, fps, duration) = unsafe {
            (
                track.naturalSize(),
                track.nominalFrameRate(),
                asset.duration().seconds(),
            )
        };
        let info = VideoInfo {
            width: size.width.max(1.0) as u32,
            height: size.height.max(1.0) as u32,
            duration_ms: if duration.is_finite() && duration > 0.0 {
                (duration * 1000.0) as u64
            } else {
                0
            },
            fps,
        };

        // SAFETY: the asset is a valid AVAsset.
        let reader = unsafe { AVAssetReader::assetReaderWithAsset_error(&asset) }
            .map_err(|e| e.localizedDescription().to_string())?;
        let key = NSString::from_str("PixelFormatType");
        let format = NSNumber::numberWithUnsignedInt(kCVPixelFormatType_32BGRA);
        let settings: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[&*key], &[format.as_ref()]);
        // SAFETY: the track belongs to the reader's asset; the settings ask
        // for decoded BGRA pixel buffers.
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
                    start: CMTime::with_seconds(start_ms as f64 / 1000.0, 600),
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
        Ok(Box::new(AvReader {
            output,
            reader,
            info,
        }))
    }
}

impl VideoReader for AvReader {
    fn info(&self) -> VideoInfo {
        self.info
    }

    fn next_frame(&mut self) -> Result<Option<VideoFrame>, String> {
        loop {
            // SAFETY: the reader is reading and owns this output.
            let Some(sample) = (unsafe { self.output.copyNextSampleBuffer() }) else {
                // SAFETY: a plain status read.
                return if unsafe { self.reader.status() } == AVAssetReaderStatus::Failed {
                    // SAFETY: as above.
                    Err(unsafe { self.reader.error() }.map_or_else(
                        || "decoding failed".to_owned(),
                        |e| e.localizedDescription().to_string(),
                    ))
                } else {
                    Ok(None)
                };
            };
            // SAFETY: a valid sample buffer from the reader.
            let (pts, image) = unsafe { (sample.presentation_time_stamp(), sample.image_buffer()) };
            // Some samples carry no picture (e.g. markers): skip them.
            let Some(image) = image else { continue };
            // SAFETY: CMTimeGetSeconds on a valid time.
            let seconds = unsafe { pts.seconds() };
            let pts_ms = if seconds.is_finite() && seconds > 0.0 {
                (seconds * 1000.0).round() as u64
            } else {
                0
            };
            return Ok(Some(copy_bgra(&image, pts_ms)?));
        }
    }
}

/// Copies a BGRA pixel buffer into tightly packed rows.
pub(crate) fn copy_bgra(
    image: &objc2_core_video::CVPixelBuffer,
    pts_ms: u64,
) -> Result<VideoFrame, String> {
    let flags = CVPixelBufferLockFlags::ReadOnly;
    // SAFETY: locking a valid pixel buffer for reading; unlocked below.
    if unsafe { CVPixelBufferLockBaseAddress(image, flags) } != 0 {
        return Err("cannot read a decoded frame".to_owned());
    }
    let width = CVPixelBufferGetWidth(image);
    let height = CVPixelBufferGetHeight(image);
    let stride = CVPixelBufferGetBytesPerRow(image);
    let base = CVPixelBufferGetBaseAddress(image).cast::<u8>();
    let row = width * 4;
    let mut bgra = Vec::with_capacity(row * height);
    if !base.is_null() && stride >= row {
        for y in 0..height {
            // SAFETY: the buffer is locked, holds `height` rows of `stride`
            // bytes, and each row has at least `row` bytes.
            let line = unsafe { std::slice::from_raw_parts(base.add(y * stride), row) };
            bgra.extend_from_slice(line);
        }
    }
    // SAFETY: balanced with the lock above.
    unsafe { CVPixelBufferUnlockBaseAddress(image, flags) };
    if bgra.len() != row * height {
        return Err("a decoded frame has an unexpected layout".to_owned());
    }
    Ok(VideoFrame {
        pts_ms,
        width: width as u32,
        height: height as u32,
        bgra: Arc::new(bgra),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A 2 s, 10 fps, 64×36 test clip: red for 1 s, then blue. Made with
    /// ffmpeg; `None` (the test is skipped) where ffmpeg is not installed.
    fn clip(dir: &Path) -> Option<std::path::PathBuf> {
        let path = dir.join("clip.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x36:r=10:d=1",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x36:r=10:d=1",
                "-filter_complex",
                "[0][1]concat=n=2:v=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .status()
            .ok()?;
        status.success().then_some(path)
    }

    #[test]
    fn decodes_frames_and_opens_at_a_time() {
        let dir = std::env::temp_dir().join(format!("probs-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let Some(path) = clip(&dir) else {
            eprintln!("ffmpeg not installed: skipped");
            return;
        };
        let mut reader = AvFoundation.open(&path, 0).expect("opens");
        let info = reader.info();
        assert_eq!((info.width, info.height), (64, 36));
        assert!((1900..=2100).contains(&info.duration_ms), "{info:?}");
        let first = reader.next_frame().expect("decodes").expect("a frame");
        assert_eq!(first.pts_ms, 0);
        assert_eq!(first.bgra.len(), 64 * 36 * 4);
        let [b, g, r, a] = [0, 1, 2, 3].map(|i| first.bgra[(18 * 64 + 32) * 4 + i]);
        assert!(
            r > 200 && g < 60 && b < 60 && a == 255,
            "red: {:?}",
            (r, g, b)
        );
        let mut frames = 1;
        while reader.next_frame().expect("decodes").is_some() {
            frames += 1;
        }
        assert_eq!(frames, 20);

        // Opened at 1.5 s: the first frames are blue (at or before 1.5 s).
        let mut reader = AvFoundation.open(&path, 1500).expect("opens");
        let frame = reader.next_frame().expect("decodes").expect("a frame");
        assert!(
            frame.pts_ms >= 1000 && frame.pts_ms <= 1500,
            "{}",
            frame.pts_ms
        );
        let [b, _, r, _] = [0, 1, 2, 3].map(|i| frame.bgra[(18 * 64 + 32) * 4 + i]);
        assert!(b > 200 && r < 60, "blue: {:?}", (r, b));
        assert!(AvFoundation.open(&dir.join("missing.mp4"), 0).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
