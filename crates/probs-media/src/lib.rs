//! Media sources: images, video, slideshows, cameras, DeckLink/NDI input and
//! screen capture.
//!
//! Media is always referenced by path and never cached or copied. Image sources
//! watch their parent directory so files replaced by Dropbox reload live, keeping
//! the last good frame while a new file is still being written. One decoder per
//! source is shared by every placement, so the same video stays in sync across
//! screens.
//!
//! - [`images`]: decoding through a platform [`ImageDecoder`] and live reload
//!   (M2-05).
//! - [`slides`]: the images of slideshow folders, listed again as files come
//!   and go (M2-12).
//! - [`video`]: one player per video source, following its playhead through
//!   a platform [`VideoOpener`] (M2-06).
//!
//! Design: `docs/ARCHITECTURE.md` §7.

pub mod audio;
pub mod images;
pub mod slides;
pub mod video;

pub use audio::{AudioChunk, AudioInfo, AudioOpener, AudioPlayer, AudioReader, Bus};
pub use images::{DecodeError, DecodedImage, ImageDecoder, ImageLoader, MediaStatus, MediaUpdate};
pub use slides::{Listing, SlideFolders};
pub use video::{
    Playhead, VideoEvent, VideoFrame, VideoInfo, VideoOpener, VideoPlayer, VideoReader,
};
