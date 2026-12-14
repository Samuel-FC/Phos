//! Screen and window capture (M7-07) with ScreenCaptureKit: one `SCStream`
//! per input, BGRA in sRGB, copied out once on a dispatch queue of its own.
//!
//! A display is found by its UUID, a window by its app's bundle ID and its
//! title (falling back to the app's front window, so a document that was
//! renamed is still found). Large displays are captured scaled down to at
//! most 2560×1440 pixels: enough for any canvas, and a 5K display at 60 fps
//! would otherwise move gigabytes a second.
//!
//! Capturing needs the Screen Recording permission ([`crate::permissions`]).
//!
//! With "Play its sound" (M7-08) the stream also captures sound: the
//! display's, or the window's app's, at 48 kHz in stereo, without ProBS's
//! own. ScreenCaptureKit hands it over as planar floats, which are
//! interleaved for the sink.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, define_class, msg_send};
use objc2_core_graphics::kCGColorSpaceSRGB;
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::kCVPixelFormatType_32BGRA;
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate,
    SCStreamOutput, SCStreamOutputType, SCWindow,
};
use probs_media::audio::{CHANNELS, SAMPLE_RATE};
use probs_media::live::{
    Capture, FrameSink, OpenError, ScreenTarget, Screens, SoundSink, WindowInfo,
};

/// The largest capture, in pixels (larger displays are scaled down).
const MAX_PIXELS: f64 = 2560.0 * 1440.0;
/// How long ScreenCaptureKit gets to answer.
const WAIT: Duration = Duration::from_secs(5);

/// Displays and windows through ScreenCaptureKit.
pub struct ScreenCaptureKit;

/// What can be captured now.
struct Content(Retained<SCShareableContent>);

// SAFETY: SCShareableContent is an immutable snapshot, safe to read from
// any thread.
unsafe impl Send for Content {}

fn shareable() -> Result<Retained<SCShareableContent>, String> {
    let (tx, rx) = sync_channel(1);
    let block = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: ScreenCaptureKit passes a valid object or null for each.
            let result = match unsafe { Retained::retain(content) } {
                Some(content) => Ok(Content(content)),
                // SAFETY: as above.
                None => Err(unsafe { error.as_ref() }.map_or_else(
                    || "screen capture is not available".to_owned(),
                    |e| e.localizedDescription().to_string(),
                )),
            };
            let _ = tx.try_send(result);
        },
    );
    // SAFETY: the handler is called once, on a queue of ScreenCaptureKit's.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, true, &block,
        );
    }
    match rx.recv_timeout(WAIT) {
        Ok(result) => result.map(|c| c.0),
        Err(_) => Err("screen capture did not answer".to_owned()),
    }
}

/// The windows worth offering: normal ones, on screen, with a title.
fn windows(content: &SCShareableContent) -> Vec<(Retained<SCWindow>, WindowInfo)> {
    let own = std::process::id();
    // SAFETY: plain property reads of the snapshot.
    unsafe { content.windows() }
        .iter()
        .filter_map(|window| {
            // SAFETY: as above.
            unsafe {
                if window.windowLayer() != 0 || !window.isOnScreen() {
                    return None;
                }
                let frame = window.frame();
                if frame.size.width < 64.0 || frame.size.height < 64.0 {
                    return None;
                }
                let app = window.owningApplication()?;
                if u32::try_from(app.processID()).ok() == Some(own) {
                    return None;
                }
                let title = window.title().map(|t| t.to_string()).unwrap_or_default();
                if title.trim().is_empty() {
                    return None;
                }
                let info = WindowInfo {
                    app: app.bundleIdentifier().to_string(),
                    app_name: app.applicationName().to_string(),
                    title,
                };
                Some((window, info))
            }
        })
        .collect()
}

impl Screens for ScreenCaptureKit {
    fn windows(&self) -> Result<Vec<WindowInfo>, String> {
        let content = shareable()?;
        let mut list: Vec<WindowInfo> = windows(&content).into_iter().map(|(_, w)| w).collect();
        list.sort_by(|a, b| a.app_name.cmp(&b.app_name).then(a.title.cmp(&b.title)));
        Ok(list)
    }

    fn open(
        &self,
        target: &ScreenTarget,
        cursor: bool,
        sink: FrameSink,
        sound: Option<SoundSink>,
    ) -> Result<Box<dyn Capture>, OpenError> {
        let content = shareable()?;
        let filter = match target {
            ScreenTarget::Display(uuid) => {
                // SAFETY: plain property reads.
                let display = unsafe { content.displays() }
                    .iter()
                    .find(|d| {
                        // SAFETY: as above.
                        let id = unsafe { d.displayID() };
                        crate::displays::display_uuid(id).as_deref() == Some(uuid.as_str())
                    })
                    .ok_or(OpenError::NotConnected)?;
                // SAFETY: a display of the snapshot; nothing excluded.
                unsafe {
                    SCContentFilter::initWithDisplay_excludingWindows(
                        SCContentFilter::alloc(),
                        &display,
                        &NSArray::new(),
                    )
                }
            }
            ScreenTarget::Window { app, title } => {
                let windows = windows(&content);
                let window = windows
                    .iter()
                    .find(|(_, w)| w.app == *app && w.title == *title)
                    .or_else(|| windows.iter().find(|(_, w)| w.app == *app))
                    .map(|(window, _)| window)
                    .ok_or(OpenError::NotConnected)?;
                // SAFETY: a window of the snapshot.
                unsafe {
                    SCContentFilter::initWithDesktopIndependentWindow(
                        SCContentFilter::alloc(),
                        window,
                    )
                }
            }
        };
        // SAFETY: plain property reads of the filter.
        let (rect, scale) = unsafe { (filter.contentRect(), filter.pointPixelScale()) };
        let mut width = rect.size.width * f64::from(scale.max(1.0));
        let mut height = rect.size.height * f64::from(scale.max(1.0));
        let shrink = (MAX_PIXELS / (width * height).max(1.0)).sqrt().min(1.0);
        width = (width * shrink).round().max(2.0);
        height = (height * shrink).round().max(2.0);

        // SAFETY: a new configuration.
        let config = unsafe { SCStreamConfiguration::new() };
        // SAFETY: plain setters with valid values (BGRA is a supported
        // format, sRGB a supported colour space).
        unsafe {
            config.setWidth(width as usize);
            config.setHeight(height as usize);
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            config.setColorSpaceName(kCGColorSpaceSRGB);
            config.setMinimumFrameInterval(CMTime::new(1, 60));
            config.setShowsCursor(cursor);
            config.setQueueDepth(5);
            config.setIgnoreShadowsSingleWindow(true);
            if sound.is_some() {
                config.setCapturesAudio(true);
                config.setSampleRate(SAMPLE_RATE as isize);
                config.setChannelCount(CHANNELS as isize);
                config.setExcludesCurrentProcessAudio(true);
            }
        }
        let alive = Arc::new(AtomicBool::new(true));
        let hears = sound.is_some();
        let output = Output::new(sink, sound);
        let delegate = StreamDelegate::new(Arc::clone(&alive));
        // SAFETY: a filter and configuration made above; the delegate is
        // kept alive in `Stream`.
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(ProtocolObject::from_ref(&*delegate)),
            )
        };
        let queue = DispatchQueue::new("probs.screen", None);
        // SAFETY: an output kept alive in `Stream`, and a serial queue.
        unsafe {
            stream.addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*output),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
        }
        .map_err(|e| e.localizedDescription().to_string())?;
        if hears {
            // SAFETY: as above, for the sound.
            unsafe {
                stream.addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    SCStreamOutputType::Audio,
                    Some(&queue),
                )
            }
            .map_err(|e| e.localizedDescription().to_string())?;
        }
        let (tx, rx) = sync_channel(1);
        let started = RcBlock::new(move |error: *mut NSError| {
            // SAFETY: a valid error or null.
            let error = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string());
            let _ = tx.try_send(error);
        });
        // SAFETY: a configured stream; the handler is called once.
        unsafe { stream.startCaptureWithCompletionHandler(Some(&started)) };
        match rx.recv_timeout(WAIT) {
            Ok(None) => {}
            Ok(Some(error)) => return Err(OpenError::Failed(error)),
            Err(_) => return Err(OpenError::Failed("screen capture did not start".to_owned())),
        }
        Ok(Box::new(Stream {
            stream,
            _output: output,
            _delegate: delegate,
            _queue: queue,
            alive,
        }))
    }
}

struct OutputIvars {
    sink: FrameSink,
    sound: Option<SoundSink>,
    /// The first sound arrived (logged once).
    heard: AtomicBool,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Output does not
    // implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "ProBSScreenOutput"]
    #[ivars = OutputIvars]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(
            &self,
            _stream: &SCStream,
            sample: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind == SCStreamOutputType::Audio {
                if let Some(sound) = &self.ivars().sound
                    && let Some(samples) = interleaved(sample)
                {
                    if !self.ivars().heard.swap(true, Ordering::Relaxed) {
                        tracing::info!(samples = samples.len(), "screen capture sound started");
                    }
                    sound(&samples);
                }
                return;
            }
            if kind != SCStreamOutputType::Screen {
                return;
            }
            // SAFETY: a valid sample buffer for the length of this call.
            // Frames where nothing changed carry no picture.
            let Some(image) = (unsafe { sample.image_buffer() }) else {
                return;
            };
            if let Ok(frame) = crate::video::copy_bgra(&image, 0) {
                (self.ivars().sink)(frame);
            }
        }
    }
);

/// A sound sample buffer's samples, as interleaved stereo (it arrives as
/// one run of floats per channel).
fn interleaved(sample: &CMSampleBuffer) -> Option<Vec<f32>> {
    // SAFETY: a valid sample buffer for the length of this call.
    let (frames, data) = unsafe { (sample.num_samples(), sample.data_buffer()) };
    let frames = usize::try_from(frames).ok().filter(|n| *n > 0)?;
    let data = data?;
    // SAFETY: a valid block buffer.
    let bytes = unsafe { data.data_length() };
    let mut planar = vec![0.0f32; bytes / size_of::<f32>()];
    let channels = planar.len() / frames;
    if channels == 0 {
        return None;
    }
    let destination = std::ptr::NonNull::new(planar.as_mut_ptr().cast())?;
    // SAFETY: `planar` has room for that many bytes.
    let status = unsafe { data.copy_data_bytes(0, planar.len() * size_of::<f32>(), destination) };
    if status != 0 {
        return None;
    }
    let left = &planar[..frames];
    let right = planar.get(frames..frames * 2).unwrap_or(left);
    Some(left.iter().zip(right).flat_map(|(l, r)| [*l, *r]).collect())
}

impl Output {
    fn new(sink: FrameSink, sound: Option<SoundSink>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputIvars {
            sink,
            sound,
            heard: AtomicBool::new(false),
        });
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

struct DelegateIvars {
    alive: Arc<AtomicBool>,
}

define_class!(
    // SAFETY: as for Output.
    #[unsafe(super(NSObject))]
    #[name = "ProBSScreenDelegate"]
    #[ivars = DelegateIvars]
    struct StreamDelegate;

    unsafe impl NSObjectProtocol for StreamDelegate {}

    unsafe impl SCStreamDelegate for StreamDelegate {
        /// The window closed, the display went away, or the permission was
        /// taken back.
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, _error: &NSError) {
            self.ivars().alive.store(false, Ordering::Relaxed);
        }
    }
);

impl StreamDelegate {
    fn new(alive: Arc<AtomicBool>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(DelegateIvars { alive });
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

/// A running capture; dropping it stops the stream.
struct Stream {
    stream: Retained<SCStream>,
    _output: Retained<Output>,
    _delegate: Retained<StreamDelegate>,
    _queue: DispatchRetained<DispatchQueue>,
    alive: Arc<AtomicBool>,
}

// SAFETY: SCStream may be started and stopped from any thread; its output
// only runs on its own queue.
unsafe impl Send for Stream {}

impl Capture for Stream {
    fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: stopping a started stream; no handler needed.
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captures the main display. Needs the Screen Recording permission:
    /// `cargo test -p probs-platform-macos -- --ignored`.
    #[test]
    #[ignore = "needs the Screen Recording permission"]
    fn the_main_display_is_captured() {
        let main = objc2_core_graphics::CGMainDisplayID();
        let Some(uuid) = crate::displays::display_uuid(main) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let sink: FrameSink = Arc::new(move |frame| {
            let _ = tx.try_send(frame);
        });
        // Sound comes too (silence counts: buffers arrive either way).
        let (sound_tx, sound_rx) = std::sync::mpsc::sync_channel(64);
        let sound: SoundSink = Arc::new(move |samples: &[f32]| {
            let _ = sound_tx.try_send(samples.len());
        });
        let capture = ScreenCaptureKit.open(&ScreenTarget::Display(uuid), true, sink, Some(sound));
        assert!(capture.is_ok(), "{:?}", capture.err());
        let frame = rx.recv_timeout(Duration::from_secs(5));
        assert!(frame.is_ok(), "no picture");
        let heard = sound_rx.recv_timeout(Duration::from_secs(5));
        assert!(heard.is_ok_and(|n| n > 0 && n % CHANNELS == 0), "no sound");
        if let Ok(frame) = frame {
            assert!(f64::from(frame.width) * f64::from(frame.height) <= MAX_PIXELS + 4096.0);
            assert_eq!(frame.bgra.len(), (frame.width * frame.height * 4) as usize);
        }
        let windows = ScreenCaptureKit.windows();
        assert!(windows.is_ok(), "{:?}", windows.err());
    }
}
