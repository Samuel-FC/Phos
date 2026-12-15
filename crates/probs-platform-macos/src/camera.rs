//! Cameras and capture cards (M7-06) with AVFoundation: an
//! `AVCaptureSession` per input, its pictures converted to BGRA by
//! AVFoundation and copied out once on a dispatch queue of its own.
//!
//! Cameras are found by their unique ID, or on another Mac by their name.
//! A picture size and rate can be chosen from what the device offers; the
//! standard broadcast rates (25, 29.97, 50 …) inside a device's ranges are
//! offered too, since webcams often list only their highest rate.
//!
//! Capturing needs the Camera permission ([`crate::permissions`]).

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, define_class, msg_send};
use objc2_av_foundation::{
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceDiscoverySession, AVCaptureDeviceFormat,
    AVCaptureDeviceInput, AVCaptureDevicePosition, AVCaptureDeviceTypeBuiltInWideAngleCamera,
    AVCaptureDeviceTypeExternal, AVCaptureOutput, AVCaptureSession, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::kCVPixelFormatType_32BGRA;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use probs_media::live::{CameraDevice, Cameras, Capture, CaptureMode, FrameSink, OpenError};

use dispatch2::{DispatchQueue, DispatchRetained};
use std::panic::AssertUnwindSafe;

/// The rates offered when a device's range includes them.
const STANDARD_RATES: [f64; 8] = [
    60.0,
    60000.0 / 1001.0,
    50.0,
    30.0,
    30000.0 / 1001.0,
    25.0,
    24.0,
    24000.0 / 1001.0,
];

/// Cameras and capture cards through AVFoundation.
pub struct AvCameras;

impl Cameras for AvCameras {
    fn list(&self) -> Vec<CameraDevice> {
        devices()
            .iter()
            .map(|device| CameraDevice {
                // SAFETY: plain property reads of a device.
                uid: unsafe { device.uniqueID() }.to_string(),
                // SAFETY: as above.
                name: unsafe { device.localizedName() }.to_string(),
                modes: modes(device),
            })
            .collect()
    }

    fn open(
        &self,
        uid: &str,
        name: &str,
        mode: Option<CaptureMode>,
        sink: FrameSink,
    ) -> Result<Box<dyn Capture>, OpenError> {
        let device = find(uid, name).ok_or(OpenError::NotConnected)?;
        // SAFETY: a connected video device; this opens it for capture.
        let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }
            .map_err(|e| e.localizedDescription().to_string())?;
        // SAFETY: plain object creation.
        let (session, output) =
            unsafe { (AVCaptureSession::new(), AVCaptureVideoDataOutput::new()) };
        let key = NSString::from_str("PixelFormatType");
        let format = NSNumber::numberWithUnsignedInt(kCVPixelFormatType_32BGRA);
        let settings: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[&*key], &[format.as_ref()]);
        let delegate = Delegate::new(sink);
        let queue = DispatchQueue::new("probs.camera", None);
        // SAFETY: settings asking for BGRA (kCVPixelBufferPixelFormatTypeKey
        // is "PixelFormatType"); a serial queue that outlives the output
        // (kept in `Camera`), and a delegate kept alive there too.
        unsafe {
            output.setVideoSettings(Some(&settings));
            output.setAlwaysDiscardsLateVideoFrames(true);
            output.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*delegate)),
                Some(&queue),
            );
        }
        // AVFoundation reports some mistakes (a rate a device refuses) by
        // throwing: catch them, so a camera can never take ProBS down.
        let started = objc2::exception::catch(AssertUnwindSafe(|| {
            // SAFETY: configuring a session that is not running yet.
            unsafe {
                session.beginConfiguration();
                let ok = session.canAddInput(&input) && session.canAddOutput(&output);
                if ok {
                    session.addInput(&input);
                    session.addOutput(&output);
                }
                session.commitConfiguration();
                if !ok {
                    return Err("the camera cannot be used".to_owned());
                }
            }
            // On macOS a format set on the device wins over the session's
            // preset if the device is still locked when the session starts.
            let locked = match mode {
                Some(mode) => apply_mode(&device, mode)?,
                None => false,
            };
            // SAFETY: a configured session; this blocks until it runs (the
            // caller is a background thread).
            unsafe { session.startRunning() };
            if locked {
                // SAFETY: balanced with the lock in apply_mode.
                unsafe { device.unlockForConfiguration() };
            }
            Ok(())
        }));
        match started {
            Ok(result) => result?,
            Err(exception) => {
                return Err(OpenError::Failed(exception.map_or_else(
                    || "the camera refused its settings".to_owned(),
                    |e| e.to_string(),
                )));
            }
        }
        Ok(Box::new(Camera {
            session,
            output,
            device,
            _delegate: delegate,
            _queue: queue,
        }))
    }
}

/// The video devices: built-in, USB and capture cards (also virtual
/// cameras such as NDI Virtual Input or OBS's).
fn devices() -> Vec<Retained<AVCaptureDevice>> {
    // SAFETY: constants of AVFoundation.
    let (types, video) = unsafe {
        (
            NSArray::from_slice(&[
                AVCaptureDeviceTypeBuiltInWideAngleCamera,
                AVCaptureDeviceTypeExternal,
            ]),
            AVMediaTypeVideo,
        )
    };
    // SAFETY: known device types and the video media type.
    let session = unsafe {
        AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
            &types,
            video,
            AVCaptureDevicePosition::Unspecified,
        )
    };
    // SAFETY: a plain property read.
    unsafe { session.devices() }.iter().collect()
}

fn find(uid: &str, name: &str) -> Option<Retained<AVCaptureDevice>> {
    // SAFETY: plain property reads.
    let named = |d: &AVCaptureDevice| unsafe { (d.uniqueID(), d.localizedName()) };
    let list = devices();
    let by_uid = list.iter().find(|d| named(d).0.to_string() == uid);
    let by_name = || {
        (!name.is_empty())
            .then(|| list.iter().find(|d| named(d).1.to_string() == name))
            .flatten()
    };
    by_uid.or_else(by_name).cloned()
}

fn dimensions(format: &AVCaptureDeviceFormat) -> Option<(u32, u32)> {
    // SAFETY: a video format's description is a video format description.
    let dims = unsafe { CMVideoFormatDescriptionGetDimensions(&format.formatDescription()) };
    Some((
        u32::try_from(dims.width).ok()?,
        u32::try_from(dims.height).ok()?,
    ))
}

/// What a device offers, largest and fastest first.
fn modes(device: &AVCaptureDevice) -> Vec<CaptureMode> {
    let mut modes: Vec<CaptureMode> = Vec::new();
    // SAFETY: plain property reads.
    for format in unsafe { device.formats() }.iter() {
        let Some((width, height)) = dimensions(&format) else {
            continue;
        };
        // SAFETY: as above.
        for range in unsafe { format.videoSupportedFrameRateRanges() }.iter() {
            // SAFETY: as above.
            let (min, max) = unsafe { (range.minFrameRate(), range.maxFrameRate()) };
            let mut rates: Vec<f64> = STANDARD_RATES
                .into_iter()
                .filter(|r| *r >= min - 0.01 && *r <= max + 0.01)
                .collect();
            if !rates.iter().any(|r| (r - max).abs() < 0.01) {
                rates.push(max);
            }
            for fps in rates {
                let fps = fps as f32;
                let known = modes
                    .iter()
                    .any(|m| m.width == width && m.height == height && (m.fps - fps).abs() < 0.01);
                if !known && fps > 0.0 {
                    modes.push(CaptureMode { width, height, fps });
                }
            }
        }
    }
    modes.sort_by(|a, b| {
        (u64::from(b.width) * u64::from(b.height))
            .cmp(&(u64::from(a.width) * u64::from(a.height)))
            .then(b.fps.total_cmp(&a.fps))
    });
    modes
}

/// Locks the device and sets the format and rate of `mode`. Returns false
/// (and leaves the device as it is) when the device no longer offers it.
fn apply_mode(device: &AVCaptureDevice, mode: CaptureMode) -> Result<bool, String> {
    let want = f64::from(mode.fps);
    let mut chosen = None;
    // SAFETY: plain property reads.
    'formats: for format in unsafe { device.formats() }.iter() {
        if dimensions(&format) != Some((mode.width, mode.height)) {
            continue;
        }
        // SAFETY: as above.
        for range in unsafe { format.videoSupportedFrameRateRanges() }.iter() {
            // SAFETY: as above.
            let (min, max) = unsafe { (range.minFrameRate(), range.maxFrameRate()) };
            if want >= min - 0.01 && want <= max + 0.01 {
                let duration = if (want - max).abs() < 0.01 {
                    // SAFETY: as above; exactly the device's own rate.
                    unsafe { range.minFrameDuration() }
                } else {
                    frame_duration(want)
                };
                chosen = Some((format.clone(), duration));
                break 'formats;
            }
        }
    }
    let Some((format, duration)) = chosen else {
        return Ok(false);
    };
    // SAFETY: locking a device for configuration; unlocked by the caller.
    unsafe { device.lockForConfiguration() }.map_err(|e| e.localizedDescription().to_string())?;
    // SAFETY: a format of this device and a rate inside its range.
    unsafe {
        device.setActiveFormat(&format);
        device.setActiveVideoMinFrameDuration(duration);
        device.setActiveVideoMaxFrameDuration(duration);
    }
    Ok(true)
}

/// One frame at `fps`: NTSC rates (29.97 …) are n × 1000/1001.
fn frame_duration(fps: f64) -> CMTime {
    let ntsc = fps * 1001.0 / 1000.0;
    let fractional = (fps - fps.round()).abs() > 0.001;
    // SAFETY: CMTimeMake with a positive timescale.
    unsafe {
        if fractional && (ntsc - ntsc.round()).abs() < 0.01 {
            CMTime::new(1001, (ntsc.round() * 1000.0) as i32)
        } else {
            CMTime::new(1, fps.round().max(1.0) as i32)
        }
    }
}

struct Ivars {
    sink: FrameSink,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Delegate does
    // not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "ProBSCameraDelegate"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Delegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            // SAFETY: a valid sample buffer for the length of this call.
            let Some(image) = (unsafe { sample.image_buffer() }) else {
                return;
            };
            if let Ok(frame) = crate::video::copy_bgra(&image, 0) {
                (self.ivars().sink)(frame);
            }
        }
    }
);

impl Delegate {
    fn new(sink: FrameSink) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { sink });
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

/// A running camera; dropping it stops the session.
struct Camera {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    device: Retained<AVCaptureDevice>,
    _delegate: Retained<Delegate>,
    _queue: DispatchRetained<DispatchQueue>,
}

// SAFETY: AVCaptureSession and AVCaptureDevice are thread-safe for what is
// done with them here (start, stop, reading `connected` and `running`); the
// delegate only runs on its own queue.
unsafe impl Send for Camera {}

impl Capture for Camera {
    fn alive(&self) -> bool {
        // SAFETY: plain property reads.
        unsafe { self.device.isConnected() && self.session.isRunning() }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        // SAFETY: stopping a session (it blocks until stopped) and letting go
        // of the delegate (a nil delegate needs no queue).
        unsafe {
            self.session.stopRunning();
            self.output.setSampleBufferDelegate_queue(None, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntsc_rates_are_exact() {
        // SAFETY: plain struct reads.
        let d = frame_duration(30000.0 / 1001.0);
        assert_eq!((d.value, d.timescale), (1001, 30000));
        let d = frame_duration(25.0);
        assert_eq!((d.value, d.timescale), (1, 25));
        let d = frame_duration(59.94);
        assert_eq!((d.value, d.timescale), (1001, 60000));
    }

    /// Opens the first camera and waits for a picture. Needs a camera and
    /// the Camera permission: `cargo test -p probs-platform-macos -- --ignored`.
    #[test]
    #[ignore = "needs a camera and the Camera permission"]
    fn a_camera_delivers_pictures() {
        let Some(camera) = AvCameras.list().into_iter().next() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let sink: FrameSink = std::sync::Arc::new(move |frame| {
            let _ = tx.try_send(frame);
        });
        let mode = camera.modes.iter().find(|m| m.width == 1280).copied();
        let capture = AvCameras.open(&camera.uid, &camera.name, mode, sink);
        assert!(capture.is_ok(), "{:?}", capture.err());
        let frame = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert!(frame.is_ok(), "no picture from {}", camera.name);
        if let (Ok(frame), Some(mode)) = (frame, mode) {
            assert_eq!((frame.width, frame.height), (mode.width, mode.height));
            assert_eq!(frame.bgra.len(), (frame.width * frame.height * 4) as usize);
        }
        assert!(capture.is_ok_and(|c| c.alive()));
    }

    /// Lists the cameras without opening any (no permission needed).
    #[test]
    fn cameras_are_listed() {
        for camera in AvCameras.list() {
            assert!(!camera.uid.is_empty());
            for pair in camera.modes.windows(2) {
                let area = |m: &CaptureMode| u64::from(m.width) * u64::from(m.height);
                assert!(area(&pair[0]) >= area(&pair[1]));
            }
        }
    }
}
