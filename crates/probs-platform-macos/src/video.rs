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
use probs_media::video::{Turn, VideoFrame, VideoInfo, VideoOpener, VideoReader};

/// Opens video files with AVFoundation.
pub struct AvFoundation;

struct AvReader {
    output: Retained<AVAssetReaderTrackOutput>,
    reader: Retained<AVAssetReader>,
    info: VideoInfo,
    /// The track's rotation (FB-48): frames are turned upright.
    turn: Turn,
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
        let (size, fps, duration, transform) = unsafe {
            (
                track.naturalSize(),
                track.nominalFrameRate(),
                asset.duration().seconds(),
                track.preferredTransform(),
            )
        };
        // Phones store portrait video as landscape frames with a rotation
        // to show them by (FB-48).
        let turn = Turn::from_matrix(transform.a, transform.b, transform.c, transform.d);
        let (width, height) = turn.size(size.width.max(1.0) as u32, size.height.max(1.0) as u32);
        let info = VideoInfo {
            width,
            height,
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
            turn,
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
            return Ok(Some(self.turn.frame(copy_bgra(&image, pts_ms)?)));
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

    /// FB-48: a phone's portrait video is stored as a landscape frame with
    /// a quarter turn to show it by; it opens upright.
    #[test]
    fn a_portrait_phone_video_opens_upright() {
        let dir = std::env::temp_dir().join(format!("probs-portrait-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (landscape, path) = (dir.join("landscape.mp4"), dir.join("portrait.mp4"));
        // Stored 64 × 36, red left and blue right, with a quarter turn right
        // to show it by (as a phone writes it; the copy keeps the frames):
        // upright it is 36 × 64, red on top.
        let ffmpeg = |args: &[&str], out: &Path| {
            Command::new("ffmpeg")
                .args(["-loglevel", "error", "-y"])
                .args(args)
                .arg(out)
                .status()
                .is_ok_and(|s| s.success())
        };
        let made = ffmpeg(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=32x36:r=10:d=1,pad=64:36:0:0:blue",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ],
            &landscape,
        ) && ffmpeg(
            &[
                "-display_rotation",
                "-90",
                "-i",
                landscape.to_str().unwrap_or_default(),
                "-c",
                "copy",
            ],
            &path,
        );
        if !made {
            eprintln!("ffmpeg not installed or too old: skipped");
            return;
        }
        let mut reader = AvFoundation.open(&path, 0).expect("opens");
        let info = reader.info();
        assert_eq!((info.width, info.height), (36, 64));
        let frame = reader.next_frame().expect("decodes").expect("a frame");
        assert_eq!((frame.width, frame.height), (36, 64));
        let at = |x: usize, y: usize| {
            let i = (y * 36 + x) * 4;
            (frame.bgra[i + 2], frame.bgra[i])
        };
        let (r, b) = at(18, 10);
        assert!(r > 200 && b < 60, "red on top: {:?}", (r, b));
        let (r, b) = at(18, 54);
        assert!(b > 200 && r < 60, "blue below: {:?}", (r, b));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
