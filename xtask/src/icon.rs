//! `cargo xtask icon`: renders `packaging/icon/AppIcon.svg` into
//! `packaging/AppIcon.icns` (with `iconutil`, which ships with macOS) and the
//! 256 px PNG the About box shows. The outputs are committed, so a normal
//! build needs neither resvg nor iconutil.

use std::path::Path;

use anyhow::{Context as _, Result, bail};
use resvg::{tiny_skia, usvg};

use crate::util::{self, Args};

/// The sizes of a macOS `.iconset`: (file name, pixel size).
const ICONSET: [(&str, u32); 10] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
];

pub fn run(args: Args) -> Result<()> {
    args.finish()?;
    let root = util::root();
    let svg = std::fs::read_to_string(root.join("packaging/icon/AppIcon.svg"))
        .context("could not read packaging/icon/AppIcon.svg")?;
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .context("AppIcon.svg is not valid SVG")?;

    let iconset = util::target_dir().join("AppIcon.iconset");
    util::remove(&iconset)?;
    std::fs::create_dir_all(&iconset)?;
    for (name, size) in ICONSET {
        render(&tree, size, &iconset.join(name))?;
    }

    let icns = root.join("packaging/AppIcon.icns");
    util::run(
        std::process::Command::new("iconutil")
            .args(["-c", "icns", "-o"])
            .arg(&icns)
            .arg(&iconset),
    )?;
    let png = root.join("crates/phos-app/assets/icon-256.png");
    render(&tree, 256, &png)?;
    eprintln!("wrote {} and {}", icns.display(), png.display());
    Ok(())
}

fn render(tree: &usvg::Tree, size: u32, path: &Path) -> Result<()> {
    let Some(mut pixmap) = tiny_skia::Pixmap::new(size, size) else {
        bail!("cannot make a {size} px image");
    };
    let scale = size as f32 / tree.size().width();
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .save_png(path)
        .with_context(|| format!("could not write {}", path.display()))
}
