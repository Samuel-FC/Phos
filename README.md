# Phos

**Phos** combines OBS and ProPresenter, built for church production on **macOS**. It is written entirely in Rust.

- **Screens side by side:** each screen is a placeholder, a display, a Blackmagic DeckLink port or an NDI output, at its own resolution and frame rate.
- **OBS-style scenes and layers for each screen.** Creating a scene adds it to every screen, and every screen gets its own layer stack. Elements are reused across screens.
- **Linked scene switching:** one click (or one Stream Deck button) switches every linked screen. Each screen has optional Studio mode (preview → transition → live), and there is a global **Transition All**.
- **Shared components:** countdowns, clock, stage messages, Current/Next lyrics, and Bible verse and reference. Each is configured once and styled per screen.
- **Live media.** Images and videos update the moment the file changes on disk, so Dropbox workflows work as expected.
- **Controllable over an API:** HTTP and WebSocket, a Bitfocus Companion module, and a web remote. MCP is planned.
- **Automatic updates** from GitHub Releases, on a Stable or Release Candidate channel.

> **Status:** in planning and early development. See [`docs/PLAN.md`](docs/PLAN.md) and [`docs/PROGRESS.md`](docs/PROGRESS.md).

## Install
1. Download the latest `Phos-x.y.z-macos-arm64.dmg` from [Releases](https://github.com/Samuel-FC/Phos/releases) and drag **Phos** to **Applications**.
2. Phos is not notarized by Apple, so the first launch is blocked. Open **System Settings → Privacy & Security**, click **Open Anyway** next to Phos, and confirm.
   - Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Phos.app`
3. Later updates install from inside Phos (**Phos → Check for Updates…**) without these steps.

Coming from **ProBS** (the name before 2.0)? Install Phos once as above; it takes over ProBS's settings, libraries, outputs and keys on first launch, and opens `.probs` files. Then delete ProBS. Details in the [setup guide](docs/manual/setup-guide.md#coming-from-probs).

Requirements:
- An Apple Silicon Mac with macOS 26 or later.
- Optional: Blackmagic **Desktop Video** (for DeckLink) and the **NDI runtime/Tools** (for NDI).

## Development
- **User manual:** [`docs/manual/`](docs/manual/README.md): the setup guide, the operator guide and troubleshooting (also under Help → Phos Manual in the app).
- Setup: [`docs/DEV_SETUP.md`](docs/DEV_SETUP.md) (Rust via rustup with the pinned toolchain, plus cargo-nextest, minisign, cargo-about and actionlint).
- Branches: `dev` (development) → `test` (release candidates `vX.Y.Z-rc.N`) → `main` (releases `vX.Y.Z`). Details are in [`docs/RELEASING.md`](docs/RELEASING.md).
- Architecture: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md). Decisions: [`docs/DECISIONS.md`](docs/DECISIONS.md).
- UI mockups: [`mockups/`](mockups/).

## License
Phos is licensed under the **GNU GPL v3.0** ([`LICENSE`](LICENSE)), with an additional permission for linking the Blackmagic DeckLink SDK and the NDI® SDK ([`COPYING.EXCEPTION`](COPYING.EXCEPTION)).
NDI® is a registered trademark of Vizrt NDI AB. DeckLink is a trademark of Blackmagic Design.
