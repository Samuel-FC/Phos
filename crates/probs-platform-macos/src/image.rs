//! Image decoding with ImageIO (M2-05): HEIC, JPEG, PNG, TIFF, WebP, PSD
//! (flattened) and everything else macOS can open. EXIF orientation is
//! applied, colour is converted to sRGB, and huge images are scaled down to
//! the GPU texture limit.

use std::ffi::c_void;
use std::os::darwin::fs::MetadataExt as _;
use std::path::Path;
use std::sync::Arc;

use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_image_io::{
    CGImageSource, CGImageSourceStatus, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceShouldCacheImmediately,
    kCGImageSourceThumbnailMaxPixelSize,
};
use probs_media::{DecodeError, DecodedImage, ImageDecoder};

/// Larger images are scaled down to this many pixels on their long side.
pub const MAX_SIDE: u32 = 8192;

/// `SF_DATALESS` from `<sys/stat.h>`: the file's contents are in the cloud.
const SF_DATALESS: u32 = 0x4000_0000;

/// The ImageIO decoder.
#[derive(Clone, Copy, Debug, Default)]
pub struct ImageIo;

impl ImageDecoder for ImageIo {
    fn decode(&self, path: &Path) -> Result<DecodedImage, DecodeError> {
        decode(path, MAX_SIDE)
    }

    fn is_online_only(&self, path: &Path) -> bool {
        is_dataless(path)
    }

    /// A small decode (ImageIO scales JPEG and HEIC while decoding) is
    /// enough for the proportions.
    fn shape(&self, path: &Path) -> Option<[u32; 2]> {
        decode(path, 512).ok().map(|d| [d.width, d.height])
    }
}

/// Whether the file is a Dropbox/iCloud placeholder (reading it downloads it).
pub fn is_dataless(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
}

/// Decodes the first image in the file to sRGB RGBA with straight alpha.
pub fn decode(path: &Path, max_side: u32) -> Result<DecodedImage, DecodeError> {
    let url = CFURL::from_file_path(path)
        .ok_or_else(|| DecodeError::Unreadable("not a file path".into()))?;
    // SAFETY: a valid URL and no options.
    let source = unsafe { CGImageSource::with_url(&url, None) }
        .ok_or_else(|| DecodeError::Unreadable("cannot open the file".into()))?;
    // SAFETY: index 0 of a valid source.
    let status = unsafe { source.status_at_index(0) };
    if status == CGImageSourceStatus::StatusIncomplete
        || status == CGImageSourceStatus::StatusReadingHeader
    {
        return Err(DecodeError::Incomplete);
    }
    if status != CGImageSourceStatus::StatusComplete {
        return Err(DecodeError::Unreadable(format!(
            "not an image macOS can read (status {})",
            status.0
        )));
    }

    // A "thumbnail" as large as the image (or MAX_SIDE) applies the EXIF
    // orientation and never scales up.
    let yes: &CFType = CFBoolean::new(true);
    let side = CFNumber::new_i32(i32::try_from(max_side).unwrap_or(i32::MAX));
    // SAFETY: the keys are ImageIO's own constant strings.
    let keys: [&CFString; 4] = unsafe {
        [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceShouldCacheImmediately,
            kCGImageSourceThumbnailMaxPixelSize,
        ]
    };
    let values: [&CFType; 4] = [yes, yes, yes, &side];
    let options: CFRetained<CFDictionary<CFString, CFType>> =
        CFDictionary::from_slices(&keys, &values);
    // SAFETY: index 0 of a valid source, options with the documented types.
    let image = unsafe { source.thumbnail_at_index(0, Some(options.as_ref())) }
        .ok_or_else(|| DecodeError::Unreadable("the image could not be decoded".into()))?;
    draw_rgba(&image)
}

/// Draws a CGImage into an sRGB RGBA bitmap and un-premultiplies it.
fn draw_rgba(image: &CGImage) -> Result<DecodedImage, DecodeError> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    if width == 0 || height == 0 {
        return Err(DecodeError::Unreadable("the image is empty".into()));
    }
    let (w, h) = (
        u32::try_from(width).map_err(|_| DecodeError::Unreadable("too large".into()))?,
        u32::try_from(height).map_err(|_| DecodeError::Unreadable("too large".into()))?,
    );
    let mut rgba = vec![0u8; width * height * 4];
    // SAFETY: the constant colour space name.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
        .ok_or_else(|| DecodeError::Unreadable("no sRGB colour space".into()))?;
    let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
    {
        // SAFETY: `rgba` holds width × height × 4 bytes and outlives the
        // context, which is dropped at the end of this block.
        let context: CFRetained<CGContext> = unsafe {
            CGBitmapContextCreate(
                rgba.as_mut_ptr().cast::<c_void>(),
                width,
                height,
                8,
                width * 4,
                Some(&space),
                info,
            )
        }
        .ok_or_else(|| DecodeError::Unreadable("cannot allocate the bitmap".into()))?;
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: width as f64,
                height: height as f64,
            },
        };
        CGContext::draw_image(Some(&context), rect, Some(image));
    }
    unpremultiply(&mut rgba);
    Ok(DecodedImage {
        width: w,
        height: h,
        rgba: Arc::new(rgba),
    })
}

fn unpremultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a == 0 || a == 255 {
            continue;
        }
        for c in &mut px[..3] {
            *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("probs-imageio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    /// A 4×2 PNG: left half red, right half half-transparent blue.
    fn write_png(path: &Path) {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, 4, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let row = [
                [255, 0, 0, 255],
                [255, 0, 0, 255],
                [0, 0, 255, 128],
                [0, 0, 255, 128],
            ];
            let data: Vec<u8> = [row, row].iter().flatten().flatten().copied().collect();
            writer.write_image_data(&data).unwrap();
        }
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn decodes_png_jpeg_and_heic_with_straight_alpha() {
        let png_path = temp("test.png");
        write_png(&png_path);
        let image = decode(&png_path, MAX_SIDE).unwrap();
        assert_eq!((image.width, image.height), (4, 2));
        assert_eq!(&image.rgba[0..4], &[255, 0, 0, 255]);
        let blue = &image.rgba[12..16];
        assert!(blue[2] >= 250 && blue[3].abs_diff(128) <= 1, "{blue:?}");

        // JPEG and HEIC through `sips`, which ships with macOS.
        for format in ["jpeg", "heic"] {
            let out = temp(&format!("test.{format}"));
            let ok = std::process::Command::new("sips")
                .args(["-s", "format", format])
                .arg(&png_path)
                .arg("--out")
                .arg(&out)
                .output()
                .is_ok_and(|o| o.status.success());
            if !ok {
                eprintln!("skipped {format}: sips could not write it");
                continue;
            }
            let image = decode(&out, MAX_SIDE).unwrap();
            assert_eq!((image.width, image.height), (4, 2), "{format}");
            assert_eq!(image.rgba[3], 255, "{format}");
        }
    }

    #[test]
    fn reports_foreign_files() {
        // (ImageIO draws a truncated file as far as it goes and calls it
        // complete; probs-media checks completeness before decoding.)
        let text = temp("notes.png");
        std::fs::write(&text, b"just some text, not an image").unwrap();
        assert!(matches!(
            decode(&text, MAX_SIDE),
            Err(DecodeError::Unreadable(_))
        ));
        let png_path = temp("plain.png");
        write_png(&png_path);
        assert!(!is_dataless(&png_path));
    }

    #[test]
    fn scales_huge_images_down() {
        let png_path = temp("small.png");
        write_png(&png_path);
        let image = decode(&png_path, 2).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
    }
}
