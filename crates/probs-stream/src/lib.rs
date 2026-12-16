//! Livestreaming (L-03): an RTMP(S) publisher in plain Rust, for a Stream
//! output that sends a screen to YouTube or any RTMP server.
//!
//! The platform crate encodes the picture (H.264) and the sound (AAC). This
//! crate packs them as FLV tags and publishes them through RTMP, or RTMPS
//! (TLS checked against the Mac's trust store). A [`session::Session`]
//! reconnects by itself when the network or the server drops it.

pub mod amf0;
pub mod flv;
pub mod rtmp;
pub mod session;

#[cfg(test)]
mod fake;

pub use flv::StreamInfo;
pub use session::{Packet, Session, Settings, Stats, StreamState};
