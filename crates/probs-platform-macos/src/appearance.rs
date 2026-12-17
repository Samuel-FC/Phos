//! The Mac's own look for the UI (ADR-030): SF Symbols drawn by AppKit, the
//! accent colour picked in System Settings, and where the system fonts are.
//!
//! Nothing here is bundled: the symbols and fonts come from the running
//! macOS, which keeps them within Apple's terms.

use std::ffi::c_void;
use std::path::Path;

use objc2_app_kit::{NSColor, NSColorSpace, NSImage, NSImageSymbolConfiguration};
use objc2_core_foundation::{CFRetained, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::NSString;

/// SF Pro, the system's UI font: a variable font with weight and optical
/// size axes.
pub const SYSTEM_FONT: &str = "/System/Library/Fonts/SFNS.ttf";
/// SF Mono, for numbers and timecodes.
pub const SYSTEM_MONO_FONT: &str = "/System/Library/Fonts/SFNSMono.ttf";

/// The system fonts' files, when this Mac has them.
pub fn system_fonts() -> Option<(Vec<u8>, Vec<u8>)> {
    let read = |path: &str| std::fs::read(Path::new(path)).ok();
    Some((read(SYSTEM_FONT)?, read(SYSTEM_MONO_FONT)?))
}

/// A symbol as a white picture whose alpha is the symbol: tint it to colour.
pub struct SymbolImage {
    pub width: u32,
    pub height: u32,
    /// Unpremultiplied RGBA, `width × height × 4` bytes.
    pub rgba: Vec<u8>,
}

/// Draws the SF Symbol `name` at `point_size` points, `weight` as AppKit's
/// font weight (−1 thin … 0 regular … 1 black), at `pixels_per_point`
/// pixels a point. `None` when this macOS has no such symbol.
pub fn symbol(
    name: &str,
    point_size: f64,
    weight: f64,
    pixels_per_point: f64,
) -> Option<SymbolImage> {
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        None,
    )?;
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(
        point_size as CGFloat,
        weight as CGFloat,
    );
    let image = image.imageWithSymbolConfiguration(&config)?;
    let size = image.size();
    let width = (size.width * pixels_per_point).ceil().max(1.0) as usize;
    let height = (size.height * pixels_per_point).ceil().max(1.0) as usize;
    let mut proposed = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: width as CGFloat,
            height: height as CGFloat,
        },
    };
    // SAFETY: `proposed` is a valid rect for the call; no context or hints.
    let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut proposed, None, None) }?;
    let alpha = draw_alpha(&cg, width, height)?;
    let mut rgba = Vec::with_capacity(alpha.len() * 4);
    for a in alpha {
        rgba.extend_from_slice(&[255, 255, 255, a]);
    }
    Some(SymbolImage {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

/// The alpha of `image` drawn into `width × height` pixels.
fn draw_alpha(image: &CGImage, width: usize, height: usize) -> Option<Vec<u8>> {
    let mut rgba = vec![0u8; width * height * 4];
    // SAFETY: the constant colour space name.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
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
        }?;
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: width as CGFloat,
                height: height as CGFloat,
            },
        };
        CGContext::draw_image(Some(&context), rect, Some(image));
    }
    Some(rgba.as_chunks::<4>().0.iter().map(|px| px[3]).collect())
}

/// The accent colour picked in System Settings ▸ Appearance, as sRGB.
pub fn accent_colour() -> Option<[u8; 3]> {
    let colour =
        NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let byte = |c: CGFloat| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([
        byte(colour.redComponent()),
        byte(colour.greenComponent()),
        byte(colour.blueComponent()),
    ])
}

/// Puts SF Symbols before menu items (FB-53): every item of the app's
/// menu bar whose title is in `symbols` gets that symbol, as a template
/// image so it follows the menu's light or dark look. Does nothing off
/// the main thread or without a menu bar.
pub fn menu_bar_symbols(symbols: &[(&str, &str)]) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() {
        menu_symbols(&menu, symbols);
    }
}

fn menu_symbols(menu: &objc2_app_kit::NSMenu, symbols: &[(&str, &str)]) {
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSString;
    for item in menu.itemArray() {
        let title = item.title().to_string();
        if let Some((_, name)) = symbols.iter().find(|(t, _)| *t == title) {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(name),
                None,
            );
            if let Some(image) = image {
                image.setTemplate(true);
                item.setImage(Some(&image));
            }
        }
        if let Some(submenu) = item.submenu() {
            menu_symbols(&submenu, symbols);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn a_symbol_is_drawn_at_the_pixel_size_asked() {
        let one = symbol("plus", 14.0, 0.0, 1.0).expect("SF Symbols has plus");
        let two = symbol("plus", 14.0, 0.0, 2.0).expect("SF Symbols has plus");
        assert!(
            one.width > 4 && one.height > 4,
            "{}×{}",
            one.width,
            one.height
        );
        assert!(
            two.width >= one.width * 2 - 1,
            "{} vs {}",
            two.width,
            one.width
        );
        assert_eq!(two.rgba.len(), (two.width * two.height * 4) as usize);
        // A plus: ink in the middle, none in the corner.
        let at = |x: u32, y: u32| two.rgba[((y * two.width + x) * 4 + 3) as usize];
        assert!(at(two.width / 2, two.height / 2) > 200);
        assert_eq!(at(0, 0), 0);
    }

    #[test]
    fn an_unknown_symbol_is_none() {
        assert!(symbol("no.such.symbol.probs", 14.0, 0.0, 1.0).is_none());
    }

    #[test]
    fn the_accent_colour_is_read() {
        assert!(accent_colour().is_some());
    }
}
