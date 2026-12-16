//! What the app gives the API besides the engine (M6): this Mac's song and
//! Bible libraries, and pictures of what the screens show (M6-03).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use probs_api::{ApiHost, ImageFormat, SongListing};
use probs_bible::Bibles;
use probs_core::bible::{BibleLibrary, Translation};
use probs_core::ids::{ScreenId, SlideId, SourceId};
use probs_lyrics::Library;
use probs_render::thread::{RenderMessage, Thumbnail};

/// The render thread, once the window has opened it.
pub(crate) type RenderSlot = Arc<Mutex<Option<Sender<RenderMessage>>>>;

/// The slides a remote asked a picture of, and when (FB-47): the media
/// thread decodes their images for a while after.
pub(crate) type WantedSlides = Arc<Mutex<HashMap<(SourceId, SlideId), Instant>>>;

/// How long a slide's images stay decoded after its picture was asked for.
pub(crate) const WANTED_SLIDE_KEEP: Duration = Duration::from_secs(30);

/// How long a picture may take; the render thread answers within a frame
/// or two.
const THUMBNAIL_WAIT: Duration = Duration::from_secs(2);
const JPEG_QUALITY: u8 = 80;

#[derive(Debug)]
pub(crate) struct AppHost {
    pub songs: Option<Arc<Library>>,
    pub bibles: Option<Arc<Bibles>>,
    pub render: RenderSlot,
    pub slides: WantedSlides,
}

impl ApiHost for AppHost {
    fn songs(&self, query: &str, limit: usize) -> Result<Vec<SongListing>, String> {
        let Some(library) = &self.songs else {
            return Err("the song library could not be opened".into());
        };
        Ok(library
            .search(query, limit)?
            .into_iter()
            .map(|s| SongListing {
                id: s.id,
                title: s.title,
                authors: s.authors,
            })
            .collect())
    }

    fn bibles(&self) -> Result<Vec<Translation>, String> {
        match &self.bibles {
            Some(bibles) => bibles.translations(),
            None => Ok(Vec::new()),
        }
    }

    fn thumbnail(&self, screen: ScreenId, width: u32, format: ImageFormat) -> Option<Vec<u8>> {
        let render = self
            .render
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let (reply, answer) = crossbeam_channel::bounded(1);
        render
            .send(RenderMessage::Thumbnail {
                screen,
                width,
                reply,
            })
            .ok()?;
        let thumbnail = answer.recv_timeout(THUMBNAIL_WAIT).ok()??;
        encode(&thumbnail, format)
    }

    fn slide_thumbnail(
        &self,
        slideshow: SourceId,
        slide: SlideId,
        width: u32,
        format: ImageFormat,
    ) -> Option<Vec<u8>> {
        let render = self
            .render
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        self.slides
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((slideshow, slide), Instant::now());
        let (reply, answer) = crossbeam_channel::bounded(1);
        render
            .send(RenderMessage::SlideThumbnail {
                source: slideshow,
                slide,
                width,
                reply,
            })
            .ok()?;
        let wait = probs_render::thread::SLIDE_IMAGE_WAIT + THUMBNAIL_WAIT;
        let thumbnail = answer.recv_timeout(wait).ok()??;
        encode(&thumbnail, format)
    }
}

/// The picture as JPEG or PNG, without the alpha channel (programs are
/// opaque).
fn encode(thumbnail: &Thumbnail, format: ImageFormat) -> Option<Vec<u8>> {
    let rgb: Vec<u8> = thumbnail
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, _]| [*r, *g, *b])
        .collect();
    let mut out = Vec::new();
    match format {
        ImageFormat::Jpeg => {
            let width = u16::try_from(thumbnail.width).ok()?;
            let height = u16::try_from(thumbnail.height).ok()?;
            jpeg_encoder::Encoder::new(&mut out, JPEG_QUALITY)
                .encode(&rgb, width, height, jpeg_encoder::ColorType::Rgb)
                .ok()?;
        }
        ImageFormat::Png => {
            let mut encoder = png::Encoder::new(&mut out, thumbnail.width, thumbnail.height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().ok()?.write_image_data(&rgb).ok()?;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_encode_as_jpeg_and_png() {
        let thumbnail = Thumbnail {
            width: 32,
            height: 18,
            rgba: [255, 0, 0, 255].repeat(32 * 18),
        };
        let jpeg = encode(&thumbnail, ImageFormat::Jpeg).unwrap_or_default();
        assert_eq!(jpeg.get(..3), Some(&[0xFF, 0xD8, 0xFF][..]));
        let png = encode(&thumbnail, ImageFormat::Png).unwrap_or_default();
        assert_eq!(png.get(1..4), Some(&b"PNG"[..]));
    }
}
