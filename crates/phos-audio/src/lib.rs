//! Audio graph: media audio routed per screen.
//!
//! Sources (video audio tracks and background audio) feed one bus per screen with
//! gain and mute. A bus goes to a CoreAudio device and/or is embedded in the
//! screen's DeckLink or NDI output. The real-time thread never allocates or
//! locks. The node-and-edge graph leaves room for a full mixer later.
//!
//! Design: `docs/ARCHITECTURE.md` §9.
