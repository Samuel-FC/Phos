# Phos — Architecture Decision Records (ADRs)

> **ProBS is now called Phos** (FB-59, ADR-031, 2026-12-18): the crates are `phos-*` (`probs-core` is now `phos-core`, and so on), project files are `.phos`. Entries written before that keep the old names.

Format: each ADR gives the date, the status, the context, the decision and its consequences. New decisions get the next number. Never delete an ADR; mark it *Superseded by ADR-xxx* instead.

---

## ADR-001: UI toolkit is egui + wgpu, with our own winit shell
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** The app must be all Rust and macOS first, with Windows later. The operator UI has to show several live output canvases with minimal latency. Options considered: egui, GPUI, Iced, native AppKit via objc2, Tauri (ruled out: not all Rust).
- **Decision:** `egui` through `egui-winit` + `egui-wgpu` in our own winit application shell (not eframe). The UI and the compositor share **one wgpu device**, so monitors draw the real program and preview textures.
- **Consequences:**
  - Monitors need no copies and add no extra latency.
  - Docking comes from `egui_dock`.
  - The look is less "native Mac", so a custom dark theme is needed.
  - Our own shell controls output windows, multi-window handling and frame pacing.

## ADR-002: The command bus is the only way to change state
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** Requirement: "an API capable of doing pretty much every task", with Stream Deck now and MCP later.
- **Decision:** All changes are serializable `Command`s handled by a single engine actor. Readers get immutable `Arc<Snapshot>`s through `arc-swap`. The UI never mutates state directly.
- **Consequences:**
  - The API matches the UI by construction.
  - Undo/redo becomes straightforward.
  - MCP tools can be generated from the Command JSON Schema.
  - The trade-off is a little boilerplate for each new action.

## ADR-003: Distribution is unsigned for Gatekeeper, with a stable self-signed code-signing identity
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** There is no Apple Developer account, by choice. Apple Silicon needs every binary to be at least ad-hoc signed. With ad-hoc signing the code identity changes on every build, so macOS (TCC) would ask for Camera, Screen Recording and Local Network permission again after **every update**.
- **Decision:**
  - Generate one self-signed code-signing certificate ("ProBS Self-Signed Code Signing", valid 10 years).
  - Keep it in GitHub Secrets (`MACOS_SIGN_P12`, `MACOS_SIGN_P12_PASSWORD`).
  - Sign every build with it. Do not notarize.
- **Consequences:**
  - The designated requirement stays stable, so TCC permissions survive updates.
  - The first install from a browser download still needs System Settings → Privacy & Security → **Open Anyway** (documented in the README).
  - In-app updates are downloaded by the app itself, so they carry no quarantine flag and launch without prompts. **This must be verified in the M0 exit test.**
  - Switching to Developer ID plus notarization later only needs secrets and a flag in `xtask`.
  - **Losing the p12 resets everyone's permissions, so back it up** (in a password manager).

## ADR-004: The updater is our own `probs-updater` crate on top of GitHub Releases
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** Sparkle is Objective-C and expects Developer ID signing. Velopack is Rust, but its macOS path produces `.pkg` installers, which Gatekeeper blocks when unsigned. We need Stable and RC channels taken from GitHub releases and pre-releases.
- **Decision:** A small crate that:
  1. Queries the GitHub Releases API (public repo, no token).
  2. Filters by channel and compares versions with semver.
  3. Downloads the `.zip`.
  4. Verifies its **minisign** signature against the embedded public key.
  5. Swaps the `.app` bundle atomically and relaunches.

  Installation is blocked while outputs are engaged.
- **Consequences:**
  - We control everything, it is about 500 lines of Rust, and it has no foreign frameworks.
  - Windows support will need its own installer path later (Velopack can be reconsidered then).
  - The minisign private key lives in `UPDATE_SIGNING_KEY` and must be backed up.

## ADR-005: Media goes through native macOS frameworks (AVFoundation/ImageIO/VideoToolbox) behind traits
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** We need hardware decode (H.264, HEVC, ProRes), zero-copy into Metal, HEIC images and audio for routing. FFmpeg would add licensing and bundling burden. GStreamer is heavy to bundle and to sign.
- **Decision:**
  - Video uses **AVAssetReader** (not AVPlayer), so our engine owns the clock and receives audio samples for routing and embedding.
  - Images use **ImageIO**.
  - Audio files use **symphonia**.
  - Everything sits behind `VideoDecoder`/`ImageDecoder` traits, so Windows can plug in Media Foundation/WIC later.
- **Consequences:** The fastest and most battery-friendly path on macOS. Seeking and looping need careful reader management.

## ADR-006: Licence is GPL-3.0 with a section 7 permission for the DeckLink and NDI SDKs
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** The repo goes public. The owner chose copyleft. The DeckLink and NDI SDKs are proprietary.
- **Decision:** `LICENSE` holds the verbatim GPL-3.0 text, so GitHub detects it. `COPYING.EXCEPTION` grants permission to link with the DeckLink SDK/Desktop Video and the NDI SDK/runtime. We do not redistribute the Desktop Video driver or the NDI runtime.
- **Consequences:**
  - Users install Desktop Video and the NDI runtime themselves; the app detects them and shows install hints.
  - NDI trademark attribution goes in the About box.
  - Contributions are accepted under GPL-3.0 with the same exception.

## ADR-007: Branch, versioning and release flow
- **Date:** 2026-12-12 · **Status:** Accepted
- **Decision:**
  - The branches are `dev` → `test` → `main`, and PRs go only in that direction.
  - Commit messages follow conventional commits.
  - A push to `test` builds a GitHub pre-release `vX.Y.Z-rc.N`.
  - A push to `main` builds the release `vX.Y.Z`.
  - The version is computed from the last stable tag and the commits since (`cargo xtask release-version`, ADR-015), and injected at build time; no version-bump commits are made.
  - After a release, `main` is merged back into `dev` (ADR-015).
  - Details are in `RELEASING.md`.

## ADR-008: CI runs on GitHub-hosted runners (not the home Linux server)
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** Samuel offered an always-on home Linux server as a self-hosted runner.
- **Decision:** Use GitHub-hosted `macos-26` (or `macos-latest`) and `ubuntu-latest` runners.
- **Why:**
  1. The macOS app (objc2, Metal, AVFoundation, codesign) cannot realistically be built on Linux, and the macOS SDK licence restricts it to Apple hardware.
  2. On a **public** repo, GitHub advises against self-hosted runners, because PRs from forks can run arbitrary code on your machine.
  3. Public repos get free, unlimited GitHub-hosted minutes, including macOS.
- **Consequences:** Nothing to maintain at home. The server could still be used later for things that don't run untrusted code.

## ADR-009: Storage is a `.probs` project file plus a local SQLite library, and media is never copied
- **Date:** 2026-12-12 · **Status:** Accepted
- **Decision:**
  - Screens, scenes, sources, timers and messages go in a JSON `.probs` file with a schema version. It can be saved anywhere, e.g. Dropbox.
  - Songs and Bibles go in a local SQLite library in `~/Library/Application Support/ProBS/` (as built: `Songs.sqlite`, ADR-018).
  - Media is referenced by path and watched live. There is never a private cache of the media itself; GPU textures are only the decoded *current* state.
  - The device mapping (screen → physical output) is stored per machine in settings, not in the project.

## ADR-010: Builds are arm64 only, with a minimum of macOS 26
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** The church Mac is an Apple Silicon Mac mini, and the dev machine is an M1 Pro.
- **Decision:** Build only `aarch64-apple-darwin` with `LSMinimumSystemVersion 26.0`. Universal builds are not planned.

## ADR-011: A screen can have several outputs
- **Date:** 2026-12-12 · **Status:** Accepted (to confirm with Samuel at the mockup review)
- **Context:** Real setups send one canvas to several places: left and right projectors showing the same image, or a livestream feed going to both DeckLink SDI and NDI.
- **Decision:** `Screen.outputs: Vec<OutputBinding>` (Display, DeckLink or NDI, each with an engaged flag). An empty list means a placeholder. This replaces the single `target` and `mirror_of`. The bindings are stored per Mac (ADR-009).
- **Consequences:** The render thread presents or reads back each canvas once and fans it out to all of that screen's sinks. Outputs with different frame rates on the same screen are not allowed; the screen's fps rules.

## ADR-012: Pin the Rust toolchain to an exact version
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** CI runs `cargo clippy -- -D warnings` on Linux and macOS. With a floating `stable`, a new Rust release can add lints that fail CI without any change to the code, and the dev Mac and CI could briefly use different compilers.
- **Decision:** `rust-toolchain.toml` pins `channel = "1.100.1"` (minimal profile plus rustfmt, clippy and the aarch64-apple-darwin target). Bumping the version is a deliberate `chore:` commit (see DEV_SETUP.md §3).
- **Consequences:** Builds are reproducible across machines. Rust updates take a manual bump, roughly every few releases or when a dependency needs a newer version. Edition 2024 needs at least 1.85, which the pin satisfies.

## ADR-013: Workspace conventions: shared lints, and dependencies declared when first used
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** The workspace has 13 crates plus `xtask`, and CI fails on any warning. Cargo 1.100 warns about dependencies a crate declares but never uses, and about unused `[workspace.dependencies]` entries.
- **Decision:**
  - All dependency versions live once in the root `[workspace.dependencies]`. A dependency, internal or third-party, is added in the task that first uses it, not up front. ARCHITECTURE §3 keeps the intended crate graph.
  - Shared `[workspace.lints]`: `unsafe_code` is denied except in the FFI and platform crates, every unsafe block needs a `SAFETY` comment, and `unwrap`, `dbg!`, `todo!` and `unimplemented!` are flagged. Tests may unwrap.
  - The binary is named `ProBS`, so `cargo xtask bundle` copies it to `Contents/MacOS/ProBS` unchanged. Run it with `cargo run -p probs-app`.
  - Dependencies build optimised in debug builds.
- **Consequences:** The manifests always show the real graph, and adding a crate edge is a visible, reviewed change. A panic on a real-time thread has to be a deliberate `expect`. Full lint list: ARCHITECTURE §3.

## ADR-014: App shell: native menu bar, always-dark theme, and the egui dependency set
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** M0-03 builds the first window. Pro Mac apps have a native menu bar, and ProBS later needs control over quitting (never quit or update while outputs are live).
- **Decision:**
  - **Native menu bar** through `muda` (NSMenu now, Windows later), installed at `StartCause::Init` after winit's own default menu is switched off. App menu: About ProBS, Check for Updates…, Services, Hide/Hide Others/Show All, Quit ProBS (⌘Q). Window menu: Minimize, Zoom, Full Screen, Bring All to Front. Help menu: ProBS on GitHub.
  - **Quit is our own item**, not AppKit's `terminate:`, so it goes through the event loop and can later be blocked or confirmed while outputs are engaged. (The Dock's Quit still calls `terminate:` directly; handle that when the live guard is built.)
  - **No Edit menu yet:** AppKit would take ⌘C/⌘V/⌘Z as menu shortcuts before egui sees them. Undo/redo arrive with the engine (M1).
  - **About and Check for Updates are egui dialogs**, not AppKit panels, because M0-14 adds licence notices and M0-13 the updater to them.
  - **Always dark,** whatever the macOS appearance. Colours come from the mockups (`theme.rs`), and a test keeps text contrast at WCAG AAA (primary) and AA (secondary).
  - **One dependency set:** egui-wgpu 0.38 is built against wgpu 30.0.2 and winit 0.30.13, so those five crates are pinned and bumped together.
  - **Fonts:** ship the mockup fonts, Inter for the UI and JetBrains Mono for numbers and timecodes. Samuel decided this on 2026-12-12; both are SIL OFL 1.1 and are bundled with their licence texts in `crates/probs-app/assets/fonts/` (`fonts.rs`). We use static TTFs (Inter 4.1 Regular and SemiBold) and the **NL** cut of JetBrains Mono 2.304, because egui 0.38 shapes text and would otherwise draw ligatures such as `->`. egui's built-in fonts (`default_fonts`, opt-in since egui 0.38) stay as fallbacks for symbols.
- **Consequences:** The app feels like a Mac app. The UI gets a missing-glyph check in tests (`MissingGlyphPolicy::Panic`), so a character the font lacks fails CI instead of showing as a box.

## ADR-015: Release pipeline as built: xtask versioning, one release workflow, Ed25519 updates
- **Date:** 2026-12-12 · **Status:** Accepted (refines ADR-004 and ADR-008)
- **Context:** M0 built the pipeline that RELEASING.md designed. A few details changed once the pieces met: the tools on the runners, the protected branches, and the crates' own defaults.
- **Decision:**
  - **Versions and release notes come from `cargo xtask`** (`release-version`, `release-notes`), not git-cliff. The rules are small (base = newest stable tag, bump from Conventional Commits, next free `-rc.N`), unit-tested in Rust, and need no extra tool on the runner. The notes use only `### Section` headings and `- ` bullets, because the update dialog renders that format.
  - **One `release.yml`** for both `test` (pre-release) and `main` (release) instead of `release-rc.yml` plus `release.yml`: the steps are the same apart from the channel.
  - **Back-merge `main` → `dev` only.** A workflow cannot push to the protected `test`, a PR opened with the workflow token would not trigger the required checks, and pr-guard only allows `dev` → `test`. `test` catches up with the next `dev` → `test` PR anyway.
  - **Signing secrets are made by `cargo xtask setup-signing`**, so the passwords never appear in a terminal or chat: random passwords go straight to `gh secret set` and to a backup folder for the password manager (Samuel chose this on 2026-12-12).
  - **The minisign key is Ed25519** (`minisign` 0.11 defaults to a newer post-quantum algorithm that `minisign-verify` and the minisign CLI do not read). The signature's trusted comment carries `file:` and `version:`, and the updater checks the file name, so an old signed zip cannot be served as a new one.
  - **The updater uses `ureq`** (blocking, rustls, certificates checked by macOS through `rustls-platform-verifier`), not `reqwest`: it runs on its own thread and needs no async runtime.
  - **Updates must keep the certificate.** The updater checks that the new app satisfies the running app's designated requirement before installing, so a release signed with another certificate cannot silently reset the macOS permissions.
  - **Third-party notices** come from `cargo xtask notices` (cargo-about 0.9.3, pinned in CI), and CI fails when the committed file is stale. Only GPL-compatible licences are accepted (`about.toml`).
- **Consequences:** The runners only need Rust and the Xcode command-line tools. Losing the signing backup means installed copies can no longer update in place, so the backup lives in the password manager.

## ADR-016: File operations are not commands; unsaved changes always survive quitting
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** Every change goes through `Command` so the API can do it too (ADR-002). But `project.open` or `project.save` with a path would let anyone on the network read or overwrite files on the Mac through the API. Separately, a live operator must never lose work to a crash, and a "Save changes?" prompt at the wrong moment of a service is a risk of its own.
- **Decision:**
  - New, Open, Save and Save As are `FileOp`s that only the app sends to the engine (`EngineHandle::file`). They are not part of the API. A path-less `project.save` command can be added later if Companion needs it.
  - Quitting never asks. Unsaved changes go to the recovery file (also written every 5 s while edited), and the next launch restores them with a notice. New and Open do ask (Save, Don't Save, Cancel), because they replace the project on purpose.
  - Undo history keeps whole `Project` copies (200 deep). Repeated edits of the same thing within one second (drags) merge into one step.
- **Consequences:** Simple and safe for v1 project sizes; if projects grow large, undo can move to diffs without changing the commands.

## ADR-017: Display outputs are windows above the menu bar, and every launch starts with outputs off
- **Date:** 2026-12-12 · **Status:** Accepted (the launch behaviour is provisional until Samuel confirms it)
- **Context:** M2-07/M2-15. macOS native fullscreen moves a window to its own Space with an animation, and with "Displays have separate Spaces" every display has a menu bar. An output that comes back by itself after a crash or restart could surprise the operator (or cover the control window on a one-display Mac).
- **Decision:**
  - An output is a borderless window covering its display at `NSStatusWindowLevel`, joining all Spaces, outside the window cycle, with the cursor hidden. Focus goes back to the control window.
  - The bindings are per Mac (`outputs.json`, ADR-009/011); being engaged is live state, so **every launch starts with all outputs off**. Engage All Outputs (⌘1) puts them back on air in one step; Disengage All Outputs (⌘.) is also the escape when an output covers the controls.
- **Consequences:** No Space switching or animations, and the operator decides when outputs go live. If the church prefers outputs to come back automatically after a restart, `live.engaged` can be persisted next to the bindings.

## ADR-018: Songs live in a per-Mac SQLite library; ProPresenter files are read with a hand-written protobuf reader
- **Date:** 2026-12-12 · **Status:** Accepted
- **Context:** M4. Songs are used across services and projects, and the church has about 800 ProPresenter 7 songs. A project file should stay small and describe the screens and scenes, not hold the song collection. ProPresenter's `.pro` format is protobuf without a published schema; the community `.proto` files have unclear licences and would add a code generator (`prost-build` needs `protoc`) to the build.
- **Decision:**
  - The song library is `Songs.sqlite` in Application Support (rusqlite with bundled SQLite and FTS5), behind the `SongLibrary` trait in `probs-core`. Song changes are commands (`song.*`) so the API can manage songs, but they are not part of undo.
  - `.pro` files are read by a ~150-line protobuf wire reader that knows only the fields ProBS uses (names, groups, colours, slide RTF, arrangements, CCLI). Unknown fields are skipped, so new ProPresenter versions keep working as long as these fields stay.
  - Importing copies the song text into the library (the files are not watched): a song is data the operator edits in ProBS, unlike media, which stays referenced (ADR-009).
- **Consequences:** No build-time code generation and no third-party schema. Songs are per Mac, like ProPresenter's library; sharing a library between Macs (e.g. via Dropbox) or exporting/importing in bulk can come later. Exports use OpenLyrics.

## ADR-019: Public-domain Bibles ship inside the app as TSV and are installed into a per-Mac SQLite library
- **Date:** 2026-12-13 · **Status:** Accepted
- **Context:** M5. The church reads from the HSV, which is licensed and cannot ship with ProBS; it also uses English (KJV/WEB). ProPresenter's downloaded Bibles cannot be imported. Public-domain texts can ship, but they come in different formats (Zefania XML, USFM) with markup, notes and differences in book naming, and parsing them at every launch would be slow and fragile.
- **Decision:**
  - The Statenvertaling (open-bibles Zefania file), the KJV and the WEB (eBible.org USFM) are converted once with ProBS's own importers into a plain TSV format (`#probs-bible` header with abbreviation, name, language, rights and version; then `book, chapter, verse, text`). The files and their sources, checksums and licences are in `crates/probs-bible/bibles/`.
  - The TSVs are compiled into the binary and installed into `Bibles.sqlite` at launch when missing or older (about 0.5 s, once). Translations the church imports (Zefania, OSIS, USFM) go into the same library.
  - Book names in Dutch and English come from ProBS's own table, not from the files, so references read the same in every translation ("Johannes 3:16", "Psalm 23").
  - The Bible library is per Mac, like the song library (ADR-018). Presenting is live state and goes through `bible.*` commands.
- **Consequences:** The app is about 13 MB larger (the DMG compresses it). Regenerating a bundled file means raising its `version` so installed copies update. The HSV can be used as soon as the church has a file it may use (REQUIREMENTS §4); it is then imported per Mac.


## ADR-020: Samuel's Mac runs the macOS jobs when it is online
- **Date:** 2026-12-14 · **Status:** Accepted
- **Context:** GitHub's macOS arm64 runners are often queued for a long time ("capacity constraints"); a PR or release could wait 15–45 minutes for a Mac, and one job was cancelled unstarted. Samuel's MacBook is on most of the time while he works on ProBS.
- **Decision (Samuel's answers, 2026-12-14):**
  - Samuel's Mac is a **self-hosted runner** (label `probs-mac`) for this repository, installed by `.github/runner/setup.sh` as a login service (LaunchAgent) in `~/actions-runner`: it takes jobs while he is logged in.
  - **Routing is automatic:** a small Linux job (`pick-mac.yml`) asks GitHub whether the runner is online and sends the job there, else to `macos-26`. It needs the secret `RUNNER_STATUS_TOKEN` (fine-grained token, Administration read on this repository only); without it, or when the call fails, jobs go to GitHub. The repository variable `MAC_RUNNER` forces `github` or `mine`.
  - **CI and releases** both use it (the release signs with the repository's secrets in a temporary keychain that is deleted after the job).
  - **Safety for a public repository:** a fork's pull request is always routed to GitHub, the runner's job-start hook (`~/actions-runner/hooks/job-started.sh`, outside the checkout) refuses every job that is not a push or a same-repository pull request of `Samuel-FC/ProBS`, and workflow runs of outside contributors need approval (repository setting).
  - **Samuel's home stays his:** on his Mac no cache is uploaded (no `rust-cache`, no npm cache), the signing keychain is never added to his keychain search list, and trunk is not installed over his own (the job checks for 0.22.2).
- **Consequences:** Mac jobs take minutes instead of waiting for capacity, and `target/` stays between jobs, so builds are incremental. A job uses most CPU cores while it runs. If the Mac sleeps or logs out mid-job, the job fails and needs a re-run; the next jobs go to GitHub. Job logs (public) show the runner's name and paths in Samuel's home folder. The status token expires and must be renewed (the route then warns and falls back to GitHub).

## ADR-021: NDI is loaded from the installed runtime through hand-written bindings; live inputs run while placed
- **Date:** 2026-12-14 · **Status:** Accepted
- **Context:** M7 adds cameras, screen capture and NDI in and out (rc 1 of M7; DeckLink follows on the church Mac mini). NDI's SDK may not be redistributed freely, and ProBS must start and run on a Mac without NDI. The SDK ships an MIT-licensed set of C headers and a runtime library that its installer puts in a standard place.
- **Decision:**
  - **Runtime (Samuel's answer):** ProBS opens `libndi.dylib` from `$NDI_RUNTIME_DIR_V6`, then `/usr/local/lib`, where the NDI Runtime installer puts it. It never borrows the copy inside another app. When it is missing, the UI says "NDI Runtime not installed" with a link to ndi.link/NDIRedistV6Apple, and it looks again, so installing it while ProBS runs is enough.
  - **Bindings:** `probs-ndi-sys` declares the few structs and calls ProBS uses, written by hand from the SDK headers (layout checked by a test), and looks each function up by name with `libloading`. No headers are vendored and no function-table layout has to match. The NDI notice and trademark line are in the third-party licences and the About box.
  - **NDI out:** the render thread reads the program back after each frame it draws (a *tap*, `RenderMessage::Tap`, at most three read-backs in flight, never waiting); a thread per output hands the newest picture to NDI as RGBX (opaque), paced by NDI's clock at the screen's rate, and repeats the last picture while nothing changes.
  - **Inputs run while placed:** a camera, screen capture or NDI input runs while its element is placed in any scene, so it is ready when the scene is taken; its pictures reach the render thread only while its scene is on a program, in a preview, fading out or in the canvas editor, so an unseen camera does not redraw every screen. Failed or lost inputs are tried again every 2 s.
  - **Objective-C exceptions** from AVFoundation (a format a device refuses) are caught (`objc2`'s `exception` feature) and shown as the input's error, so a camera cannot take ProBS down.
- **Consequences:** NDI pictures cross the CPU (read back, copied, converted by NDI). On an M1 Pro a debug build runs a camera, a screen capture and NDI out and in at about 80 % of one core, most of it NDI's own work. GPU conversion to UYVY (planned for DeckLink, M7-02) can halve that later. Sound over NDI came with M7-08 (ADR-023).

## ADR-022: Themes are resolved when drawn, one theme is on air, and scene actions run on the program change
- **Date:** 2026-12-14 · **Status:** Accepted
- **Context:** FB-20. The church shows the same scenes with other backgrounds for a series or a season ("Sermon", "Easter"). Copying scenes per theme would multiply the scene list and every later edit. Samuel also wants a scene to switch the theme (and start a timer) when it goes on air.
- **Decision (Samuel's answers, 2026-12-14):**
  - **A theme is a set of files, not a set of scenes:** an image, video or slideshow element can have a file per theme; elements without one keep their own file. A screen's override of the element still wins.
  - **One theme on air** for every screen (`LiveState.theme`), switched from the toolbar ("Theme: Sermon ▾"), the Themes tab, the remote and Companion. "Default" is built in and cannot be renamed or deleted.
  - **Resolved when drawn, never copied:** paths are swapped at draw and load time (`Source::kind_in`), every theme's files are preloaded, and video players and textures are keyed per theme. Files stay referenced by path and watched (golden rule).
  - **A switch crossfades** with each screen's own transition, from the old theme's picture to the new one.
  - **Scene actions** (Set theme; Timer start, stop, reset, set) run when a command really changes a program to the scene: the click in Direct mode, the Transition in Studio mode; once per command across linked screens. Preview shows a cued scene in the theme it will set.
- **Consequences:** A theme with large videos costs a decoder per theme only while shown (preloading is for images and slideshow folders). The project file stays small and portable; old projects load unchanged (every new field has a default). Removing a theme cannot leave dangling references, because `theme.delete` removes its files and actions.

## ADR-023: Sound goes to one bus per consumer; live inputs play through a jitter buffer
- **Date:** 2026-12-14 · **Status:** Accepted
- **Context:** M7-08. A screen's sound must reach several consumers at once: sound devices (CoreAudio, each on its own clock), NDI outputs (paced by the pictures), later DeckLink (its own clock). Live inputs (cameras' sound inputs, NDI sources, screen captures) deliver sound on their own clocks, not from a file that can be read ahead. The realtime callbacks must never wait or allocate.
- **Decision (with Samuel's answers, 2026-12-14):**
  - Each consumer has its own `Bus`; a sound source pushes into one lock-free queue per bus. No shared mixer thread: each consumer mixes its queues when it needs sound, on its own clock.
  - NDI outputs always carry their screen's sound after its fader and mute, one frame's worth per picture.
  - Live inputs push through a `LiveVoice`: a bus starts playing it once 40 ms is queued and drops what would go beyond 160 ms, so clock drift costs a small click now and then instead of growing delay. Sound is resampled linearly to 48 kHz stereo, which is plenty for cameras and streams.
  - "Play its sound" is off by default. A camera uses the Mac sound input with its name unless another is chosen.
  - Meters measure each bus after the gain, so they show what leaves ProBS; the UI shows the loudest of a screen's buses.
- **Consequences:** Adding DeckLink embedding (M7-02) is one more bus per port, pulled by its scheduled playback. A full mixer later can sit between the sources and the buses without changing the consumers. A source on two consumers is decoded once but queued twice (a few kilobytes). A screen without sound outputs shows no meter, because nothing measures its sound.

## ADR-024: DeckLink through hand-written Rust bindings to Desktop Video 14's interfaces
- **Date:** 2026-12-15 · **Status:** Accepted (replaces the C++ shim planned in ARCHITECTURE §2)
- **Context:** M7-01 to M7-03 and FB-22. The DeckLink API is a set of COM-style C++ interfaces. A C++ shim would need the SDK headers at build time, but the SDK may not be committed, and CI and the release runner would each need it installed. The church Mac mini runs Desktop Video 14, while the current SDK (16.6) declares interfaces that changed after 14: a build against them fails on 14 (FB-22). There is no DeckLink card or driver on the development Mac.
- **Decision:**
  - Bind the interfaces by hand in Rust (`probs-decklink-sys/src/raw.rs`): one `#[repr(C)]` vtable struct per interface, with unused methods kept as reserved slots. Slots, interface IDs and constants were read off by compiling the headers on arm64 macOS (IUnknown first, then each class's methods, then its virtual destructor's two slots). ProBS's own callbacks are Rust objects with such a vtable and an atomic reference count.
  - Use the versions Desktop Video 14 has: `CreateDeckLinkIteratorInstance_0004`, `IDeckLinkOutput_v14_2_1`, `IDeckLinkInput_v14_2_1`, the `_v14_2_1` frames and callbacks, `IDeckLinkProfileAttributes_v15_3_1` (falling back to the current one). Newer drivers keep answering to them, so one build serves 14 to 16.
  - Load `DeckLinkAPI.framework` with `libloading`, like NDI (ADR-021): ProBS runs without Desktop Video, and says when it is missing or older than 14.
  - The SDK headers' licence notice, which their derivative works must carry, is `crates/probs-decklink-sys/SDK-NOTICE.txt`.
  - Before the church test, check the bindings against a stand-in driver compiled from the SDK headers on the development Mac (kept out of the repo), which checks every call it gets and calls the Rust callbacks as C++ does.
- **Consequences:** No SDK, C++ compiler or Xcode is needed to build, and CI is unchanged. A binding mistake is a crash, not a compile error, so each slot is checked against the headers and the stand-in, and the ignored driver tests can run on a Mac with a card. Newer API features (the v15+ video buffers, HDR metadata) are out of reach until the minimum Desktop Video version is raised.
- **Amended (FB-65, 2026-12-27):** connectors come from the driver's notifications (`IDeckLinkDiscovery`, `CreateDeckLinkDiscoveryInstance_0003`) instead of `CreateDeckLinkIteratorInstance_0004`, and are opened once and never released. Listing them with the iterator every 2 s opened and closed all four connectors each time; on the church Mac mini (Desktop Video 14.5) that very likely caused four crashes in the middle of a service.

## ADR-025: Livestreams through an own RTMP(S) publisher and the Mac's hardware encoders; the key in the Keychain
- **Date:** 2026-12-16 · **Status:** Accepted
- **Context:** L-03: the church streams the service to YouTube. Samuel chose a Stream output with its own Start and Stop (REQUIREMENTS 2026-12-16). Options were ffmpeg (a large LGPL/GPL binary to bundle and sign, with a codec licence question), GStreamer (larger still), or the Mac's own encoders with a small RTMP client.
- **Decision:**
  - Encode on the Mac: H.264 through VideoToolbox (hardware, High profile, no B-frames, a keyframe at least every 2 s, the average and a 1.5× peak bitrate, BT.709) and AAC-LC through AudioToolbox (48 kHz stereo), in `probs-platform-macos::encode`.
  - Publish with `probs-stream`, an RTMP client in plain Rust: handshake, chunking, AMF0 commands, FLV tags; RTMPS through rustls with the Mac's trust store (`rustls-platform-verifier`). A `Session` reconnects by itself (1 s up to 10 s), and after a connect or a drop waits for a keyframe with its SPS and PPS; each connection's timestamps start at that keyframe.
  - A stream is an output (`OutputTarget::Stream`) that runs from `stream.start` to `stream.stop`, apart from engaging: turning the projectors off never ends the stream. A running stream counts as on air, so no update installs.
  - *Amended 2026-12-16 (Samuel's feedback):* the screen's on-air dot in the UI sends `stream.start` with `output.engage`, and turning it off while streaming asks first, then sends `stream.stop` with `output.disengage`. The commands themselves are unchanged: `output.engage` / `output.disengage` (the API, Companion, ⌘.) still leave streams alone.
  - The stream key lives in the Keychain (service "ProBS stream key", the output's id), written by the UI only: never in `outputs.json`, a command, the API or a log.
- **Consequences:** Nothing to bundle, no codec licence question, and the encoder costs little CPU on Apple Silicon. Only RTMP(S) for now (no SRT or HLS), one bitrate per stream, H.264 only. The RTMP client is ours to maintain; it is tested against a fake server in its tests and against ffmpeg as a real RTMP server (`stream_out::tests`).

## ADR-026: Project paths stay absolute; files record the saving Mac's media folder
- **Date:** 2026-12-16 · **Status:** Accepted
- **Context:** FB-42: Samuel builds a service at home (his Dropbox under `/Users/samuel/Dropbox`) and plays it at church (the church Mac's Dropbox elsewhere). He chose both a media folder per Mac and a replace dialog (REQUIREMENTS 2026-12-16).
- **Decision:**
  - The model keeps absolute paths everywhere (the renderer, the media thread and the watchers need them). A saved file also records the saving Mac's media folder (`media_folder`), instead of storing paths relative to it: the file stays readable by older versions, and a Mac without a media folder still opens it as saved.
  - Opening on a Mac with another media folder replaces that prefix by this Mac's, by whole path components.
  - One command, `project.replace_paths`, does every bulk change (also from the API), in one undo step. The Missing files dialog widens a located folder to the part that differs, but only moves files it then finds, so a guess never breaks a path that works.
- **Consequences:** Media is still never copied. Paths outside the media folder (a file on a desktop) need Locate… or Replace File Paths…. Missing files are looked for once, when a project opens, on the UI thread (`Path::exists` per file).

## ADR-027: The MCP server is Streamable HTTP on the API's port, a tool per Command
- **Date:** 2026-12-16 · **Status:** Accepted (Claude, while Samuel was away; L-01)
- **Context:** L-01 asks for an MCP server with tools generated from the Command schema. ProBS is a GUI app that already runs an HTTP API on the LAN with an optional token; an AI assistant may run on the same Mac or another one.
- **Decision:**
  - Serve MCP with the official Rust SDK (rmcp) over **Streamable HTTP at `/mcp`** on the API's port, behind the API's bearer token. No stdio transport: an app with a window is not started by the assistant, and HTTP works from other Macs too.
  - **Stateless** (no sessions) with JSON responses: every call stands alone, like the REST API, and nothing is kept per client.
  - **One tool per `Command` variant**, generated at start from the JSON Schema (so a new command is a new tool with no extra code), plus `get_status`. The state is two resources (`probs://status`, `probs://state`).
- **Consequences:** About 127 tools: clients that load every tool up front spend context on them; Claude's clients defer large tool sets. Commands run live in the room, so the server's instructions tell the assistant to take scenes only when asked. The Host header check is off (as for the rest of the API); the token is the guard on shared networks.

## ADR-028: Every slide is a mini scene; images become slides, and the engine keeps followed folders in step
- **Date:** 2026-12-16 · **Status:** Accepted (Samuel chose "Keep following" and "Mini scene with the image"; inbox card "Slideshow bugs & fixes")
- **Context:** FB-10 kept folder and images slides as one slide that stepped through its images, so they couldn't be edited and didn't show as tiles. Samuel wants every image to be its own slide, every slide editable like a scene, and a folder to keep adding its new images.
- **Decision:**
  - A slide is always designed (`SlideContent::Designed`). An image becomes a slide with one layer: a slide-only Image element (`Source.slide_only`, `fit = "contain"`), filling the slide. `Slide.image` remembers its file and whether it came from a followed folder.
  - `SlideContent::Folder` and `Images` stay in the command and file formats only as input: `slideshow::settle` (run at the end of every `apply` and in `Project::tidy`) turns picked images into a slide each and a folder into a `FollowedFolder { folder, known, after }`.
  - The media side lists followed folders and sends what each holds with `slideshow.folder_sync` (a live command: no undo step, the project isn't marked edited). The engine adds slides for names it doesn't know yet and removes the slides of names that went, unless layers were added to them. `known` makes it heal after an undo and keeps slides deleted by hand from coming back. A folder that isn't there is never synced, so a missing Dropbox can't empty a slideshow.
  - Slide-only images stay out of the library, the + menu and name lookups (`resolve_source` finds them by id only); `drop_unused_slide_images` removes them with their last slide. The renderer loads them only for the slides around the one shown, the tiles and the slide being edited, and holds the last whole slide up to 2 s while the next one's images load.
- **Consequences:** A folder of 300 photos is 300 slides and 300 small elements in the project file. Per-slide time and transition apply per image. A slide's image element can be restyled like any element, but it isn't shared with other slideshows. `slideshow.facts` no longer counts folder images.

## ADR-029: Voordienst and Vertaling fill the playlists through `playlist.import`; their keys live in the Keychain
- **Date:** 2026-12-16 · **Status:** Accepted (Samuel's answers on inbox card FB-49)
- **Context:** Samuel plans services in his own apps: Voordienst holds the song setlists, and Vertaling reads each sermon and lists its Bible references. Both have a read-only HTTP API behind a bearer token. He wants a button next to each playlist that fetches them.
- **Decision:**
  - The app (`probs-app::integrations`) calls the APIs with `ureq` on a thread per call (`Job`), never on the UI thread. Vertaling answers 202 while it reads a sermon; ProBS asks again after `Retry-After` for up to 3 minutes, and stops when the window closes.
  - The **addresses** are this Mac's settings (`settings.json`, prefilled, editable for test servers). The **keys** go into the Keychain (service "ProBS integration token", accounts `voordienst` and `vertaling`), like stream keys, so they are never in a file or the API.
  - What comes back becomes a playlist only through one new command, **`playlist.import`** (list, items, replace): one undo step, all or nothing, and reachable from the API, MCP and Companion like every command. The window resolves songs to ids before sending, so the command stays strict.
  - Songs are matched to this Mac's library by title, then by Voordienst's original title, with case, accents, punctuation and spacing ignored. Failing that, the closest title is taken if it is at least 0.6 alike (the best of edit-distance similarity, Dice on words, and 0.9 when one title holds the other) and shown in amber; anything less is listed and skipped. The operator can pick any song by hand, or none (Samuel, after testing rc.12). References become language-neutral specs ("LUK 15:11-15:20") and are read in the translation in use, like + Passage.
  - The import windows ask the apps only when opened. Nothing is fetched in the background, and nothing syncs later.
- **Consequences:** The integration needs the network only while a window is open; a service runs fine offline once the playlists are filled. Voordienst's ProPresenter UUIDs aren't used, because ProBS songs don't keep them. An HTTP API in the core is avoided: `probs-core` still has no network or OS code.

## ADR-030: The overhauled UI uses macOS's own font, icons and accent colour at runtime
- **Date:** 2026-12-17 · **Status:** Accepted (Samuel's answers on FB-53, the major UI overhaul)
- **Context:** Samuel wants ProBS to look and feel like a Mac app (macOS dark controls, clean icons, less text), closer to ProPresenter's layout. ADR-014 bundled Inter and JetBrains Mono to match the first mockups, and the few icons are painted by hand (FB-23).
- **Decision:**
  - **Font:** SF Pro for the UI and SF Mono for numbers and timecodes, loaded from macOS at runtime (`/System/Library/Fonts`), never bundled or redistributed. Inter and JetBrains Mono stay bundled as the fallback (and for Windows later). Supersedes the UI part of ADR-014.
  - **Icons:** SF Symbols, drawn by AppKit at runtime (`NSImage(systemSymbolName:)` rendered to a bitmap in `probs-platform-macos`, cached as egui textures per symbol, size and colour), behind an icon trait so Windows can bring a lookalike set. Nothing is bundled, which keeps them within Apple's terms for use in apps on Apple platforms.
  - **Accent:** the Mac's accent colour (`NSColor.controlAccentColor`), read at start and on change; Live red and Preview green stay fixed. **Dark only.**
  - **Widgets:** one shared set of macOS-style widgets (filled rounded buttons, segmented pills, pop-up buttons, sliders with a filled track, number fields with right-aligned digits) used everywhere, so the look stays consistent.
- **Consequences:** The app's look depends on the macOS version it runs on (fine: macOS 26+). The offscreen UI test still renders on CI (Linux has no SF fonts or symbols: it falls back to Inter and the painted icons). A Windows build will need its own icon set and font choice.

## ADR-031: The app is renamed Phos; the bundle ID and the signing certificate stay
- **Date:** 2026-12-18 · **Status:** Accepted (Samuel's answers on FB-59)
- **Context:** Samuel renamed the app from ProBS to **Phos** (Greek for light), with a new logo. v1.0.0 is installed at church. Its updater pins the repository, the zip name `ProBS-<v>-macos-arm64.zip`, a zip holding exactly `ProBS.app`, the `ProBSVersion` key, the bundle ID and the signing certificate, so it can't take a Phos update. macOS ties permissions (Screen Recording, camera, microphone, local network) and Keychain access to the bundle ID and the certificate.
- **Decision:**
  - **Phos everywhere** a person or another program sees the name: the app (`Phos.app`, menus, windows, About, the DMG and zip names, `PhosVersion`), the crates (`phos-*`), environment variables (`PHOS_*`), Bonjour (`_phos._tcp`), MCP (`phos://`), the web remote, the API docs and the Companion module (id `phos`, with `legacyIds: ["probs"]` so Companion moves existing connections over). The GitHub repository becomes `Samuel-FC/Phos` and the Trello board Phos.
  - **Unchanged:** the bundle ID `io.github.samuel-fc.probs`, the certificate "ProBS Self-Signed Code Signing" (renaming it would make a new certificate and break the update chain), the update signing key, and the self-hosted runner's label `probs-mac`. None of these is shown to users.
  - **Carried over on first launch:** `~/Library/Application Support/ProBS` is copied to `…/Phos` when Phos has no folder yet (settings, Songs and Bibles libraries, outputs, workspace layout, recovery). NDI outputs without their own name keep going by "ProBS – <screen>" (`legacy_name`), so receivers at church still find them; new ones are "Phos – <screen>". Keychain secrets saved under "ProBS stream key" and "ProBS integration token" move to the Phos services when first read. The web remote and the API docs read their old saved token.
  - **Project files** are saved as **`.phos`**; `.probs` files still open, and saving one writes a `.phos` file next to it (the old file stays). Bible TSV files accept the old `#probs-bible` header.
  - **The logo:** the wordmark PHOS in Montserrat (SIL OFL) at weight 560, ivory on navy, with a two-tone gold beam shining from the centre of the O through a cut in the ring. The beam starts in a smooth round tip. The app icon is that O centred on a navy squircle, with the beam to the top-right corner (`packaging/icon/AppIcon.svg`). Its outline is Apple's continuous-corner rounded square of the icon grid (added 2026-12-19: macOS 26 framed the first icon, a superellipse, in grey at 1024 px). Sources, the wordmark files and the generator are in `Mockup/phos-logo/final/` (not in git).
  - **Version 2.0.0** (`feat!:`): the 1.0.0 updater ignores Phos releases (their zip has another name), so Phos is installed once by hand from the DMG; ProBS.app is deleted after that.
- **Consequences:** The first Phos install is manual on every Mac, and macOS asks for Open Anyway once more (a new app name). Permissions and Keychain access carry over because the bundle ID and the certificate are the same. ProBS's folder stays as a backup. Older docs entries keep the old name.
