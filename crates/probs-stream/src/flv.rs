//! The bodies of RTMP's audio, video and metadata messages: FLV tags
//! without their tag header. Video is H.264 in AVCC form (NAL units with
//! 4-byte lengths, as VideoToolbox writes them); sound is AAC-LC.

use crate::amf0::Amf;

/// What a stream carries, for its metadata.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub video_kbps: u32,
    pub audio_kbps: u32,
    pub sample_rate: u32,
    pub channels: u8,
}

/// `@setDataFrame onMetaData`: the stream's size, rate and codecs.
pub fn metadata(info: &StreamInfo) -> Vec<u8> {
    let mut out = Vec::new();
    Amf::str("@setDataFrame").encode(&mut out);
    Amf::str("onMetaData").encode(&mut out);
    Amf::EcmaArray(vec![
        ("width".into(), Amf::Number(f64::from(info.width))),
        ("height".into(), Amf::Number(f64::from(info.height))),
        ("framerate".into(), Amf::Number(info.fps)),
        ("videocodecid".into(), Amf::Number(7.0)),
        (
            "videodatarate".into(),
            Amf::Number(f64::from(info.video_kbps)),
        ),
        ("audiocodecid".into(), Amf::Number(10.0)),
        (
            "audiodatarate".into(),
            Amf::Number(f64::from(info.audio_kbps)),
        ),
        (
            "audiosamplerate".into(),
            Amf::Number(f64::from(info.sample_rate)),
        ),
        ("audiosamplesize".into(), Amf::Number(16.0)),
        (
            "audiochannels".into(),
            Amf::Number(f64::from(info.channels)),
        ),
        ("stereo".into(), Amf::Bool(info.channels == 2)),
        ("encoder".into(), Amf::str("ProBS")),
    ])
    .encode(&mut out);
    out
}

/// The H.264 decoder configuration (AVC sequence header) from the stream's
/// SPS and PPS. Sent before the first frame, and again after reconnecting.
pub fn video_config(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut out = vec![0x17, 0x00, 0, 0, 0];
    // AVCDecoderConfigurationRecord: version, profile, compatibility,
    // level, 4-byte NAL lengths, one SPS, one PPS.
    let profile = |i: usize| sps.get(i).copied().unwrap_or(0);
    out.extend_from_slice(&[1, profile(1), profile(2), profile(3), 0xFF, 0xE1]);
    out.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    out.extend_from_slice(pps);
    out
}

/// One H.264 frame: AVCC NAL units; `cts_ms` is the presentation time
/// after the decode time (0 without B-frames).
pub fn video_frame(keyframe: bool, cts_ms: i32, avcc: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(avcc.len() + 5);
    out.push(if keyframe { 0x17 } else { 0x27 });
    out.push(0x01);
    out.extend_from_slice(&cts_ms.to_be_bytes()[1..]);
    out.extend_from_slice(avcc);
    out
}

/// The AAC decoder configuration (AudioSpecificConfig): sent before the
/// first sound, and again after reconnecting.
pub fn audio_config(config: &[u8]) -> Vec<u8> {
    let mut out = vec![0xAF, 0x00];
    out.extend_from_slice(config);
    out
}

/// One raw AAC frame (1024 samples per channel).
pub fn audio_frame(aac: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(aac.len() + 2);
    out.extend_from_slice(&[0xAF, 0x01]);
    out.extend_from_slice(aac);
    out
}

/// The AudioSpecificConfig of AAC-LC at `rate` with `channels`.
pub fn aac_lc_config(rate: u32, channels: u8) -> [u8; 2] {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let index = RATES.iter().position(|r| *r == rate).unwrap_or(3) as u16;
    // Object type 2 (LC): 5 bits, rate index: 4 bits, channels: 4 bits.
    let bits = (2u16 << 11) | (index << 7) | (u16::from(channels & 0x0F) << 3);
    bits.to_be_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_laid_out_as_flv_wants() {
        // AAC-LC, 48 kHz, stereo: the bytes every encoder writes.
        assert_eq!(aac_lc_config(48000, 2), [0x11, 0x90]);
        assert_eq!(aac_lc_config(44100, 2), [0x12, 0x10]);
        assert_eq!(audio_config(&[0x11, 0x90]), [0xAF, 0x00, 0x11, 0x90]);
        assert_eq!(audio_frame(&[1, 2]), [0xAF, 0x01, 1, 2]);
        let sps = [0x67, 0x64, 0x00, 0x28, 0xAC];
        let pps = [0x68, 0xEE, 0x3C, 0x80];
        let config = video_config(&sps, &pps);
        assert_eq!(
            &config[..11],
            [0x17, 0, 0, 0, 0, 1, 0x64, 0x00, 0x28, 0xFF, 0xE1]
        );
        assert_eq!(&config[11..13], [0, 5]);
        assert_eq!(&config[18..21], [1, 0, 4]);
        assert_eq!(video_frame(false, 40, &[9]), [0x27, 1, 0, 0, 40, 9]);
        assert_eq!(video_frame(true, 0, &[])[0], 0x17);
        let meta = Amf::decode_all(&metadata(&StreamInfo {
            width: 1920,
            height: 1080,
            fps: 30.0,
            video_kbps: 6000,
            audio_kbps: 160,
            sample_rate: 48000,
            channels: 2,
        }))
        .expect("amf");
        assert_eq!(meta[1].as_str(), Some("onMetaData"));
        assert_eq!(meta[2].get("width").and_then(Amf::as_number), Some(1920.0));
    }
}
