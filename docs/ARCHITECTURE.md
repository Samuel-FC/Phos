# Phos — Architecture

> Status: **design, M0 built** (2026-12-12). Every crate below exists. Real code so far: `phos-app` (the app shell: winit event loop, native menu bar, wgpu device, egui control window, logging, update UI, settings), `phos-updater` (M0-12) and `xtask` (bundling, releases, signing setup, notices). Update this doc when the implementation diverges.

## 1. Goals that shape the architecture

- **Several independent output canvases** at their own resolution and frame rate, rendered on one GPU and shown on displays, DeckLink ports and NDI.
- **Zero-copy monitors.** The operator UI shows the *actual* program and preview textures.
- **Live media.** File changes reach the outputs in under about 250 ms.
- **API parity.** Anything the UI can do, the API can do.
- **Reliability during a service.** A UI hiccup must never stall outputs, and an update must never interrupt a live service.
- **macOS first, Windows later.** Platform code sits behind traits in its own crates.

## 2. Tech stack

| Concern | Choice | Notes |
|---|---|---|
| Language | Rust stable, edition 2024 | toolchain pinned via `rust-toolchain.toml` |
| Windowing | `winit` 0.30.13 | our own shell, not eframe, so output windows and pacing stay under our control. Pinned to the version egui-winit uses (0.31 is still beta) |
| UI | `egui` 0.38 + `egui-winit` + `egui-wgpu`, `egui_dock` | dark pro theme; monitors use `register_native_texture`. egui, egui-winit, egui-wgpu, wgpu and winit are bumped together (ADR-014) |
| Menus | `muda` | native menu bar (NSMenu); Windows menu bar later |
| GPU | `wgpu` 30 | Metal backend on macOS; DX12/Vulkan on Windows later. The version egui-wgpu 0.38 is built against |
| Text | `cosmic-text` + `glyphon` | font discovery via fontdb (system fonts); outline and shadow as extra passes |
| macOS APIs | `objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-av-foundation`, `objc2-core-video`, `objc2-core-media`, `objc2-io-surface`, `objc2-metal`, `objc2-screen-capture-kit`, ImageIO via `objc2-image-io`/`objc2-core-graphics` | in `phos-platform-macos` and `phos-media` |
| File watching | `notify` (FSEvents) + `notify-debouncer-full` | Dropbox live reload |
| Async / API | `tokio`, `axum`, `tower-http`, `utoipa`, `schemars`, `serde`/`serde_json` | REST, WebSocket, OpenAPI |
| Discovery | `mdns-sd` | advertises `_phos._tcp` |
| Storage | `rusqlite` (bundled, FTS5) | songs and Bible library |
| Audio | `cpal` (CoreAudio), `symphonia` (file decode), `rtrb` (lock-free ring) | |
| Formats | `prost` (ProPresenter `.pro` protobuf), `quick-xml` (OpenLyrics, Zefania, OSIS, Beblia) | |
| Concurrency | `crossbeam-channel`, `arc-swap`, `parking_lot` | |
| Logging | `tracing`, `tracing-subscriber`, `tracing-appender` | `~/Library/Logs/Phos/` |
| Updater | `ureq` (rustls + platform verifier), `semver`, `minisign-verify`, `ditto` for zips | see `RELEASING.md`, ADR-015 |
| Web remote | `leptos` (CSR) built with `trunk`, embedded via `rust-embed` | served by `phos-api` |
| MCP (later) | `rmcp` | tools generated from the Command schema |
| DeckLink | COM interfaces bound by hand in Rust, `DeckLinkAPI.framework` loaded with `libloading` (ADR-024) | users install Blackmagic Desktop Video 14 or later |
| NDI | NDI SDK headers, runtime loaded with `libloading` | users install the NDI runtime/Tools; attribution required |

## 3. Workspace layout

```
Cargo.toml              # [workspace], shared deps, lints, profile.release (lto="thin", codegen-units=1)
rust-toolchain.toml
.cargo/config.toml      # `cargo xtask` alias
clippy.toml             # allow-unwrap-in-tests
crates/
  phos-app/            # bin "Phos" (Contents/MacOS/Phos in the bundle): winit shell, egui UI, menus, wiring of all subsystems
  phos-core/           # domain model, Command/Event, Engine actor, undo, persistence, inheritance (no GPU/OS deps)
  phos-render/         # wgpu compositor, shaders, text, transitions, frame scheduler, readback
  phos-media/          # sources: images (+watch), video (AVAssetReader), slideshow, camera, ScreenCaptureKit
  phos-output/         # OutputSink trait + display/DeckLink/NDI sinks
  phos-platform-macos/ # displays + hot-plug, IOSurface/CVPixelBuffer→wgpu, display link, file flags
  phos-decklink-sys/   # DeckLink API bound by hand (vtables), loaded at runtime; pixel conversions
  phos-ndi-sys/        # runtime-loaded NDI bindings
  phos-stream/         # RTMP(S) publisher with FLV packaging, for livestreams (L-03)
  phos-audio/          # audio graph, device outputs, embedding taps
  phos-lyrics/         # song model, library DB, importers
  phos-bible/          # Bible DB, importers, reference parser (NL/EN)
  phos-api/            # REST + WS + OpenAPI + auth + mDNS + thumbnails + web remote hosting
  phos-updater/        # GitHub release check, verify, install, relaunch
web-remote/             # Leptos CSR app (M6-05), built by `cargo xtask remote`
integrations/companion-module-phos/   # Bitfocus Companion module (TypeScript)
xtask/                  # cargo xtask {bundle, dist, sign, dmg, version}
packaging/              # Info.plist template, AppIcon.icns, entitlements (if any)
mockups/                # HTML prototype(s)
docs/
.github/workflows/
```

**Dependency direction:** `phos-app` → everything. `phos-api` → `phos-core` only, and talks to the engine through a channel. `phos-render` → `phos-core` (snapshot types) + wgpu. `phos-output` → `phos-decklink-sys` + `phos-ndi-sys`. `phos-core` depends on no other Phos crate and has no GPU or OS dependencies, so it can be tested on Linux CI.

**Workspace conventions** (ADR-013):
- **Dependencies are declared when first used.** Every version, internal or third-party, lives once in the root `[workspace.dependencies]`; member crates write `name.workspace = true`. Cargo 1.100 warns about unused dependencies and unused workspace entries, and CI fails on warnings, so the graph above is wired edge by edge as code starts using it. Today `phos-app` → `phos-core` and `phos-app` → `phos-updater` exist.
- **Shared lints** (`[workspace.lints]`, every crate opts in with `[lints] workspace = true`):
  - `unsafe_code = "deny"`. Only `phos-platform-macos`, `phos-decklink-sys` and `phos-ndi-sys` opt out, with `#![allow(unsafe_code)]` at the crate root. Another crate that needs unsafe does the same with a comment saying why.
  - `clippy::undocumented_unsafe_blocks`: every `unsafe` block needs a `// SAFETY:` comment.
  - `clippy::unwrap_used`, because a panic on the render, output or audio thread takes a live service down. Use `?`, or `expect("why this cannot fail")` for real invariants. Tests may unwrap (`clippy.toml`).
  - `clippy::dbg_macro`, `todo` and `unimplemented`, so no debugging leftovers or panicking placeholders reach a build.
  - `clippy::all` and `rust_2018_idioms`.
- **Version:** `phos_core::VERSION` is `PHOS_VERSION` when set at compile time (release builds, via `cargo xtask dist`), otherwise the Cargo version `0.0.0`.
- **App shell modules** (`crates/phos-app/src/`): `shell.rs` (winit `ApplicationHandler`, repaint scheduling, menu events), `gpu.rs` (device, window surface, egui painter), `menu.rs` (menu bar and `MenuAction`), `theme.rs` (palette, the Mac's accent colour and egui visuals), `fonts.rs` (SF Pro and SF Mono from the system, bundled Inter and JetBrains Mono behind them; ADR-030), `symbols.rs` (SF Symbols as cached egui textures, drawn by `phos_platform_macos::appearance`), `kit.rs` (the shared widgets: icon buttons, segmented pills, number fields, foldable sections, form rows, the override dot), `logging.rs` (log files, panic hook, crash reports), `ui.rs` (egui UI; view state only), `update.rs` + `update_dialog.rs` (update checks on background threads, the update dialog), `settings.rs` (per-Mac preferences), `licences.rs` (About → Licences).
- **Settings for now:** `settings.json` (§12) is read and written by the app shell directly, because there is no engine yet. When the engine arrives (M1) it moves behind a `settings.set` command like every other change.
- **Logging** (`logging.rs`, M0-04): `tracing` with a daily rolling file `~/Library/Logs/Phos/Phos.YYYY-MM-DD.log`; the last 14 days are kept. A background thread writes the file, so logging never blocks a real-time thread. `log` records from wgpu and winit are captured too. Debug builds also log to stderr. UTC timestamps. Filter: `PHOS_LOG` (default `info`, GPU crates at `warn`).
  - **Crash reports:** a panic hook (any thread) and a fatal error returned from `main` both write `crash-<UTC>.log` with the version, thread, location and backtrace.
  - **Every way out flushes the log:** the end of `main`, and `ApplicationHandler::exiting`, because Quit from the Dock (AppKit `terminate:`) ends the process without returning from the event loop.
  - **Help → Reveal Logs in Finder** opens the folder.
- **Profiles:** dependencies build at `opt-level = 2` even in debug builds, because image, video and GPU code is unusable at opt-level 0. Our own crates stay at 0 for fast rebuilds.

## 4. Domain model (`phos-core`)

```rust
struct Project {
    schema_version: u32,
    screens: Vec<Screen>,                 // column order in UI
    scenes: Vec<SceneDef>,                // global ordered list, grouped by section
    sections: Vec<SceneSection>,          // header rows of the scene list (FB-08)
    sources: IndexMap<SourceId, Source>,  // reusable elements (OBS "sources")
    timers: IndexMap<TimerId, TimerDef>,
    messages: IndexMap<MessageId, StageMessage>,
    screen_scenes: HashMap<(ScreenId, SceneId), SceneInstance>,
    settings: ProjectSettings,            // global mode (Studio/Direct), default transition, etc.
}

struct Screen {
    id, name, canvas: Size, fps: FrameRate,       // 50, 59.94, 60, 25, 29.97, 30
    outputs: Vec<OutputBinding>,                   // empty = placeholder; each: Display{uuid} | DeckLink{device, name, mode} | Ndi{name} (+ engaged flag)
    mode_override: ModeOverride,                   // Inherit | Studio | Direct
    linked: bool,
    transition: TransitionSpec,                    // kind + duration
    audio_route: AudioRoute,
}

struct SceneDef { id, name, color, hotkey: Option<..>, section: Option<SectionId> }
struct SceneSection { id, name, color: Option<Rgba>, collapsed: bool }   // shared by every screen
struct SceneInstance { excluded: bool, items: Vec<SceneItem> }   // items bottom→top = z-order

struct SceneItem {
    id, source: SourceId, name: Option<String>,
    transform: Transform,       // px: pos, size, rotation, crop, anchor
    opacity: f32, visible: bool, locked: bool, blend: BlendMode,
    overrides: PropertyBag,     // sparse; see inheritance
}

struct Source { id, name, kind: SourceKind, props: PropertyBag /* global defaults */ }
enum SourceKind {
    Color, Image{path}, Video{path, loop, in_out}, Slideshow(Slideshow{slides, size, interval, transition}),
    Text, Timer{timer: TimerId}, Clock, StageMessage, LyricsCurrent, LyricsNext,
    BibleVerse, BibleReference, BackgroundAudio{playlist},
    Camera{device_uid}, DeckLinkIn{device, name}, NdiIn{name}, ScreenCapture{target},
    NoInput,   // live video without its input yet (FB-21)
}
```

**As built (feedback batch B): sections and built-in elements.**
- *Sections (FB-08).* A section is a header row: every scene below it, up to the next header, is in it; scenes above the first header have none. The model stores membership (`SceneDef.section`) plus the section order, and `Project::order_scenes` keeps `scenes` grouped (no section first, then each section's scenes in section order), after every command and on load. Commands: `section.create {name, color?, scene?}` (with `scene`, the header goes right above it and takes it and the scenes below it in its section), `section.update`, `section.delete` (its scenes join the section above), `section.move` (with its scenes), `section.set_collapsed` (shared by every column, saved, undoable like any edit). `scene.move {scene, index, section?, no_section?}` counts `index` within the scene's (new) section; `scene.create` takes `after` (right below a scene, in its section) or `section` (at its end), else it goes last.
- *Built-in elements (FB-09).* `SourceKind::is_builtin`: Current and Next lyrics, Bible verse and reference, Clock and Stage message each show one thing, so a project has at most one of each (style is per placement anyway). They live in `sources` like any element, are made on first use and hidden from the library. `source.create` of a built-in kind returns the one there is, `source.delete` refuses them, and `source.update` refuses to make a second one. `Project::tidy` (on load and engine start) merges duplicates from older files into the first: each placement of a duplicate gets the duplicate's differing defaults as overrides, so it looks the same.
- *As built (FB-35): every project has its built-ins.* `Project::tidy` (and so `Project::starter`, loading and engine start) adds any built-in that is missing (`SourceKind::builtins()`), and the library lists them: the text ones under Text, the Clock under Timer. The element menu has no Duplicate or Delete for them. `source.create` of a built-in kind still returns the one there is; one that still has its default name (the kind's label) takes the name given, so scripts that create "Lyrics" and then refer to it by that name keep working.
- *Text from outside (FB-38).* `LiveState.feeds: BTreeMap<SourceId, String>` holds text from outside per text element, set by the live command `text.feed {source, text?}` (no text: back to its own). The renderer's Text arm shows the feed before the element's own text, and empty text shows nothing. Two ways in: (1) `phos-app/src/feeds.rs` reads the element props `text_url`, `text_url_path` and `text_url_every` (5 s) and fetches each URL on a background thread with ureq (platform certificates, 4 s timeout). It picks the value with `phos_core::feed::pick` (whole body, or a dotted JSON path) and sends `text.feed` when the value changes. The last value and any error are kept for the Inspector (`feeds::status`). (2) `PUT /api/v1/text/{element}` with a plain-text body, or `text.feed` over the API.
- *Padding (FB-38).* Style keys `padding` (all sides) and `padding_left/right/top/bottom` (a side's own). `TextStyle.padding = [left, top, right, bottom]`, and `rasterize` aligns and fits the text inside the layer minus the padding. In the Inspector: Padding, an "Each side" switch, and a row per side that shows the all-sides value until it has its own.
- *Hide after (FB-36).* `SceneItem.hide_after: Option<HideAfter {after_ms, fade_ms (1000)}>`, set with `item.set_hide_after`. `ScreenLive.since_ms` records when `program` went on air (`go_live`), and `Transition.from_since_ms` when the scene going out did. `Renderer::render_program` sets `on_air = (since, now)` around each scene it draws, and `scene_layers` multiplies such a layer's opacity by `HideAfter::level` (dropping it at 0) and wakes at the time and through the fade. Previews and the canvas editor draw without `on_air`, so they always show the layer. The layer list greys such a layer once `since_ms + gone_ms` has passed while its scene is the screen's program, and asks egui to repaint at that moment.
- *Copy Format (FB-32)* is UI only (`workspace/format.rs`): it remembers a layer's or element's style (for a text kind every style key, filled with the built-in value; `text_style::style_keys`/`style_value`) and, from a layer, its transform, opacity and blend. Pasting sends the existing commands as one batch: `item.set_override`/`item.reset_override` (only where the element's own value differs) and `item.update` for a layer, `source.set_prop` for an element. Text kinds share; a clock's format and a timer's don't cross.
- *Placing and pasting (FB-09).* `item.create {screen, scene, kind, name?, props?, transform?}` makes an element and places it in one step (one undo step); for a built-in kind it places the built-in one. `item.copy {item, screen, scene, independent?}` pastes a layer: the same element with its transform (scaled to the target canvas), opacity, blend and overrides, or with `independent` a new copy of the element ("<name> copy"; built-ins stay shared).

**Several outputs per screen.** A screen can feed several sinks at once, e.g. two projectors, or DeckLink plus NDI. The physical binding (display UUID, DeckLink port) is stored per Mac in settings, keyed by screen id (ADR-009), so the project file stays portable.

**Property inheritance.** `effective(item) = source.props.merge(item.overrides)`. Properties are typed: font family, size, colour, alignment, outline, shadow, box, format string, line mode, etc. The UI shows each property as inherited (hollow dot) or overridden (filled dot) and offers *reset*.

**Live state** (`LiveState`, kept apart from `Project`):
- Per screen: `program`, `preview`, active transition.
- Lyric cursor `{song, arrangement, slide}` and Bible cursor `{passage, slide}`.
- Timer runtime state and visible messages.

Live state is autosaved every few seconds for crash recovery.

**As built (M3): timers, clock and stage messages** (`phos_core::timers`):
- `TimerDef { name, kind, overrun }` with `TimerKind::{Countdown{seconds}, CountdownTo{time: "HH:MM"}, Stopwatch}`. Their running state is `LiveState.timers: TimerId → TimerLive { elapsed_ms, since_ms, running, ended }`, anchored in time like media: nothing ticks, and every reader computes the value for its own moment (`timers::read(def, live, now_ms, wall_ms)`), so all screens agree. Countdowns to a time follow the wall clock (`clock::wall_ms()`, local time of day through `jiff`), so they have no start or stop.
- Countdowns show whole seconds rounded up (5:00 until a full second has gone), stopwatches rounded down. Without overrun a countdown stops at 0:00 (Samuel's default); with it, it counts on as -0:12. The engine wakes when the next running countdown reaches zero (`timers::next_end_ms`), stops it if it has no overrun, and broadcasts `Event::TimerEnded { timer, name }` once.
- Commands: `timer.create/update/delete` (document) and `timer.start/stop/reset/set/adjust` (live). `set` sets the time shown (left on a countdown, counted on a stopwatch); `adjust` adds or removes seconds; a new kind or length resets the timer.
- Stage messages: `StageMessage { name, text }` in the project; `LiveState.message: MessageLive { current, previous, since_ms }` with `MessageContent::{Saved{message}, Text{text}}`. One is on air at a time: showing another replaces it (Samuel), and `previous` plus `since_ms` drive the crossfade. Commands `message.create/update/delete` and `message.show`, `message.show_text` (typed for the moment), `message.hide`. `{Timer name}` in a message is replaced by that timer's time on screen (`timers::expand_timers`).
- Text style properties (keys in `props::keys`): font family, `font_weight` (100–900, default 400; FB-52), size, colour, bold (at least weight 700), italic, `underline`, `strikethrough` (FB-52), align, valign, line height, auto-fit, outline width and colour, shadow (on, colour, blur, offset), box (on, colour, padding, corner radius), plus `format` (timers, clock), `overrun_color` (timers) and `fade_ms` (messages, later lyrics and Bible). Each is inherited from the element or overridden per placement, like every property.

**As built (FB-20, ADR-022): themes and scene actions.**
- *Themes.* `Project.themes: Vec<Theme {id, name}>`, in the order the user gives them. "Default" is built in: `ThemeId::DEFAULT` is the nil UUID, never stored in `themes`, and means "the element's own file". `LiveState.theme` is the one theme on air for every screen. An image or video element (`SourceKind::themeable`; since FB-10 not a slideshow: themes change nothing on one) can have a file per theme in `Source.theme_files: ThemeId → path`; a screen's own override of the element still wins over it.
- *Late resolution.* Nothing is copied when the theme changes: readers resolve the path when they draw or load. `Source::theme_key(theme)` is the theme when the element has a file for it, else Default; `Source::kind_in(theme)` is the element's kind with that file swapped in; `Source::all_kinds()` gives every variant, so the image loader and slideshow watcher preload every theme's files and a switch shows them at once. A video has a player per `(SourceId, ThemeId)` that is shown, and the render thread keys video textures the same way.
- *Which theme a scene is drawn in.* Program is drawn in `live.theme`. Preview is drawn in `Project::theme_of(preview, live.theme)`: the theme the cued scene will set (its last Set theme action, if that theme still exists), else the one on air, so the operator sees what Transition will put on air. A fading-out scene is drawn in `Transition.from_theme` (None: the theme on air).
- *Switching crossfades.* `theme.set` (live, not undoable) changes `live.theme`; each screen whose program shows an element with a different file in the new theme gets a transition from its program to itself with `from_theme` set to the old theme, using the screen's own transition (a Cut screen switches at once). Screens taking a scene in the same command keep their scene transition and only get `from_theme`.
- *Visibility per theme (FB-25).* `Source.themes: Option<BTreeSet<ThemeId>>`: `None` (the default) shows the element on every theme; a set shows it only while one of those themes is on air (`ThemeId::DEFAULT` included), in every scene that uses it. `Source::shows_in(theme)` is the one check: the renderer skips the item when drawing a scene in a theme it doesn't show in, and `live::on_air_by_screen` leaves it out (so a hidden video stops and its sound goes quiet). A theme switch that shows or hides an element on a program gets the same crossfade as a file change. `theme.delete` takes the theme out of the sets; an element left with an empty set shows on no theme (the Inspector warns).
- *Scene actions.* `SceneDef.actions: Vec<SceneAction>`: `SetTheme{theme}` and `Timer{timer, op: start|stop|reset|set, seconds}`. They run in `apply::on_air` when a command actually changes a screen's program to that scene: a click in Direct mode (`scene.cue`), `scene.take`, the Transition (`screen.transition`, `transition.all`). Each scene's actions run once per command even when several linked screens take it, in scene-list order. Taking the scene that is already live runs nothing.
- *Commands.* `theme.create {name}` (replies with the id), `theme.rename`, `theme.delete` (also removes its files and Set theme actions; if it was on air, Default goes on air), `theme.move {theme, index}`, `theme.set {theme}` ("default" or the nil id for Default); `source.set_theme_file {source, theme, path?}` (no path: back to the element's own file); `source.set_themes {source, themes?}` (FB-25, below); `scene.add_action {scene, action, index?}`, `scene.update_action {scene, index, action}`, `scene.remove_action {scene, index}`. Status carries `themes` (Default first) and `theme`.

**As built (FB-30): time formats.** `timers::TimeFormat` writes durations (timers, the video countdown) and times of day (clocks) from the `format` property: `auto` (4:59, 1:04:59 from an hour), `min` (whole minutes rounded up) or a pattern of `H`/`HH`, `h`/`hh` (1–12 on a clock), `m`/`mm`, `s`/`ss` and `a`, with 'quoted' text kept as is. In a duration the largest unit present counts everything above it (`m:ss` gives 64:59); a countdown past zero gets a minus sign. `TIMER_PRESETS` and `CLOCK_PRESETS` are what the Inspector lists, then Custom…. The old stored values keep working (`h:mm:ss`, `HH:mm`, `h:mm a`, …); only the old "minutes only" value `mm:ss` now pads to 04:59 below ten minutes (the preset 64:59 is `m:ss`).

## 5. Command bus and engine

- `enum Command` covers **every** mutation and action. It is serde-tagged (`{"type":"scene.take", …}`) and has a JSON Schema via `schemars`. Examples:
  - `scene.create`, `scene.cue`, `scene.take`, `screen.transition`, `transition.all`
  - `item.add`, `item.create`, `item.copy`, `item.update_transform`, `item.set_override`, `item.reset_override`, `item.reorder`
  - `section.create`, `section.update`, `section.delete`, `section.move`, `section.set_collapsed`
  - `source.create`, `source.update`
  - `lyrics.show_slide`, `lyrics.next`, `lyrics.prev`, `lyrics.clear`
  - `bible.show`, `timer.start`, `timer.reset`, `message.show`, `output.engage`
  - `slideshow.next`, `slideshow.previous`, `slideshow.go_to`, `slideshow.play`, `slideshow.pause`
  - `project.save`, `undo`, `redo`
  - `batch {commands}` (FB-18): project edits applied in order on one copy, kept only when all apply, as **one undo step**; the reply has `replies`, one per command. Live, output, library and history commands, and batches, are refused inside. A batch whose edits all merge (several layers dragged together) merges like a single edit. The UI's multi-select sends its batch actions this way, so the API and Companion can too.
- **Engine actor** (its own thread):
  1. Receive `(Command, Origin)` from a crossbeam channel.
  2. Validate and apply it to `Project`/`LiveState`.
  3. Push an undo record (for document edits only, not live actions).
  4. Emit `Event`s to subscribers (UI, API WebSocket, Companion feedback).
  5. Publish an `Arc<Snapshot>` through `ArcSwap`.
- **Readers never lock.** The render thread loads the latest snapshot each frame, and the UI does the same each repaint.
- **Golden rule:** the UI never mutates state directly; it sends Commands. This guarantees API parity, and it lets MCP tools be generated from the same schema later.
- **References** accept an id *or* a unique name (`"scene": "welcome"`), so the API stays friendly for Stream Deck and Companion.

## 6. Threads and frame flow

```
Main thread (AppKit/winit) ── egui control window ── creates output windows
        │ Commands                        ▲ Arc<Snapshot>
        ▼                                 │
Engine actor ── Events ──► API (tokio) ── WebSocket/REST ── Companion / web remote / MCP
        │ Arc<Snapshot> (ArcSwap)
        ▼
Render thread (owns wgpu Queue)
  for each canvas whose deadline is due:
     collect layers → upload/import textures → draw → (transition mix) → program texture
     → present to display surface | readback ring → DeckLink/NDI sink
Media workers: decode video/images → IOSurface-backed textures → handed to render
Audio RT thread: sources → per-screen bus → CoreAudio device / DeckLink & NDI embedding
```

- **Pacing:** each canvas has its own `fps`.
  - Display outputs present with vsync on their own display.
  - DeckLink uses scheduled playback with a preroll of 3 frames, and its completion callbacks drive the deadlines.
  - NDI runs on a timer clocked at the canvas rate.
  - Preview canvases render only when visible, throttled to the UI rate.
- **Video import (macOS):** AVAssetReader produces a CVPixelBuffer (NV12 or P010). CVMetalTextureCache turns it into an MTLTexture, which is wrapped as a wgpu texture through the hal interop. A YUV→RGB shader applies the BT.709 or BT.2020 matrix and range.
  - **As built (M2-06), first version:**
    - AVAssetReader asks VideoToolbox for **BGRA** pixel buffers, so the hardware decoder applies the colour matrix and range. Each frame is copied once into a `Vec`, then `write_texture` uploads it into a `Bgra8UnormSrgb` texture per video source.
    - At 1080p30 a debug build used about 21 % CPU, with no dropped frames.
    - The zero-copy IOSurface/CVMetalTextureCache path above is the optimisation for 4K60 when it is needed. It does not change the API (`phos_media::VideoOpener`/`VideoReader`).
  - One `VideoPlayer` thread per video source (shared by every placement) follows a playhead computed from `LiveState.media` and `clock::now_ms()`. It decodes just ahead and reopens the file for restarts, loops and jumps. Frames go to the render thread as `RenderMessage::VideoFrame`.
  - Videos play while their scene is on a program, in a preview or fading out. Each one gets a player then; preview-only videos stand on their first frame.
- **Readback (DeckLink/NDI):** a compute shader converts RGBA → UYVY (8-bit) or v210 (10-bit) on the GPU. The result goes through a ring of 3 mapped staging buffers to the sink thread, so the CPU never blocks the GPU.
- **Colour:** work in linear light with sRGB textures. Outputs are Rec.709/sRGB. HDR is out of scope for v1.
- **As built (M2):**
  - `phos-render::Compositor` draws layers (rotated quads with crop, opacity, Normal/Add/Multiply/Screen) onto `Rgba8UnormSrgb` canvases; textures hold straight alpha and the shader outputs premultiplied. Images get alpha-weighted mipmaps.
  - `Renderer` turns a scene into layers and a screen's program into pixels, including fade (exact additive crossfade), dip to colour, and the panic states. Text is shaped and rasterised by cosmic-text with system fonts (loaded on their own thread) and cached as textures.
  - `thread::RenderThread` owns the renderer. Each screen has a deadline at its fps and is drawn only when it is due *and* something it shows changed (snapshot revision, a running transition, new images or fonts). The UI gets an `Rgba8Unorm` view of each canvas (egui treats samples as gamma-encoded) through `register_native_texture`. Textures the UI shows (monitors, the canvas editor) are dropped with `Compositor::release`, never `destroy()`d: the UI may still submit a frame that samples one after the render thread moved on, and a destroyed texture in a submission is a wgpu validation error, which panics (FB-01). Output surfaces are presented right after their screen is drawn, letterboxed.
  - The canvas editor gets its own canvas: `RenderMessage::Editor(Some((screen, scene)))` makes the render thread draw that scene (no transition, no panic) into an extra target whenever the snapshot changes, shared as `RenderThread::editor`. The editor widget (`phos-app/src/canvas_editor.rs`) only returns actions; every move is an `item.update` command, and the engine merges a drag into one undo step.
  - Transitions are timed with `phos_core::clock::now_ms`, shared by the engine (start time) and the render thread.
  - Output windows are created on the main thread (`phos-app/src/outputs.rs`); their surfaces are handed to the render thread, and a window is dropped only after the render thread let go of its surface.
  - **Configuring a surface can fail (FB-64).** wgpu waits for an idle GPU first and gives up when another thread submits meanwhile (the window and the render thread share a queue); uncaught, that error is a panic. Always use `phos_render::surface::configure`, which tries again, and don't draw to a surface whose configure failed (`stale`).
  - **Quitting (FB-64).** `Media`'s drop waits (at most 5 s) for the follower and device threads, which own the DeckLink, NDI and stream outputs and the inputs. A driver still calling back while the process ends is a crash. So (FB-65) the process also ends with `phos_platform_macos::process::end` (`_exit`) instead of returning from `main`: no library's exit handlers run while its threads do. Everything that must be saved goes before it, in `App::exiting`. Dropping a video or sound player waits at most 250 ms for its thread (`video::end_soon`), because opening a file can take many seconds and the follower thread also owns the outputs.
- **As built (M3): text components.**
  - `phos_render::text` rasterises styled text on the CPU (cosmic-text, system fonts plus the bundled Inter registered with `text::add_font`): the weight of a typeface (the family's nearest face; FB-52; a variable font is drawn at that weight on its `wght` axis), bold and italic, underline and strikethrough, horizontal and vertical alignment, line height, auto-fit (a binary search for the largest size that fits; it never breaks words), an outline from an exact Euclidean distance transform, a soft shadow (three box blurs), and a rounded box fitted around the text. Effects are computed only around the text. The Typeface list comes from `font_families`: each face under the font's own subfamily name, a variable font's named instances along `wght` (read with skrifa, since fontdb lists a variable file once, at its default weight), normal-width faces only when a family has them, and no name twice (FB-61).
  - **Text thread:** fonts load and text is rasterised on `phos-text`, not the render thread. A layer whose text changes keeps its previous texture until the new one arrives (`Renderer::poll_text`, which makes the screens redraw); only a layer with nothing to show yet waits. A 360 px outlined countdown went from 185 ms to 0.5 ms of render-thread time per tick (debug build); in a release build the rasterising itself takes about 10 ms on the text thread.
  - Timer, clock and stage message layers ask for a redraw exactly when their text changes next (`Renderer::wake_ms`): the next second of a running timer, the next minute (or second) of the clock, every frame while a message crossfades. A countdown at zero uses the placement's overrun colour.
  - A stage message crossfades in, out and between messages over its placement's `fade_ms` (400 ms for new elements), from `LiveState.message`, the same way on every screen.

## 7. Media sources

- **Images:** ImageIO decode (HEIC, PNG, JPEG, TIFF, WebP, PSD flattened) on a worker, then upload with mipmaps.
- **Live reload:** watch the *parent directory*, because Dropbox and other editors replace files with an atomic rename. After debouncing (about 100 ms):
  - Re-stat the file.
  - If `st_flags & SF_DATALESS` is set, flag "online-only" in the UI. Do *not* trigger a download storm.
  - Try to decode, retrying with backoff while the file is incomplete. Keep the last good texture meanwhile.
  - A file is wanted by its path only (FB-50): moved, renamed or deleted, its texture is dropped after a 250 ms grace (for delete-then-write saves), so its layers go transparent, and it is Missing until a file is at that path again (watched folder plus a recheck every 3 s). Shown files are also stat-checked every 3 s in case an event is missed.
  - Swap the texture atomically on the next frame.
- **Video:** AVAssetReader with hardware decode; loop and in/out points; audio track → audio graph. One decoder per *source*, shared by every placement.
- **As built (FB-29): trim, end and the video countdown.**
  - `SourceKind::Video {path, looping, playback}`, with `Playback {in_ms, out_ms?, end: hold | fade_clear | fade_black, end_fade_ms (1000)}` (omitted from the JSON when default, so older files read unchanged). `Playback::span/length/left/end_level` hold the math.
  - The live position (`MediaLive`) counts from the cut-in point. `phos_media::Playhead` carries `in_ms`, `out_ms` and `fade_out_ms`, and `file_time` maps the position into [cut-in, cut-off], wrapping when looping and holding at the cut-off point otherwise. The video player needs nothing else. The audio streamer reopens at the cut-in point when it loops, drops sound past the cut-off point, and ramps the sound to silence over the end fade.
  - The media follower sends `RenderMessage::VideoLength` once per player. The renderer keeps the lengths per (source, theme) and applies the end: `fade_clear` multiplies the layer's opacity by `end_level`, `fade_black` its tint, waking every frame during the fade.
  - `SourceKind::VideoCountdown {video}` (checked to point at a video element): the renderer shows the video's time left, rounded up, in the element's `format`, while the video is on air on a screen (`live::media_on_air`, not when it is only played or scrubbed in the Inspector) and its length is known; otherwise nothing. `video: None` (batch N) means any video on air: `live::countdown_videos` lists the candidates, and the renderer shows the one with the most time left.
  - `media.seek {source, position_ms}`, a live command, moves the position (from the cut-in point), keeping play or pause. The Inspector's timeline (`workspace/video.rs`) seeks while dragging and changes the trim with one `source.update` when a handle is let go.
- **As built (M2-05):** `phos_media::ImageLoader` (decoder behind the `ImageDecoder` trait; `phos_platform_macos::image::ImageIo` applies EXIF orientation and converts to sRGB, up to 8192 px). Before decoding a file changed in the last 5 s, it checks that the file ends where its format says (PNG IEND, JPEG EOI, GIF trailer, ISO-BMFF box sizes), because ImageIO draws truncated files without complaint. Watcher read events are ignored (inotify reports them). An atomic replace shows in about 75 ms.
- **Slideshow:** an explicit list *or* a watched folder (new files appear automatically), with interval and transition. `next` and `prev` commands are available. (FB-10 replaced this with slides as mini scenes; see As built (FB-10) below.)
- **As built (M2-12):**
  - `SourceKind::Slideshow {folder?, files, interval_ms, fade_ms}`.
  - The position is live state, anchored in time: `LiveState.slideshows[source] = {slide, since_ms, playing, from}`. The slide shown is computed from `clock::now_ms()` (`SlideshowLive::at`), so auto-advance needs no timer, and every screen showing the slideshow shows the same slide. Slide numbers wrap modulo the slides that exist, which only the media side knows.
  - `phos_media::SlideFolders` lists each folder (images only, natural name order, hidden and `~` files skipped), watches it, and lists it again 150 ms after changes, plus every 3 s. A new file showed up in about 190 ms.
  - The app's media follower decodes only the slides around the current one (previous, current, two ahead) and looks again every 500 ms. The renderer fits each slide inside the layer, dissolves the previous slide out (previous at full opacity, the new slide fading in on top: exact for opaque slides), keeps the last slide up while the next one loads, and tells the render thread when to wake (`Renderer::wake_ms`), so a still slideshow costs nothing between slides.
- **As built (FB-10, slides as mini scenes):**
  - `SourceKind::Slideshow(Slideshow)` (`phos-core/src/slideshow.rs`): `slides: Vec<Slide>`, `size` (1920×1080), `interval_ms` (5000), `transition: TransitionSpec` (Fade 1 s). A `Slide { id: SlideId, name, content, time, transition }` is `Designed { items: Vec<SceneItem> }`, `Folder { folder }` or `Images { files }`; `time` is `Show`, `Ms(u32)` or `UntilVideoEnds`; `transition: None` is the slideshow's. Old files (`folder`, `files`, `fade_ms`) read into one folder or images slide (`SlideshowFile`, `#[serde(from)]`).
  - **Timeline.** `Slideshow::timeline(facts) -> Vec<SlideStep { slide, image, time_ms, fade_ms }>`: a designed slide is one step, a folder or images slide one per image. `SlideshowLive::at(now, &steps) -> SlidePosition { current, since_ms, previous, fade, next_change_ms }` walks the steps' own times (never under `MIN_SLIDE_MS`). What only the media side knows (images per folder slide, video length per until-its-video-ends slide) is `SlideFacts`, reported by the app's media follower with the live command `slideshow.facts` and kept in `LiveState.slide_facts`.
  - **Commands:** `slideshow.update`, `.slide_add`, `.slide_update`, `.slide_move`, `.slide_duplicate`, `.slide_remove`, `.item_add` (a library element), `.item_create` (a new one, like `item.create`), `.item_copy` (a layer of a scene or slide, like `item.copy`; FB-62), `.facts`, and `.go_to {slide | name}` (a step, or a slide by name or id). Slide layers are `SceneItem`s: `Project::item_list_mut`, `slide_item` and `item_canvas` find them, so every `item.*` command works on them.
  - **On air.** `live::slides_on_air` gives the slides shown (and the one fading out) with when each came up; `live::slide_layers` their visible layers (and the next slide's, for preloading). `live::media_state` derives a slide video's position from its slide's start unless it has its own `live.media` entry, so it plays from its cut-in each time; `scene_media_on_air` (scenes only) drives `follow_media`. Inputs and video players include the layers of the slides shown and the next one.
  - **Renderer.** A designed slide is drawn with its own layers (`items_layers` with `in_slide`, no themes, hide-after counted from the slide's start) into a transparent canvas per `(SourceId, SlideId)` at the slideshow's size (`slide_canvases`, freed after `TEXT_TTL` unused). Canvases hold premultiplied colour, so their layers set `Layer::premultiplied` and the shader skips its own premultiply (`flags.x`). `slide_layers` composes previous and current: Cut, Fade (previous under, current at `fade`) or Dip (a colour over the layer's box, the previous out in the first half, the current in in the second). `Renderer::render_slide` draws one slide for the canvas editor.
  - **Canvas editor.** `render::thread::EditTarget::{Scene(screen, scene), Slide(source, slide)}` is what `RenderMessage::Editor` and `EditorView` carry; the app's `CanvasEditor` holds one. `workspace/slides.rs` has the slideshow Inspector and `slide_editor_panel`; the + menu, `create_item` and `place` take an `EditTarget`. File drops on a slide use `DropTarget::Slide` (`slideshow.item_create`).
  - **Slide tiles (FB-10b).** The Inspector records which slideshow it drew (`Workspace::slide_tiles_target`); the shell sends `RenderMessage::SlideThumbs(Option<SourceId>)` and tells the media follower, which also decodes the first image of each folder or images slide (`Renderer::slide_thumb_images`). The render thread keeps a 256 px wide target per slide (the first `MAX_SLIDE_THUMBS` = 60; textures of slides still there are kept when the list changes) and draws them with `Renderer::render_slide_thumb` (a designed slide's layers, the canvas stretched over the small target; an image fitted, black while it loads). It redraws on a new revision, and for images, text and video frames arriving at most every 250 ms. The views go out like `EditorView` (`SlideThumbs {source, slides, generation}`), and `EguiPainter::sync_slide_tiles` registers them as egui textures when the generation changes.
  - **Remotes.** `status::Status.slideshows` lists each slideshow with its slides by name (`Slide::label`), the slide shown, `playing` and `on_air`.
- **As built (slideshow feedback, ADR-028):**
  - Every slide is designed. `Slide.image: Option<SlideImage { file, followed }>` marks a slide made from an image: its first layer is a `slide_only` Image source with `fit = "contain"` (`slideshow::image_slide`). `SlideContent::Folder`/`Images` are input only; `slideshow::settle` (end of `apply`, `Project::tidy`) expands images into slides and turns a folder into `Slideshow.follows: Vec<FollowedFolder { folder, known: BTreeSet<String>, after: Option<SlideId> }>`. `drop_unused_slide_images` removes slide-only sources no slide uses.
  - The media follower lists `Slideshow::folders()` (the follows) with `SlideFolders` and, when a listing differs from `known` and the folder exists, sends `slideshow.folder_sync { source, folder, files }` (`Effect::Live`). `slideshow::sync_folder` inserts new names after the folder's last followed slide (else after `after`), removes the slides of gone names that are untouched (only their own image), and keeps the playhead on the shown slide (`keep_slide_shown`). `slideshow.unfollow` stops following (its slides become plain image slides).
  - `Slideshow::timeline` is one step per slide; `SlideFacts` holds only video lengths. `resolve_source` skips `slide_only` sources by name. `Renderer::image_paths` skips them; `wanted_images` adds `Renderer::slide_images` of the slides around the current one, the tiles' (`slide_thumb_images`) and the edited slide's (`media::SlideTilesFor = (SourceId, Option<SlideId>)`). `slide_layers` holds the last whole slide (`shown_slides`) up to `HOLD_LOADING_MS` while the current slide's images load. The Image layer honours `keys::FIT == "contain"` (letterboxed in its box, after the crop).
  - **Slideshow editor.** `EditTarget::Slide` in `workspace/slides.rs::slide_editor_panel`: LAYERS over a SLIDES column (`editor_slide_list`, the same tiles with `TilePlace::Editor`: a click switches the edited slide without changing what is on air). `Workspace::open_slide_editor` keeps the Inspector on the slideshow (`selected_source`) and the edited slide (`selected_slide`); `edit_slideshow` picks the selected, shown or first slide. Entry points: the Inspector's Edit Slideshow…, the library's and a scene layer's right-click.
- **Pictures keep their shape (FB-44):** `keys::FIT` on an element or as a layer override: `contain` (Fit), `cover` (Fill) or `stretch`; unset is Stretch, so older projects look the same, and `SourceKind::default_props` gives new images and videos `contain`. The renderer's picture branch (images, videos, live inputs) shrinks the layer rect for `contain` and narrows the UVs for `cover`, after the crop. Placing: `Workspace::run` passes every command through `shape_new_layers`, which gives `item.create`, `item.add`, `slideshow.item_create` and `slideshow.item_add` of an image or video without a transform `Transform::fitted(shape, canvas)`. The shape comes from a `ShapeReader` the shell hands the workspace (`media::MediaShapes`: `ImageDecoder::shape`, a 512 px ImageIO decode on macOS, or `VideoOpener::open(..).info()`; cached per path, modification time and length; online-only files skipped). Reset to Original is an `item.update` with `Transform::with_shape`. Commands sent from outside keep the whole-canvas box, with the picture fitted inside it.
- **A–Z (FB-45):** `workspace::by_name` (natural order through `phos_media::slides::natural_cmp`, case folded), `library_order` (built-ins in `SourceKind::builtins()` order, then by name) and `timers_by_name` sort the lists that have no order of their own. The model's `IndexMap`s keep creation order.
- **Files from Finder (FB-27):** `workspace/drop.rs`. egui-winit puts winit's `HoveredFile`/`DroppedFile` into `RawInput`. winit 0.30 on macOS sends no position during a drag from another app, and AppKit sends the window no mouse moves, so while files hover or drop the shell asks `phos_platform_macos::displays::mouse_in_window` (`mouseLocationOutsideOfEventStream`, converted to the content view's top-left points) and adds a `PointerMoved`, and keeps redrawing while files hover. Drop zones (a scene row, a scene's LAYERS, the canvas editor's canvas, the Elements tab) register with `file_drop_zone`, light up while hovered, and the last one under the pointer gets the drop at the end of the frame: one `batch` of `item.create` (on a scene, the last file on top) or `source.create` (Elements). A folder becomes a slideshow of that folder, an image, video or sound file its element by extension (`FileKind::of_path`); other files are skipped with a notice. Paths are referenced, never copied.
- **Camera/capture:** AVCaptureSession. **DeckLink in:** SDK capture callbacks. **NDI in:** recv thread. **Screen capture:** ScreenCaptureKit `SCStream`, which needs the Screen Recording permission.
- **As built (M7-05, M7-06, M7-07, ADR-021):**
  - `SourceKind::Camera {device_uid, name, format?}`, `ScreenCapture {display_uuid, window?: {app, title}, cursor}` and `NdiIn {name}`. A camera is found by its unique ID, or on another Mac by its name; a window by its app's bundle ID and title, falling back to the app's front window.
  - Behind `phos_media::live::{Cameras, Screens}`: `phos_platform_macos::camera::AvCameras` (an `AVCaptureSession` per input, BGRA from AVFoundation, the device locked while the session starts so a chosen format sticks; the standard rates inside a device's ranges are offered too) and `screen::ScreenCaptureKit` (an `SCStream` per input, sRGB BGRA, scaled down to at most 2560×1440, up to 60 fps). NDI input is a receive thread in the app (BGRX/BGRA, made opaque).
  - `crate::inputs::Inputs`, on the media follower thread: an input runs while its element is placed in any scene; its latest picture is kept, and sent as `RenderMessage::VideoFrame` while shown (program, preview, fading out, canvas editor). Opening runs on a thread of its own; failures and lost devices are retried every 2 s. Statuses (`Starting`, `Live`, `NoSignal`, `NeedsPermission`, `NotConnected`, `NoNdiRuntime`, `Unused`, `Failed`) go to the Inspector. `DeviceLists` refreshes cameras, NDI sources and (while a picker is open) windows every 2 s.

- **As built (FB-21, live video):** every live input is one *live video* element (`SourceKind::is_live_video`): `Camera`, `ScreenCapture`, `NdiIn`, `DeckLinkIn`, or `NoInput {sound}` while none is chosen. "+ Live video" makes a `NoInput` element, which draws black and runs no capture (status `InputStatus::NoInput`). Choosing an input is a `source.update` with the new kind: the element keeps its id, so its layers in every scene (position, crop, opacity) stay, and the UI carries "Play its sound" over (a camera's chosen sound input too, from camera to camera). It keeps its name unless it was still named after its old device. The runner sees a new picture key and restarts the capture; on air that is a cut. DeckLink inputs join the same picker with M7-03.

## 8. Outputs (`OutputSink` trait)

```rust
trait OutputSink { fn describe(&self) -> OutputInfo; fn submit(&mut self, frame: FrameRef, audio: AudioSlice); fn timing(&self) -> Timing; }
```

- **Display:** a borderless fullscreen winit window on the matching `NSScreen` (stable identity: `CGDisplayCreateUUIDFromDisplayID`).
  - Hot-plug is handled: when a display disappears, the screen falls back to placeholder and shows a warning. When it returns, the screen reattaches.
  - The cursor is hidden, and the output window is excluded from Mission Control.
- **As built (M2-07, M2-15):** bindings (`phos_core::outputs`) live in `outputs.json` in Application Support, per Mac; `live.engaged` says which are on air, and every launch starts with all outputs off. Commands `output.add/remove/engage/disengage`. The window is borderless at `NSStatusWindowLevel` (above the menu bar), joins all Spaces, ignores the window cycle, and hides the cursor; focus returns to the control window. Displays are rescanned every 2 s (hot-plug) and named by `NSScreen.localizedName`. The updater's live guard follows `Outputs::any_engaged`.
- **DeckLink:** enumerate devices and sub-devices (each connector of a Duo or Quad is its own device). Each port has its mode (1080p50, 2160p50, …), scheduled playback, 8 or 16 channels of embedded audio, and keying later.
- **As built (M7-01 to M7-03, ADR-024):**
  - **Driver.** `phos_decklink_sys::DeckLink::load` opens `/Library/Frameworks/DeckLinkAPI.framework` at runtime (`PHOS_DECKLINK_FRAMEWORK` names a stand-in for tests). It uses the entry points and interface versions Desktop Video 14 has (`CreateDeckLinkDiscoveryInstance_0003`, `IDeckLinkOutput_v14_2_1`, `IDeckLinkInput_v14_2_1`, `IDeckLinkProfileAttributes_v15_3_1`, …), which 15 and 16 still answer to (FB-22). It reads the version (`BMDDeckLinkAPIVersion`) and refuses a driver older than 14 with a clear message; a missing driver is looked for again every 2 s, a too-old one is remembered until restart.
  - **Connectors.** `devices()` lists each sub-device (each connector of the 8K Pro, as Desktop Video Setup's profile sets them up) with its id (persistent ID and sub-device index, stable across restarts), name, and the modes it can play out and capture. **Connectors stay open (FB-65):** the driver reports each one as it arrives or leaves (`IDeckLinkDiscovery`), Phos reads it once and never releases it, not even when it is unplugged. Never list them with `IDeckLinkIterator`: that opens and closes every connector each time, and closing one now and then ended the app (a mach port gone while libdispatch watched it). A changed card profile (Desktop Video Setup) shows after a restart of Phos. The device-list thread copies the list every 2 s (`inputs::Devices.decklink`, a `decklink::Driver`); THIS MAC shows "Desktop Video 14.2.1 · n DeckLink connectors".
  - **Outputs.** `OutputTarget::DeckLink {device, name, mode}`, serde `decklink`; one output per connector across all screens. `mode` is a four-character code (`Hp50`); empty is the mode that fits the screen (`phos_decklink_sys::pick`: same size and rate, else same rate at the closest size, never interlaced when a whole-frame mode exists). `output.update` changes it (an output keeps its kind). `crate::decklink::DeckLinkOutputs` (media thread) starts one `Output` per engaged binding: the render tap reads the program back at the mode's size (`RenderMessage::Tap.size`: scaled and letterboxed on the GPU when it differs), and scheduled playback keeps 3 frames queued; each completion callback refills the frame that came back with the newest picture and queues it one slot on (late or dropped frames skip a slot to catch up). A picture is converted only into frames that don't hold it yet, as BGRA (`bmdFormat8BitBGRA`) when the card takes it, else 8-bit 4:2:2 (Rec. 709, video range) on the CPU. A failed start (not connected, in use, no driver) shows in Screen settings and is retried every 3 s. Fill only, no sound (M7-10, M7-11).
  - **Inputs.** `SourceKind::DeckLinkIn {device, name, sound}`, serde `decklink_in`, chosen in the Input picker's DECKLINK group (FB-21). Capture starts in 1080p50 with format detection; on `VideoInputFormatChanged` it restarts in the detected mode, as 4:2:2 for YUV or BGRA (ARGB) for RGB, as the SDK's CapturePreview sample does. Frames are converted to BGRA for the video texture; frames flagged `bmdFrameHasNoInputSource` are dropped, so the element shows "No signal". Sound: channels 1–2 at 48 kHz, into the element's `LiveVoice` when "Play its sound" is on.
  - **Checked without hardware** against a stand-in driver compiled from the SDK headers (not in the repo): Rust calls it through the vtables, and it calls the Rust callbacks back as C++ virtual calls; `crates/phos-decklink-sys/tests/driver.rs` (ignored) runs the same checks against any driver.
- **NDI:** `NDIlib_send` per screen, named "Phos – <screen>". Video is UYVY or BGRA, with audio. Clocked by the canvas.
- **As built (M7-04, ADR-021):** `OutputTarget::Ndi {name}` (empty: "Phos – <screen>", following renames). The render thread's tap reads the program back after every frame drawn (three buffers in flight at most); `crate::ndi_out` runs a sender thread per engaged output that sends the newest picture as RGBX at the screen's `FrameRate::ratio()`, paced by NDI, repeating the last one while nothing changes. Screen settings show "On air · n watching". Its sound: see §9 "As built (M7-08)".
- **As built (L-03, ADR-025): livestreams.** `OutputTarget::Stream {name, server, width, height, video_kbps, audio_kbps}` (serde `stream`; 1920×1080, 6000 and 160 kbps by default; YouTube's RTMPS server prefilled). `stream.start` and `stream.stop` (one `output`, a `screen`'s streams, or all) fill `live.streaming`; `output.engage` and `output.disengage` skip streams and refuse one named. The app reports each running stream's state with `stream.report` (`live.stream_states`: connecting, live since, reconnecting and why), and `Status.streams` carries it to the remotes. `Outputs::any_engaged` counts a running stream, so the updater waits. `crate::stream_out::Streams` (media thread) starts one thread per running stream: a render tap at the stream's size (letterboxed), its own `Bus` for the screen's sound, and the screen's frame rate on its own clock: each tick it encodes the newest picture (the last one again while nothing changes) and exactly one frame's worth of sound, then hands both to the `phos_stream::Session`. The key comes from the Keychain (`phos_platform_macos::keychain`) when the stream starts; without one the row says "No stream key" and the Keychain is looked at again every 2 s.
- **Placeholder:** renders only for the monitors in the UI.

## 9. Audio (v1 scope)

- **Sources:** video audio tracks and the BackgroundAudio element (a playlist of files decoded with symphonia).
- Each screen has a **bus** with gain and mute. A bus feeds a CoreAudio output device (chosen per screen) and/or the screen's DeckLink or NDI embedding.
- The graph is built so mic and line inputs, filters and a mixer UI can be added later without a rewrite: node and edge graph, RT-safe, no allocations on the audio thread.
- **As built (M2-13):**
  - **Decoding:** AVFoundation (`AVAssetReader`) decodes the first audio track to 48 kHz stereo float, in place of symphonia. It handles AAC, video soundtracks and everything else macOS plays, and it sits behind `phos_media::audio::AudioOpener` so a Windows port can bring its own decoder.
  - **Elements:** `SourceKind::Audio {path, looping}` is a single file. A playlist (the planned BackgroundAudio) comes later.
  - **Timing:** each video or audio element on air gets one `AudioPlayer`. It follows the same playhead as the picture (`LiveState.media`) and queues about 150 ms ahead. It restarts at the playhead after a jump, a restart or drift beyond 120 ms, and goes silent at once on pause.
  - **Queues:** samples go into one lock-free rtrb queue per bus.
  - **Buses and output:** a sound output is an `OutputTarget::AudioDevice {uid}` (CoreAudio UID) bound to a screen like a display, and it plays only while engaged. Each one has a `Bus` that its cpal stream callback mixes from. That callback only `try_lock`s the voice list, reads the queues and adds, so it never waits or allocates.
  - **Gain and sample rate:** the screen's gain and mute (`screen.set_audio`) set the bus gain. Streams ask for 48 kHz, so CoreAudio switches the device to 48 kHz if it can.
  - **Scope:** only program audio plays; preview is silent. No mixer UI yet.
- **As built (M7-08, ADR-023):**
  - **A bus per consumer.** A screen's program sound goes to one `Bus` per consumer, each pulled on its own clock: a sound output's CoreAudio callback, and each engaged NDI output's sender. Every player or live voice pushes into one lock-free queue per bus, so consumers on different clocks never wait on each other. The screen's fader and mute set every one of its buses' gain.
  - **NDI out** (`crate::ndi_out`): after each picture the sender takes exactly one frame's worth from its bus (`FrameSound`: 960 samples at 50p, 1601.6 on average at 29.97, counted so the total stays exact) and sends it as planar float (`NDIlib_send_send_audio_v2`), so the pictures' clock paces the sound. Always on, after the fader (Samuel).
  - **Live inputs** (`LiveVoice`, `crate::inputs`): sound that arrives as it happens. The capture pushes 48 kHz stereo (`Resampler`: linear, any rate and channel count); a bus plays a live voice once 40 ms is queued (its jitter buffer), starts waiting again when it runs dry, and the voice drops what would queue beyond 160 ms (clock drift). `SourceKind::{Camera, NdiIn, ScreenCapture, DeckLinkIn}` have `sound` ("Play its sound", off by default); `core::live::sound_on_air_by_screen` adds them to the videos and audio. An NDI source brings its sound with its pictures (`recv_capture` with an audio frame while the voice plays somewhere). A camera records a Mac sound input with cpal: `Camera.sound_input` (CoreAudio UID), or when empty the input with the camera's name (exact, or one name starting with the other: "Cam Link 4K Audio"); it needs the Microphone permission. A screen capture asks ScreenCaptureKit for the display's or window's app's sound (48 kHz stereo, Phos's own left out); this one is set up when the stream starts, so changing it restarts the capture, while the other inputs change their sound in place (`inputs::picture`).
  - **Live sound elements (FB-41):** `SourceKind::LiveSound {input, name, channels}` plays a Mac sound input (Dante Virtual Soundcard, an audio interface) in the scenes it is placed in, like a camera's sound. `crate::live_sound` records each input once (cpal, all its channels, found by UID then by name) and fans it out to each element's `LiveVoice`, which picks its two channels (`Resampler::pick`; one channel for mono). Each element has `Source.sound` (`source.set_sound`: level −60…+12 dB, mute, a delay up to 1000 ms to line it up with the cameras), applied in the voice; its meter in the Inspector reads the voice's peaks.
  - **A strip per sound source (L-02):** the Audio tab shows, beside the screens' strips, a strip for every element whose sound plays (video, sound file, Live sound, an input with "Play its sound" on): meter, level fader, mute, and for live sound a delay. The same `Source.sound` applies everywhere: `sound.rs` sets every `LiveVoice` (cameras, NDI, captures too) and every `AudioPlayer` (`AudioPlayer::set_sound`, a shared `SourceLevel` whose gain all its bus voices multiply by, so it applies at once to what is queued). A file plays in step with its picture, so it has no delay. Each strip's meter reads the source's peaks after its level and before its mute (`audio::Peaks`, shared to the UI as `SourceMeters`). No routing matrix and no filters (REQUIREMENTS 2026-12-16).
  - **Meters:** every bus keeps its peak per channel after the gain (`Bus::take_peaks`, an atomic max). The UI takes them once a frame per screen (`Media::take_levels`), shows them falling at 24 dB/s from −60 dB (green, yellow from −12, red from −3), repaints at 30 fps while they move and four times a second while a screen has a sound output. A screen without sound outputs has no meter.

## 10. Lyrics and Bible

### Songs as built (M4)

- **Song** (`phos_core::songs`): `{id, title, authors, copyright, ccli, sections: [{label, color?, slides: [text]}], arrangements: [{name, sections: [label]}], arrangement?}`.
  - Section labels are unique within a song and are what arrangements refer to. A slide is plain text with `\n` line breaks.
  - `arrangement` is the one the song starts in; `None` means each section once, in order.
  - `SectionKind::of(label)` recognises English and Dutch names (Verse/Couplet, Chorus/Refrein, Bridge/Brug, Pre-Chorus/Voorrefrein, Intro, Outro/Slot, Ending, Tag) for the slide-grid colours; a colour from ProPresenter wins.
  - `order(arrangement)` is the list of `SlideRef{section, slide}` that the grid shows and `lyrics.next`/`previous` step through; repeats are included (REQUIREMENTS, M4 decisions).
- **Library:** songs live per Mac in `~/Library/Application Support/Phos/Songs.sqlite`, not in the project (`phos_lyrics::Library`, ADR-018).
  - Table `songs(id, title, data JSON)` and an FTS5 table over title, authors and lyrics (`unicode61 remove_diacritics 2`, so "een" finds "één"). Search is prefix terms ranked by bm25 with the title weighted highest; an empty query lists all songs by title.
  - The engine holds it as `Arc<dyn SongLibrary>` (a trait in `phos-core`; tests use `MemoryLibrary`). The UI reads it directly to search and to open the editor; changes go through commands.
- **Commands:** `song.create`, `song.update`, `song.delete` change the library (`Effect::Library`, not undoable, bump `Snapshot.library_revision` so the song list searches again). `lyrics.select_song`, `lyrics.set_arrangement`, `lyrics.show_slide {song?, position}`, `lyrics.show_section {section}`, `lyrics.next`, `lyrics.previous`, `lyrics.clear` change `LiveState.lyrics`.
- **Live lyrics** (`LyricsLive`): the selected song (an `Arc<Song>` and its arrangement) and the slide shown (song, arrangement, position, on air or cleared), plus the text before the last change and when it changed, for the crossfade.
  - Selecting a song does not show anything. Next after selecting a different song shows its first slide; Next after Clear shows the slide after the cleared one.
  - Lyrics survive File New and Open: they are live state, not project state.
- **Rendering:** a `lyrics_current` element shows the slide on air; `lyrics_next` shows the slide after it, as the whole slide or only its first line (property `lines`: `slide` | `first_line`, per placement). Both crossfade with the `fade_ms` text style, like stage messages.
- **Importers** (`phos_lyrics::import_file`; the format is picked from the content, not the extension):
  - **ProPresenter 7 `.pro`:** protobuf read by a small hand-written wire reader (ADR-018), using only the fields below. Field numbers: Presentation `3` name, `10` selected arrangement uuid, `11` arrangements (`1` uuid, `2` name, `3` group uuids), `12` cue groups, `13` cues, `14` CCLI (`1` author, `3` title, `4` publisher, `5` year, `6` song number). CueGroup `1` group (`1` uuid, `2` name, `3` colour) and `2` cue uuids. Cue `1` uuid, `10` actions; the slide text is action `23` → `2` → `1` → elements `1` → element `1` (`2` name, `13` text → `5` RTF).
    - The RTF (Cocoa RTF, cp1252, `\uN`) is converted to plain text by `rtf::to_text`.
    - A group that appears twice with the same slides becomes one section; with different slides it becomes "Chorus (2)". The group order of the file becomes the arrangement "Default", and ProPresenter's own arrangements are kept.
    - Checked against 770 local `.pro` files from the church's library: all imported (structure only; no lyrics are kept in the repo).
  - **OpenLyrics XML** (read and write): the first language only (one language per song), `verseOrder` becomes the arrangement "Default", `<br/>` breaks lines. Export writes OpenLyrics 0.9.
  - **ChordPro:** directives for title, artist and copyright; `start_of_verse`/`chorus`/`bridge` and comment headings become sections; chords are stripped.
  - **Text:** `[Verse 1]` tags or a bare known section name on its own line; a blank line starts a new slide. A heading that repeats becomes an arrangement "Default". This is also the song editor's format, with arrangements written as `Name: Verse 1, Chorus, …`.
- **Import in the app** runs on its own thread, adds each song with `song.create`, and skips a file whose title and sections are already in the library.

### Bible as built (M5)

- **Model** (`phos_core::bible`): `Translation{abbrev, name, language, bundled, rights}`, `BibleText` (books → verses, for import) and `Passage{translation, book, book_name, book_short, spec, verses}`, the verses a reference found.
  - `spec` is the parsed reference in USFM codes ("JHN 3:16-3:18", spans joined by ";"), so a passage can be found again in another translation.
  - `Passage::slides(Split)`: `verse` (one verse per slide, the default) or `combine {chars}` (verses that follow each other share a slide up to that many characters; at least 20).
  - `Passage::text(verses)` numbers each verse when a slide has more than one; `reference(verses, RefStyle{short, translation})` gives "Johannes 3:16", "Joh 3:16-18", "Genesis 1:31-2:3" or "Johannes 3:16 (SV)".
- **Library:** `~/Library/Application Support/Phos/Bibles.sqlite` per Mac (`phos_bible::Bibles`, SQLite in WAL mode), behind the `BibleLibrary` trait in `phos-core`.
  - Tables: `translations(abbrev, name, language, bundled, rights, version)`, `books(translation, book 1–66, name, short)`, `verses(translation, book, chapter, verse, text)` and the FTS5 table `verses_fts` (`unicode61 remove_diacritics 2`). Search finds verses with every word (prefix match), in Bible order.
  - Book names: Dutch (HSV style: "Mattheüs", "1 Korinthe", "Psalm") and English come from Phos's own table (`phos_bible::books`), so every translation in a language reads the same; other languages use the names in the file.
  - Bundled translations (`phos_bible::bundled`, ADR-019): the Statenvertaling, KJV and WEB are TSV files compiled into the app (`crates/phos-bible/bibles/`, ~13 MB). At launch they are installed when missing or older than the shipped `#version`. The first launch takes about half a second, and a translation the church imported under the same abbreviation is left alone. Bundled translations cannot be deleted or overwritten.
- **Importers** (`phos_bible::import`, the format picked from the content): Zefania XML, OSIS (container and milestone verses), Beblia XML (`<bible translation>` with `<book number>`, `<chapter number>`, `<verse number>`; books 1–66 kept; a leading language name in `translation` sets the language, FB-26), USFM (one file per book or a folder; footnotes, cross-references, headings and word attributes are dropped; verse bridges are kept), and Phos's own TSV. Only verse text is kept.
- **Reference parser** (`phos_bible::reference`): Dutch and English names and abbreviations, accents and dots optional ("Joh 3:16-18", "1 Kor 13", "Ps. 23:1-3", "Jn 3:16", "Gen 1:1-2:3", "I Cor 13:4", "1e Petrus 2", "Joh 3 vers 16 tot 18", "Ps 23; 121"). An ambiguous name lists the books it could be. Half verses ("16a") are read as the whole verse.
- **Commands:** `bible.select {reference, translation?}` (preview, nothing on air), `bible.show` (select and show the first slide), `bible.set_translation` (finds the selected and shown passage again in the other translation, keeping the slide), `bible.set_split`, `bible.show_slide {position}`, `bible.next`, `bible.previous`, `bible.clear`; `bible.add_translation {bible}` and `bible.delete_translation` change the library (`Effect::Library`).
- **Live Bible** (`BibleLive` in `LiveState.bible`): the translation in use, the selected passage, the split, the slide shown (passage, split, position, on air or cleared), and what was on screen before the last change, for the crossfade. Next and Previous after Clear work as for lyrics.
- **Which slides the keys step:** `LiveState.presenting` (`lyrics` | `bible`) is set by the last command that picked or showed lyrics or a Bible passage (`Command::presents()`); the workspace's arrow keys follow it (Samuel, 2026-12-13).
- **Rendering:** a `bible_verse` element shows the verse text on air; a `bible_reference` element shows its reference. The reference has two placement properties, `book_names` (`full` | `short`) and `show_translation` (bool), with defaults "Johannes 3:16". Both crossfade with `fade_ms`.

## 11. API (`phos-api`)

- Binds to `0.0.0.0:7070` by default; the port is configurable. 4455 is avoided because OBS WebSocket uses it. An optional bearer token is configured in Settings.
- **REST:**
  - `GET /api/v1/state` returns the whole snapshot.
  - `GET /api/v1/{screens,scenes,sources,timers,messages,songs,bibles}`
  - `POST /api/v1/command` takes any Command as JSON.
  - Convenience routes: `POST /api/v1/scenes/{ref}/take`, `/scenes/{ref}/cue`, `/transition` (all) and `/screens/{ref}/transition`, `/lyrics/{next|prev|clear}`, `/bible/show`, `/timers/{ref}/{start|stop|reset}`, `/messages/{ref}/{show|hide}`.
  - `GET /api/v1/screens/{ref}/thumbnail.jpg?w=320` (rate-limited, for Companion buttons and the web remote).
- **WebSocket** at `GET /api/v1/ws`:
  - The server pushes `Event`s.
  - The client can send Commands and gets acks with correlation ids.
- **Docs:** OpenAPI JSON at `/api/openapi.json` and a docs UI at `/api/docs`.
- **Hosting and discovery:** the web remote is served at `/remote`. mDNS advertises `_phos._tcp`.
- **MCP (L-01, as built; ADR-027):** `phos_api::mcp`, Model Context Protocol over Streamable HTTP at `/mcp` on the API's port, behind the same token middleware. rmcp 3.15 (`StreamableHttpService`, stateless: `NeverSessionManager`, `legacy_session_mode(false)`, JSON responses, Host check off because the API is reached by its LAN address). `Tools::from_schema` turns every `Command` variant of `schema_for!(Command)` into a tool: `scene.take` → `scene_take`, the doc comment as description, the variant's properties without `type` as input, with only the `$defs` it uses (followed transitively). A call adds the `type` back, deserializes the `Command` and runs it like `POST /api/v1/command` (`Origin::Api`); the reply (`created`, `changed`) or the error text comes back as the tool's result (`isError` on failure). `get_status` and the resources `phos://status` (the remotes' `Status`) and `phos://state` (the snapshot) expose the state. Settings → Remote control shows the address.
- **As built (M6-01):**
  - `GET /api/v1/status` serves `phos_core::status::Status`, a compact view for remotes: screens with program/preview/panic, scenes and sections in list order, the selected song's slides in arrangement order with the position on air, the passage's slides, timers as shown ("4:59"), messages and which is on air. Remotes and Companion read this rather than the whole snapshot, so slide order and timer text are worked out in one place.
  - Lists: `/screens`, `/scenes`, `/sections`, `/sources`, `/timers`, `/messages`, `/lyrics`, `/bible` (from the snapshot), `/songs?q=&limit=` and `/bibles` (from the libraries).
  - Shortcuts, one command each: scenes take/cue, `/transition`, `/screens/{s}/{transition|clear|restore}`, `/screens/{s}/panic/{black|logo}`, `/lyrics/{next|previous|prev|clear}`, `/lyrics/slides/{n}`, `/songs/{s}/select`, `/bible/show` (body `{reference, translation?}`), `/bible/{next|previous|prev|clear}`, `/bible/slides/{n}`, `/timers/{t}/{start|stop|reset}`, `/messages/{m}/show`, `/messages/hide`, `/undo`, `/redo`. Unknown routes answer a JSON 404.
  - The libraries (and later thumbnails) reach the API through the `phos_api::ApiHost` trait, which the app implements (`api_host.rs`), so `phos-api` depends only on `phos-core`. Host calls run on `spawn_blocking`.
  - **M6-02:** a WebSocket client may send `{"subscribe": ["status"]}`; it then gets `{"event": "status", "status": …}` at once, after every engine event, and on a 250 ms check while anything changes by itself (a running timer), only when the status differs from the last one sent. One connection's commands run in order on a per-client worker, so "create, then start" works. Stopping the server gives open connections 500 ms, so a restart or quitting never waits for Companion to disconnect.
  - **Port and token** are in Settings → Remote control (`settings.json` → `api`: `port`, `require_token`, `token`). The token is 32 hex digits from a v4 UUID, made when the switch first goes on and kept when it goes off. Changing any of them restarts the server. They are not reachable over the API: a remote must not change its own access. `PHOS_API_BIND` still overrides the address for development.
  - **mDNS** (`mdns.rs`, crate `mdns-sd`): advertises `Phos on <Mac name>` as `_phos._tcp` with TXT `version`, `api=/api/v1` and `token=required|none`. It uses its own host name `phos-<Mac name>.local.` so its records never clash with the Mac's own, which could make macOS rename the Mac. Failing to advertise only logs.
  - **Slide pictures (FB-47):** `GET /api/v1/slideshows/{slideshow}/slides/{slide}/thumbnail.jpg` and `.png` (the slide by id or name, `?w=` 16–1280, default 320), for the web remote's Slideshows tab. `ApiHost::slide_thumbnail` marks the slide in `WantedSlides` (the media thread then decodes its images for 30 s) and sends `RenderMessage::SlideThumbnail`. The render thread waits up to `SLIDE_IMAGE_WAIT` (4 s) for those images (`Renderer::images_loaded`), draws the slide with `render_slide_thumb` at the slideshow's shape and reads it back like a screen thumbnail (`read_back`). The API keeps a picture 60 s per slide, revision (`status::slide_rev`, a hash of the slide and its elements), width and format. The status adds `slideshows[].order` (the remote's order: scene, screen, layer from the top; `None` when in no scene) and `slides[].rev`, which the remote puts in the picture's URL so it reloads only when the slide changes. `<img>` passes the token as `?token=`.
  - **Playlist import (FB-49, ADR-029):** `crate::integrations` holds the Voordienst and Vertaling clients (`ureq`, bearer token from `keychain::integration_token`, `http_status_as_error(false)` to read 202 and the apps' `{error}` bodies), `match_songs` (fold + alphanumerics, title then original title; else `Found::Close` from `similarity` ≥ 0.6), `changed` (a file's `modified` in the system time zone via jiff, with days ago), `BibleRef::spec` and `unique_refs`, and `Job<T>` (a thread with a channel and a cancel flag; dropping it stops a sermon being polled). `workspace::service_import` draws the two windows and sends one `playlist.import {list, items, replace}`, which `playlist::apply_edit` resolves item by item before touching the list. `integrations_ui` is the Settings tab; `Settings.integrations` holds the addresses and is shared with the workspace as `SharedAddresses`.
  - **Upright video (FB-48):** `AvFoundation::open` reads the track's `preferredTransform`; `phos_media::video::Turn` (quarter turns only; mirrors count as none) gives the upright `VideoInfo` size and turns each copied frame in 32 × 32 tiles on the decode thread. Phones store portrait video as landscape frames with a quarter turn.
  - **Arrow keys (FB-46):** `playlist.next` and `playlist.previous` take `show: true` to put the new entry's first slide on air (`lyrics.show_slide` or `bible.show_slide` position 0); at either end nothing changes. The app's ↓ ↑ send it for the playlist of what is presented; ← → (Space, the page keys) step slides.
  - **M6-03 thumbnails:** `GET /api/v1/screens/{s}/thumbnail.jpg` and `.png`, `?w=` 16–1280 (default 320), never larger than the screen. The app's `ApiHost` sends `RenderMessage::Thumbnail` to the render thread, which halves the program on the GPU until it is near the width (each 2:1 step averages four pixels, so text stays smooth), draws the last step at the exact size, copies it to a buffer and maps it **without waiting**: the loop polls it every 2 ms (`device.poll(Poll)`) and answers when it is ready, so outputs keep their pace. The host encodes it off the render thread (`jpeg-encoder`, quality 80, or `png`). The API shares a picture younger than 250 ms between requests for the same screen, width and format, and makes at most two at once.
  - `openapi.rs` builds the OpenAPI 3.1 document once at start: schemas from schemars (`definitions_path = /components/schemas`), routes from the `ENDPOINTS` table. `/api/docs` is a self-contained page (`docs.html`, no CDN) that renders it, with a Send/Run button per route and per command and a token field. The docs and `openapi.json` need no token; everything under `/api/v1` does when one is set. A test calls every documented route and checks that every `$ref` resolves.
  - **M6-04 Companion module** (`integrations/companion-module-phos/`, TypeScript, MIT, module API `@companion-module/base` 2.1 for Companion 5): one WebSocket per connection that sends `{"subscribe": ["status"]}` and runs every action as a command (`{id, command}`, answered by an ack; refusals go to the connection's log). Before opening the socket it asks `GET /status` over HTTP, because a refused WebSocket cannot say "wrong token" but a 401 can (status *Authentication failure*). It reconnects by itself (1 s doubling to 10 s). The config is a Bonjour picker for `_phos._tcp` (manifest `bonjourQueries`), or address and port, plus a `secret-text` token. Actions, feedbacks, variables and presets are built from the status and sent again only when screens, scenes, sections, timers or messages are added, removed or renamed (`definitionKey`); variables and `checkAllFeedbacks` follow every status. Dropdowns store ids (buttons survive renames) and `allowCustom` lets a name be typed. Presets: one button per scene in its colour, grouped by section, red on air and green cued; Transition All and Take per screen; lyrics/Bible stepping with the text on the button; timers counting on the button; messages; panic. `state.ts` holds the pure parts and has `node --test` tests; CI runs them and `companion-module-build`, and every release attaches `companion-phos-<version>.tgz`.
  - **M6-05 web remote** (`web-remote/`, Leptos 0.8 CSR, crate `phos-web-remote`): `cargo xtask remote` runs `trunk build --release` with the size-tuned `wasm-release` profile (opt-level z, fat LTO: about 350 KB of wasm, 130 KB gzipped) into `web-remote/dist`; `cargo xtask bundle` runs it first. `phos-api/src/remote.rs` serves the folder with `rust-embed` at `/remote/` (embedded in release builds, read from disk in debug), `index.html` with `no-cache` and the hashed files as immutable; `/` redirects there. The files need no token. The page checks `GET /status` first (a 401 shows a token prompt; the token lives in `localStorage`, and a `#token=` link from Settings sets it and is taken out of the address bar), then subscribes over the WebSocket and sends every tap as a command; refusals show as a toast. It reconnects with backoff and at once when a phone wakes the page. It mirrors the `Status` types instead of compiling `phos-core` to WebAssembly. Phone: one column (scenes, Transition All, lyrics with the slides to tap, Bible, timers, messages); from 760 px two columns. Tapping a scene takes it (`scene.take` with the scene: on air at once, also on Studio screens, FB-17). Settings → Remote control shows the remote's address on this Mac's network (`if-addrs`, Wi-Fi or Ethernet first) with Copy and Open, both with the token when one is required. The notices list the remote's crates in a second part (`cargo about --target wasm32-unknown-unknown`).

## 12. Persistence

- **Project** is a `*.phos` JSON file with `schema_version` and migrations (`phos_core::persist`), written atomically. Media paths are absolute.
- **Projects between Macs (FB-42, ADR-026):** each Mac can have a media folder (Settings → Media, `settings.json` `media_folder`, shared with the engine as `EngineConfig.media_folder`). Saving records it in the file (`Project.media_folder`, `persist::save_on_this_mac`); opening a file saved with another media folder moves every path under it to this Mac's (`persist::load_on_this_mac`, also at launch). `Project::media_paths` lists every path (images, videos, sound files, slideshow folders and images, theme files). `project.replace_paths {from, to, only_found}` replaces a folder prefix by whole components in one undo step; the reply's `changed` counts them. When a project opens with files that aren't there, the Missing files window lists them a row per file (`paths::missing_paths`, FB-60), minus the paths ignored on this Mac (`WorkspacePrefs.ignored_missing`, listed in Settings → Media). Replace… opens Finder in `paths::closest_existing_folder` and sends a `batch` of `paths::replacements`: the file itself, its folder and the folder widened (`paths::widen`: the folders both places end in are dropped, so one Dropbox subfolder fixes the rest), all `only_found` (a path changes only when its file is missing and is found at the new place). File → Replace File Paths… replaces any prefix, with a count first.
- **Crash recovery (M1):** the engine writes unsaved changes every 5 s to `~/Library/Application Support/Phos/Recovery/recovery.json`, and once more when it stops. Saving, opening or starting a new project deletes it. At launch the app restores it if present (with a notice), else reopens the last project, else starts a new one (ADR-016).
- **Workspace view state:** `workspace.json` next to `settings.json` holds the last project, the column width and the dock layout.
- **Song library (M4):** `~/Library/Application Support/Phos/Songs.sqlite` (SQLite, WAL), per Mac (§10, ADR-018).
- **Bible library (M5):** `~/Library/Application Support/Phos/Bibles.sqlite` (SQLite, WAL), per Mac, with the bundled translations installed at launch (§10, ADR-019). `workspace.json` also remembers the translation used last.
- **Settings:** `~/Library/Application Support/Phos/settings.json` holds the update channel, the skipped update version and the automatic-check switch (M0), the API port, token switch and token (M6-02), later recent projects, and the device mapping (screen → output assignment per machine, so a project opened on another Mac doesn't fight over devices).

## 13. Platform and packaging (macOS)

- Builds are arm64 only, with `LSMinimumSystemVersion 26.0` and bundle id `io.github.samuel-fc.probs`.
- **Info.plist:**
  - `NSCameraUsageDescription` and `NSMicrophoneUsageDescription`.
  - `NSLocalNetworkUsageDescription` plus `NSBonjourServices` (`_ndi._tcp`, `_phos._tcp`), needed for NDI and the API on macOS 15+.
  - `NSHighResolutionCapable`.
- Signing with a stable self-signed identity. Not notarized. See `RELEASING.md` and ADR-003.
- **Bundle layout** (`cargo xtask bundle`): `Contents/MacOS/Phos`, `Contents/Resources/AppIcon.icns`, `Contents/Info.plist` from `packaging/Info.plist` (with the custom key `PhosVersion`, the full version including `-rc.N`). Fonts, the icon PNG and the licence texts are compiled into the binary.
- **Updates** replace the bundle in place (`phos-updater`, RELEASING.md): verified minisign signature, same bundle id, same signing certificate.
- The app is not sandboxed, because it needs arbitrary file access (Dropbox) and DeckLink/NDI.

## 14. Testing strategy

- `phos-core`, `phos-lyrics`, `phos-bible`, `phos-api`: unit and property tests, run on Linux and macOS CI.
- `phos-render`: golden-image tests render offscreen and compare against PNGs with a tolerance. They run locally, and on CI when a Metal device is available; otherwise `#[ignore]`.
- API: integration tests start the engine headless and drive it over HTTP and WebSocket.
- Manual: the `docs/PROGRESS.md` checklist per milestone, plus a 3-hour soak test before v1.0.
