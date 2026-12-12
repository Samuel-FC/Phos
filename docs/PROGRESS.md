# ProBS — Progress & Handoff Log

> **Every session:** read `CLAUDE.md` first, then this file. Before you stop (or when context runs low), update **Current status**, **Next steps** and the **Session log**.

## Current status
- **Phase:** **M2 (render engine and display outputs) is released as v0.3.0** (2026-12-12, session 5). M1 is v0.2.0 and M0 is v0.1.0. **M3 needs Samuel's go-ahead** (the merge permission was per milestone). M1 is v0.2.0 (2026-12-12), M0 was v0.1.0. Samuel allowed merging M2 to test and main via PRs when needed; for M3 and later, ask again.
- **M2 (session 5):** all cards done: M2-01 compositor, M2-02 zero-copy monitors, M2-03 per-screen scheduler and stats, M2-04 colour/image/text layers, M2-05 images with ImageIO and live reload, M2-07 display outputs (hot-plug untested: only one display here), M2-08/09 (from M1), M2-10 transitions, M2-14 panic with a logo per screen, M2-15 engage/disengage, M2-11 canvas editor, M2-12 slideshow, M2-06 video (first version: BGRA copy path), M2-13 media audio (AVFoundation decode, cpal output per sound output). Details: ARCHITECTURE §6–§9 "As built", UI.md "Implemented (M2 so far)", ADR-017.
- **M1 (session 4):** all 13 cards are done and in Trello Done. `probs-core` has the model, commands, engine actor (snapshot, events, undo/redo, `.probs` files, autosave recovery) and property inheritance; `probs-api` serves `/api/v1/state`, `/command`, `/ws` on port 7070; the app shows the operator workspace (UI.md "Implemented (M1)"). **M1-13 i18n:** all UI text goes through `locales/en.ftl` (`i18n::t`/`tf`), except legal text kept verbatim (licence names, trademark notices) and the "ProBS" name.
- **M0-16 exit test:** passed on Samuel's Mac. rc.1 was installed from the DMG, camera and screen recording were granted, and the in-app update to rc.2 (Install & Restart) relaunched with no Gatekeeper prompt and kept both permissions. **Not run yet:** the clean standard-account run (Open Anyway from a Safari download, and the administrator prompt when the user cannot write /Applications). Samuel decided to assume it works; run it when convenient (Next steps).
- **Code:** `probs-core` (model, commands, engine, persistence), `probs-api` (axum), `probs-app` (operator workspace, app shell, fonts, logging and crash reports, update dialog, Settings, Licences, i18n), `probs-updater`, `probs-platform-macos` (permissions only), `xtask` (`bundle`, `dist`, `icon`, `release-version`, `release-notes`, `setup-signing`, `notices`). 83 tests, including an offscreen GPU render of the workspace and every dialog state. Rust 1.100.1 is pinned.
- **CI/CD:** `ci.yml` (jobs Linux and macOS; macOS also signs its smoke-test bundle with a throwaway certificate), `pr-guard.yml` (PR guard), `release.yml` (Release rc/stable, Sync main into dev, which ran after v0.1.0). The ruleset `protect-main-and-test` requires Linux, macOS and PR guard.
- **Branches:** `main` = v0.3.0, `test` = v0.3.0-rc.4 (same content), `dev` = main (synced). Work continues on `dev`.
- **Repo:** public at `github.com/Samuel-FC/ProBS`.
- **Trello:** https://trello.com/b/cGOZCpgv/probs. All M0, M1 and M2 cards are in Done. IDs are in `TRACKING.md`.
- **Mockup canvas:** https://claude.ai/artifact/FixLoxogVqaK9v888kCkm9 (private; sources in `mockups/canvas/`)

## Next steps (in order)
1. **Samuel, signing backup:** put the two passwords from `~/Desktop/ProBS-signing-backup/passwords.txt` into the Passwords app, delete `passwords.txt`, and move the rest of the folder to iCloud Drive (the `.p12` and `.key` are encrypted with those passwords, so the files alone are useless). See the session 3 log.
2. **Samuel, when convenient:** the clean standard-account run of M0-16 (Safari download of a DMG, Open Anyway, permissions, in-app update with the administrator prompt). Also check the Dock icon and Help → Reveal Logs in Finder.
3. **Samuel:** click through the v0.2.0 workspace (UI.md "Implemented (M1)": screens, scenes, layers, elements, inspector, File menu, ⌘Z) and give feedback; record it in UI.md's feedback log. The installed copy updates from rc.2 to 0.2.0 through the in-app updater (macOS may ask to allow incoming connections for the API on port 7070).
4. **M3 (shared components):** ask Samuel before starting; M3 needs its own go-ahead and merge permission. Then plan its cards from PLAN.md.
5. **Samuel:** test a display output with a second display (plug/unplug while engaged), live reload from the Dropbox folder (including an online-only file), and answer ADR-017's question (outputs back on air after a restart?).
6. Collect the open items in `REQUIREMENTS.md` §4 from Samuel when they are relevant: screen resolutions in M2, the DeckLink model in M7, Bible licences in M5, and the ProPresenter version in M4.

**Follow-ups noticed (not blocking):**
- The API binds 0.0.0.0:7070 without a token by default (ARCHITECTURE §11). The token and port belong in Settings (M8 API work) — macOS may ask to allow incoming connections on first launch.
- macOS 27 deprecates `hdiutil attach/detach` (warnings only); `xtask dist` uses them. Switch to `diskutil image` once the runners are on macOS 27.
- Quitting through SIGTERM (e.g. `pkill`) skips the "ProBS quit" log line; only the menu, ⌘Q and the Dock go through `exiting()`.
- The M0-15 card mentions a DMG background; the DMG has the volume icon and an Applications link, no background picture.

## Open questions for Samuel
See `REQUIREMENTS.md` §4.

## Session log

### Session 5 (2026-12-12): M2 render engine
- Samuel's M2 answers (REQUIREMENTS §4/Later decisions): Direct screens in a linked group go live at once; several outputs per screen; frame rates mixed / not sure yet; **a logo per screen** for the panic button.
- `5ecec25` compositor, text, transitions, panic (core: `live::Transition` with a shared monotonic `clock`, `TransitionKind::Dip` + colour, `Screen.logo`, `screen.panic` / `screen.restore` / `screen.set_logo`).
- `ee79786` render thread + real monitors. Gotcha: egui-wgpu treats sampled textures as gamma-encoded, so the UI gets an `Rgba8Unorm` view of the `Rgba8UnormSrgb` canvases (`Compositor::gamma_view`).
- `47a019a` transition picker, per-screen transition and logo in Screen settings, panic buttons.
- `4f78176` images: `probs-media::ImageLoader` (watch the folder, debounce, retry, completeness check, online-only, missing), ImageIO decoder, GPU mipmaps, element/inspector warnings and "Change…" file. Gotcha: ImageIO decodes truncated files as "complete", hence `looks_complete`.
- `4e2f58b` core outputs (per-Mac `outputs.json`, `output.*` commands, `live.engaged`); `900a649` output windows, hot-plug rescan, UI and Outputs menu. Smoke-tested in the real app with the built-in display (isolated `HOME`, API on 7071 because the installed ProBS holds 7070): the output covered the display above the menu bar, letterboxed, cursor hidden; disengage closed it.
- `c4574e2` fix: inotify reports reads, which made the loader reload forever on Linux (CI caught it).
- Canvas editor (M2-11): its own render target per (screen, scene); move/resize/rotate with rotation-aware anchors, snapping with guides, safe areas, nudging. Geometry has unit tests, and the widget is driven by simulated egui pointer events in tests (`drag_in_editor`); the UI snapshot has a `canvas-editor` state. Gotcha: a test that runs an egui `Context` without painting must `clear()` the `textures_delta`, or epaint's debug assert fires.
- Slideshow (M2-12): the position is live state anchored in time (no timer thread), and folders are listed and watched by `probs_media::SlideFolders`. Only the slides near the current one are decoded, and the render thread wakes itself for slide changes. Smoke-tested in the dev app over the API: the dissolve was visible mid-way, a file added while running joined the show in natural order, and next/pause/go_to worked.
- Releases: v0.3.0-rc.1 (without video and audio), rc.2 (all of M2), rc.3 and rc.4 (two timing-sensitive tests made robust after they failed on a slow macOS runner: the audio player test's simulated device now pulls by real time, and the image loader test waits for its status to settle), then **v0.3.0** (PR #9).
- Audio (M2-13): `probs_media::audio` (`AudioPlayer` following the playhead into rtrb queues, `Bus` mixing in the device callback; tested with a fake reader and a simulated device), `probs_platform_macos::audio` (AVFoundation decode to 48 kHz stereo, tested with an ffmpeg tone; cpal device list and streams), core `SourceKind::Audio`, `Screen.audio` and `screen.set_audio`, `OutputTarget::AudioDevice`, and `video.*` renamed `media.*`. UI: New Element → Audio…, Screen settings → Audio (gain, mute) and Add Sound Output. Smoke test: a tone on the MacBook speakers (muted bus) opened the stream, and the CoreAudio callback and decoder ran at 0.7 % CPU.
- Video (M2-06): `probs_media::video` (player following a playhead; tested with a fake reader), `probs_platform_macos::video::AvFoundation` (AVAssetReader → BGRA; tested with an ffmpeg clip, skipped without ffmpeg), core `LiveState.media` with auto-start when a video goes on air (provisional default, REQUIREMENTS §4), `media.play/pause/restart`, BGRA video textures, and inspector controls. Smoke test: a 1080p30 clip played in the dev app at 31 fps with 0 dropped frames (about 21 % CPU in a debug build).

### Session 4 (2026-12-12): M1 core, API and workspace
- Samuel: leave the signing backup folder for now; do all of M1 and merge to test and main when needed (recorded in memory and Current status).
- **Core** (`9ead4f2`): ids, props (Rgba, PropValue, PropertyBag, `effective`), model (Project, Screen with per-scene instances, SceneDef, SceneItem, Transform with `scaled`, Source/SourceKind, TimerDef, StageMessage), live state, `Command` (dotted tags, `Ref` = id or unique name), `apply` (all rules, 9 tests), engine (ArcSwap snapshot, crossbeam events, undo/redo with drag merging, FileOp, autosave recovery), persist (atomic save, schema version, migration hook).
- **API** (`1b5b28b`): axum 0.8 on its own tokio runtime, bridge thread for events, bearer token middleware, integration tests over HTTP and WebSocket (`tokio-tungstenite`).
- **App** (`b1bf3a0`): `workspace.rs` (the whole operator UI), `i18n.rs` + `locales/en.ftl` (with a test that every `t("…")` key exists), File menu, shell owns Engine and ApiServer, recovery at launch, `workspace.json` prefs. egui_dock 0.23 and rfd 0.18 added. Offscreen render "workspace" uses a sample service. Smoke test: the dev app took a `scene.create` over the API and showed it.
- CI on `2c587b7` failed only on stale licence notices (new core deps); regenerated in `b1bf3a0`. **Remember:** run `cargo xtask notices` after adding any dependency the app uses.
- ADR-016 (file operations are not commands; quitting never asks, recovery restores).
- **i18n finished** (`33de9a8`): M0 dialogs moved into `en.ftl` too.
- **Released:** PR #5 dev→test → v0.2.0-rc.1 (zip SHA and minisign OK). PR #6 test→main → **v0.2.0** (Latest; zip SHA and minisign OK, trusted comment `version:0.2.0`); Sync main into dev succeeded.
- Trello: every M1 card has a comment with what was built and is in Done.

### Session 3 (2026-12-12): M0-03 to M0-15
**M0-03 fonts:** Inter 4.1 (Regular, SemiBold) and JetBrains Mono NL 2.304 as static TTFs with their OFL texts in `crates/probs-app/assets/fonts/` (provenance and SHA-256 of the release zips in its README). `fonts.rs` sets the families; egui's fonts stay as fallbacks. The NL cut avoids ligatures, because egui 0.38 shapes text.

**M0-04 logging:** `logging.rs`: daily log files in `~/Library/Logs/ProBS/` (14 kept) through a non-blocking writer, `PROBS_LOG` filter, `log` records from wgpu and winit captured, a panic hook that writes `crash-<UTC>.log`, a fatal-error report from `main`, and Help → Reveal Logs in Finder.

**M0-15 icon:** `packaging/icon/AppIcon.svg` (a green preview screen behind a red live screen with lyric bars). `cargo xtask icon` renders it with resvg into `packaging/AppIcon.icns` (iconutil) and `assets/icon-256.png` for the About box.

**M0-05/06 bundle and dist:** `cargo xtask bundle` builds `target/dist/ProBS.app` (Info.plist template with `ProBSVersion`, ad-hoc or identity signing with `--keychain`, verified with `codesign --verify --deep --strict`). `cargo xtask dist` adds the zip (ditto), the minisign signature (Ed25519, trusted comment with file and version, verified before writing), a DMG with an Applications link and volume icon, and SHA256SUMS. Checked by mounting the DMG and verifying the signature with the minisign CLI.

**M0-07 signing:** `cargo xtask setup-signing` made the certificate "ProBS Self-Signed Code Signing" (SHA-1 8E:81:C4:81:E7:CF:27:43:26:2A:44:A2:39:FD:B0:84:C7:32:30:DC) and the update key (ID 39A477FB10E0549E), uploaded the four secrets and left the backup on the Desktop. A throwaway run proved that signing with the identity works without touching the keychain search list, and that the designated requirement then pins the certificate leaf.

**M0-08 to M0-11 workflows:** `ci.yml`, `pr-guard.yml`, `release.yml` and `.github/scripts/import-signing-cert.sh`; actionlint-clean. The first CI run on `dev` passed (Linux 47 s, macOS 8.5 min, the GPU render test runs on the macos-26 runner). Required checks Linux, macOS and PR guard added to the ruleset. Choices that differ from the design (xtask instead of git-cliff, one release workflow, back-merge into `dev` only, ureq): ADR-015.

**M0-12 updater:** `probs-updater`: `check` (GitHub Releases, channel, skipped version, semver precedence so rc.10 > rc.9), `download` (progress, size check), `verify` (minisign with the built-in key and the `file:` name, `ditto` unpack, bundle id, version, code signature, same certificate as the running app), `install` (staged copy, rename swap with rollback, admin prompt via AppleScript when not writable, refuses translocated and DMG copies, relaunch after exit, `.old` copy removed on next launch). 15 tests.

**M0-13 update UI:** `update.rs` (controller with background threads, 30 s automatic check skipped while engaged, install guard re-checked before installing) and `update_dialog.rs` (the mockup's Update board), Settings… ⌘, with the channel and the automatic-check switch (`settings.rs`, `~/Library/Application Support/ProBS/settings.json`), and the status-bar badge. The snapshot test renders every state; `PROBS_SIMULATE_ENGAGED=1` simulates engaged outputs in debug builds.

**M0-14 notices:** About → Licences (`licences.rs`): GPL-3.0 and the SDK exception, NDI and DeckLink trademark notices, the font licences, and 211 crates under 49 licence texts generated by `cargo xtask notices` (cargo-about 0.9.3, `about.toml`, `packaging/notices.hbs`). CI checks that the file is current. The render test caught an egui ID clash between licence entries with the same title.

**Decisions recorded:** REQUIREMENTS (signing setup task, Claude merges the M0 release PRs), ADR-014 fonts, ADR-015.

**Permissions (for M0-16):** Settings → Permissions shows Camera (AVFoundation) and Screen Recording (CoreGraphics) with Ask and Open System Settings (`probs-platform-macos::permissions`, `permissions_ui.rs`). Ask is offered only when running from a bundle.

**Releases:**
- PR #1 merged; the release run failed at signing: on the macos-26 runner `codesign --keychain` alone said "no identity found" (it works on the dev Mac). Fix: on GitHub runners the import script also puts the temporary keychain in the search list. CI's macOS job now imports a throwaway certificate through the same script and checks that the smoke-test bundle's requirement pins it.
- PR #2 → **v0.1.0-rc.1**, PR #3 (Settings shows the last update check) → **v0.1.0-rc.2**. Both have dmg, zip, .minisig and SHA256SUMS; the designated requirement pins the real certificate (8E81…30DC).
- Verified locally: `shasum -c`, `minisign -V` (trusted comment with file and version), install from the DMG into /Applications, launch, automatic check after 30 s against the real GitHub API (TLS through the macOS verifier), and the rc.2 offer with the status-bar badge.
- Samuel ran M0-16 on his account: granted camera and screen recording in rc.1, then Install & Restart to rc.2: no Gatekeeper prompt, both permissions kept. The clean-account run is postponed (assumed to work).
- PR #4 `test` → `main` → **v0.1.0** (latest, zip signature verified), and "Sync main into dev" merged `main` back into `dev`. M0 is done.
- **Signing backup advice:** Apple's Passwords app stores passwords and notes, not files. So the two passwords go into Passwords (end-to-end encrypted, synced), and the encrypted `.p12` and `.key` go to iCloud Drive (plus Time Machine). Either half alone cannot sign a ProBS update.

### Session 2 (2026-12-12): M0-01 toolchain, M0-02 workspace, M0-03 app shell
**M0-03, app shell:**
- Dependencies (root `Cargo.toml`): egui, egui-winit and egui-wgpu 0.38.0, wgpu 30.0.2 and winit 0.30.13, pinned as one set because egui-wgpu is built against exactly those (crates.io already has wgpu 31 and a winit 0.31 beta). Plus muda 0.22.2 (menu bar), pollster and anyhow.
- Code in `crates/probs-app/src/`: `shell.rs`, `gpu.rs`, `menu.rs`, `theme.rs` and `ui.rs` (ARCHITECTURE §3). Decisions in ADR-014: native menu bar, our own Quit item, no Edit menu yet, egui dialogs, always-dark theme.
- Gotchas found in egui 0.38:
  - Fonts are opt-in (`default_fonts`); without them all text was boxes.
  - `TexturesDelta` must be drained, or it panics in debug builds.
  - Panels are `Panel::top/bottom(..).show(ui, ..)` inside `ctx.run_ui`.
  - `Id::new` is deprecated (`Id::unique`).
- Found and fixed an idle redraw loop (about 90% CPU, around 105 frames/s with nothing changing). Two causes:
  1. egui-winit answers `RedrawRequested` itself with "repaint". The shell now handles `RedrawRequested` without passing it to egui.
  2. A hidden window returns `Occluded`, and the old code retried right away. `WindowSurface::acquire` now returns `Frame`, `Retry` (outdated, lost or timeout) or `Skip` (occluded). Idle CPU is now 0.0%.
  - Re-check after shell changes: run the app, then `ps -o %cpu= -p <pid>`.
- Tests: menu-id round trip, WCAG contrast of the palette, dark visuals, and `renders_the_ui_offscreen`. That last one renders the real UI on the GPU (main window, About, Check for Updates, both dialogs) with `MissingGlyphPolicy::Panic` and checks a pixel's colour. With `PROBS_UI_SNAPSHOT_DIR` set it also saves the frames as images (DEV_SETUP §6). The snapshots were checked by eye this session.
- The app ran on the dev Mac with no errors. Screenshots of the real window and reading the menu through System Events were blocked: Screen Recording only takes effect after VS Code restarts, and Accessibility is not granted. Samuel checks the native menu bar by hand.
- Samuel verified the menu bar and dialogs in the running app, and decided to **ship Inter and JetBrains Mono**. This finishes M0-03 next session.
- Samuel granted VS Code the Screen Recording permission. It becomes active after the VS Code restart at the end of this session. Accessibility (reading menus through System Events) is still not granted.
- **Session 2 ends here** (VS Code restart). Next: the fonts, to finish M0-03 (Next steps, item 3).

**M0-02, workspace scaffold:**
- Root `Cargo.toml`: resolver 3, edition 2024, `rust-version` 1.100, licence `GPL-3.0-only`, `publish = false`, version `0.0.0` (the real one is injected at release time), shared `[workspace.lints]`, release profile `lto = "thin"` and `codegen-units = 1`, dependencies optimised in debug builds. Also `.cargo/config.toml` (the `cargo xtask` alias) and `clippy.toml`. Details: ARCHITECTURE §3 and ADR-013.
- Crates: `probs-app` (bin `ProBS`), `probs-core`, `-render`, `-media`, `-output`, `-platform-macos`, `-decklink-sys`, `-ndi-sys`, `-audio`, `-lyrics`, `-bible`, `-api`, `-updater`, plus `xtask`. The three FFI and platform crates allow `unsafe`.
- Found out that Cargo 1.100 warns about unused dependencies and unused workspace-dependency entries. So only `probs-app` → `probs-core` is wired for now; every other edge is added by the task that first uses it.
- Verified:
  - A clean build of all 14 packages has 0 warnings.
  - clippy `--all-targets -D warnings` and `fmt --check` are clean.
  - `cargo test` and `cargo nextest run` pass (1 test, `version_is_semver_shaped`).
  - `PROBS_VERSION=0.1.0-rc.1` triggers a rebuild and the binary prints it.
  - `cargo xtask` exits 0 for help, 1 for the stubs and 2 for an unknown task.
  - A throwaway copy confirmed that the lints fire: unsafe is denied in core but allowed in the FFI crates, an unsafe block without a `SAFETY` comment is flagged, and so are `unwrap` and `dbg!`.
- Trello: M0-02 moved to Done.

**M0-01, toolchain:**
- Installed rustup 1.29.3 with the stable toolchain (Rust 1.100.1, plus rust-analyzer and rust-src) using the checksum-verified `rustup-init`. It added `. "$HOME/.cargo/env"` to `~/.zshenv`, `~/.profile` and `~/.bash_profile`.
- Installed cargo-nextest 0.9.152, git-cliff 2.14.2 and minisign 2.0.1 with Homebrew. They come prebuilt and don't pull in Homebrew's rust.
- Added `rust-toolchain.toml`, pinned to 1.100.1 (ADR-012). The pinned toolchain installs automatically inside the repo.
- Wrote `docs/DEV_SETUP.md`, and linked it from README and CLAUDE.md.
- Trello: M0-01 moved to Done.

### Session 1 (2026-12-11/12): planning
- Gathered requirements through six rounds of multiple-choice Q&A, recorded in `REQUIREMENTS.md`.
- Wrote PLAN, ARCHITECTURE, DECISIONS (ADR-001 to ADR-010), RELEASING, UI and TRACKING. Added LICENSE (GPL-3.0), COPYING.EXCEPTION and .gitignore.
- Created the branches `dev` and `test` and made the repo public. Created the ruleset `protect-main-and-test` (id 29332407): PR required, merge commits only, no force-push or deletion, no bypass. See RELEASING.md.
- Built an interactive design canvas with 6 boards (Main, Components, Bible, Settings, Update, Remote). Link: https://claude.ai/artifact/FixLoxogVqaK9v888kCkm9 (artifact slug `773b8a8f-55a1-4dd7-b9c1-184c6ee15214`). Sources are copied to `mockups/canvas/`.
- While designing, the screen model changed to **several outputs per screen** (`outputs: Vec<OutputBinding>`), replacing the single target and `mirror_of`. See ARCHITECTURE §4 and ADR-011.
- Created the Trello board https://trello.com/b/cGOZCpgv/probs with 5 lists and 23 labels. All 93 cards (M0 to M8 plus Later) are labelled by milestone and category. M0 is in To Do; the rest is in Backlog. The read-back of the label counts matched.
- Notes:
  - Rust is **not installed** on the dev Mac yet (M1 Pro, 16 GB, macOS 27). Only the Xcode Command Line Tools are present, which is enough because we don't need full Xcode.
  - `gh` is signed in as Samuel-FC.
  - The repo is public, so the git author email on commits is visible. Samuel can switch to the GitHub noreply address (`git config user.email`) if wanted.
- **Session 1 ends here.** Next session: M0-01 (install Rust). Ask Samuel to review the mockup canvas and confirm ADR-011.
