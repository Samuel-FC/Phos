# ProBS — Progress & Handoff Log

> **Every session:** read `CLAUDE.md` first, then this file. Before you stop (or when context runs low), update **Current status**, **Next steps** and the **Session log**.

## Current status
- **Feedback batch B (session 10, 2026-12-13):** Samuel tested v0.6.1-rc.1: FB-01–FB-07 work, FB-05 needed a follow-up (a click on an empty spot deselects), and a new card became FB-11 (snap to the safe-area borders). Built on `dev`: the FB-05 follow-up, FB-11, FB-08 scene sections and FB-09 scene items (+ per scene, built-in elements, ⌘C/⌘V/⇧⌘V, library filters). Details: UI.md "Implemented (feedback batch B)", ARCHITECTURE §4 "As built (feedback batch B)". Samuel's decisions (REQUIREMENTS "Later decisions"): batch B goes to test as an rc, then **M6 starts at once, with merge permission for test and main**.
- **Feedback batch A (session 9, 2026-12-13):** Samuel's first app test produced 10 Trello cards (list "Bugs, Changes and Wishes"). They are now FB-01–FB-10, with the plan on each card and in PLAN.md "Feedback". Order: batch A, then batch B (FB-08 sections, FB-09 scene items), then M6, then FB-10 (slideshow redesign; design questions first). **Batch A (FB-01–FB-07) is released as test build v0.6.1-rc.1** (PR #18 into dev, PR #19 into test; zip checksum and minisign `version:0.6.1-rc.1` verified; cards in Testing): the crash on Done, element tiles, per-column widths and cut-off names, scene colour None, Duplicate, drag-and-drop reordering, and a hideable inspector.
- **Phase:** **M5 (Bible) is released as v0.6.0** (2026-12-13, session 8; Samuel's "continu" was the go-ahead and merge permission). M4 is v0.5.0, M3 v0.4.0, M2 v0.3.0, M1 v0.2.0, M0 v0.1.0. **M6 needs Samuel's go-ahead** (the merge permission is per milestone).
- **M5 (session 8):** M5-01 Bible library (SQLite with FTS5, per Mac) and Zefania import, M5-02 OSIS and USFM import, M5-03 bundled Statenvertaling, KJV and WEB (licence-checked; sources in `crates/probs-bible/bibles/README.md`), M5-04 Dutch/English reference parser, M5-05 Bible tab (reference with live preview, translation, one verse per slide or combined, word search, verse grid, CURRENT/NEXT, Translations window with import), M5-06 Verse and Reference elements (full or short book name, translation optional, crossfade). The arrow keys step whatever was picked or shown last. Details: ARCHITECTURE §10 "Bible as built (M5)", UI.md "Implemented (M5)", ADR-019.
- **M4 (session 7):** M4-01 song model and per-Mac SQLite library with accent-insensitive search, M4-02 song editor (paste or type tagged text, also plain .txt import; arrangements; live preview), M4-03 OpenLyrics import and export, M4-04 ChordPro import, M4-05 ProPresenter 7 `.pro` import (hand-written protobuf reader, RTF to text, groups, arrangements, CCLI; all 770 local church files import), M4-06 Lyrics dock (song list, slide grid following the arrangement, CURRENT/NEXT, keys), M4-07 Current and Next lyrics elements (whole next slide or first line, crossfade), M4-08 lyrics commands for the API (each sends `Event::Changed` with its name over `/api/v1/ws`). Details: ARCHITECTURE §10 "Songs as built (M4)", UI.md "Implemented (M4)", ADR-018.
- **M3 (session 6):** M3-01 timer engine (countdown, countdown to a time, stopwatch, clock; start/stop/reset/set/adjust; stop at 0:00 or count into overtime; `timer.ended` event), M3-02 timer components with per-placement style, M3-03 stage messages (one on air, `{Timer}` tokens), M3-04 text styling (fonts incl. bundled Inter, bold/italic, alignment, line height, auto-fit, outline, shadow, box), M3-05 crossfade of message text (`fade_ms` per placement), M3-06 Timers & Messages dock and the Text style inspector. Text is now rasterised on its own thread. Details: ARCHITECTURE §4 and §6 "As built (M3)", UI.md "Implemented (M3)".
- **M2 (session 5):** compositor, monitors, per-screen scheduler, colour/image/text layers, images with live reload, display outputs (hot-plug untested), transitions, panic with a logo per screen, engage/disengage, canvas editor, slideshow, video (BGRA copy path), media audio. ARCHITECTURE §6–§9, UI.md "Implemented (M2 so far)", ADR-017.
- **M1 (session 4):** core model, commands, engine actor, persistence, `probs-api` (`/api/v1/state`, `/command`, `/ws` on port 7070), operator workspace, i18n (`locales/en.ftl`).
- **M0-16 exit test:** passed on Samuel's Mac, except the clean standard-account run (Next steps).
- **Code:** `probs-core`, `probs-lyrics`, `probs-bible`, `probs-api`, `probs-render`, `probs-media`, `probs-app`, `probs-updater`, `probs-platform-macos`, `xtask`. 177 tests (including offscreen GPU renders of the workspace, every dialog state, and the Timers, Lyrics and Bible tabs). Rust 1.100.1 is pinned.
- **CI/CD:** `ci.yml` (Linux and macOS), `pr-guard.yml`, `release.yml` (Release rc/stable, Sync main into dev). The ruleset `protect-main-and-test` requires Linux, macOS and PR guard.
- **Branches:** `main` = v0.6.0, `test` = v0.6.1-rc.1 (batch A), `dev` = test. Work continues on `dev`.
- **Repo:** public at `github.com/Samuel-FC/ProBS`.
- **Trello:** https://trello.com/b/cGOZCpgv/probs. All M0–M5 cards are in Done. IDs are in `TRACKING.md`.
- **Mockup canvas:** https://claude.ai/artifact/FixLoxogVqaK9v888kCkm9 (private; sources in `mockups/canvas/`)

## Next steps (in order)
0. **Batch B release:** PR dev → test (rc), cards FB-05, FB-08, FB-09, FB-11 to Testing with the rc version. Then **M6-01–M6-05** (go-ahead and merge permission given on 2026-12-13). Samuel tests the batch B rc meanwhile (UI.md "Implemented (feedback batch B)"). After M6: FB-10 (design questions first). Each session, read the Bugs, Changes and Wishes list first (TRACKING.md "Feedback inbox").
1. **Samuel, signing backup:** put the two passwords from `~/Desktop/ProBS-signing-backup/passwords.txt` into the Passwords app, delete `passwords.txt`, and move the rest of the folder to iCloud Drive. See the session 3 log.
2. **Samuel, when convenient:** the clean standard-account run of M0-16 (Safari download of a DMG, Open Anyway, permissions, in-app update with the administrator prompt).
3. **Samuel:** import the ProPresenter library (Lyrics → Import… → Folder…, ~/Documents/ProPresenter/Libraries), try the Lyrics tab, the song editor and Next lyrics on the stage screen (UI.md "Implemented (M4)"), plus the Timers & Messages tab and Text style inspector, and give feedback; record it in UI.md's feedback log.
4. **Samuel:** try the Bible tab (UI.md "Implemented (M5)"): references as the church writes them, the translation switch, search, the Verse and Reference elements on the LED wall and stage screen. For the HSV, ask the GBS for a file the church may use (Zefania, OSIS or USFM; REQUIREMENTS §4) and import it via Translations….
5. **M6:** go-ahead and merge permission for test and main given on 2026-12-13 (after batch B).
6. **Samuel:** test a display output with a second display (plug/unplug while engaged), live reload from the Dropbox folder (including an online-only file), a real sound output, and answer ADR-017's question (outputs back on air after a restart?) and the video default (REQUIREMENTS §4).
7. Collect the other open items in `REQUIREMENTS.md` §4 when they are relevant: the DeckLink model in M7.

**Follow-ups noticed (not blocking):**
- The API binds 0.0.0.0:7070 without a token by default (ARCHITECTURE §11). The token and port belong in Settings (M8 API work) — macOS may ask to allow incoming connections on first launch.
- macOS 27 deprecates `hdiutil attach/detach` (warnings only); `xtask dist` uses them. Switch to `diskutil image` once the runners are on macOS 27.
- Quitting through SIGTERM (e.g. `pkill`) skips the "ProBS quit" log line; only the menu, ⌘Q and the Dock go through `exiting()`.
- The M0-15 card mentions a DMG background; the DMG has the volume icon and an Applications link, no background picture.

## Open questions for Samuel
See `REQUIREMENTS.md` §4.

## Session log

### Session 10 (2026-12-13): feedback batch B
- Samuel: FB-01–FB-07 work; FB-05 comment (on the main screen a click on an empty spot should deselect, as in the canvas editor); a new wishlist card; then FB-08, FB-09, and M6-01–05. Answers: batch B → test as an rc, then M6 without waiting; M6 may merge to test and main; + Scene goes right below the open scene. The new card is **FB-11** (snap to safe-area borders; Feedback + UI/UX labels).
- **FB-05 follow-up:** the central panel and the Elements tab register a click-only area first, so every widget on top keeps its own clicks and a click on nothing clears the selection. Test `a_click_on_an_empty_spot_clears_the_selection` drives the real workspace with pointer events (it fails with the fix turned off).
- **FB-11:** `Guides::new(.., safe_areas)` adds the four action-safe and title-safe borders.
- **FB-08 core:** `SceneSection`, `SceneDef.section`, `Project::order_scenes` after every command; `section.*` commands; `scene.move` index within the section (+ `section`, `no_section`); `scene.create` `after`/`section`. UI: header rows painted by hand (Inter has no ▸/▾ glyphs, so the triangle is a shape), click folds, drag moves sections, scenes drop into sections, New Section Here, Move to Section ▸.
- **FB-09 core:** `SourceKind::is_builtin` (lyrics ×2, Bible ×2, clock, stage message; stage message added because it is equally one-of-a-kind), made on first use, merged by `Project::tidy` on load and engine start; `item.create` and `item.copy`. UI: + menu per scene, built-ins out of the library, ⌘C/⌘V/⇧⌘V (egui-winit sends ⌘C/⌘V as Copy/Paste events and ⌘V only with clipboard text, so ⌘C puts the layer's name on the clipboard and ⌘V pastes only while it is still there), filter chips and search. Gotcha: `source.update` may change a built-in's kind (a render test turns a Reference into a Verse); it only refuses to make a second one.
- Checks: 177 tests, clippy `-D warnings`, fmt. Smoke test in the dev app (isolated `HOME`, API on 7071): sections, a folded section with the live dot, built-in Lyrics placed twice as one element, `item.copy` (also independent), a refused `source.delete` of a built-in, and undo.

### Session 9 (2026-12-13): feedback inbox and batch A
- Cloud session (Linux container, no Mac attached). Samuel: look at the Trello list "Bugs, Changes and Wishes", plan each card, ask questions, then build; keep the list as his inbox. Answers (REQUIREMENTS "Later decisions"): order A, B, M6, C; sections are header rows and collapse everywhere; + per scene creates or places; fixed items are built in, one each; ⌘V pastes the same element and ⌘⇧V an independent copy; a closed inspector comes back on the next selection.
- Trello: the cards were renamed FB-01–FB-10, given the new **Feedback** label and a category label, and their descriptions now hold the plan. FB-01–FB-09 are in To Do (in order) and FB-10 is at the top of Backlog. TRACKING.md "Feedback inbox" describes the routine.
- **FB-01 cause:** closing the editor sends `Editor(None)` to the render thread before the UI submits the frame that still samples the editor canvas. The render thread then `destroy()`ed the texture, so the submission failed wgpu validation and panicked. Fix: `Compositor::release` (drop without destroy) for the editor canvas and the monitor textures. The UI render test now closes the editor and paints once more. With the old code it fails with "Texture with 'probs canvas' label has been destroyed".
- Core: `scene.update` `clear_color`, and `scene.duplicate` (below the original, same colour, no hotkey, every screen's layers with new ids, excluded state copied, "<name> copy 2" when taken), with tests.
- UI: fixed-size element tiles, per-screen column widths (`WorkspacePrefs::column_widths`), truncated names with hover, Duplicate and Colour → None, drag-and-drop of scenes and layers (`SceneDrag`/`LayerDrag` payloads, insertion line, `drop_index` with a unit test), inspector hidden when nothing is selected, × in its header, toggle in the status bar and ⌥⌘I. A new snapshot state `workspace-long-names`. The Inspector toggle went to the status bar because in the toolbar it overlapped Restore at 1280 px.
- Verified in Linux with a throwaway stub copy (DEV_SETUP "Checking the app from a Linux cloud session"): `probs-app` 35 tests including the offscreen UI renders on llvmpipe, clippy `-D warnings`, the Linux CI test set, and `cargo fmt --check`. The macOS CI job is the real check.
- Samuel: merge to dev and release a test build. PR #18 (branch → dev) and PR #19 (dev → test) merged; the Release workflow published **v0.6.1-rc.1** (dmg, zip, minisig, SHA256SUMS). Gotcha: the ruleset counts the push run's macOS check on the same commit too, so a release PR can only merge once both macOS runs are done.

### Session 8 (2026-12-13): M5 Bible
- Samuel: "continu" (go-ahead for M5 and merging). M5 answers (REQUIREMENTS "Later decisions"): the church uses the HSV and English (KJV/WEB); one verse per slide (combining short verses is an option); the reference reads "Johannes 3:16" (full book name, no translation, both per placement); the keys follow whatever was shown last.
- The HSV is licensed and ProPresenter's Bibles can't be imported, so the bundled Dutch text is the Statenvertaling until the church has an HSV file (REQUIREMENTS §4). Sources: open-bibles (SV, Zefania) and eBible.org (KJV `eng-kjv2006`, WEB `engwebp`, USFM); the files' SHA-256 are in `crates/probs-bible/bibles/README.md`. eBible.org has no Statenvertaling.
- Converted with ProBS's own importers (`cargo run -p probs-bible --example bundle`): SV 31,080 verses, KJV 31,102, WEB 31,098; spot-checked (Gen 1:1, Ps 23:1, Mt 5:3, Mt 17:21, Joh 3:16, Luk 23:43), with no markup left. Gotcha: USFM character markers (`\wj`, `\w`, `\add`, …) must not add a space, or quotes come out as "“ Blessed".
- Smoke test in the dev app (isolated `HOME`, API on 7071): the first launch installed the three translations in 0.65 s (debug) into a 38 MB `Bibles.sqlite`; `bible.show` Joh 3:16-18 in the SV and `bible.next` showed 3:17 with "Johannes 3:17" on the program monitor; `bible.set_translation` KJV kept the verse ("John"); errors read "Psalm 151 is not in the Statenvertaling".
- Commits `a918642` core and `probs-bible` with the bundled data, `9846be0` render, `f88a676` UI, `cf9e5d6` docs. Gotcha: pushing the ~13 MB of TSVs failed with HTTP 400 until `git -c http.postBuffer=157286400 push` (once; later pushes are small).
- Release: PR #16 dev→test → v0.6.0-rc.1, PR #17 test→main → **v0.6.0** (Latest, DMG 19.8 MB). Checksums, minisign (`version:0.6.0`) and the DMG (ULFO) were verified, and Sync main into dev ran. All M5 Trello cards are in Done with comments.

### Session 7 (2026-12-12): M4 lyrics
- Samuel: start M4 and merge to test and main when needed. M4 answers (REQUIREMENTS "Later decisions"): ProPresenter 7 on a Mac (the app reports 21.4; libraries in ~/Documents/ProPresenter/Libraries), Next lyrics shows the whole next slide by default (first line per placement), the grid and keys follow the arrangement with repeats, one language per song.
- The `.pro` layout was worked out from the church's own files (structure only; nothing from them is in the repo, and test fixtures are invented). Reading online-only Dropbox files starts downloads, so only local files (`stat -f %Sf` without "dataless") were read: 770 files, 1920 sections, 6401 slides, all imported in ~43 ms (release build). Field numbers: ARCHITECTURE §10.
- `1f375ee` core, `probs-lyrics` and render: `probs_core::songs` (songs, arrangements, live lyrics, `SongLibrary`), song and lyrics commands applied by the engine (`Effect::Library`, `library_revision`), the SQLite library with FTS5, the importers and OpenLyrics export, and Current/Next lyrics rendering with a crossfade.
- `6cabc85` UI: the Lyrics tab, song editor, import (own thread, skips duplicates) and export, Next lyrics "Shows" choice. Gotcha: in egui a button with keyboard focus (Tab) is pressed by Space and the arrow keys move focus, so the lyrics keys stand down while anything has focus.
- Smoke test in the dev app (isolated `HOME`, API on 7071): `Songs.sqlite` created, a song created and stepped through over the API, and the lyrics element showed the second slide on the program monitor.
- Release: PR #14 dev→test → v0.5.0-rc.1, PR #15 test→main → **v0.5.0** (Latest). Checksums, minisign (`version:0.5.0`) and the DMG (ULFO) were verified, and Sync main into dev ran. All M4 Trello cards are in Done with comments. Note: on a release PR, the first passing checks can come from the branch's push run; wait for the PR's own Linux and macOS runs before merging.

### Session 6 (2026-12-12): M3 shared components
- Samuel: start M3 and merge to test and main when needed. M3 answers (REQUIREMENTS "Later decisions"): one stage message on air at a time (showing another replaces it), countdowns stop at 0:00 unless the timer counts into overtime, the clock shows 14:05 by default, and `{Timer}` tokens in messages are in M3.
- `64c8327` core and render: `probs_core::timers` (state anchored in time, read per frame for its own moment, so all screens agree; local time through `jiff`), timer and message commands, the engine's wake-up at a countdown's end with `Event::TimerEnded`, `SourceKind::Clock`, the text style properties, and `probs_render::text` rewritten (outline by distance transform, shadow by box blur, box, auto-fit). The renderer wakes exactly when a timer's or the clock's text changes next.
- `26b0a6f` UI: the Timers & Messages tab (`workspace/timers.rs`) and the Text style inspector (`workspace/text_style.rs`), with Reset and Use Everywhere per value; New Element → Clock and Timer ▸. `default_prop` in `probs_render::text` is the one place for style defaults. Gotcha: Fluent writes a literal brace as `{"{"}`; `i18n` now unquotes those.
- `2a47466` the image loader test could see a late re-read of the old picture after an atomic replace under load; it now waits for the new picture (`next_new_image`). Lesson: the command chain's `grep` hid that test failure before a push, so check the nextest summary line.
- Release: PR #12 dev→test → v0.4.0-rc.1, PR #13 test→main → **v0.4.0** (Latest). Checksums, minisign (`version:0.4.0`) and the DMG were verified, and Sync main into dev ran. The stable build first failed in `xtask dist`: `hdiutil detach` failed on the runner although the volume had gone, so the retries failed as well. A re-run of the failed job passed, and `7be9aa5` now checks `mount` after a failed detach.
- `4ed4916` smoke test in the dev app (isolated `HOME`, API on 7071): a 360 px outlined countdown, a clock and a boxed message with `{Sermon}` all showed and ticked, but the Stage screen dropped frames: rasterising took 185 ms per tick in a debug build (our crates are at opt-level 0). Text now rasterises on its own thread, and a layer keeps its previous text until the new texture arrives: 0.5 ms per tick on the render thread, no dropped frames. Golden tests call `set_sync_text(true)` to read pixels right after a draw.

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
