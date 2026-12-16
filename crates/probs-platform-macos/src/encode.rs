//! The livestream's encoders (L-03): H.264 on the Mac's hardware encoder
//! (VideoToolbox) and AAC-LC through AudioToolbox.
//!
//! The video encoder takes sRGB RGBA frames (as the render thread reads a
//! screen back), at a constant rate, and hands out AVCC frames: NAL units
//! with 4-byte lengths, a keyframe at least every two seconds, no B-frames,
//! with the SPS and PPS on every keyframe. The sound encoder takes 48 kHz
//! stereo floats and hands out raw AAC frames of 1024 samples.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use crossbeam_channel::Sender;
use objc2_audio_toolbox::{
    AudioConverterDispose, AudioConverterFillComplexBuffer, AudioConverterNew, AudioConverterRef,
    AudioConverterSetProperty, kAudioConverterEncodeBitRate,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioStreamPacketDescription,
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM, kAudioFormatMPEG4AAC,
};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionGetH264ParameterSetAtIndex, kCMTimeInvalid, kCMVideoCodecType_H264,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferPool, CVPixelBufferUnlockBaseAddress,
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVPixelBufferHeightKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionSetProperty,
    kVTCompressionPropertyKey_AllowFrameReordering, kVTCompressionPropertyKey_AverageBitRate,
    kVTCompressionPropertyKey_ColorPrimaries, kVTCompressionPropertyKey_DataRateLimits,
    kVTCompressionPropertyKey_ExpectedFrameRate, kVTCompressionPropertyKey_MaxKeyFrameInterval,
    kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, kVTCompressionPropertyKey_ProfileLevel,
    kVTCompressionPropertyKey_RealTime, kVTCompressionPropertyKey_TransferFunction,
    kVTCompressionPropertyKey_YCbCrMatrix, kVTEncodeFrameOptionKey_ForceKeyFrame,
    kVTProfileLevel_H264_High_AutoLevel,
};

/// A keyframe at least this often (YouTube asks for 2 seconds or less).
const KEYFRAME_SECONDS: f64 = 2.0;

/// One encoded H.264 frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedFrame {
    pub pts_ms: u64,
    pub keyframe: bool,
    /// NAL units, each after its 4-byte length.
    pub avcc: Vec<u8>,
    /// The SPS and PPS, on keyframes.
    pub config: Option<(Vec<u8>, Vec<u8>)>,
}

/// An H.264 encoder on VideoToolbox; frames come out on its channel.
pub struct H264Encoder {
    session: CFRetained<VTCompressionSession>,
    pool: CFRetained<CVPixelBufferPool>,
    /// The channel the output callback sends on (owned here; freed after
    /// the session is invalidated).
    out: *mut Sender<EncodedFrame>,
    width: usize,
    height: usize,
}

// SAFETY: the session and pool are thread-safe CoreFoundation objects, and
// the sender is only read by VideoToolbox's callback while the session
// lives.
unsafe impl Send for H264Encoder {}

impl H264Encoder {
    /// A `width` × `height` encoder at `fps` and `kbps`.
    pub fn new(
        width: u32,
        height: u32,
        fps: f64,
        kbps: u32,
        frames: Sender<EncodedFrame>,
    ) -> Result<Self, String> {
        let (w, h) = (
            i32::try_from(width).map_err(|_| "too wide")?,
            i32::try_from(height).map_err(|_| "too high")?,
        );
        // The pool hands out BGRA buffers of the stream's size.
        let format = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
        let (fw, fh) = (CFNumber::new_i32(w), CFNumber::new_i32(h));
        // SAFETY: CoreVideo's constant keys.
        let keys: [&CFString; 3] = unsafe {
            [
                kCVPixelBufferPixelFormatTypeKey,
                kCVPixelBufferWidthKey,
                kCVPixelBufferHeightKey,
            ]
        };
        let values: [&CFType; 3] = [&format, &fw, &fh];
        let attributes: CFRetained<CFDictionary<CFString, CFType>> =
            CFDictionary::from_slices(&keys, &values);
        let out = Box::into_raw(Box::new(frames));
        let mut session: *mut VTCompressionSession = ptr::null_mut();
        // SAFETY: valid sizes, a valid dictionary, a callback that matches
        // VTCompressionOutputCallback, and `out` alive until `drop`.
        let status = unsafe {
            VTCompressionSession::create(
                None,
                w,
                h,
                kCMVideoCodecType_H264,
                None,
                Some(attributes.as_opaque()),
                None,
                Some(on_frame),
                out.cast(),
                NonNull::from(&mut session),
            )
        };
        let Some(session) = NonNull::new(session).filter(|_| status == 0) else {
            // SAFETY: made by Box::into_raw above, never handed out.
            drop(unsafe { Box::from_raw(out) });
            return Err(format!("the H.264 encoder did not start ({status})"));
        };
        // SAFETY: a session VideoToolbox just created (+1).
        let session = unsafe { CFRetained::from_raw(session) };
        let bytes_per_second = f64::from(kbps) * 1000.0 / 8.0;
        let limits_bytes = CFNumber::new_f64(bytes_per_second * 1.5);
        let limits_seconds = CFNumber::new_f64(1.0);
        let limits =
            objc2_core_foundation::CFArray::from_objects(&[&*limits_bytes, &*limits_seconds]);
        let keyframes = (fps * KEYFRAME_SECONDS).round().max(1.0) as i32;
        let (yes, no) = (CFBoolean::new(true), CFBoolean::new(false));
        let bitrate = CFNumber::new_i32(kbps as i32 * 1000);
        let rate = CFNumber::new_f64(fps);
        let interval = CFNumber::new_i32(keyframes);
        let seconds = CFNumber::new_f64(KEYFRAME_SECONDS);
        // SAFETY: VideoToolbox's and CoreVideo's constant keys and values.
        let properties: [(&CFString, &CFType); 11] = unsafe {
            [
                (kVTCompressionPropertyKey_RealTime, yes.as_ref()),
                (
                    kVTCompressionPropertyKey_ProfileLevel,
                    kVTProfileLevel_H264_High_AutoLevel.as_ref(),
                ),
                (kVTCompressionPropertyKey_AllowFrameReordering, no.as_ref()),
                (kVTCompressionPropertyKey_AverageBitRate, bitrate.as_ref()),
                (
                    kVTCompressionPropertyKey_DataRateLimits,
                    limits.as_opaque().as_ref(),
                ),
                (kVTCompressionPropertyKey_ExpectedFrameRate, rate.as_ref()),
                (
                    kVTCompressionPropertyKey_MaxKeyFrameInterval,
                    interval.as_ref(),
                ),
                (
                    kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration,
                    seconds.as_ref(),
                ),
                (
                    kVTCompressionPropertyKey_ColorPrimaries,
                    kCVImageBufferColorPrimaries_ITU_R_709_2.as_ref(),
                ),
                (
                    kVTCompressionPropertyKey_TransferFunction,
                    kCVImageBufferTransferFunction_ITU_R_709_2.as_ref(),
                ),
                (
                    kVTCompressionPropertyKey_YCbCrMatrix,
                    kCVImageBufferYCbCrMatrix_ITU_R_709_2.as_ref(),
                ),
            ]
        };
        for (key, value) in properties {
            // SAFETY: a valid session, key and value of the documented type.
            let status = unsafe { VTSessionSetProperty(&session, key, Some(value)) };
            if status != 0 {
                tracing::debug!(key = %key, status, "H.264 encoder property not taken");
            }
        }
        // SAFETY: a valid session.
        unsafe { session.prepare_to_encode_frames() };
        // SAFETY: a valid session; the pool lives as long as it.
        let Some(pool) = (unsafe { session.pixel_buffer_pool() }) else {
            // SAFETY: as in `drop`: the session stops, then `out` can go.
            unsafe {
                session.invalidate();
                drop(Box::from_raw(out));
            }
            return Err("the H.264 encoder has no picture buffers".to_owned());
        };
        Ok(Self {
            session,
            pool,
            out,
            width: width as usize,
            height: height as usize,
        })
    }

    /// Encodes one frame (sRGB RGBA rows of the encoder's size) shown at
    /// `pts_ms`; `keyframe` asks for one now.
    pub fn encode(&mut self, rgba: &[u8], pts_ms: u64, keyframe: bool) -> Result<(), String> {
        if rgba.len() < self.width * self.height * 4 {
            return Err("a frame of the wrong size".to_owned());
        }
        let mut buffer: *mut CVPixelBuffer = ptr::null_mut();
        // SAFETY: a valid pool; the buffer comes back retained (+1).
        let status = unsafe {
            CVPixelBufferPool::create_pixel_buffer(None, &self.pool, NonNull::from(&mut buffer))
        };
        let Some(buffer) = NonNull::new(buffer).filter(|_| status == 0) else {
            return Err(format!("no picture buffer ({status})"));
        };
        // SAFETY: created above (+1).
        let buffer = unsafe { CFRetained::from_raw(buffer) };
        fill_bgra(&buffer, rgba, self.width, self.height)?;
        let force = CFBoolean::new(true);
        // SAFETY: VideoToolbox's constant key.
        let key: [&CFString; 1] = [unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }];
        let value: [&CFType; 1] = [force.as_ref()];
        let options: CFRetained<CFDictionary<CFString, CFType>> =
            CFDictionary::from_slices(&key, &value);
        // SAFETY: plain value constructors.
        let (pts, duration) = unsafe { (CMTime::new(pts_ms as i64, 1000), kCMTimeInvalid) };
        // SAFETY: a valid session and pixel buffer; the options dictionary
        // has the documented types.
        let status = unsafe {
            self.session.encode_frame(
                &buffer,
                pts,
                duration,
                keyframe.then(|| options.as_opaque()),
                ptr::null_mut(),
                ptr::null_mut::<VTEncodeInfoFlags>(),
            )
        };
        if status != 0 {
            return Err(format!("the H.264 encoder refused a frame ({status})"));
        }
        Ok(())
    }
}

impl Drop for H264Encoder {
    fn drop(&mut self) {
        // SAFETY: a valid session: finish what is in flight, then stop it,
        // after which the callback no longer runs and `out` can go.
        unsafe {
            self.session.complete_frames(kCMTimeInvalid);
            self.session.invalidate();
            drop(Box::from_raw(self.out));
        }
    }
}

/// Copies RGBA rows into a BGRA pixel buffer.
fn fill_bgra(
    buffer: &CVPixelBuffer,
    rgba: &[u8],
    width: usize,
    height: usize,
) -> Result<(), String> {
    let flags = CVPixelBufferLockFlags(0);
    // SAFETY: locking a valid pixel buffer; unlocked below.
    if unsafe { CVPixelBufferLockBaseAddress(buffer, flags) } != 0 {
        return Err("cannot write a picture buffer".to_owned());
    }
    let stride = CVPixelBufferGetBytesPerRow(buffer);
    let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
    let fits = CVPixelBufferGetWidth(buffer) >= width
        && CVPixelBufferGetHeight(buffer) >= height
        && stride >= width * 4;
    if !base.is_null() && fits {
        for (y, row) in rgba.chunks_exact(width * 4).take(height).enumerate() {
            // SAFETY: the buffer is locked and holds `height` rows of
            // `stride` bytes, each at least `width * 4` long.
            let line = unsafe { std::slice::from_raw_parts_mut(base.add(y * stride), width * 4) };
            for (out, px) in line
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<4>().0)
            {
                out.copy_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
    }
    // SAFETY: balanced with the lock above.
    unsafe { CVPixelBufferUnlockBaseAddress(buffer, flags) };
    if base.is_null() || !fits {
        return Err("a picture buffer has an unexpected layout".to_owned());
    }
    Ok(())
}

/// VideoToolbox's output callback: one encoded frame.
unsafe extern "C-unwind" fn on_frame(
    out: *mut c_void,
    _source: *mut c_void,
    status: i32,
    _flags: VTEncodeInfoFlags,
    sample: *mut CMSampleBuffer,
) {
    if status != 0 || out.is_null() || sample.is_null() {
        return;
    }
    // SAFETY: `out` is the encoder's sender, alive while the session is,
    // and `sample` a valid sample buffer for the length of the call.
    let (out, sample) = unsafe { (&*out.cast::<Sender<EncodedFrame>>(), &*sample) };
    // SAFETY: a valid sample buffer.
    let Some(block) = (unsafe { sample.data_buffer() }) else {
        return;
    };
    // SAFETY: a valid block buffer.
    let length = unsafe { block.data_length() };
    let mut avcc = vec![0u8; length];
    let Some(target) = NonNull::new(avcc.as_mut_ptr().cast::<c_void>()) else {
        return;
    };
    // SAFETY: `avcc` holds `length` bytes.
    if unsafe { block.copy_data_bytes(0, length, target) } != 0 {
        return;
    }
    let keyframe = is_keyframe(&avcc);
    // SAFETY: a valid sample buffer.
    let pts = unsafe { sample.presentation_time_stamp() };
    let pts_ms = if pts.timescale > 0 {
        (pts.value.max(0) as u64 * 1000) / pts.timescale as u64
    } else {
        0
    };
    let config = if keyframe {
        // SAFETY: a valid sample buffer.
        unsafe { sample.format_description() }.and_then(|d| parameter_sets(&d))
    } else {
        None
    };
    let _ = out.send(EncodedFrame {
        pts_ms,
        keyframe,
        avcc,
        config,
    });
}

/// Whether AVCC data holds an IDR slice (NAL type 5).
fn is_keyframe(avcc: &[u8]) -> bool {
    let mut at = 0;
    while at + 4 < avcc.len() {
        let len = u32::from_be_bytes([avcc[at], avcc[at + 1], avcc[at + 2], avcc[at + 3]]) as usize;
        if avcc[at + 4] & 0x1F == 5 {
            return true;
        }
        at += 4 + len;
    }
    false
}

/// The SPS and PPS of an H.264 format description.
fn parameter_sets(description: &CMFormatDescription) -> Option<(Vec<u8>, Vec<u8>)> {
    let set = |index| {
        let (mut data, mut size) = (ptr::null::<u8>(), 0usize);
        // SAFETY: a valid format description; the pointer it returns lives
        // as long as the description, and is copied at once.
        let status = unsafe {
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                description,
                index,
                &mut data,
                &mut size,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        (status == 0 && !data.is_null())
            // SAFETY: `size` bytes at `data`, per the call above.
            .then(|| unsafe { std::slice::from_raw_parts(data, size) }.to_vec())
    };
    Some((set(0)?, set(1)?))
}

/// Frames of sound per AAC frame.
pub const AAC_FRAME: usize = 1024;

/// An AAC-LC encoder for 48 kHz stereo.
pub struct AacEncoder {
    converter: AudioConverterRef,
    pending: Vec<f32>,
    out: Vec<u8>,
}

// SAFETY: the converter is used from one thread at a time (`&mut self`).
unsafe impl Send for AacEncoder {}

/// The sound handed to the converter in one call.
struct Input {
    data: *const f32,
    frames: u32,
}

/// "No more input for now" (any status but 0 makes the converter wait).
const NO_DATA: i32 = 0x6E6F_6474;

unsafe extern "C-unwind" fn give_input(
    _converter: AudioConverterRef,
    packets: NonNull<u32>,
    data: NonNull<AudioBufferList>,
    _descriptions: *mut *mut AudioStreamPacketDescription,
    input: *mut c_void,
) -> i32 {
    // SAFETY: `input` is the `Input` passed to FillComplexBuffer, and the
    // pointers are the converter's, valid during the call.
    unsafe {
        let input = &mut *input.cast::<Input>();
        let list = data.as_ptr();
        if input.frames == 0 {
            *packets.as_ptr() = 0;
            return NO_DATA;
        }
        (*list).mNumberBuffers = 1;
        (*list).mBuffers[0] = AudioBuffer {
            mNumberChannels: 2,
            mDataByteSize: input.frames * 8,
            mData: input.data.cast_mut().cast(),
        };
        *packets.as_ptr() = input.frames;
        input.frames = 0;
    }
    0
}

impl AacEncoder {
    pub fn new(kbps: u32) -> Result<Self, String> {
        let source = AudioStreamBasicDescription {
            mSampleRate: 48_000.0,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 8,
            mFramesPerPacket: 1,
            mBytesPerFrame: 8,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        let target = AudioStreamBasicDescription {
            mSampleRate: 48_000.0,
            mFormatID: kAudioFormatMPEG4AAC,
            // kMPEG4Object_AAC_LC
            mFormatFlags: 2,
            mBytesPerPacket: 0,
            mFramesPerPacket: AAC_FRAME as u32,
            mBytesPerFrame: 0,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        let mut converter: AudioConverterRef = ptr::null_mut();
        // SAFETY: valid descriptions and an out pointer.
        let status = unsafe {
            AudioConverterNew(
                NonNull::from(&source),
                NonNull::from(&target),
                NonNull::from(&mut converter),
            )
        };
        if status != 0 || converter.is_null() {
            return Err(format!("the AAC encoder did not start ({status})"));
        }
        let mut rate: u32 = kbps.clamp(64, 320) * 1000;
        // SAFETY: a valid converter and a u32 property.
        unsafe {
            AudioConverterSetProperty(
                converter,
                kAudioConverterEncodeBitRate,
                4,
                NonNull::from(&mut rate).cast(),
            );
        }
        Ok(Self {
            converter,
            pending: Vec::new(),
            out: vec![0; 8192],
        })
    }

    /// Takes 48 kHz stereo samples (interleaved) and returns the AAC frames
    /// they complete.
    pub fn encode(&mut self, samples: &[f32]) -> Vec<Vec<u8>> {
        self.pending.extend_from_slice(samples);
        let mut frames = Vec::new();
        while self.pending.len() >= AAC_FRAME * 2 {
            let mut input = Input {
                data: self.pending.as_ptr(),
                frames: AAC_FRAME as u32,
            };
            let mut list = AudioBufferList {
                mNumberBuffers: 1,
                mBuffers: [AudioBuffer {
                    mNumberChannels: 2,
                    mDataByteSize: self.out.len() as u32,
                    mData: self.out.as_mut_ptr().cast(),
                }],
            };
            let mut packets: u32 = 1;
            let mut description = AudioStreamPacketDescription {
                mStartOffset: 0,
                mVariableFramesInPacket: 0,
                mDataByteSize: 0,
            };
            // SAFETY: a valid converter, an input that outlives the call,
            // and an output buffer of `out.len()` bytes for one packet.
            let status = unsafe {
                AudioConverterFillComplexBuffer(
                    self.converter,
                    Some(give_input),
                    (&raw mut input).cast(),
                    NonNull::from(&mut packets),
                    NonNull::from(&mut list),
                    &mut description,
                )
            };
            self.pending.drain(..AAC_FRAME * 2);
            if (status == 0 || status == NO_DATA) && packets > 0 {
                let size = (list.mBuffers[0].mDataByteSize as usize).min(self.out.len());
                frames.push(self.out[..size].to_vec());
            }
        }
        frames
    }
}

impl Drop for AacEncoder {
    fn drop(&mut self) {
        // SAFETY: a converter made in `new`, disposed once.
        unsafe { AudioConverterDispose(self.converter) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn video_comes_out_as_h264_with_keyframes() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut encoder = match H264Encoder::new(320, 180, 30.0, 1000, tx) {
            Ok(e) => e,
            Err(why) => {
                eprintln!("skipped: {why}");
                return;
            }
        };
        let mut frame = vec![0u8; 320 * 180 * 4];
        for i in 0..70u64 {
            for (n, px) in frame.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px.copy_from_slice(&[(n as u64 + i * 3) as u8, 128, (i * 5) as u8, 255]);
            }
            encoder.encode(&frame, i * 33, i == 40).expect("encodes");
        }
        drop(encoder);
        let frames: Vec<EncodedFrame> =
            std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(2)).ok()).collect();
        assert!(frames.len() >= 60, "{} frames", frames.len());
        let first = &frames[0];
        assert!(first.keyframe, "starts with a keyframe");
        let (sps, pps) = first.config.clone().expect("the SPS and PPS");
        assert_eq!((sps[0] & 0x1F, pps[0] & 0x1F), (7, 8));
        assert!(
            frames.iter().any(|f| f.pts_ms == 1320 && f.keyframe),
            "a keyframe on request"
        );
        assert!(
            frames.windows(2).all(|w| w[0].pts_ms < w[1].pts_ms),
            "in order"
        );
        assert!(
            frames
                .iter()
                .filter(|f| !f.keyframe)
                .all(|f| f.config.is_none())
        );
    }

    #[test]
    fn sound_comes_out_as_aac_frames() {
        let mut encoder = AacEncoder::new(128).expect("an AAC encoder");
        // One second of a 440 Hz tone in pieces of 10 ms.
        let mut frames = Vec::new();
        for chunk in 0..100 {
            let samples: Vec<f32> = (0..480)
                .flat_map(|i| {
                    let t = (chunk * 480 + i) as f32 / 48_000.0;
                    let s = (t * 440.0 * std::f32::consts::TAU).sin() * 0.5;
                    [s, s]
                })
                .collect();
            frames.extend(encoder.encode(&samples));
        }
        // 46 frames of 1024 in a second, less the encoder's start.
        assert!((40..=47).contains(&frames.len()), "{} frames", frames.len());
        assert!(frames.iter().all(|f| !f.is_empty() && f.len() < 2048));
    }
}
