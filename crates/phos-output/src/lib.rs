//! Output sinks: where a rendered canvas goes.
//!
//! Defines the `OutputSink` trait and its implementations for fullscreen
//! displays, DeckLink ports (via `phos-decklink-sys`) and NDI senders (via
//! `phos-ndi-sys`). Placeholder screens have no sink and are only shown in the UI
//! monitors.
//!
//! Design: `docs/ARCHITECTURE.md` §8.
