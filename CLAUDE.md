# CLAUDE.md — Phos

Phos is a native **macOS 26+ app written entirely in Rust** that combines OBS (scenes, layers, studio mode) and ProPresenter (lyrics, Bible, timers, multiple outputs) for a church's workflow. It has many output screens side by side, scenes linked across screens, shared components with per-screen overrides, live-updating media (Dropbox), and an API for everything (Companion, web remote, MCP later).

## Start of every session
1. Read **`docs/PROGRESS.md`**: current status, next steps and the session log.
2. Read the doc that matches your task (doc map below). `docs/REQUIREMENTS.md` is the source of truth for scope.
3. Check the Trello board (ids in `docs/TRACKING.md`), and move the card you work on. Read the **Bugs, Changes and Wishes** list, which is Samuel's inbox: classify and plan new cards as `docs/TRACKING.md` "Feedback inbox" describes, and keep the list.
4. Before you stop, or when context runs low, **update `docs/PROGRESS.md`** (status, next steps, session log) and commit it.

## Doc map
| Doc | Contents |
|---|---|
| `docs/REQUIREMENTS.md` | Original brief, every Q&A answer, derived rules, open questions |
| `docs/PLAN.md` | Milestones M0–M8 and the task list (IDs match the Trello cards) |
| `docs/ARCHITECTURE.md` | Stack, crates, domain model, threading, render/media/output/API design |
| `docs/DECISIONS.md` | ADRs (why egui, self-signed signing, own updater, AVFoundation, GPL, …) |
| `docs/RELEASING.md` | Branches, versioning, CI workflows, signing, updater, secrets |
| `docs/DEV_SETUP.md` | Mac dev setup: rustup, pinned toolchain, dev tools, troubleshooting |
| `docs/UI.md` | UI concept, key flows, mockup index, feedback log |
| `docs/TRACKING.md` | Trello board, lists, labels, working agreement |
| `mockups/` | Interactive HTML prototype |

## Golden rules
- **Command bus only.** All state changes go through `phos_core::Command` and the engine actor, and the UI never mutates state directly. Every new user action needs a Command variant, which automatically makes it available to the API.
- **Never cache or copy media.** Reference files by path and watch them (FSEvents). Live reload of changed files is a core feature.
- **The render and output path must never block on the UI.** The render thread reads `Arc<Snapshot>` lock-free.
- **Keep platform code behind traits** in platform-specific crates (`phos-platform-macos`, …), because Windows comes later.
- **`phos-core` has no GPU or OS dependencies**, so it is testable on Linux CI.
- **Never install an update while outputs are engaged.**
- **No copyrighted content in the repo.** Only public-domain Bible texts; no song lyrics.

## Branches and commits
- Work on `dev`, or on `feat/*` and `fix/*` branches into `dev`. Promote `dev` → `test` → `main` **only through PRs**.
- Never commit or push straight to `test` or `main`.
- **Conventional Commits** are required (`feat:`, `fix:`, `docs:`, `chore:`, `ci:`, `refactor:`, `perf:`, `test:`), because versions and changelogs are derived from them.
- A push to `test` creates the pre-release `vX.Y.Z-rc.N`. A push to `main` creates the release `vX.Y.Z`. See `docs/RELEASING.md`.
- Commit or push only when Samuel asks, or when the agreed plan says so.
- **When a batch of features is done, release it to `test` without asking** (feature PR into `dev`, then the `dev` → `test` PR, once CI is green), and move its cards to Testing with how to test. A single request from Samuel is a whole batch. `test` → `main` still waits for his OK (Samuel, 2026-12-19).
- **Before anything that starts CI or a release** (a push, a PR, a merge, a rerun), when you run on Samuel's Mac: **check that its runner is online, and start it if it isn't**, so the macOS jobs go to his Mac first and not into GitHub's queue (Samuel, 2026-12-23). You may start it without asking:
  ```bash
  gh api repos/Samuel-FC/Phos/actions/runners --jq '.runners[] | [.name, .status] | @tsv'
  launchctl kickstart gui/$(id -u)/actions.runner.Samuel-FC-ProBS.probs-mac   # only if offline; then check again
  ```
  The Mac is picked when a run starts, so do this first. A run already waiting for GitHub's Mac needs a full `gh run rerun <id>` (not `--failed`, which keeps the old choice). If the runner won't come online, go on with GitHub's Mac and tell Samuel. Don't add an automatic restart (he declined it for now). Details: `docs/RELEASING.md` "Samuel's Mac as a runner".

## Build and run
```bash
cargo run -p phos-app                 # run the app (debug)
cargo nextest run --workspace          # tests (or: cargo test --workspace)
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo xtask bundle                     # build target/dist/Phos.app (M0-05)
cargo xtask dist --version 0.1.0-rc.1  # dmg + zip + minisig, CI does this (M0-06)
```
Workspace conventions (dependencies added when first used, shared lints, no `unwrap`, `unsafe` only in FFI crates): `docs/ARCHITECTURE.md` §3.

## Environment notes
- Dev machine: MacBook Pro M1 Pro, 16 GB, macOS 27. Church machine: Mac mini (Apple Silicon). Builds are arm64 only, with a minimum of macOS 26.
- Only the Xcode Command Line Tools are installed (no full Xcode); avoid tooling that needs Xcode, such as `actool`.
- **To see the UI**, render it offscreen: `PHOS_UI_SNAPSHOT_DIR=<dir> cargo test -p phos-app renders_the_ui`, convert with `sips`, then read the PNGs (DEV_SETUP §6). VS Code has the Screen Recording permission since 2026-12-12, so `screencapture -x <file>` can capture the running app. Accessibility is not granted, so ask Samuel to click through menus.
- Rust is installed via rustup in `~/.cargo`. The repo pins the toolchain in `rust-toolchain.toml` (ADR-012). If `cargo` isn't on PATH in a non-login shell, run `. "$HOME/.cargo/env"`. Setup details: `docs/DEV_SETUP.md`.
- The GitHub repo is `Samuel-FC/Phos` (public). `gh` is signed in.
- The app was called **ProBS** until 2.0 (FB-59, ADR-031). Some names keep "probs" on purpose; never rename them: the bundle ID `io.github.samuel-fc.probs`, the certificate "ProBS Self-Signed Code Signing", the runner label `probs-mac`, and the legacy fallbacks (`.probs` files, `Application Support/ProBS` migration, the old Keychain services, `#probs-bible`, the old localStorage token keys, Companion `legacyIds`). The local folder is still called `ProBS`.
- Trello workspace: AVIOZ. The board is private.

## Working with Samuel
- Ask **multiple-choice questions** (AskUserQuestion) for functional and UI decisions, with a recommended option first.
- Record decisions in `docs/REQUIREMENTS.md` or `docs/DECISIONS.md` immediately.
