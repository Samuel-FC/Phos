//! Runs the bindings against a DeckLink driver: Desktop Video's, or the one
//! `PHOS_DECKLINK_FRAMEWORK` names (a stand-in built from the SDK headers,
//! which checks every call it gets). Ignored by default, since most Macs
//! have neither; run with `cargo test -p phos-decklink-sys -- --ignored`.
//! On a Mac with a DeckLink card, the first connector that plays out shows
//! a grey picture for a second.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use phos_decklink_sys::{DeckLink, FrameMut, PixelFormat, VideoIn, convert};

fn api() -> Arc<DeckLink> {
    match DeckLink::load() {
        Ok(api) => api,
        Err(e) => panic!("no DeckLink driver: {e}"),
    }
}

#[test]
#[ignore = "needs a DeckLink driver"]
fn lists_connectors_and_modes() {
    let api = api();
    println!("Desktop Video {}", api.version());
    let devices = api.devices();
    assert!(!devices.is_empty(), "no connectors");
    for device in &devices {
        println!(
            "{} · {} · {} · out {} modes, in {} modes, detects {}",
            device.id,
            device.name,
            device.model,
            device.output_modes.len(),
            device.input_modes.len(),
            device.detects_input_format
        );
        for mode in device.output_modes.iter().take(3) {
            println!(
                "  {} {} {}×{} {:.2}",
                mode.fourcc(),
                mode.name,
                mode.width,
                mode.height,
                mode.fps()
            );
        }
    }
    let ids: std::collections::BTreeSet<&str> = devices.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids.len(), devices.len(), "ids are unique");
    for _ in 0..200 {
        assert_eq!(api.devices(), devices, "the list stays the same");
    }
}

#[test]
#[ignore = "needs a DeckLink driver"]
fn plays_out_a_picture() {
    let api = api();
    let Some(device) = api
        .devices()
        .into_iter()
        .find(|d| !d.output_modes.is_empty())
    else {
        panic!("no connector plays out");
    };
    let Some(mode) = phos_decklink_sys::pick(&device.output_modes, 1920, 1080, 50, 1).cloned()
    else {
        panic!("no mode");
    };
    let filled = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&filled);
    let grey = vec![128_u8; mode.width as usize * mode.height as usize * 4];
    let output = api
        .open_output(
            &device.id,
            mode.code,
            Box::new(move |frame: &mut FrameMut<'_>| {
                count.fetch_add(1, Ordering::Relaxed);
                let (w, h) = (frame.width as usize, frame.height as usize);
                match frame.format {
                    PixelFormat::Bgra => {
                        convert::rgba_into_bgra(&grey, w, h, frame.bytes, frame.row_bytes)
                    }
                    PixelFormat::Uyvy => {
                        convert::rgba_into_uyvy(&grey, w, h, frame.bytes, frame.row_bytes)
                    }
                    PixelFormat::Argb => {}
                }
            }),
        )
        .unwrap_or_else(|e| panic!("{}: {e}", device.name));
    println!(
        "{} plays {} as {:?}",
        device.name,
        output.mode().name,
        output.format()
    );
    std::thread::sleep(Duration::from_secs(1));
    let misses = output.misses();
    drop(output);
    let filled = filled.load(Ordering::Relaxed);
    println!("{filled} frames filled, {misses:?} late and dropped");
    assert!(filled >= 3 + 25, "only {filled} frames in a second");
    assert_eq!(misses, (0, 0));
}

#[test]
#[ignore = "needs a DeckLink driver"]
fn captures_a_signal() {
    let api = api();
    let Some(device) = api
        .devices()
        .into_iter()
        .rev()
        .find(|d| !d.input_modes.is_empty())
    else {
        panic!("no connector captures");
    };
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sound = Arc::new(AtomicUsize::new(0));
    let (pictures, heard) = (Arc::clone(&seen), Arc::clone(&sound));
    let input = api
        .open_input(
            &device.id,
            Box::new(move |frame: Option<VideoIn<'_>>| {
                let line = match frame {
                    None => "no signal".to_owned(),
                    Some(f) => {
                        let bgra = match f.format {
                            PixelFormat::Uyvy => convert::uyvy_to_bgra(
                                f.bytes,
                                f.width as usize,
                                f.height as usize,
                                f.row_bytes,
                            ),
                            other => convert::rgb_to_bgra(
                                f.bytes,
                                f.width as usize,
                                f.height as usize,
                                f.row_bytes,
                                other == PixelFormat::Argb,
                            ),
                        };
                        format!(
                            "{}×{} {:?} first pixel {:?}",
                            f.width,
                            f.height,
                            f.format,
                            &bgra[..4]
                        )
                    }
                };
                if let Ok(mut seen) = pictures.lock() {
                    seen.push(line);
                }
            }),
            Some(Box::new(move |samples: &[i16]| {
                heard.fetch_add(samples.len(), Ordering::Relaxed);
            })),
        )
        .unwrap_or_else(|e| panic!("{}: {e}", device.name));
    std::thread::sleep(Duration::from_secs(1));
    let mode = input.mode();
    drop(input);
    let seen = seen.lock().map(|s| s.clone()).unwrap_or_default();
    println!(
        "{} captured in {}: {} pictures, {} samples",
        device.name,
        mode.name,
        seen.len(),
        sound.load(Ordering::Relaxed)
    );
    for line in seen.iter().take(4) {
        println!("  {line}");
    }
    assert!(seen.len() >= 25, "only {} pictures in a second", seen.len());
}
