//! Golden-image and colour tests of the compositor and renderer (M2-01, M2-04,
//! M2-10, M2-14, M3-02 to M3-05). They render offscreen and are skipped
//! without a GPU (or, for text, without system fonts).
//!
//! Golden images live in `tests/golden/`. To accept new output after a
//! deliberate change: `PHOS_UPDATE_GOLDEN=1 cargo test -p phos-render`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use phos_core::apply::apply;
use phos_core::command::Command;
use phos_core::ids::ThemeId;
use phos_core::live::LiveState;
use phos_core::model::{Project, SourceKind};
use phos_render::{Blend, Layer, Renderer, linear};

fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

macro_rules! renderer_or_skip {
    () => {
        match gpu() {
            Some((device, queue)) => {
                let mut renderer = Renderer::new(&device, &queue);
                renderer.set_sync_text(true);
                renderer
            }
            None => {
                eprintln!("skipped: no GPU");
                return;
            }
        }
    };
}

fn render_layers(r: &mut Renderer, size: [u32; 2], layers: &[Layer]) -> Vec<u8> {
    let target = r.compositor.render_target(size[0], size[1]);
    let mut encoder = r
        .compositor
        .device()
        .create_command_encoder(&Default::default());
    r.compositor
        .draw_into(&mut encoder, target, [0.0, 0.0, 0.0, 1.0], layers);
    r.compositor.queue().submit([encoder.finish()]);
    r.compositor.read_rgba(target).unwrap()
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn near(got: [u8; 4], want: [u8; 4], tolerance: u8) -> bool {
    got.iter()
        .zip(want)
        .all(|(g, w)| g.abs_diff(w) <= tolerance)
}

/// Compares with `tests/golden/<name>.png`, allowing anti-aliasing noise on
/// edges: at most 1 % of the pixels may differ by more than 8 levels.
fn check_golden(name: &str, size: [u32; 2], rgba: &[u8]) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/{name}.png"));
    if std::env::var_os("PHOS_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size[0], size[1]);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(rgba)
            .unwrap();
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).unwrap_or_else(|_| panic!("missing golden {}", path.display())),
    ));
    let mut reader = decoder.read_info().unwrap();
    let mut golden = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut golden).unwrap();
    assert_eq!(golden.len(), rgba.len(), "{name}: size changed");
    let differing = golden
        .chunks(4)
        .zip(rgba.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8))
        .count();
    let allowed = golden.len() / 4 / 100;
    assert!(
        differing <= allowed,
        "{name}: {differing} pixels differ (allowed {allowed}); \
         run with PHOS_UPDATE_GOLDEN=1 if the change is intended"
    );
}

#[test]
fn layers_match_the_golden_image() {
    let mut r = renderer_or_skip!();
    // A 4×2 texture: red, green, blue, white on top; half-transparent below.
    let texture = r.compositor.texture_from_rgba(
        4,
        2,
        &[
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255, //
            255, 0, 0, 128, 0, 255, 0, 128, 0, 0, 255, 128, 255, 255, 255, 128,
        ],
    );
    let size = [160, 90];
    let layers = [
        Layer::solid([0.0, 0.0, 160.0, 90.0], [40, 40, 60, 255]),
        Layer::solid([10.0, 10.0, 60.0, 40.0], [255, 0, 0, 255]),
        Layer {
            opacity: 0.5,
            ..Layer::solid([40.0, 20.0, 60.0, 40.0], [0, 0, 255, 255])
        },
        Layer {
            rotation: 45.0,
            ..Layer::solid([110.0, 10.0, 30.0, 30.0], [0, 255, 0, 255])
        },
        Layer {
            // Crop: only the green and blue columns.
            uv: [0.25, 0.0, 0.75, 1.0],
            ..Layer::texture(texture, [10.0, 55.0, 64.0, 32.0])
        },
        Layer {
            blend: Blend::Add,
            ..Layer::solid([100.0, 50.0, 50.0, 30.0], [128, 0, 0, 255])
        },
    ];
    let rgba = render_layers(&mut r, size, &layers);
    // Plain checks that do not depend on the golden file.
    assert!(near(pixel(&rgba, 160, 15, 15), [255, 0, 0, 255], 1), "red");
    assert!(
        near(pixel(&rgba, 160, 2, 2), [40, 40, 60, 255], 1),
        "background"
    );
    // 50 % blue over red, blended in linear light: 188 in sRGB.
    assert!(
        near(pixel(&rgba, 160, 50, 30), [188, 0, 188, 255], 2),
        "linear blend"
    );
    check_golden("layers", size, &rgba);
}

fn service() -> (Project, LiveState) {
    let mut project = Project::default();
    let mut live = LiveState::default();
    for json in [
        r#"{"type":"screen.create","name":"Wall","width":64,"height":36}"#,
        r#"{"type":"scene.create","name":"Red"}"#,
        r#"{"type":"scene.create","name":"Blue"}"#,
        r##"{"type":"source.create","name":"R","kind":{"type":"color"},"props":{"color":{"color":"#ff0000"}}}"##,
        r##"{"type":"source.create","name":"B","kind":{"type":"color"},"props":{"color":{"color":"#0000ff"}}}"##,
        r#"{"type":"item.add","screen":"Wall","scene":"Red","source":"R"}"#,
        r#"{"type":"item.add","screen":"Wall","scene":"Blue","source":"B"}"#,
        r#"{"type":"scene.take","scene":"Red"}"#,
    ] {
        let command: Command = serde_json::from_str(json).unwrap();
        apply(&mut project, &mut live, &command).unwrap();
    }
    (project, live)
}

fn run(project: &mut Project, live: &mut LiveState, json: &str) {
    let command: Command = serde_json::from_str(json).unwrap();
    apply(project, live, &command).unwrap();
}

fn program_pixel(
    r: &mut Renderer,
    project: &Project,
    live: &LiveState,
    at: impl Fn(u64) -> u64,
) -> [u8; 4] {
    let screen = &project.screens[0];
    let state = live.screen(screen.id);
    let now = at(state.transition.map_or(0, |t| t.started_ms));
    let target = r.compositor.render_target(64, 36);
    let mut encoder = r
        .compositor
        .device()
        .create_command_encoder(&Default::default());
    r.render_program(&mut encoder, target, project, screen, &state, now);
    r.compositor.queue().submit([encoder.finish()]);
    let rgba = r.compositor.read_rgba(target).unwrap();
    pixel(&rgba, 64, 32, 18)
}

#[test]
fn fades_and_dips_mix_in_linear_light() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    run(
        &mut project,
        &mut live,
        r#"{"type":"project.update","transition":{"kind":"fade","duration_ms":1000}}"#,
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"scene.take","scene":"Blue"}"#,
    );
    let start = program_pixel(&mut r, &project, &live, |s| s);
    let half = program_pixel(&mut r, &project, &live, |s| s + 500);
    let end = program_pixel(&mut r, &project, &live, |s| s + 2000);
    assert!(near(start, [255, 0, 0, 255], 2), "start {start:?}");
    assert!(near(half, [188, 0, 188, 255], 2), "half {half:?}");
    assert!(near(end, [0, 0, 255, 255], 2), "end {end:?}");

    run(
        &mut project,
        &mut live,
        r##"{"type":"project.update","transition":{"kind":"dip","duration_ms":1000,"color":"#ffffff"}}"##,
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"scene.take","scene":"Red"}"#,
    );
    // A quarter in: blue at 50 % over white. Halfway: white.
    let quarter = program_pixel(&mut r, &project, &live, |s| s + 250);
    let middle = program_pixel(&mut r, &project, &live, |s| s + 500);
    assert!(
        near(quarter, [188, 188, 255, 255], 2),
        "quarter {quarter:?}"
    );
    assert!(near(middle, [255, 255, 255, 255], 2), "middle {middle:?}");
}

/// FB-20: an image element shows its file for the theme on air, and a theme
/// change crossfades from the old file to the new one.
#[test]
fn themes_swap_files_with_a_crossfade() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    for json in [
        r#"{"type":"project.update","transition":{"kind":"fade","duration_ms":1000}}"#,
        r#"{"type":"source.create","name":"Bg","kind":{"type":"image","path":"/bg.png"}}"#,
        r#"{"type":"item.add","screen":"Wall","scene":"Red","source":"Bg"}"#,
        r#"{"type":"theme.create","name":"Sermon"}"#,
        r#"{"type":"source.set_theme_file","source":"Bg","theme":"Sermon","path":"/sermon.png"}"#,
    ] {
        run(&mut project, &mut live, json);
    }
    r.set_image(
        std::path::Path::new("/bg.png"),
        4,
        4,
        &[0, 255, 0, 255].repeat(16),
    );
    r.set_image(
        std::path::Path::new("/sermon.png"),
        4,
        4,
        &[0, 0, 255, 255].repeat(16),
    );
    r.set_live_at(0, 0, &live);
    let before = program_pixel(&mut r, &project, &live, |s| s + 5000);
    assert!(near(before, [0, 255, 0, 255], 2), "before {before:?}");

    run(
        &mut project,
        &mut live,
        r#"{"type":"theme.set","theme":"Sermon"}"#,
    );
    r.set_live_at(0, 0, &live);
    let half = program_pixel(&mut r, &project, &live, |s| s + 500);
    let end = program_pixel(&mut r, &project, &live, |s| s + 2000);
    assert!(near(half, [0, 188, 188, 255], 2), "half {half:?}");
    assert!(near(end, [0, 0, 255, 255], 2), "end {end:?}");
}

/// FB-25: an element set to show on Sermon only is hidden on Default, and
/// fades in when Sermon goes on air.
#[test]
fn elements_hidden_by_the_theme_fade_in_with_it() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    for json in [
        r#"{"type":"project.update","transition":{"kind":"fade","duration_ms":1000}}"#,
        r#"{"type":"item.add","screen":"Wall","scene":"Red","source":"B"}"#,
        r#"{"type":"theme.create","name":"Sermon"}"#,
        r#"{"type":"source.set_themes","source":"B","themes":["Sermon"]}"#,
    ] {
        run(&mut project, &mut live, json);
    }
    r.set_live_at(0, 0, &live);
    let before = program_pixel(&mut r, &project, &live, |s| s + 5000);
    assert!(
        near(before, [255, 0, 0, 255], 2),
        "red, B hidden: {before:?}"
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"theme.set","theme":"Sermon"}"#,
    );
    r.set_live_at(0, 0, &live);
    let half = program_pixel(&mut r, &project, &live, |s| s + 500);
    let end = program_pixel(&mut r, &project, &live, |s| s + 2000);
    assert!(near(half, [188, 0, 188, 255], 2), "half {half:?}");
    assert!(near(end, [0, 0, 255, 255], 2), "blue on top: {end:?}");
}

/// FB-29: a video that fades to black darkens over the fade before its
/// cut-off point; one that fades to clear shows what is under it.
#[test]
fn videos_fade_to_black_or_clear_at_their_end() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    for json in [
        r#"{"type":"source.create","name":"Clip","kind":{"type":"video","path":"/clip.mov","playback":{"out_ms":10000,"end":"fade_black","end_fade_ms":1000}}}"#,
        r#"{"type":"item.add","screen":"Wall","scene":"Red","source":"Clip"}"#,
    ] {
        run(&mut project, &mut live, json);
    }
    let clip = project
        .sources
        .values()
        .find(|s| s.name == "Clip")
        .unwrap()
        .id;
    let green: Vec<u8> = [0, 255, 0, 255].repeat(16);
    r.set_video_frame(clip, ThemeId::DEFAULT, 4, 4, &green);
    r.set_video_length(clip, ThemeId::DEFAULT, 20_000);
    live.media.insert(
        clip,
        phos_core::live::MediaLive {
            position_ms: 0,
            since_ms: 0,
            playing: true,
        },
    );
    let at = |r: &mut Renderer, project: &Project, live: &LiveState, now: u64| {
        r.set_live_at(now, 0, live);
        program_pixel(r, project, live, |_| now)
    };
    let before = at(&mut r, &project, &live, 5_000);
    let half = at(&mut r, &project, &live, 9_500);
    let after = at(&mut r, &project, &live, 10_500);
    assert!(near(before, [0, 255, 0, 255], 2), "before {before:?}");
    assert!(near(half, [0, 188, 0, 255], 3), "half {half:?}");
    assert!(near(after, [0, 0, 0, 255], 1), "black {after:?}");

    run(
        &mut project,
        &mut live,
        &format!(
            r#"{{"type":"source.update","source":"{clip}","kind":{{"type":"video","path":"/clip.mov","playback":{{"out_ms":10000,"end":"fade_clear","end_fade_ms":1000}}}}}}"#
        ),
    );
    let half = at(&mut r, &project, &live, 9_500);
    let after = at(&mut r, &project, &live, 10_500);
    assert!(near(half, [188, 188, 0, 255], 3), "half over red {half:?}");
    assert!(
        near(after, [255, 0, 0, 255], 1),
        "the red under it {after:?}"
    );
}

/// FB-36: a layer set to hide after 1 s fades out over 1 s on air, and
/// shows again when its scene goes on air again.
#[test]
fn layers_hide_a_while_after_going_on_air() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    for json in [
        r##"{"type":"source.create","name":"Banner","kind":{"type":"color"},"props":{"color":{"color":"#00ff00"}}}"##,
        r#"{"type":"item.add","screen":"Wall","scene":"Red","source":"Banner"}"#,
    ] {
        run(&mut project, &mut live, json);
    }
    let banner = project.screens[0]
        .instances
        .values()
        .flat_map(|i| &i.items)
        .find(|i| project.sources[&i.source].name == "Banner")
        .unwrap()
        .id;
    run(
        &mut project,
        &mut live,
        &format!(
            r#"{{"type":"item.set_hide_after","item":"{banner}","hide_after":{{"after_ms":1000,"fade_ms":1000}}}}"#
        ),
    );
    let shown = program_pixel(&mut r, &project, &live, |s| s + 600);
    let half = program_pixel(&mut r, &project, &live, |s| s + 1500);
    let gone = program_pixel(&mut r, &project, &live, |s| s + 2600);
    assert!(near(shown, [0, 255, 0, 255], 2), "shown {shown:?}");
    assert!(near(half, [188, 188, 0, 255], 3), "half {half:?}");
    assert!(near(gone, [255, 0, 0, 255], 1), "gone {gone:?}");
    // On air again: it counts from then.
    run(
        &mut project,
        &mut live,
        r#"{"type":"scene.take","scene":"Blue"}"#,
    );
    std::thread::sleep(std::time::Duration::from_millis(5));
    run(
        &mut project,
        &mut live,
        r#"{"type":"scene.take","scene":"Red"}"#,
    );
    let again = program_pixel(&mut r, &project, &live, |s| s + 600);
    assert!(near(again, [0, 255, 0, 255], 2), "shown again {again:?}");
}

#[test]
fn panic_shows_black_or_the_logo() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    run(
        &mut project,
        &mut live,
        r#"{"type":"source.create","name":"Logo","kind":{"type":"image","path":"/logo.png"}}"#,
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"screen.set_logo","screen":"Wall","source":"Logo"}"#,
    );
    r.set_image(
        std::path::Path::new("/logo.png"),
        2,
        2,
        &[0, 255, 0, 255].repeat(4),
    );

    run(
        &mut project,
        &mut live,
        r#"{"type":"screen.panic","to":"black"}"#,
    );
    assert!(near(
        program_pixel(&mut r, &project, &live, |s| s),
        [0, 0, 0, 255],
        0
    ));
    run(
        &mut project,
        &mut live,
        r#"{"type":"screen.panic","to":"logo"}"#,
    );
    assert!(
        near(
            program_pixel(&mut r, &project, &live, |s| s),
            [0, 255, 0, 255],
            1
        ),
        "logo in the centre"
    );
    run(&mut project, &mut live, r#"{"type":"screen.restore"}"#);
    let back = program_pixel(&mut r, &project, &live, |s| s + 10_000);
    assert!(
        near(back, [255, 0, 0, 255], 2),
        "back to the program {back:?}"
    );
}

#[test]
fn text_is_drawn_with_system_fonts() {
    let text = phos_render::text::TextRenderer::new();
    if !text.has_fonts() {
        eprintln!("skipped: no system fonts");
        return;
    }
    let mut text = text;
    let style = phos_render::text::TextStyle {
        family: "Helvetica".into(),
        size: 40.0,
        color: [255, 255, 255, 255],
        align: phos_render::text::TextAlign::Center,
        ..Default::default()
    };
    let pixels = text.rasterize("Welcome home", &style, 400, 80);
    let covered = pixels.chunks(4).filter(|p| p[3] > 128).count();
    assert!(covered > 500, "only {covered} pixels covered");
    // Centred: the left and right margins are empty.
    let column_empty = |x: usize| (0..80).all(|y| pixels[(y * 400 + x) * 4 + 3] == 0);
    assert!(column_empty(2) && column_empty(397));
    assert_eq!(linear([255, 255, 255, 255]), [1.0; 4]);
}

#[test]
fn shrunk_images_use_alpha_weighted_mipmaps() {
    let mut r = renderer_or_skip!();
    // 64×64: opaque red and fully transparent (black) texels alternating.
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            rgba.extend_from_slice(if (x + y) % 2 == 0 {
                &[255, 0, 0, 255]
            } else {
                &[0, 0, 0, 0]
            });
        }
    }
    let image = r.compositor.image_from_rgba(64, 64, &rgba);
    let layers = [
        Layer::solid([0.0, 0.0, 16.0, 16.0], [255, 255, 255, 255]),
        Layer::texture(image, [4.0, 4.0, 8.0, 8.0]),
    ];
    let out = render_layers(&mut r, [16, 16], &layers);
    // Half-covered red over white: (1, .5, .5) linear. Averaging the black
    // of the transparent texels would give a darker, duller red.
    let p = pixel(&out, 16, 8, 8);
    assert!(near(p, [255, 188, 188, 255], 3), "{p:?}");
}

#[test]
fn slideshows_dissolve_fit_and_wake_for_the_next_slide() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    // Three slides: red and blue squares (16×16) and a wide green one.
    let dir = std::path::PathBuf::from("/slides");
    let files = ["1.png", "2.png", "3.png"].map(|n| dir.join(n));
    let solid = |rgba: [u8; 4], w: usize, h: usize| rgba.repeat(w * h);
    r.set_image(&files[0], 16, 16, &solid([255, 0, 0, 255], 16, 16));
    r.set_image(&files[1], 16, 16, &solid([0, 0, 255, 255], 16, 16));
    r.set_image(&files[2], 32, 8, &solid([0, 255, 0, 255], 32, 8));
    let json = serde_json::json!({"type":"source.create","name":"Show","kind":{
        "type":"slideshow","files":files,"interval_ms":5000,"fade_ms":1000}});
    apply(
        &mut project,
        &mut live,
        &serde_json::from_value(json).unwrap(),
    )
    .unwrap();
    // On top of the red scene, over the whole canvas (64×36).
    run(
        &mut project,
        &mut live,
        r#"{"type":"item.add","screen":"Wall","scene":"Red","source":"Show"}"#,
    );
    let screen = project.screens[0].clone();
    let state = live.screen(screen.id);
    let draw = |r: &mut Renderer, live: &LiveState, now: u64| {
        r.set_live(now, live);
        r.begin_draw();
        let target = r.compositor.render_target(64, 36);
        let mut encoder = r
            .compositor
            .device()
            .create_command_encoder(&Default::default());
        r.render_program(&mut encoder, target, &project, &screen, &state, now);
        r.compositor.queue().submit([encoder.finish()]);
        (r.compositor.read_rgba(target).unwrap(), r.wake_ms())
    };
    // Slide 1 at t=2 s, fitted (36×36 in the middle, red bars of the scene
    // either side), and the next change is due at 5 s.
    let (rgba, wake) = draw(&mut r, &live, 2_000);
    assert!(near(pixel(&rgba, 64, 32, 18), [255, 0, 0, 255], 2));
    assert_eq!(wake, 5_000);
    // Half way through the dissolve to slide 2, in linear light.
    let (rgba, wake) = draw(&mut r, &live, 5_500);
    let p = pixel(&rgba, 64, 32, 18);
    assert!(near(p, [188, 0, 188, 255], 2), "dissolve {p:?}");
    assert_eq!(wake, 5_500, "redraws every frame while dissolving");
    // Slide 3 is wide: fitted 64×16, so the red scene shows above it.
    let (rgba, _) = draw(&mut r, &live, 11_000);
    assert!(near(pixel(&rgba, 64, 32, 18), [0, 255, 0, 255], 2));
    assert!(near(pixel(&rgba, 64, 32, 4), [255, 0, 0, 255], 2));
    // The next slide after the last is the first again.
    let (rgba, _) = draw(&mut r, &live, 16_000);
    assert!(near(pixel(&rgba, 64, 32, 18), [255, 0, 0, 255], 2));
    // Slides around the current one are wanted; the others are not.
    let wanted = Renderer::wanted_images(&project, &live, 2_000);
    assert!(
        files.iter().all(|f| wanted.contains(f)),
        "3 slides: all near"
    );
    // A slide whose image is not loaded yet keeps the last one up (and
    // looks again every frame), for a moment.
    r.remove_image(&files[1]);
    let (rgba, wake) = draw(&mut r, &live, 6_500);
    assert!(near(pixel(&rgba, 64, 32, 18), [255, 0, 0, 255], 2));
    assert_eq!(wake, 6_516, "held");
    let (_, wake) = draw(&mut r, &live, 7_500);
    assert_eq!(wake, 10_000, "given up holding");
}

/// FB-10b: a slide tile is the slide drawn small: its layers scaled into
/// the tile; an image slide's image fits inside (black bars).
#[test]
fn slide_tiles_draw_each_slide_small() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    let dir = std::path::PathBuf::from("/tiles");
    let files = ["1.png", "2.png"].map(|n| dir.join(n));
    r.set_image(&files[0], 8, 16, &[0u8, 0, 255, 255].repeat(8 * 16));
    let json = serde_json::json!({"type":"source.create","name":"Show","kind":{
        "type":"slideshow","files":files,"interval_ms":5000,"fade_ms":0}});
    let show: phos_core::ids::SourceId = apply(
        &mut project,
        &mut live,
        &serde_json::from_value(json).unwrap(),
    )
    .unwrap()
    .created
    .unwrap()
    .parse()
    .unwrap();
    let created = |project: &mut Project, live: &mut LiveState, json: serde_json::Value| {
        let command: Command = serde_json::from_value(json).unwrap();
        apply(project, live, &command).unwrap().created.unwrap()
    };
    // A designed slide first: green over its right half (1920×1080).
    let designed: phos_core::ids::SlideId = created(
        &mut project,
        &mut live,
        serde_json::json!({"type":"slideshow.slide_add","source":show.to_string(),"at":0}),
    )
    .parse()
    .unwrap();
    created(
        &mut project,
        &mut live,
        serde_json::json!({"type":"slideshow.item_create","source":show.to_string(),
            "slide":designed,"kind":{"type":"color"},
            "props":{"color":{"color":"#00ff00"}},
            "transform":{"x":960.0,"y":0.0,"width":960.0,"height":1080.0}}),
    );
    let SourceKind::Slideshow(slideshow) = &project.sources[&show].kind else {
        panic!("a slideshow");
    };
    let images = slideshow.slides[1].id;
    let tile = |r: &mut Renderer, slide| {
        r.set_live(0, &live);
        let target = r.compositor.render_target(64, 36);
        let mut encoder = r
            .compositor
            .device()
            .create_command_encoder(&Default::default());
        r.render_slide_thumb(&mut encoder, target, &project, show, slide);
        r.compositor.queue().submit([encoder.finish()]);
        r.compositor.read_rgba(target).unwrap()
    };
    let rgba = tile(&mut r, designed);
    assert!(
        near(pixel(&rgba, 64, 48, 18), [0, 255, 0, 255], 2),
        "green right"
    );
    assert!(
        near(pixel(&rgba, 64, 12, 18), [0, 0, 0, 255], 2),
        "black left"
    );
    // The tall blue image fitted in the middle: 18×36 of 64×36.
    let rgba = tile(&mut r, images);
    assert!(
        near(pixel(&rgba, 64, 32, 18), [0, 0, 255, 255], 2),
        "blue middle"
    );
    assert!(
        near(pixel(&rgba, 64, 4, 18), [0, 0, 0, 255], 2),
        "black bars"
    );
    // Each image is a slide; the tiles want their images.
    assert_eq!(slideshow.slides.len(), 3);
    assert_eq!(
        Renderer::slide_thumb_images(&project, show),
        vec![files[0].clone(), files[1].clone()]
    );
}

/// FB-10: a designed slide is drawn at the slideshow's size and fitted into
/// the layer; where it has nothing, the scene under it shows through (its
/// half-transparent parts blend once, not twice). A slide with its own time
/// and a dip to black, then a cut back to the first.
#[test]
fn designed_slides_have_their_own_layers_times_and_dips() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    let created = |project: &mut Project, live: &mut LiveState, json: String| {
        let command: Command = serde_json::from_str(&json).unwrap();
        apply(project, live, &command).unwrap().created.unwrap()
    };
    for json in [
        r##"{"type":"source.create","name":"G","kind":{"type":"color"},"props":{"color":{"color":"#00ff00"}}}"##,
        r##"{"type":"source.create","name":"W","kind":{"type":"color"},"props":{"color":{"color":"#ffffff"}}}"##,
        r#"{"type":"source.create","name":"Show","kind":{"type":"slideshow","slides":[],"size":{"width":32,"height":18},"interval_ms":4000,"transition":{"kind":"cut","duration_ms":0}}}"#,
        r#"{"type":"item.add","screen":"Wall","scene":"Red","source":"Show"}"#,
    ] {
        run(&mut project, &mut live, json);
    }
    // Slide A (32×18): blue on the left half, white at half opacity on the
    // right half, a green square top left.
    let a = created(
        &mut project,
        &mut live,
        r#"{"type":"slideshow.slide_add","source":"Show"}"#.into(),
    );
    for (element, [x, y, w, h], opacity) in [
        ("B", [0, 0, 16, 18], 1.0),
        ("W", [16, 0, 16, 18], 0.5),
        ("G", [0, 0, 4, 4], 1.0),
    ] {
        let item = created(
            &mut project,
            &mut live,
            format!(
                r#"{{"type":"slideshow.item_add","source":"Show","slide":"{a}","element":"{element}","transform":{{"x":{x},"y":{y},"width":{w},"height":{h}}}}}"#
            ),
        );
        run(
            &mut project,
            &mut live,
            &format!(r#"{{"type":"item.update","item":"{item}","opacity":{opacity}}}"#),
        );
    }
    // Slide B: a red image, 2 s, coming in through black over 1 s.
    let red = std::path::PathBuf::from("/slides/red.png");
    r.set_image(&red, 16, 16, &[255, 0, 0, 255].repeat(16 * 16));
    let b = created(
        &mut project,
        &mut live,
        serde_json::json!({"type":"slideshow.slide_add","source":"Show",
            "content":{"type":"images","files":[red]}})
        .to_string(),
    );
    run(
        &mut project,
        &mut live,
        &format!(
            r#"{{"type":"slideshow.slide_update","source":"Show","slide":"{b}","time":{{"ms":2000}},"transition":{{"kind":"dip","duration_ms":1000}}}}"#
        ),
    );
    let screen = project.screens[0].clone();
    let state = live.screen(screen.id);
    let draw = |r: &mut Renderer, now: u64| {
        r.set_live(now, &live);
        r.begin_draw();
        let target = r.compositor.render_target(64, 36);
        let mut encoder = r
            .compositor
            .device()
            .create_command_encoder(&Default::default());
        r.render_program(&mut encoder, target, &project, &screen, &state, now);
        r.compositor.queue().submit([encoder.finish()]);
        r.end_frame();
        (r.compositor.read_rgba(target).unwrap(), r.wake_ms())
    };
    // Slide A, scaled ×2 to the 64×36 canvas.
    let (rgba, wake) = draw(&mut r, 1_000);
    let at = |rgba: &[u8], x, y| pixel(rgba, 64, x, y);
    assert!(
        near(at(&rgba, 16, 20), [0, 0, 255, 255], 2),
        "blue {:?}",
        at(&rgba, 16, 20)
    );
    assert!(
        near(at(&rgba, 3, 3), [0, 255, 0, 255], 2),
        "green {:?}",
        at(&rgba, 3, 3)
    );
    // Half-transparent white over the red scene, in linear light.
    let p = at(&rgba, 48, 20);
    assert!(near(p, [255, 188, 188, 255], 3), "see-through {p:?}");
    assert_eq!(wake, 4_000);
    // A quarter into the dip: slide A at half strength over black.
    let (rgba, wake) = draw(&mut r, 4_250);
    assert!(
        near(at(&rgba, 16, 20), [0, 0, 188, 255], 3),
        "dip out {:?}",
        at(&rgba, 16, 20)
    );
    assert!(
        near(at(&rgba, 48, 20), [137, 137, 137, 255], 3),
        "dip out {:?}",
        at(&rgba, 48, 20)
    );
    assert_eq!(wake, 4_250, "redraws while changing");
    // Three quarters: slide B (fitted, 36×36 in the middle) at half strength.
    let (rgba, _) = draw(&mut r, 4_750);
    assert!(
        near(at(&rgba, 32, 18), [188, 0, 0, 255], 3),
        "dip in {:?}",
        at(&rgba, 32, 18)
    );
    assert!(
        near(at(&rgba, 2, 18), [0, 0, 0, 255], 2),
        "black either side"
    );
    // Slide B for its own 2 s, then a cut back to A.
    let (rgba, wake) = draw(&mut r, 5_500);
    assert!(near(at(&rgba, 32, 18), [255, 0, 0, 255], 2));
    assert_eq!(wake, 6_000);
    let (rgba, wake) = draw(&mut r, 6_001);
    assert!(
        near(at(&rgba, 16, 20), [0, 0, 255, 255], 2),
        "cut {:?}",
        at(&rgba, 16, 20)
    );
    assert_eq!(wake, 10_000);
    // B's image is wanted while A shows: it comes up next.
    let wanted = Renderer::wanted_images(&project, &live, 1_000);
    assert!(wanted.contains(&red));
}

/// FB-38: padding keeps the text off the layer's edges: top-right text
/// with padding moves left and down by it.
#[test]
fn padding_moves_text_in_from_the_edges() {
    use phos_render::text::{TextAlign, TextStyle, VAlign};
    let base = TextStyle {
        family: "Helvetica".into(),
        size: 30.0,
        align: TextAlign::Right,
        valign: VAlign::Top,
        auto_fit: false,
        ..Default::default()
    };
    let padded = TextStyle {
        padding: [0.0, 40.0, 60.0, 0.0],
        ..base.clone()
    };
    let (w, h) = (400u32, 200u32);
    let ink = |pixels: &[u8]| {
        let (mut right, mut top) = (0, h);
        for y in 0..h {
            for x in 0..w {
                if pixels[((y * w + x) * 4 + 3) as usize] > 128 {
                    right = right.max(x);
                    top = top.min(y);
                }
            }
        }
        (right, top)
    };
    let Some(plain) = styled("12", &base, w, h) else {
        return;
    };
    let Some(moved) = styled("12", &padded, w, h) else {
        return;
    };
    let ((r0, t0), (r1, t1)) = (ink(&plain), ink(&moved));
    assert!((58..=62).contains(&(r0 - r1)), "right {r0} → {r1}");
    assert!((38..=42).contains(&(t1 - t0)), "top {t0} → {t1}");
}

#[test]
fn text_weights_underline_and_strikethrough_show() {
    use phos_render::text::TextStyle;
    let (w, h) = (400u32, 120u32);
    let ink = |p: &[u8]| p.chunks(4).filter(|c| c[3] > 128).count();
    // Rows with a long unbroken run of ink: an underline or a
    // strikethrough, which letters never make.
    let rows = |p: &[u8]| -> Vec<u32> {
        (0..h)
            .filter(|y| {
                let (mut run, mut longest) = (0, 0);
                for x in 0..w {
                    run = if pixel(p, w, x, *y)[3] > 128 {
                        run + 1
                    } else {
                        0
                    };
                    longest = longest.max(run);
                }
                longest > 100
            })
            .collect()
    };
    let style = |weight: u16| TextStyle {
        family: "Helvetica Neue".into(),
        size: 40.0,
        weight,
        auto_fit: false,
        ..Default::default()
    };
    let Some(light) = styled("Hallelujah", &style(300), w, h) else {
        return;
    };
    let regular = styled("Hallelujah", &style(400), w, h).unwrap();
    let bold = styled("Hallelujah", &style(700), w, h).unwrap();
    let (l, r, b) = (ink(&light), ink(&regular), ink(&bold));
    assert!(l < r && r < b, "light {l}, regular {r}, bold {b}");

    // A wide word, plain, underlined and struck through.
    let plain = styled("mmmmmmmm", &style(400), w, h).unwrap();
    assert!(rows(&plain).is_empty(), "{:?}", rows(&plain));
    let underlined = TextStyle {
        underline: true,
        ..style(400)
    };
    let under = rows(&styled("mmmmmmmm", &underlined, w, h).unwrap());
    let struck = TextStyle {
        strikethrough: true,
        ..style(400)
    };
    let through = rows(&styled("mmmmmmmm", &struck, w, h).unwrap());
    assert!(!under.is_empty() && !through.is_empty());
    assert!(
        under[0] > through[0],
        "under the text {under:?}, through it {through:?}"
    );
}

#[test]
fn the_font_list_has_each_familys_faces() {
    let families = phos_render::text::font_families();
    let Some(helvetica) = families.iter().find(|f| f.name == "Helvetica Neue") else {
        eprintln!("skipped: no Helvetica Neue");
        return;
    };
    let weights: Vec<u16> = helvetica.faces.iter().map(|f| f.weight).collect();
    // Light, Regular, Medium and Bold are separate faces of one family.
    for weight in [300, 400, 500, 700] {
        assert!(weights.contains(&weight), "{weight} in {weights:?}");
    }
    assert!(helvetica.faces.iter().any(|f| f.italic));
    assert!(
        !families
            .iter()
            .any(|f| f.name.starts_with("Helvetica Neue ")),
        "a face listed as a family of its own"
    );
}

#[test]
fn variable_fonts_list_and_draw_every_weight() {
    use phos_render::text::{FontFace, TextStyle};
    // FB-61: STIX Two Text ships with macOS as two variable fonts, upright
    // and italic, Regular to Bold. fontdb sees each file as one face.
    let families = phos_render::text::font_families();
    let Some(stix) = families.iter().find(|f| f.name == "STIX Two Text") else {
        eprintln!("skipped: no STIX Two Text");
        return;
    };
    let faces: Vec<(u16, bool)> = stix.faces.iter().map(|f| (f.weight, f.italic)).collect();
    for weight in [400, 500, 600, 700] {
        for italic in [false, true] {
            assert!(faces.contains(&(weight, italic)), "{weight} in {faces:?}");
        }
    }
    let names: Vec<String> = stix.faces.iter().map(FontFace::name).collect();
    assert!(names.iter().any(|n| n == "SemiBold Italic"), "{names:?}");

    // Each face is drawn at its weight, from the one file.
    let (w, h) = (400u32, 120u32);
    let ink = |p: &[u8]| p.chunks(4).filter(|c| c[3] > 128).count();
    let style = |weight: u16| TextStyle {
        family: "STIX Two Text".into(),
        size: 40.0,
        weight,
        auto_fit: false,
        ..Default::default()
    };
    let Some(regular) = styled("Hallelujah", &style(400), w, h) else {
        return;
    };
    let semibold = styled("Hallelujah", &style(600), w, h).unwrap();
    let bold = styled("Hallelujah", &style(700), w, h).unwrap();
    let (r, s, b) = (ink(&regular), ink(&semibold), ink(&bold));
    assert!(r < s && s < b, "regular {r}, semibold {s}, bold {b}");
}

/// Rasterises with system fonts, or `None` (skip) when there are none.
fn styled(text: &str, style: &phos_render::text::TextStyle, w: u32, h: u32) -> Option<Vec<u8>> {
    let mut renderer = phos_render::text::TextRenderer::new();
    if !renderer.has_fonts() {
        eprintln!("skipped: no system fonts");
        return None;
    }
    Some(renderer.rasterize(text, style, w, h))
}

#[test]
fn text_has_outline_shadow_box_alignment_and_auto_fit() {
    use phos_render::text::{Outline, Shadow, TextBox, TextStyle, VAlign};
    let base = TextStyle {
        family: "Helvetica".into(),
        size: 40.0,
        ..Default::default()
    };
    let (w, h) = (300u32, 120u32);
    let at = |p: &[u8], x: u32, y: u32| pixel(p, w, x, y);
    let count = |p: &[u8], f: &dyn Fn(&[u8]) -> bool| p.chunks(4).filter(|c| f(c)).count();

    // Outline: red around white glyphs.
    let outlined = TextStyle {
        outline: Some(Outline {
            width: 4.0,
            color: [255, 0, 0, 255],
        }),
        ..base.clone()
    };
    let Some(p) = styled("HOME", &outlined, w, h) else {
        return;
    };
    let red = count(&p, &|c| c[3] > 200 && c[0] > 200 && c[1] < 60);
    let white = count(&p, &|c| c[3] > 200 && c[0] > 200 && c[1] > 200);
    assert!(red > 300 && white > 300, "red {red}, white {white}");

    // A box fitted around the text, with rounded corners, inside the layer.
    let boxed = TextStyle {
        text_box: Some(TextBox {
            color: [0, 0, 255, 255],
            padding: 10.0,
            radius: 8.0,
        }),
        ..base.clone()
    };
    let p = styled("Hi", &boxed, w, h).unwrap();
    // 40 px text (48 px lines) in the middle of 100 px: the box spans 26..94.
    assert_eq!(at(&p, w / 2, 30)[2], 255, "box above the text");
    assert_eq!(at(&p, w / 2, 20)[3], 0, "nothing above the box");
    assert_eq!(at(&p, 2, h / 2)[3], 0, "the box hugs the text");
    let blue = count(&p, &|c| c[3] == 255 && c[2] == 255 && c[0] == 0);
    assert!(blue > 1000, "{blue}");

    // A shadow falls down and to the right: dark, half-transparent pixels.
    let shadowed = TextStyle {
        shadow: Some(Shadow {
            color: [0, 0, 0, 255],
            blur: 3.0,
            offset: 6.0,
        }),
        ..base.clone()
    };
    let p = styled("HOME", &shadowed, w, h).unwrap();
    let dark = count(&p, &|c| c[3] > 100 && c[0] < 40);
    assert!(dark > 200, "{dark}");

    // Top and bottom alignment.
    let rows_used = |p: &[u8]| -> (u32, u32) {
        let used: Vec<u32> = (0..h)
            .filter(|y| (0..w).any(|x| at(p, x, *y)[3] > 0))
            .collect();
        (used[0], *used.last().unwrap())
    };
    let top = styled(
        "Hi",
        &TextStyle {
            valign: VAlign::Top,
            ..base.clone()
        },
        w,
        h,
    )
    .unwrap();
    let bottom = styled(
        "Hi",
        &TextStyle {
            valign: VAlign::Bottom,
            ..base.clone()
        },
        w,
        h,
    )
    .unwrap();
    assert!(rows_used(&top).1 < h / 2, "top: {:?}", rows_used(&top));
    assert!(
        rows_used(&bottom).0 > h / 2,
        "bottom: {:?}",
        rows_used(&bottom)
    );

    // Auto-fit shrinks a long line into the box; without it, it wraps and
    // runs off the bottom.
    let long = "Welcome to the morning service, we are glad you are here";
    let big = TextStyle {
        size: 80.0,
        ..base.clone()
    };
    let fitted = styled(long, &big, w, 60).unwrap();
    let edge_empty = |p: &[u8], y: u32| (0..w).all(|x| pixel(p, w, x, y)[3] == 0);
    assert!(edge_empty(&fitted, 0) && edge_empty(&fitted, 59), "fits");
    let covered = fitted.chunks(4).filter(|c| c[3] > 128).count();
    assert!(covered > 300, "still readable: {covered}");
    let clipped = styled(
        long,
        &TextStyle {
            auto_fit: false,
            ..big
        },
        w,
        60,
    )
    .unwrap();
    assert!(!edge_empty(&clipped, 59), "without auto-fit it overflows");
}

/// A 320×90 stage screen showing an element of `kind` over the whole
/// canvas, with a 90 s countdown called "Countdown" (`$TIMER` in `kind` is
/// its id).
fn stage_with(kind: &str) -> (Project, LiveState) {
    let mut project = Project::default();
    let mut live = LiveState::default();
    run(
        &mut project,
        &mut live,
        r#"{"type":"screen.create","name":"Stage","width":320,"height":90}"#,
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"scene.create","name":"S"}"#,
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"timer.create","name":"Countdown","kind":{"type":"countdown","seconds":90}}"#,
    );
    let timer = project.timers.keys().next().unwrap().to_string();
    let kind = kind.replace("$TIMER", &timer);
    for json in [
        format!(r#"{{"type":"source.create","name":"Thing","kind":{kind}}}"#),
        r#"{"type":"item.add","screen":"Stage","scene":"S","source":"Thing"}"#.to_owned(),
        r#"{"type":"scene.take","scene":"S"}"#.to_owned(),
    ] {
        run(&mut project, &mut live, &json);
    }
    (project, live)
}

fn draw_stage(
    r: &mut Renderer,
    project: &Project,
    live: &LiveState,
    now: u64,
    wall: u64,
) -> (Vec<u8>, u64) {
    let screen = &project.screens[0];
    r.set_live_at(now, wall, live);
    r.begin_draw();
    let target = r.compositor.render_target(320, 90);
    let mut encoder = r
        .compositor
        .device()
        .create_command_encoder(&Default::default());
    // Past the scene's own transition.
    r.render_program(
        &mut encoder,
        target,
        project,
        screen,
        &live.screen(screen.id),
        now + 10_000_000,
    );
    r.compositor.queue().submit([encoder.finish()]);
    (r.compositor.read_rgba(target).unwrap(), r.wake_ms())
}

/// The brightest red, green and blue on the canvas.
fn brightest(rgba: &[u8]) -> [u8; 3] {
    rgba.chunks(4).fold([0; 3], |m, c| {
        [m[0].max(c[0]), m[1].max(c[1]), m[2].max(c[2])]
    })
}

#[test]
fn timers_tick_turn_red_at_zero_and_the_clock_wakes_each_minute() {
    let mut r = renderer_or_skip!();
    r.wait_for_fonts();
    if !r.has_fonts() {
        eprintln!("skipped: no system fonts");
        return;
    }
    let (project, mut live) = stage_with(r#"{"type":"timer","timer":"$TIMER"}"#);
    run(
        &mut project.clone(),
        &mut live,
        r#"{"type":"timer.start","timer":"Countdown"}"#,
    );
    let id = *project.timers.keys().next().unwrap();
    let since = live.timer(id).since_ms;
    // Running: white digits, and a redraw when the second changes.
    let (rgba, wake) = draw_stage(&mut r, &project, &live, since + 300, 0);
    assert_eq!(wake, since + 1000);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
    // At 0:00 it stops, in the overrun colour (red).
    run(
        &mut project.clone(),
        &mut live,
        r#"{"type":"timer.set","timer":"Countdown","seconds":0}"#,
    );
    let (rgba, wake) = draw_stage(&mut r, &project, &live, since + 5000, 0);
    assert_eq!(wake, u64::MAX, "nothing changes by itself");
    let [red, green, _] = brightest(&rgba);
    assert!(
        red == 255 && green < 100,
        "red, not white: {:?}",
        brightest(&rgba)
    );

    // The clock wakes when the minute changes.
    let (project, live) = stage_with(r#"{"type":"clock"}"#);
    let wall = ((14 * 60 + 5) * 60 + 30) * 1000;
    let (rgba, wake) = draw_stage(&mut r, &project, &live, 1000, wall);
    assert_eq!(wake, 1000 + 30_000);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
}

#[test]
fn stage_messages_crossfade_and_show_running_timers() {
    let mut r = renderer_or_skip!();
    r.wait_for_fonts();
    if !r.has_fonts() {
        eprintln!("skipped: no system fonts");
        return;
    }
    let (mut project, mut live) = stage_with(r#"{"type":"stage_message"}"#);
    // Nothing shown: black.
    let (rgba, _) = draw_stage(&mut r, &project, &live, 0, 0);
    assert_eq!(brightest(&rgba), [0, 0, 0]);
    run(
        &mut project,
        &mut live,
        r#"{"type":"message.create","name":"Wrap","text":"Wrap up in {countdown}"}"#,
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"timer.start","timer":"Countdown"}"#,
    );
    run(
        &mut project,
        &mut live,
        r#"{"type":"message.show","message":"Wrap"}"#,
    );
    let since = live.message.since_ms;
    // Half way through the default 400 ms fade in: half bright (in linear
    // light, so 188 in sRGB), and redrawn every frame.
    let (rgba, wake) = draw_stage(&mut r, &project, &live, since + 200, 0);
    let [v, _, _] = brightest(&rgba);
    assert!(v.abs_diff(188) <= 4, "half faded in: {v}");
    assert_eq!(wake, since + 200);
    // Faded in; the running countdown in it wakes it every second.
    let (rgba, wake) = draw_stage(&mut r, &project, &live, since + 400, 0);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
    let timer_since = live.timer(*project.timers.keys().next().unwrap()).since_ms;
    assert!(
        wake > since + 400 && wake <= timer_since + 1000 + 400,
        "{wake}"
    );
    // Hiding fades it out.
    run(&mut project, &mut live, r#"{"type":"message.hide"}"#);
    let hidden = live.message.since_ms;
    let (rgba, _) = draw_stage(&mut r, &project, &live, hidden + 200, 0);
    assert!(brightest(&rgba)[0].abs_diff(188) <= 4);
    let (rgba, _) = draw_stage(&mut r, &project, &live, hidden + 400, 0);
    assert_eq!(brightest(&rgba), [0, 0, 0]);
}

#[test]
fn new_text_is_rasterised_off_the_render_thread_keeping_the_old_text_up() {
    let mut r = renderer_or_skip!();
    r.set_sync_text(false);
    r.wait_for_fonts();
    if !r.has_fonts() {
        eprintln!("skipped: no system fonts");
        return;
    }
    let (mut project, mut live) = stage_with(r#"{"type":"text"}"#);
    run(
        &mut project,
        &mut live,
        r#"{"type":"source.set_prop","source":"Thing","key":"text","value":{"text":"Welcome"}}"#,
    );
    // Nothing to show yet: the first draw waits for its text.
    let (rgba, _) = draw_stage(&mut r, &project, &live, 0, 0);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
    r.poll_text();
    // New text (red) is rasterised on the text thread: the frame keeps the
    // old text instead of waiting.
    run(
        &mut project,
        &mut live,
        r##"{"type":"source.set_prop","source":"Thing","key":"color","value":{"color":"#ff0000"}}"##,
    );
    let (rgba, _) = draw_stage(&mut r, &project, &live, 0, 0);
    assert_eq!(brightest(&rgba), [255, 255, 255], "the old text meanwhile");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !r.poll_text() {
        assert!(std::time::Instant::now() < deadline, "the text never came");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (rgba, _) = draw_stage(&mut r, &project, &live, 0, 0);
    assert_eq!(brightest(&rgba), [255, 0, 0], "then the new text");
}

/// Rows of the canvas with any lit pixel.
fn lit_rows(rgba: &[u8]) -> usize {
    rgba.chunks(320 * 4)
        .filter(|row| row.chunks(4).any(|p| p[0] > 128))
        .count()
}

#[test]
fn lyrics_fade_in_change_and_clear_and_next_shows_a_slide_or_a_line() {
    use phos_core::songs::{MemoryLibrary, apply_songs};
    let mut r = renderer_or_skip!();
    r.wait_for_fonts();
    if !r.has_fonts() {
        eprintln!("skipped: no system fonts");
        return;
    }
    let library = MemoryLibrary::default();
    let song = |live: &mut LiveState, json: &str, now: u64| {
        let command: Command = serde_json::from_str(json).unwrap();
        apply_songs(&library, &mut live.lyrics, &command, now).unwrap();
    };
    let (mut project, mut live) = stage_with(r#"{"type":"lyrics_current"}"#);
    // Two lines fit the 90 px stage.
    run(
        &mut project,
        &mut live,
        r#"{"type":"source.set_prop","source":"Thing","key":"font_size","value":{"number":30}}"#,
    );
    song(
        &mut live,
        r#"{"type":"song.create","song":{"title":"Invented","sections":[
            {"label":"Verse 1","slides":["First slide\nsecond line","Next slide\nmore"]}]}}"#,
        0,
    );
    song(
        &mut live,
        r#"{"type":"lyrics.select_song","song":"Invented"}"#,
        0,
    );
    let (rgba, _) = draw_stage(&mut r, &project, &live, 1000, 0);
    assert_eq!(brightest(&rgba), [0, 0, 0], "selecting shows nothing");

    song(&mut live, r#"{"type":"lyrics.next"}"#, 1000);
    let (rgba, wake) = draw_stage(&mut r, &project, &live, 1200, 0);
    assert!(brightest(&rgba)[0].abs_diff(188) <= 4, "fading in");
    assert_eq!(wake, 1200, "redrawn every frame while it fades");
    let (rgba, wake) = draw_stage(&mut r, &project, &live, 1400, 0);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
    assert_eq!(wake, u64::MAX, "then still");
    let two_lines = lit_rows(&rgba);

    song(&mut live, r#"{"type":"lyrics.clear"}"#, 2000);
    let (rgba, _) = draw_stage(&mut r, &project, &live, 2200, 0);
    assert!(brightest(&rgba)[0].abs_diff(188) <= 4, "fading out");
    let (rgba, _) = draw_stage(&mut r, &project, &live, 2400, 0);
    assert_eq!(brightest(&rgba), [0, 0, 0], "cleared");

    // The Next element shows the slide after the current one, whole or
    // only its first line.
    let next = project.sources.values().next().unwrap().id;
    run(
        &mut project,
        &mut live,
        &format!(r#"{{"type":"source.update","source":"{next}","kind":{{"type":"lyrics_next"}}}}"#),
    );
    song(
        &mut live,
        r#"{"type":"lyrics.show_slide","position":0}"#,
        3000,
    );
    let (rgba, _) = draw_stage(&mut r, &project, &live, 4000, 0);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
    let whole = lit_rows(&rgba);
    assert!(
        whole * 10 > two_lines * 7,
        "the whole next slide: {whole} vs {two_lines}"
    );
    run(
        &mut project,
        &mut live,
        &format!(
            r#"{{"type":"source.set_prop","source":"{next}","key":"lines","value":{{"text":"first_line"}}}}"#
        ),
    );
    let (rgba, _) = draw_stage(&mut r, &project, &live, 4000, 0);
    let one_line = lit_rows(&rgba);
    assert!(
        one_line > 0 && one_line * 10 < whole * 7,
        "{one_line} vs {whole}"
    );
    // On the last slide there is no next one.
    song(&mut live, r#"{"type":"lyrics.next"}"#, 5000);
    let (rgba, _) = draw_stage(&mut r, &project, &live, 6000, 0);
    assert_eq!(brightest(&rgba), [0, 0, 0]);
}

/// Columns with lit pixels: how wide the text is.
fn lit_columns(rgba: &[u8]) -> usize {
    (0..320)
        .filter(|x| rgba.chunks(320 * 4).any(|row| row[x * 4] > 128))
        .count()
}

#[test]
fn bible_verse_and_reference_follow_the_passage_on_air() {
    use std::sync::Arc;

    use phos_core::bible::{Passage, ShownVerses, Split, Translation, VerseText};
    let mut r = renderer_or_skip!();
    r.wait_for_fonts();
    if !r.has_fonts() {
        eprintln!("skipped: no system fonts");
        return;
    }
    let (mut project, mut live) = stage_with(r#"{"type":"bible_reference"}"#);
    run(
        &mut project,
        &mut live,
        r#"{"type":"source.set_prop","source":"Thing","key":"font_size","value":{"number":30}}"#,
    );
    let verse = |verse: u16| VerseText {
        chapter: 3,
        verse,
        text: "Invented verse text".into(),
    };
    let passage = Arc::new(Passage {
        translation: Translation {
            abbrev: "SMP".into(),
            name: "Sample".into(),
            language: "nl".into(),
            ..Translation::default()
        },
        book: 43,
        book_name: "Johannes".into(),
        book_short: "Joh".into(),
        spec: "JHN 3:16-3:17".into(),
        verses: vec![verse(16), verse(17)],
    });
    let (rgba, _) = draw_stage(&mut r, &project, &live, 1000, 0);
    assert_eq!(brightest(&rgba), [0, 0, 0], "nothing on air");

    live.bible.shown = Some(ShownVerses {
        passage,
        split: Split::Verse,
        position: 0,
        own: false,
    });
    live.bible.on_air = true;
    live.bible.since_ms = 1000;
    let (rgba, wake) = draw_stage(&mut r, &project, &live, 1200, 0);
    assert!(brightest(&rgba)[0].abs_diff(188) <= 4, "fading in");
    assert_eq!(wake, 1200);
    let (rgba, _) = draw_stage(&mut r, &project, &live, 1400, 0);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
    let full = lit_columns(&rgba);

    // "Joh 3:16" is narrower than "Johannes 3:16"; "(SMP)" makes it wider.
    run(
        &mut project,
        &mut live,
        r#"{"type":"source.set_prop","source":"Thing","key":"book_names","value":{"text":"short"}}"#,
    );
    let (rgba, _) = draw_stage(&mut r, &project, &live, 1400, 0);
    let short = lit_columns(&rgba);
    assert!(short > 0 && short < full, "{short} vs {full}");
    run(
        &mut project,
        &mut live,
        r#"{"type":"source.set_prop","source":"Thing","key":"show_translation","value":{"bool":true}}"#,
    );
    let (rgba, _) = draw_stage(&mut r, &project, &live, 1400, 0);
    assert!(lit_columns(&rgba) > short);

    // The Verse element shows the verse text.
    let thing = project.sources.values().next().unwrap().id;
    run(
        &mut project,
        &mut live,
        &format!(
            r#"{{"type":"source.update","source":"{thing}","kind":{{"type":"bible_verse"}}}}"#
        ),
    );
    let (rgba, _) = draw_stage(&mut r, &project, &live, 1400, 0);
    assert_eq!(brightest(&rgba), [255, 255, 255]);
    live.bible.on_air = false;
    live.bible.previous = live
        .bible
        .shown
        .as_ref()
        .map(|s| phos_core::bible::OnScreen {
            passage: Arc::clone(&s.passage),
            verses: phos_core::bible::Verses { first: 0, last: 0 },
        });
    live.bible.since_ms = 2000;
    let (rgba, _) = draw_stage(&mut r, &project, &live, 2400, 0);
    assert_eq!(brightest(&rgba), [0, 0, 0], "cleared");
}

/// The API's thumbnails (M6-03): the render thread scales the program down
/// on the GPU and reads it back without holding up the outputs.
#[test]
fn thumbnails_are_the_program_scaled_down() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no GPU");
        return;
    };
    let engine =
        phos_core::Engine::start(Project::default(), None, phos_core::EngineConfig::default());
    let handle = engine.handle();
    for json in [
        r#"{"type":"screen.create","name":"Wall","width":1920,"height":1080}"#,
        r#"{"type":"scene.create","name":"Flag"}"#,
        r##"{"type":"source.create","name":"R","kind":{"type":"color"},"props":{"color":{"color":"#ff0000"}}}"##,
        r##"{"type":"source.create","name":"B","kind":{"type":"color"},"props":{"color":{"color":"#0000ff"}}}"##,
        r#"{"type":"item.add","screen":"Wall","scene":"Flag","source":"R"}"#,
        r#"{"type":"item.add","screen":"Wall","scene":"Flag","source":"B","transform":{"x":0,"y":0,"width":960,"height":1080}}"#,
        r#"{"type":"scene.take","scene":"Flag"}"#,
    ] {
        let command: Command = serde_json::from_str(json).unwrap();
        handle.execute(command, phos_core::Origin::Api).unwrap();
    }
    let screen = handle.snapshot().project.screens[0].id;
    let render = phos_render::thread::RenderThread::start(device, queue, handle, Box::new(|| {}));
    let ask = |width: u32| {
        let (reply, answer) = crossbeam_channel::bounded(1);
        render
            .sender()
            .send(phos_render::thread::RenderMessage::Thumbnail {
                screen,
                width,
                reply,
            })
            .unwrap();
        answer
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
    };
    // The first frame may not be drawn yet: ask until the colours are there.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let thumb = loop {
        let thumb = ask(320).expect("the screen exists");
        if near(
            pixel(&thumb.rgba, thumb.width, 240, 90),
            [255, 0, 0, 255],
            2,
        ) || std::time::Instant::now() > deadline
        {
            break thumb;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!([thumb.width, thumb.height], [320, 180]);
    assert_eq!(thumb.rgba.len(), 320 * 180 * 4);
    assert!(near(pixel(&thumb.rgba, 320, 80, 90), [0, 0, 255, 255], 2));
    assert!(near(pixel(&thumb.rgba, 320, 240, 90), [255, 0, 0, 255], 2));
    // Never larger than the screen; an unknown screen has none.
    let big = ask(4000).unwrap();
    assert_eq!([big.width, big.height], [1280, 720]);
    let (reply, answer) = crossbeam_channel::bounded(1);
    render
        .sender()
        .send(phos_render::thread::RenderMessage::Thumbnail {
            screen: phos_core::ids::ScreenId::new(),
            width: 320,
            reply,
        })
        .unwrap();
    assert!(answer.recv().unwrap().is_none());
}

/// FB-47: the remote's picture of a slide, drawn by the render thread at
/// the slideshow's shape, whether or not the slideshow is on air.
#[test]
fn slide_thumbnails_show_the_slide() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no GPU");
        return;
    };
    let engine =
        phos_core::Engine::start(Project::default(), None, phos_core::EngineConfig::default());
    let handle = engine.handle();
    let run = |json: &str| {
        let command: Command = serde_json::from_str(json).unwrap();
        handle.execute(command, phos_core::Origin::Api).unwrap()
    };
    run(r#"{"type":"source.create","name":"Show","kind":{"type":"slideshow"}}"#);
    let slide = run(r#"{"type":"slideshow.slide_add","source":"Show"}"#)
        .created
        .unwrap();
    run(&format!(
        r##"{{"type":"slideshow.item_create","source":"Show","slide":"{slide}","kind":{{"type":"color"}},"props":{{"color":{{"color":"#00ff00"}}}},"transform":{{"x":0,"y":0,"width":960,"height":1080}}}}"##
    ));
    let source = handle
        .snapshot()
        .project
        .sources
        .values()
        .find(|s| s.name == "Show")
        .unwrap()
        .id;
    let render = phos_render::thread::RenderThread::start(device, queue, handle, Box::new(|| {}));
    let ask = |slide: phos_core::ids::SlideId| {
        let (reply, answer) = crossbeam_channel::bounded(1);
        render
            .sender()
            .send(phos_render::thread::RenderMessage::SlideThumbnail {
                source,
                slide,
                width: 320,
                reply,
            })
            .unwrap();
        answer
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
    };
    let thumb = ask(slide.parse().unwrap()).expect("the slide exists");
    assert_eq!([thumb.width, thumb.height], [320, 180]);
    assert!(
        near(pixel(&thumb.rgba, 320, 80, 90), [0, 255, 0, 255], 2),
        "the colour layer"
    );
    assert!(
        near(pixel(&thumb.rgba, 320, 240, 90), [0, 0, 0, 255], 2),
        "black beside it"
    );
    assert!(
        ask(phos_core::ids::SlideId::new()).is_none(),
        "no such slide"
    );
}

/// Taps (M7-04): a tapped screen's program comes back at full size, at once
/// and after every change, without the render thread waiting on the reader.
#[test]
fn taps_read_the_program_back() {
    let Some((device, queue)) = gpu() else {
        eprintln!("skipped: no GPU");
        return;
    };
    let engine =
        phos_core::Engine::start(Project::default(), None, phos_core::EngineConfig::default());
    let handle = engine.handle();
    let run = |json: &str| {
        let command: Command = serde_json::from_str(json).unwrap();
        handle.execute(command, phos_core::Origin::Api).unwrap();
    };
    for json in [
        r#"{"type":"screen.create","name":"Wall","width":640,"height":360}"#,
        r#"{"type":"scene.create","name":"Flag"}"#,
        r##"{"type":"source.create","name":"R","kind":{"type":"color"},"props":{"color":{"color":"#ff0000"}}}"##,
        r#"{"type":"item.add","screen":"Wall","scene":"Flag","source":"R"}"#,
        r#"{"type":"scene.take","scene":"Flag"}"#,
    ] {
        run(json);
    }
    let screen = handle.snapshot().project.screens[0].id;
    let render =
        phos_render::thread::RenderThread::start(device, queue, handle.clone(), Box::new(|| {}));
    let output = phos_core::ids::OutputId::new();
    let (sink, frames) = crossbeam_channel::bounded(2);
    render
        .sender()
        .send(phos_render::thread::RenderMessage::Tap {
            output,
            screen,
            sink,
            size: None,
            top_left: false,
        })
        .unwrap();
    let wait_for = |colour: [u8; 4]| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let frame = frames
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("a frame");
            assert_eq!([frame.width, frame.height], [640, 360]);
            assert_eq!(frame.rgba.len(), 640 * 360 * 4);
            if near(pixel(&frame.rgba, 640, 320, 180), colour, 2) {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "never {colour:?}");
        }
    };
    wait_for([255, 0, 0, 255]);
    run(r##"{"type":"source.set_prop","source":"R","key":"color","value":{"color":"#00ff00"}}"##);
    wait_for([0, 255, 0, 255]);
    render
        .sender()
        .send(phos_render::thread::RenderMessage::Untap(output))
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    while frames.try_recv().is_ok() {}
    run(r##"{"type":"source.set_prop","source":"R","key":"color","value":{"color":"#0000ff"}}"##);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(frames.try_recv().is_err(), "untapped");
    // A DeckLink mode of another shape (M7-02): 400×400, the 16:9 program
    // fitted in the middle, black above and below.
    let (sink, scaled) = crossbeam_channel::bounded(2);
    render
        .sender()
        .send(phos_render::thread::RenderMessage::Tap {
            output,
            screen,
            sink,
            size: Some([400, 400]),
            top_left: false,
        })
        .unwrap();
    let frame = scaled
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("a scaled frame");
    assert_eq!([frame.width, frame.height], [400, 400]);
    assert!(near(pixel(&frame.rgba, 400, 200, 200), [0, 0, 255, 255], 2));
    assert!(near(pixel(&frame.rgba, 400, 200, 20), [0, 0, 0, 255], 2));
    assert!(near(pixel(&frame.rgba, 400, 200, 380), [0, 0, 0, 255], 2));
    // FB-43: top left, 1:1, in a bigger mode (an LED processor takes its
    // part): the program at (0, 0), black to the right and below.
    let (sink, placed) = crossbeam_channel::bounded(2);
    render
        .sender()
        .send(phos_render::thread::RenderMessage::Tap {
            output,
            screen,
            sink,
            size: Some([1280, 720]),
            top_left: true,
        })
        .unwrap();
    let frame = placed
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("a placed frame");
    assert_eq!([frame.width, frame.height], [1280, 720]);
    assert!(near(pixel(&frame.rgba, 1280, 2, 2), [0, 0, 255, 255], 2));
    assert!(near(
        pixel(&frame.rgba, 1280, 637, 357),
        [0, 0, 255, 255],
        2
    ));
    assert!(
        near(pixel(&frame.rgba, 1280, 642, 100), [0, 0, 0, 255], 2),
        "black to the right"
    );
    assert!(
        near(pixel(&frame.rgba, 1280, 100, 362), [0, 0, 0, 255], 2),
        "black below"
    );
}

/// FB-44: a tall picture over the whole red canvas (64×36) fits inside its
/// box keeping its shape (red bars either side), fills it cropped (its
/// middle rows across the whole box), or stretches to it.
#[test]
fn pictures_fit_fill_or_stretch() {
    let mut r = renderer_or_skip!();
    let (mut project, mut live) = service();
    // 8×16: white rows 0–3, blue rows 4–7, green rows 8–15.
    let path = PathBuf::from("/fit/tall.png");
    let mut rgba = [255u8, 255, 255, 255].repeat(8 * 4);
    rgba.extend([0u8, 0, 255, 255].repeat(8 * 4));
    rgba.extend([0u8, 255, 0, 255].repeat(8 * 8));
    r.set_image(&path, 8, 16, &rgba);
    run(
        &mut project,
        &mut live,
        r#"{"type":"item.create","screen":"Wall","scene":"Red","kind":{"type":"image","path":"/fit/tall.png"}}"#,
    );
    let item = project.screens[0]
        .instances
        .values()
        .flat_map(|i| i.items.iter())
        .find(|i| matches!(project.sources[&i.source].kind, SourceKind::Image { .. }))
        .unwrap()
        .id;
    let draw = |r: &mut Renderer, project: &Project, live: &LiveState| {
        let screen = project.screens[0].clone();
        let state = live.screen(screen.id);
        // Well after the take's transition.
        let now = state.transition.map_or(0, |t| t.started_ms) + 60_000;
        r.set_live(now, live);
        r.begin_draw();
        let target = r.compositor.render_target(64, 36);
        let mut encoder = r
            .compositor
            .device()
            .create_command_encoder(&Default::default());
        r.render_program(&mut encoder, target, project, &screen, &state, now);
        r.compositor.queue().submit([encoder.finish()]);
        r.compositor.read_rgba(target).unwrap()
    };
    let (white, blue, green, red) = (
        [255, 255, 255, 255],
        [0, 0, 255, 255],
        [0, 255, 0, 255],
        [255, 0, 0, 255],
    );
    // Fit (new images): 18×36 in the middle, red at the sides.
    let rgba = draw(&mut r, &project, &live);
    assert!(near(pixel(&rgba, 64, 32, 4), white, 2), "fit: the top");
    assert!(near(pixel(&rgba, 64, 32, 28), green, 2), "fit: the bottom");
    assert!(near(pixel(&rgba, 64, 4, 18), red, 2), "fit: a bar left");
    assert!(near(pixel(&rgba, 64, 60, 18), red, 2), "fit: a bar right");
    // Fill: rows 5.75–10.25 across the whole box (no white, no bars).
    let set = |project: &mut Project, live: &mut LiveState, fit: &str| {
        run(
            project,
            live,
            &format!(
                r#"{{"type":"item.set_override","item":"{item}","key":"fit","value":{{"text":"{fit}"}}}}"#
            ),
        );
    };
    set(&mut project, &mut live, "cover");
    let rgba = draw(&mut r, &project, &live);
    assert!(
        near(pixel(&rgba, 64, 4, 4), blue, 2),
        "fill: cropped, no bar"
    );
    assert!(near(pixel(&rgba, 64, 60, 32), green, 2), "fill: the bottom");
    // Stretch: the whole picture over the whole box.
    set(&mut project, &mut live, "stretch");
    let rgba = draw(&mut r, &project, &live);
    assert!(near(pixel(&rgba, 64, 4, 4), white, 2), "stretch: the top");
    assert!(
        near(pixel(&rgba, 64, 60, 32), green, 2),
        "stretch: the bottom"
    );
}
