# ProBS — Developer Setup (macOS)

How to set up a Mac to build ProBS. The steps were run on the dev MacBook (M1 Pro, macOS 27) on 2026-12-12 (card M0-01).

## Requirements
- An **Apple Silicon** Mac with **macOS 26 or later**. Builds are arm64 only (ADR-010).
- The **Xcode Command Line Tools**. The full Xcode is *not* needed; avoid tools that require it, such as `actool`.
- **Homebrew** (https://brew.sh).

## 1. Command Line Tools
```bash
xcode-select -p || xcode-select --install   # should print /Library/Developer/CommandLineTools
```
They provide `cc`/`clang` (the linker Rust uses), `git`, `codesign`, `hdiutil` and the macOS SDK.

## 2. Rust via rustup
Use the official **rustup** installer rather than Homebrew's `rust` formula: rustup handles the pinned toolchain in `rust-toolchain.toml`.

The quick way, which is the official one-liner:
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y \
  --default-toolchain stable --profile default -c rust-analyzer -c rust-src
```

The verified way, which is how the dev Mac was set up: download the binary, check its SHA-256, then run it.
```bash
d=$(mktemp -d); u=https://static.rust-lang.org/rustup/dist/aarch64-apple-darwin/rustup-init
curl --proto '=https' --tlsv1.2 -sSfL -o "$d/rustup-init" "$u"
curl --proto '=https' --tlsv1.2 -sSfL "$u.sha256" | awk '{print $1"  '"$d"'/rustup-init"}' | shasum -a 256 -c -
chmod +x "$d/rustup-init"
"$d/rustup-init" -y --default-toolchain stable --profile default -c rust-analyzer -c rust-src
```

What the installer changes:
- It installs into `~/.rustup` (toolchains) and `~/.cargo` (`cargo`, `rustc`, `rustup` and binaries installed with `cargo install`).
- It adds `. "$HOME/.cargo/env"` to `~/.zshenv`, `~/.profile` and `~/.bash_profile`, which puts `~/.cargo/bin` on `PATH`. Open a new terminal, or run `. "$HOME/.cargo/env"`, to pick it up.

## 3. The pinned project toolchain
`rust-toolchain.toml` in the repo root pins the exact Rust version, currently **1.100.1**, with `rustfmt` and `clippy` (ADR-012). The first `cargo`/`rustc` command run inside the repo installs that toolchain automatically. Outside the repo, your default `stable` toolchain is used.

```bash
cd ProBS
rustup show active-toolchain   # 1.100.1-aarch64-apple-darwin (overridden by .../rust-toolchain.toml)
```

**Editor support:** the VS Code rust-analyzer extension ships its own server, but it needs `rust-src` for the toolchain the project uses. Run this once inside the repo:
```bash
rustup component add rust-src rust-analyzer   # adds them to the pinned toolchain
```

**Bumping Rust:** change `channel` in `rust-toolchain.toml`, then run `cargo fmt --all`, `cargo clippy --workspace -- -D warnings` and the tests, fix new lints, and commit as `chore: bump Rust toolchain to X.Y.Z`. CI picks up the same file.

## 4. Dev tools
```bash
brew install cargo-nextest minisign cargo-about actionlint
```
| Tool | Used for |
|---|---|
| `cargo-nextest` | The test runner (`cargo nextest run --workspace`). It is faster and gives clearer output than `cargo test`, which still works. |
| `minisign` | Checking an updater zip by hand: `minisign -V -p packaging/update-signing.pub -m <zip>`. Releases are signed by `cargo xtask dist`; the **private** update key is never stored in the repo. |
| `cargo-about` | Regenerating the third-party licences after a dependency change: `cargo xtask notices` (CI runs `--check`). |
| `actionlint` | Linting `.github/workflows/*.yml` before pushing. |

Two more for the integrations (M6):
```bash
cargo install trunk --version 0.22.2 --locked   # builds the web remote (CI pins the same version)
brew install node                               # the Companion module (TypeScript); Node 22 or newer
```
`rust-toolchain.toml` lists the `wasm32-unknown-unknown` target, so rustup installs it with the pinned toolchain. trunk downloads the matching `wasm-bindgen` and `wasm-opt` on its first build.

Versions and release notes come from `cargo xtask release-version` and `release-notes`, so `git-cliff` is no longer needed (ADR-015).

These Homebrew packages come prebuilt and do **not** install Homebrew's `rust`, which would clash with rustup.

## 5. Verify
```bash
rustc --version          # rustc 1.100.1   (inside the repo)
cargo clippy --version   # clippy 0.1.100
cargo nextest --version  # cargo-nextest 0.9.152
minisign -v              # minisign 2.0.1
cargo about --version    # cargo-about 0.9.3
actionlint --version     # 1.7.12
```
The versions shown are the ones installed on 2026-12-12; newer versions are fine, except for the pinned Rust.

## 6. Everyday commands
They match `CLAUDE.md`.
```bash
cargo run -p probs-app                                # run the app (debug)
cargo nextest run --workspace                         # tests
cargo clippy --workspace --all-targets -- -D warnings # lints, as CI runs them
cargo fmt --all                                       # format
cargo xtask                                           # list the build tasks
cargo xtask remote                                    # build the web remote into web-remote/dist
cargo xtask bundle                                    # web remote, then build and sign target/dist/ProBS.app
cargo xtask dist --version 0.1.0-rc.1 --unsigned      # dmg, zip, SHA256SUMS (CI signs)
cargo xtask notices                                   # regenerate the third-party licences
cargo xtask icon                                      # re-render the app icon from its SVG
```
`cargo xtask` is an alias (`.cargo/config.toml`) for `cargo run --package xtask --`, so flags after `xtask` go to the task, not to cargo.

The first debug build compiles dependencies with optimisations (ARCHITECTURE §3, Profiles), so it is slower than later builds.

**Web remote:** run `cargo xtask remote` once before `cargo run`, and again after changing `web-remote/`; a debug app reads `web-remote/dist` from disk on every request, so reloading the page shows the new build without restarting ProBS. Without it, `/remote` says how to build it. Open it at `http://127.0.0.1:7070/remote/` (or the address in Settings → Remote control). **Companion module:** `cd integrations/companion-module-probs && npm ci && npm test`; see its README.

### Seeing the UI without a screen
A test renders the real UI offscreen on the GPU. Set `PROBS_UI_SNAPSHOT_DIR` to also save each state as an image (main window, About, Licences, Settings, every state of the update dialog, the update badge):
```bash
mkdir -p /tmp/probs-ui
PROBS_UI_SNAPSHOT_DIR=/tmp/probs-ui cargo test -p probs-app renders_the_ui -- --nocapture
cd /tmp/probs-ui && for f in *.bmp; do sips -s format png "$f" --out "${f%.bmp}.png"; done
```
This is how a Claude session checks the UI: a terminal cannot take screenshots without the Screen Recording permission. The native menu bar and window frame are not in these images; check those in the running app.

### Checking the app from a Linux cloud session (no Mac attached)
`probs-app` only builds on macOS. A cloud Claude session can still type-check it, run clippy and render the UI snapshots on a software Vulkan driver, with a throwaway copy that is never committed:
1. `apt-get install -y libgtk-3-dev libxdo-dev mesa-vulkan-drivers libvulkan1`.
2. Copy the repo without `target/` and `.git/` to a scratch folder. In the copy: add `features = ["gtk3"]` to `rfd` in the root `Cargo.toml`; add stub `audio`, `displays`, `image` (returns a solid picture) and `video` modules under `#[cfg(not(target_os = "macos"))]` to `probs-platform-macos`, plus a non-macOS dependency on `probs-media` and `raw-window-handle`; and replace `MonitorHandleExtMacOS::native_id` in `outputs.rs` with a stub.
3. In the copy, run `CARGO_TARGET_DIR=<repo>/target cargo test -p probs-app` (with `PROBS_UI_SNAPSHOT_DIR` for images) and `cargo clippy -p probs-app --all-targets -- -D warnings`.
CI's macOS job remains the real check.

### Running a second copy next to an installed ProBS
An installed ProBS holds the API port 7070, and both would share `~/Library/Application Support/ProBS`. A dev copy can use its own port and a throwaway home folder (settings, recovery, `outputs.json` and logs all go there):
```bash
mkdir -p /tmp/probs-home
HOME=/tmp/probs-home PROBS_API_BIND=127.0.0.1:7071 cargo run -p probs-app
curl -s -X POST 127.0.0.1:7071/api/v1/command -H 'content-type: application/json' \
  -d '{"type":"output.disengage"}'   # e.g. take outputs off air from a script
```

## 7. Tools added later (install them when their milestone starts)
| When | What | Why |
|---|---|---|
| M0-07 | Self-signed signing certificate | One-time setup **together with Samuel**; see RELEASING.md. Secrets go only into GitHub Secrets and a password manager, never into the repo or the chat. |
| M7 | Blackmagic **Desktop Video** (driver) and the **DeckLink SDK** headers | DeckLink in and out. The SDK is downloaded from Blackmagic; it is not stored in the repo. |
| M7 | **NDI runtime** (NDI Tools) | NDI in and out, loaded at runtime. |

## 8. Keeping things up to date
```bash
rustup update            # updates the default stable toolchain (not the pin)
rustup self update       # updates rustup itself
brew upgrade cargo-nextest minisign cargo-about actionlint
```

## Troubleshooting
- **Logs and crash reports:** `~/Library/Logs/ProBS/` (Help → Reveal Logs in Finder). More detail: `PROBS_LOG=debug cargo run -p probs-app`. Debug builds also print the log to the terminal.
- **`cargo: command not found`:** open a new terminal, or run `. "$HOME/.cargo/env"`.
- **`linker 'cc' not found` or SDK errors:** reinstall the Command Line Tools with `xcode-select --install`. After a macOS update, `sudo xcode-select --reset` can help.
- **Two Rusts on `PATH`:** `which -a cargo` should list only `~/.cargo/bin/cargo`. If `/opt/homebrew/bin/cargo` appears, run `brew uninstall rust`.
- **Text shows as boxes in the UI:** a character has no glyph in the font. egui 0.38 ships no fonts unless the `default_fonts` feature is on (it is, in the root `Cargo.toml`). The UI test panics on missing glyphs and names the character.
- **`screencapture` says "could not create image from display":** the terminal lacks the Screen Recording permission (System Settings → Privacy & Security → Screen & System Audio Recording). After granting it, quit and reopen the terminal app.
- **Uninstalling Rust:** `rustup self uninstall` removes `~/.rustup`, `~/.cargo` and the PATH lines.
