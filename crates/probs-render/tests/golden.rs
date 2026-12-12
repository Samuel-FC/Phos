//! Golden-image and colour tests of the compositor and renderer (M2-01, M2-04,
//! M2-10, M2-14). They render offscreen and are skipped without a GPU.
//!
//! Golden images live in `tests/golden/`. To accept new output after a
//! deliberate change: `PROBS_UPDATE_GOLDEN=1 cargo test -p probs-render`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use probs_core::apply::apply;
use probs_core::command::Command;
use probs_core::live::LiveState;
use probs_core::model::Project;
use probs_render::{Blend, Layer, Renderer, linear};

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
            Some((device, queue)) => Renderer::new(&device, &queue),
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
    if std::env::var_os("PROBS_UPDATE_GOLDEN").is_some() {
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
         run with PROBS_UPDATE_GOLDEN=1 if the change is intended"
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
    let text = probs_render::text::TextRenderer::new();
    if !text.has_fonts() {
        eprintln!("skipped: no system fonts");
        return;
    }
    let mut text = text;
    let style = probs_render::text::TextStyle {
        family: "Helvetica".into(),
        size: 40.0,
        color: [255, 255, 255, 255],
        align: probs_render::text::TextAlign::Center,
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
    let wanted = Renderer::wanted_images(&project, &live, &Default::default(), 2_000);
    assert!(
        files.iter().all(|f| wanted.contains(f)),
        "3 slides: all near"
    );
    // A slide that is not loaded yet keeps the last one up.
    r.remove_image(&files[1]);
    let (rgba, _) = draw(&mut r, &live, 7_000);
    assert!(near(pixel(&rgba, 64, 32, 18), [255, 0, 0, 255], 2));
}
