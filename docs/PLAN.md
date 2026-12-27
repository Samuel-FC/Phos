# Phos — Master Plan & Roadmap

> **ProBS is now called Phos** (FB-59, ADR-031, 2026-12-18): the crates are `phos-*` (`probs-core` is now `phos-core`, and so on), project files are `.phos`. Entries written before that keep the old names.

**ProBS** is a native macOS app, written entirely in Rust, that combines OBS-style scenes and layers with ProPresenter-style lyrics, Bible, timers and multi-output control, built for the church's workflow.

Related docs:
- `REQUIREMENTS.md`: what was asked and decided.
- `ARCHITECTURE.md`: how the app is built.
- `DECISIONS.md`: why things were chosen.
- `RELEASING.md`: how it ships.
- `UI.md`: what it looks like.
- `TRACKING.md`: the Trello board.
- `PROGRESS.md`: where we are now.

## Vision in one paragraph
- Screens sit side by side as columns. Each screen is a placeholder or a real output: a display, a DeckLink port or NDI.
- Scenes are global. Every screen has its own layer stack for each scene, and elements are reused across screens.
- Clicking a scene switches every linked screen at once, with an optional preview → transition step for each screen.
- Shared components (timers, clock, lyrics, Bible, stage messages) are defined once and styled per screen.
- Media updates live from disk (Dropbox).
- Everything can be controlled through an HTTP/WebSocket API, a Bitfocus Companion module and a web remote. MCP comes later.
- Shipped from GitHub with rc and stable channels and an in-app updater.

## Milestones overview

| # | Milestone | Outcome / exit criterion |
|---|---|---|
| M0 | Foundation & delivery pipeline | Install `v0.1.0-rc.1` from GitHub, and it updates itself in-app to `rc.2`. CI is green on all branches. |
| M1 | Core model & UI shell | Create screens, scenes, sources and layers in the real UI, save and reload a `.probs` file, and change state over the API |
| M2 | Render engine & display outputs | Image, video and text scenes play on real displays. Studio/direct modes, linked switching, transitions and Dropbox live reload work. |
| M3 | Shared components | Timers, clock and stage messages work, with global definitions and per-screen overrides |
| M4 | Lyrics | Import a ProPresenter library. Current/Next lyrics update on all screens. Song editor works. |
| M5 | Bible | Import Bible files, parse NL/EN references, show verse and reference components |
| M6 | API & control | Full API with OpenAPI docs, a Companion module that drives a Stream Deck with feedback, and a web remote |
| M7 | Pro I/O | DeckLink and NDI out and in, cameras, screen capture, audio embedded per screen |
| M8 | Hardening & v1.0 | Soak-tested on the church Mac mini; v1.0.0 released |
| Later | Post-v1 | MCP, mixer, streaming and recording, Windows, and more |

Suggested order of work: M0 → M1 → M2 → M3 → M4 → M5 → M6 → M7 → M8. M6's API skeleton already exists from M1, so Companion work can start as soon as M2 is usable.

## Task list
Each task below is one Trello card. Card names are prefixed with the ID, e.g. `M0-03 · App shell …`. Categories are shown in [brackets].

### M0 · Foundation & delivery pipeline
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M0-01 | Install the Rust toolchain and document the dev setup | Foundation | `rustup` stable plus `rust-toolchain.toml`. `cargo`, `cargo-nextest`, `git-cliff` and `minisign` installed. `docs/DEV_SETUP.md` written. |
| M0-02 | Cargo workspace scaffold with all crates | Foundation | Every crate in ARCHITECTURE §3 exists and compiles. Shared lints are set. `cargo test` is green. |
| M0-03 | App shell: winit + egui + wgpu "Hello ProBS" window | UI/UX | The window opens with the dark theme, a menu bar (About, Check for Updates, Quit) and the version shown. |
| M0-04 | Logging & diagnostics | Foundation | `tracing` writes to `~/Library/Logs/ProBS/` with rotation, a panic hook writes a crash log, and Help → Reveal Logs works. |
| M0-05 | xtask: build the `.app` bundle | Distribution & Updates | `cargo xtask bundle` produces `ProBS.app` with Info.plist (usage strings, `LSMinimumSystemVersion` 26.0), icon and the version injected. |
| M0-06 | xtask: DMG, updater zip and minisign signature | Distribution & Updates | `cargo xtask dist --version X` produces the dmg, zip, `.minisig` and `SHA256SUMS`. |
| M0-07 | Self-signed code-signing certificate and CI keychain import | Distribution & Updates | The cert is created, stored in secrets and backed up. CI signs the app, and `codesign --verify` passes. |
| M0-08 | CI workflow (fmt, clippy, tests on Linux and macOS) | Foundation | `ci.yml` is green on dev, with caching. Required checks are added to the rulesets. |
| M0-09 | Branch rulesets and PR guard | Foundation | Rulesets protect main and test. `pr-guard.yml` enforces dev→test→main. |
| M0-10 | Release RC workflow (test → vX.Y.Z-rc.N) | Distribution & Updates | A push to test publishes a pre-release with assets and release notes (`cargo xtask release-notes`, ADR-015). |
| M0-11 | Release workflow (main → vX.Y.Z) and back-merge | Distribution & Updates | A push to main publishes the latest release, then main is merged back into test and dev. |
| M0-12 | probs-updater crate | Distribution & Updates | Channel filter, semver compare, download, minisign verify, bundle swap, relaunch. Unit tests cover the selection logic. |
| M0-13 | Update UI: menu, dialog, channel setting, live guard | UI/UX | The dialog shows notes. Install & Restart is disabled while outputs are engaged. Install on Quit and Skip work. |
| M0-14 | Licence, SDK exception and third-party notices | Docs | LICENSE (GPL-3.0), COPYING.EXCEPTION, and an About box with dependency licences (`cargo-about`). |
| M0-15 | App icon and branding placeholder | UI/UX | `AppIcon.icns` (made with iconutil), shown in the Dock, the About box and the DMG. |
| M0-16 | End-to-end pipeline test: install rc.1, update to rc.2 | Distribution & Updates | Done on a clean user account. Permissions persist across the update. Results are written in PROGRESS. |

### M1 · Core model & UI shell
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M1-01 | Domain model types | Core Model | Project, Screen, SceneDef, SceneInstance, SceneItem, Source, Timer and Message, with serde and schemars. Unit tests. |
| M1-02 | Command bus, events and engine actor | Core Model | A Command enum (serde-tagged), the engine thread, `Arc<Snapshot>` via arc-swap and an event broadcast. |
| M1-03 | Undo/redo | Core Model | Document edits can be undone, live actions cannot. Cmd+Z and Cmd+Shift+Z work. |
| M1-04 | `.probs` persistence, autosave and crash recovery | Core Model | Save, open, schema version and migrations. Autosave every 5 s and a recovery prompt. |
| M1-05 | Property inheritance (global defaults plus per-item overrides) | Core Model | Effective props merge correctly. Set, reset and "global changed" all propagate. Tested. |
| M1-06 | Main window: screen columns, monitors, scene list, layer stack | UI/UX | Matches the mockup layout. Columns can be resized and scrolled. |
| M1-07 | Inspector panel | UI/UX | Transform, source settings and override indicators with reset. Edits are sent as Commands. |
| M1-08 | Bottom dock with tabs | UI/UX | egui_dock tabs for Media, Lyrics, Bible, Timers & Messages and Audio. The layout is persisted. |
| M1-09 | Scene management | Core Model | Create, rename, reorder, colour and delete. Scenes are added to every screen automatically, and can be excluded per screen. |
| M1-10 | Element library, drag-and-drop and copy-to-screen | UI/UX | Create sources, drag them onto layer stacks and reuse them. "Copy layers to screen…" scales transforms. |
| M1-11 | Placeholder screens (add, remove, resolution, fps) | Core Model | Screens CRUD with name, size, fps and link toggle. |
| M1-12 | API server skeleton | API & Control | axum serves `/api/v1/state`, `/api/v1/command` and `/api/v1/ws`. An integration test drives the engine. |
| M1-13 | i18n scaffolding | UI/UX | All UI strings go through a translation layer (`fluent`/`rust-i18n`), with the English catalogue. |

### M2 · Render engine & display outputs
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M2-01 | wgpu compositor core | Render Engine | Canvases and layer quads with transform, crop, rotation, opacity and blend. Golden-image tests. |
| M2-02 | Zero-copy monitors in egui (shared device) | Render Engine | Program and preview textures shown through native textures, with no CPU copies. |
| M2-03 | Per-screen frame scheduler and perf stats | Render Engine | Each canvas runs at its own fps. Frame time, dropped frames and GPU time are shown in the UI. |
| M2-04 | Colour, image and static text layers | Render Engine | cosmic-text/glyphon text with system fonts. Colour and image quads. |
| M2-05 | Image source with ImageIO decode and **live reload** | Inputs & Media | HEIC, PNG and JPG supported. An atomic replace shows up in under 250 ms. Half-written files are retried. Dropbox online-only files show a warning. |
| M2-06 | Video source (AVAssetReader + VideoToolbox) | Inputs & Media | NV12/P010 → RGB shader, loop, in/out points, one shared decoder per source, smooth playback at 1080p60 and 4K. |
| M2-07 | Display enumeration, hot-plug and fullscreen outputs | Outputs | A screen can be assigned to a display (by UUID). Fullscreen with the cursor hidden. Unplugging and replugging reattaches. |
| M2-08 | Studio and Direct modes (global plus per-screen override) | Core Model | Preview and Live monitors appear and disappear. Clicking cues or takes according to the mode. |
| M2-09 | Linked scene switching, unlink and Transition All | Core Model | Linked screens follow, excluded scenes are ignored, and Transition All takes every preview live. |
| M2-10 | Transitions: cut, fade, dip-to-colour | Render Engine | Duration per screen. Each screen has a Transition button, and Transition All exists. |
| M2-11 | Canvas editor (handles, snapping, safe areas) | UI/UX | Drag, resize and rotate on the preview with snapping to edges and centre. Changes are sent as Commands. |
| M2-12 | Slideshow source (image list or watched folder) | Inputs & Media | Interval, transition, next/prev commands. New files in the folder appear automatically. |
| M2-13 | Media audio: video audio and background audio per screen | Audio | Audio from videos and the BackgroundAudio element plays to the chosen device per screen, with gain and mute. |
| M2-14 | Panic buttons: clear to black or logo | Core Model | Per screen and global. Available over the API. |
| M2-15 | Output engage/disengage | Outputs | Outputs can be engaged or disengaged one by one or all at once. This feeds the updater's live guard. |

### M3 · Shared components
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M3-01 | Timer engine (countdown to time, duration, stopwatch, clock) | Components | Start, stop, reset and set. Overrun behaviour. Commands and events. |
| M3-02 | Timer components with per-placement style | Components | Format, font, size, colour and overrun colour, each inherited or overridden. |
| M3-03 | Stage messages | Components | Global message list with show/hide. The component shows only where placed. |
| M3-04 | Text styling: fonts, outline, shadow, box, alignment, auto-fit | Render Engine | Every text-based component supports these. Fit-to-box scaling. |
| M3-05 | Crossfade when component content changes | Render Engine | Lyric, Bible and message text crossfades. Duration per placement. |
| M3-06 | Timers & Messages dock UI | UI/UX | Control timers, type and show messages, and get quick presets. |

### M4 · Lyrics
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M4-01 | Song model and library DB (SQLite + FTS5) | Lyrics | Sections, slides, arrangements and metadata (CCLI, authors). Instant search. |
| M4-02 | Song editor: paste or type with section tags | Lyrics | `[Verse 1]`/`[Chorus]` tags. A blank line starts a new slide. Live preview. |
| M4-03 | OpenLyrics import and export | Lyrics | Round-trip tests. |
| M4-04 | ChordPro import | Lyrics | Chords stripped, sections kept. |
| M4-05 | ProPresenter 7+ `.pro` import | Lyrics | Protobuf parsing, RTF → text, groups → sections, arrangements kept. Bulk library import. |
| M4-06 | Lyrics dock: search, slide grid, keyboard navigation | UI/UX | The slide grid is coloured by group. Arrow keys and space step through slides. Clicking a slide shows it. |
| M4-07 | Current and Next lyrics components | Components | Per-placement style. Line modes (whole slide, first line of next). Hidden when cleared. |
| M4-08 | Lyrics commands and API | Lyrics | show_slide, next, prev, clear and select_song. Events go to Companion. |

### M5 · Bible
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M5-01 | Bible DB schema and Zefania XML import | Bible | Translations, books and verses with FTS. |
| M5-02 | OSIS and USFM import | Bible | Tested on sample files. |
| M5-03 | Bundled public-domain translations | Bible | Statenvertaling (public-domain text), KJV and WEB, each licence-checked, shipped in the app. |
| M5-04 | NL/EN reference parser | Bible | "Joh 3:16-18", "1 Kor 13", "Ps. 23:1-3", "Jn 3:16", cross-chapter ranges. Table-driven tests. |
| M5-05 | Bible dock: reference input, translation, verse grid, search | UI/UX | Type a reference and the passage appears as slides. Click to show. |
| M5-06 | Verse and Reference components, passage → slides | Components | One verse per slide, or auto-fit to the component box. |

### M6 · API & control
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M6-01 | Full REST coverage and OpenAPI docs | API & Control | Every Command is reachable. Docs at `/api/docs`. |
| M6-02 | WebSocket events, auth token and mDNS | API & Control | Bearer token, `_probs._tcp` advertising, command acks. |
| M6-03 | Screen thumbnail endpoint | API & Control | JPEG at a requested width, rate-limited. |
| M6-04 | Bitfocus Companion module | API & Control | Actions, feedbacks (scene live = red), variables (current lyric, timers) and presets. Each release attaches the module package to import; submitting it to Bitfocus waits for Samuel's OK (2026-12-13). |
| M6-05 | Web remote (Leptos) | API & Control | Phone and iPad layout for scenes, Transition All, lyrics next/prev/clear, timers and messages. |

### M7 · Pro I/O
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M7-01 | DeckLink SDK FFI crate and device enumeration | Outputs | Devices, sub-devices and modes listed. Clear message when Desktop Video is missing. |
| M7-02 | DeckLink playout per connector | Outputs | The screen's mode or a chosen one (scaled), scheduled playback, no drops at 1080p50 and 2160p50. Fill only; no embedded audio yet (M7-10, M7-11). |
| M7-03 | DeckLink input source | Inputs & Media | Capture as a source with mode auto-detect. |
| M7-04 | NDI runtime loading and NDI output per screen | Outputs | "ProBS – <screen>" visible in NDI tools, with audio. Install hint when the runtime is missing. |
| M7-05 | NDI input source | Inputs & Media | Browse and receive sources. Low latency. |
| M7-06 | Camera and capture-device source (AVCaptureSession) | Inputs & Media | Device and format selection. Permission prompt handled. |
| M7-07 | Screen and window capture source (ScreenCaptureKit) | Inputs & Media | Pick a display or window. Permission handled. |
| M7-08 | Audio routing per screen and embedding into DeckLink/NDI | Audio | Per-screen bus → device and/or embedded channels. Meters. |
| M7-09 | Screens & Outputs settings UI | UI/UX | Assign targets, modes, fps and the display arrangement view. Per-machine device mapping. |
| M7-10 | DeckLink fill and key | Outputs | A screen out as fill on one connector and its transparency (key) on another, frame-locked, for an ATEM's downstream or upstream keyer (lyrics over cameras on the livestream). **Moved to the end of the list (2026-12-15):** not needed for at least two months; in Backlog. |
| M7-11 | DeckLink audio embedding | Audio | A screen's program sound embedded on SDI channels 1–2, after its fader and mute, as one more bus per output (ADR-023). |

### M8 · Hardening & v1.0
| ID | Task | Category | Acceptance criteria |
|---|---|---|---|
| M8-01 | Performance profiling on the church Mac mini | Render Engine | 5 canvases at their target rates, CPU under 40%, no drops. Instruments traces recorded. |
| M8-02 | 3-hour soak test and live-state crash recovery | Foundation | No leaks or drops. After a forced crash, the app restores the live scenes in under 5 s. |
| M8-03 | Onboarding wizard and sample project | UI/UX | First-run walkthrough. A sample project matching the church layout. |
| M8-04 | User manual | Docs | Operator guide and setup guide (screens, DeckLink, NDI, Companion). |
| M8-05 | v1.0.0 release checklist | Distribution & Updates | All M0–M7 cards done, release notes written, tag `v1.0.0`. |

### Feedback (FB): Samuel's Bugs, Changes and Wishes
Samuel adds cards to the Trello list **Bugs, Changes and Wishes** while he uses the app. Each session, Claude classifies them, gives them an `FB-xx` ID, writes the plan on the card, and moves them to **To Do** or **Backlog** (process: `TRACKING.md`). The order was decided on 2026-12-13: **batch A** (bugs and quick fixes), then **batch B** (FB-08, FB-09, FB-11 and the FB-05 follow-up), then **M6**, then **batch C**. Batch D (FB-12) came after M6; **batch E** (2026-12-14) is FB-15, FB-14, FB-13 in that order, before FB-10. After M7 rc 1 (2026-12-14): **batch F** (FB-16, FB-17, FB-19) as rc A, **FB-20** as rc B, then M7 rc 2, then FB-18.

| ID | Task | Category | Batch | Acceptance |
|---|---|---|---|---|
| FB-01 | Crash when closing the canvas editor | Render Engine | A | Done/Esc never crash. Textures the UI shows are released, not destroyed. Regression test in the UI render test. |
| FB-02 | Elements list tiles squished | UI/UX | A | Fixed-size tiles that wrap to the next row; names cut off with the full name on hover. |
| FB-03 | Columns resize independently; long names don't shift the layout | UI/UX | A | Each column has its own width (`workspace.json`). Scene, layer and screen names are cut off at the column width. |
| FB-04 | Scene colour "None" | Core Model | A | `scene.update` with `clear_color`; Colour → None. |
| FB-05 | Hide the inspector | UI/UX | A | × in the header. Hidden when nothing is selected, back on the next selection. Status-bar toggle and ⌥⌘I. Follow-up (B): a click on an empty spot of the columns or the Elements tab clears the selection. |
| FB-06 | Duplicate scene | Core Model | A | `scene.duplicate`: "<name> copy" below it, every screen's layers copied (new placements, same elements). |
| FB-07 | Drag and drop to reorder scenes and layers | UI/UX | A | Drag in the scene list (`scene.move`, shared) and in Layers (`item.move`, per screen), with an insertion line. |
| FB-08 | Scene sections | Core Model | B | Header rows with a title and colour, collapsible and shared by every column; commands for the API. |
| FB-09 | Scene items: + per scene, built-in fixed items, copy/paste, library filters | Components | B | See the Trello card for the decisions. |
| FB-11 | Snap to the safe-area borders | UI/UX | B | With Safe areas and Snap on, layers snap to the action-safe and title-safe borders too. |
| FB-10 | Slideshow redesign: slides as stacks of components | Inputs & Media | after batch O | Decided 2026-12-15 (REQUIREMENTS). The full plan in four phases is on the Trello card: model and migration, renderer, Inspector and Edit Canvas, polish. |
| FB-12 | UI simplifications | UI/UX | D (after M6, before FB-10) | Screen info and stats into the screen's Settings; link and gear icons; an on/off dot before the screen name; To Black/To Logo and Engage Outputs out of the toolbar; Studio/Direct into a new Settings → View tab. Plan on the card. |
| FB-13 | Playlists for lyrics and Bible | Lyrics | E (third) | A song playlist and a Bible playlist per project; "+ Song"/"+ Passage" windows; Next/Previous Song and Passage (select only) in the app, API, remote and Companion. Plan on the card. |
| FB-14 | Duplicate a scene with shared or copied elements | Core Model | E (second) | `scene.duplicate` with `copies`; a dialog lists the scene's elements as Shared or Copy. |
| FB-15 | Rename elements from a layer or the inspector | UI/UX | E (first) | Rename… on a layer's right-click menu; click the inspector title to rename the element. |
| FB-16 | Studio mode: Transition swaps Preview and Program | Core Model | F (rc A) | Taking the preview puts the old program into Preview; a second Transition goes back. Named takes leave Preview alone. |
| FB-17 | The web remote always works as in Direct mode | API & Control | F (rc A) | A tap on a scene in the remote puts it on program (`scene.take`), skipping Preview. |
| FB-19 | Song editor without a height limit | Lyrics | F (rc A) | The lyrics text and the preview fill the window's height; a taller window shows more without scrolling. |
| FB-20 | Themes and scene actions | Core Model | G (rc B) | Themes per project, one on air; media elements get a file per theme; toolbar indicator and Themes tab; ACTIONS under LAYERS (Set theme, Timers) run on take; `theme.*` and action commands for the API, Companion and remote. Decisions in REQUIREMENTS. |
| FB-21 | Switching the input of a live video element | Inputs & Media | next (own rc) | "+ Live video" adds an element with no input; the Inspector's Input picker lists every camera, display or window, NDI source and DeckLink input and switches in place; the Elements filter "Inputs" becomes "Live video". Decisions in REQUIREMENTS. |
| FB-18 | Multi-select | UI/UX | after FB-21; follow-up H (rc.12) | Shift and ⌘ selection in scenes, layers, playlists and the Elements library, with the batch actions in REQUIREMENTS (2026-12-14). Follow-up: copy and paste of several layers (not scenes, REQUIREMENTS 2026-12-15). |
| FB-22 | DeckLink: Desktop Video 14 and later | Outputs | M7 rc 3 (with M7-01) | Bind the 14.2.1 interfaces (`IDeckLinkOutput_v14_2_1` BE2D9020…, `IDeckLinkInput_v14_2_1` C21CDB6E…, `IDeckLinkVideoFrame_v14_2_1` 3F716FE0…) and the `CreateDeckLinkIteratorInstance_0004` / `CreateDeckLinkAPIInformationInstance_0001` entry points, which Desktop Video 14 to 16 all provide; read the driver version at runtime, show it under THIS MAC, and say clearly when it is older than 14 or missing. |
| FB-23 | Lock and eye icons on layers | UI/UX | H (rc.12) | The layer's name left, then an eye and a lock on the right, both clickable. Visible and unlocked are dim; hidden is a struck-through eye with the greyed name; locked is a clear lock, unlocked an almost transparent open lock. |
| FB-24 | Font family: type to jump | UI/UX | H (rc.12) | With the font list open, typing letters jumps to the first family that starts with them, as in macOS menus (no filter). |
| FB-25 | Element visibility per theme | Core Model | I (rc.13) | Inspector: "Visible on all themes" on by default; off, a tick per theme. Hidden elements aren't drawn while another theme is on air, in every scene, and a theme switch crossfades them like the rest. A command for the API. |
| FB-26 | Beblia XML Bibles | Bible | I (rc.13) | Translations → Import accepts the Beblia "Holy-Bible-XML-Format" (`<bible><testament><book number><chapter number><verse number>`), detected by its content. Tested with a made-up sample, no Bible text in the repo. |
| FB-27 | Drag and drop files from Finder | Inputs & Media | I (rc.13) | Images and videos become elements, a folder a slideshow, referenced by path. On a scene's row, its layers or the canvas: added on top, fitted. On Elements: library only. One undo step per drop. |
| FB-28 | Submenus in the + element picker | UI/UX | H (rc.12) | Lyrics ▸ (Current, Next), Bible ▸ (Verse, Reference), Slideshow ▸ (From Folder…, From Images…), next to Timer ▸ and From Library ▸. |
| FB-29 | Video Inspector options | Inputs & Media | J (rc.14) | End of a non-looping video: hold, fade to clear or fade to black (fade adjustable, 1 s). A timeline in the Inspector with cut-in and cut-off points (per element). A video countdown element: time left of one video while it is on air anywhere, nothing otherwise. Follow-up N (rc.18): or of any video on air, the one with the most time left. |
| FB-30 | Time formats | Core Model | J (rc.14) | Presets plus a custom pattern (hh:mm:ss, h.mm a, …) for timers, clocks and the video countdown. |
| FB-31 | Unreachable layers in the canvas editor | UI/UX | K (rc.15) | The selected layer is grabbed first, locked layers aren't picked by a click in the canvas, and the editor zooms out to show layers off the canvas. |
| FB-32 | Copy Format | UI/UX | L (rc.16) | Copy a layer's or element's format and paste it onto others of the same type (text kinds share): style, and from a layer its place and size. |
| FB-33 | Scene selection follows on linked screens | UI/UX | L (rc.16) | Clicking a scene selects it on every linked screen, so all Layers panes show it. |
| FB-34 | No Transition All in Direct mode | UI/UX | L (rc.16) | The toolbar's Transition All shows only while a screen is in Studio mode. |
| FB-35 | Built-in elements in the library | Core Model | L (rc.16) | Every project has its built-in elements from the start; the library lists them (Text, Timer). |
| FB-36 | Hide after x seconds | Render Engine | M (rc.17) | A layer fades out a set time after its scene went on air (a livestream banner for 30 s). Follow-up N (rc.18): its layer row greys out once it has faded. |
| FB-37 | Web remote in Direct mode | UI/UX | M (rc.17) | The remote hides Transition All and the PREVIEW tag in Direct mode. |
| FB-38 | Text additions | Core Model | O (v0.9.0-rc.1) | Text can be empty; text from outside (a URL that ProBS fetches, or pushed through the API); padding in Text style ▸ Layout. |
| FB-39 | Enter saves a rename | UI/UX | O (v0.9.0-rc.1) | Return saves and closes every name popup, and Escape cancels. |
| FB-40 | Inspector keeps the clicked screen in view | UI/UX | P (after FB-10) | When a selection opens the Inspector, the columns scroll so the clicked screen's right edge meets the Inspector; nothing else moves. |
| FB-41 | Dante audio: a Live sound element | Audio | Q (with L-03) | A "Live sound" element from any Mac sound input (Dante Virtual Soundcard), a channel pair, level and delay; heard on its screen's sound, NDI and stream while its scene is on air. |
| FB-42 | Projects between Macs: media folder and path replace | Core Model | after Q | A media folder per Mac (paths inside saved relative to it), and a replace dialog for missing files plus File → Replace File Paths… (`project.replace_paths`, one undo). |
| FB-43 | DeckLink: the screen unscaled at the top left of a standard mode | Outputs | P (after FB-10) | Place: Scaled to fit or Top left 1:1; with Top left, "Screen's" mode is the smallest that holds the screen (3072×1152@50 → 2160p50), rest black. |
| FB-44 | Scale to fit as the default for media | Render Engine | R (v0.9.0-rc.9) | New image and video layers take the media's own shape, fitted in the canvas; a per-layer Scale (Fit, Fill, Stretch; Fit for new media); Reset to Original restores proportions and rotation |
| FB-45 | Alphabetical order | UI/UX | R (v0.9.0-rc.9) | Elements tab (built-ins first), Audio strips, From Library and pickers in natural A–Z order |
| FB-46 | ↑/↓ between songs | Lyrics | S (v0.9.0-rc.10) | ↓/↑ next/previous song or passage with its first slide on air; `playlist.next`/`.previous` `show` |
| FB-47 | Simpler web remote | API & Control | S (v0.9.0-rc.10) | Stream icon instead of Start/Stop; Slideshows tab with slide pictures (`/api/v1/slideshows/{s}/slides/{slide}/thumbnail.jpg`) |
| FB-48 | Vertical video upright | Inputs & Media | T (v0.9.0-rc.11) | Apply the video track's rotation (`Turn` from `preferredTransform`): upright size and frames |
| FB-49 | Playlists from Voordienst and Vertaling | Lyrics, Bible, API & Control | U (v0.9.0-rc.12) | `playlist.import`; `integrations` (ureq clients, matching, 202 polling, `Job`); import windows; Settings → Integrations with Keychain keys (ADR-029) |
| FB-50 | Keep the file path when a file moves | Inputs & Media | V (v0.10.0-rc.1) | The image loader drops a picture whose file left its path (250 ms grace), stat-checks shown files every 3 s; Inspector warning sign "File not found at <path>" |
| FB-51 | Space as the Transition key | UI/UX | V (v0.10.0-rc.1) | Space = Transition All in Studio mode (no repeat), nothing in Direct; no longer steps slides |
| FB-52 | Font options | Render Engine | V (v0.10.0-rc.1) | Typeface per family (`font_weight`), `underline`, `strikethrough`; Font group: Family, Typeface, B I U S + size, Colour |
| FB-53 | Major UI overhaul | UI/UX | W (one release) | Decided 2026-12-17 (REQUIREMENTS, ADR-030): SF Pro, SF Symbols, Mac accent, shared macOS widgets; Inspector (lines, foldable, header, transform, align, scale pill, opacity, dot menu, Element section); one preview height; scene bar; toolbar, dock, column header, status bar, Settings sidebar, menu icons |
| FB-54 | Keychain prompts while Claude works | Foundation | — (tests only) | The offscreen UI test read the real login Keychain (Voordienst/Vertaling keys, stream key) and each new test build is a new program to macOS, so it asked once per key; tests now use an in-memory key store (`secrets.rs`) |
| FB-55 | Elements tab and dock feedback | UI/UX | X (one release) | No Media tab; one-line filter/search/new; one-line tiles with amber warning sign; unused elements greyed; Timers and Messages tabs; timer cards with controls and editable length/time, Inspector on click; no title rows above song/passage slides; arrangement in playlist right-click; no status bar (toast, toolbar update badge) |
| FB-56 | Inspector feedback | UI/UX | X (one release) | PER THEME foldable, "Own file per theme" gate; slideshow icons, pencil, Transition pill, unnamed slides with number badge only, Duration and Transition pills per slide; Video, Live video, Slideshow and Timer panels tidied |
| FB-57 | Canvas editor feedback | UI/UX | X (one release) | Screen ◀ ▶ and scene ▲ ▼ steppers under Edit Canvas, no size, no help line; Edit Slideshow from Edit Canvas returns to it |
| FB-58 | Screen previews: bars and corners | UI/UX | X (one release) | Faint checker in the bars, picture clipped inside the rounded border |
| FB-59 | Rename ProBS to Phos, with the new logo | Distribution & Updates | 2.0.0 | The app, icon, DMG, Companion module, Bonjour and API say Phos; settings, libraries, Keychain secrets and permissions carry over; `.probs` files open and save as `.phos`; existing unnamed NDI outputs keep their ProBS name (ADR-031) |
| FB-60 | Missing files: ignore a file, short names, one tooltip | UI/UX | 2.1.0 | One row per missing file (name, folder, full path in one tooltip); Replace… picks the file from its closest existing folder and fixes the rest found alike; Ignore is remembered on this Mac for every project; Settings → Media lists ignored files with Warn Again |
| FB-61 | Variable fonts: every weight in Typeface | Render Engine | 2.1.1 | A variable font (Manrope at church) lists its named weights, not only its default (ExtraLight), and picking one draws it; faces carry the font's own names (Manrope's ExtraLight, weight 250, was a second "Light"); no name twice; Condensed faces that are never drawn left out |
| FB-62 | Copy and paste layers in the Slideshow Editor | UI/UX | Y (2.2.0) | ⌘C, ⌘V, ⇧⌘V, Copy Format and Paste Format on slide layers, between slides and scenes both ways, scaled; ⇧/⌘-click picks several layers on a slide; a slideshow is refused on a slide |
| FB-63 | Full Screen (⌘F) and Center on Screen (⌘D) | UI/UX | Y (2.2.0) | Keys and right-click, on the main screen and in both editors; Full Screen follows the layer's Scale; several layers centre as one group; locked layers stay |
| FB-64 | Crash on quit (DeckLink) and while resizing the window | Foundation | Y (2.2.0) | Quit waits (at most 5 s) until DeckLink, NDI, streams and inputs have stopped; a surface configure that fails is tried again instead of ending the app |
| FB-65 | Church Mac mini still crashes (DeckLink, five reports of 2.2.0) | Outputs | Z (2.2.1) | DeckLink connectors are opened once and kept (driver notifications), never listed again every 2 s; a slow media file can't hold up the thread with the outputs; quitting runs no library exit handlers, so no crash warning; the log names the file whose sound can't play |
| FB-66 | Warning icon on the layers | UI/UX | AA (2.3.0) | A layer whose element has a problem (missing file, no signal, …) shows the amber sign instead of its kind's icon, with the reason in the tooltip; also in the Slideshow Editor |
| FB-67 | Remote: separate scrolling, more tabs, Scenes folds away | API & Control | AA (2.3.0) | iPad: two panes that scroll on their own, Scenes folds to a strip (remembered per device); Timers, Message and Themes are tabs; phone: Scenes is the first tab |
| FB-68 | Edit for a song is not always there | Lyrics | AA (2.3.0) | The whole row in the Song Library and the playlists takes a click, double-click or right-click; Edit… and Arrangement work for a playlist song found by its title |
| FB-69 | Lyrics and Bible cards: show cut-off text | Lyrics | AA (2.3.0) | A text that doesn't fit fades out above a small arrow; the card shown last grows over the rows below to its full text and is scrolled into view |

### Later (post-v1 backlog)
| ID | Task | Category |
|---|---|---|
| L-01 | MCP server (rmcp), with tools generated from the Command schema | API & Control |
| L-02 | Full audio mixer (inputs, faders, meters, filters, routing matrix) | Audio |
| L-03 | Built-in RTMP/SRT streaming and recording (VideoToolbox). **Brought forward (2026-12-16) into batch Q with FB-41:** RTMP(S) to YouTube as a Stream output with its own Start/Stop; no recording or SRT yet. Plan on the card. | Outputs |
| L-04 | Windows port (DX12, Media Foundation, Windows updater) | Foundation |
| L-05 | Stinger, slide and wipe transitions | Render Engine |
| L-06 | Syphon output | Outputs |
| L-07 | OSC/MIDI control | API & Control |
| L-08 | Developer ID signing and notarization | Distribution & Updates |
| L-09 | Native Elgato Stream Deck plugin | API & Control |
| L-10 | Dutch UI translation | UI/UX |

## Risks and mitigations
| Risk | Mitigation |
|---|---|
| Interop between wgpu and Metal/IOSurface is fiddly | Spike it early in M2 (M2-02, M2-06). Fall back to a CPU upload path for images. |
| egui performance with many monitors | Monitors are native textures, so egui only draws quads. Previews are throttled. |
| DeckLink C++ SDK FFI | Bound by hand in Rust to Desktop Video 14's interfaces (ADR-024), checked against a stand-in driver compiled from the SDK headers; the real test is on the church Mac mini (M7 rc 3). |
| Unsigned app UX | Self-signed stable identity (ADR-003), clear README, updates without quarantine. |
| Copyright of Bible and lyrics content | Only public-domain texts are bundled. Users import their licensed files. |
| A live service interrupted by an update or a crash | Live guard on updates, autosaved live state, and the output thread isolated from the UI. |
