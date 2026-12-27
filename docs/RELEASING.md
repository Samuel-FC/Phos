# Phos — Branches, CI/CD, Releases & Updates

> Status: **implemented** in M0 (2026-12-12). Workflows: `ci.yml`, `pr-guard.yml`, `release.yml`. Build tasks: `cargo xtask` (`xtask/`). Updater: `crates/phos-updater`. Choices that differ from the first design are in ADR-015.

## Branches

| Branch | Purpose | What CI does on push |
|---|---|---|
| `dev` | Day-to-day work and local testing | `ci.yml`: fmt, clippy, tests (Linux + macOS), licence check, bundle smoke test |
| `test` | Integration and testing features on real machines | `ci.yml`, and `release.yml`: build, sign, publish a **pre-release** `vX.Y.Z-rc.N` |
| `main` | Production releases only | `ci.yml`, and `release.yml`: build, sign, publish the **release** `vX.Y.Z` (marked latest), then merge `main` back into `dev` |

**Rules:**
- Work happens on `dev`, or on short-lived `feat/*` and `fix/*` branches that merge into `dev`.
- `dev` → `test` and `test` → `main` happen **only through pull requests**. `pr-guard.yml` (check "PR guard") fails PRs into `test` whose head is not `dev`, and PRs into `main` whose head is not `test`.
- GitHub ruleset **`protect-main-and-test`** (id `29332407`) applies to `main` and `test`. It requires a PR (0 approvals, merge commits only), blocks force-push and deletion, and requires the checks **Linux**, **macOS** and **PR guard**. There are no bypass actors. Renaming a CI job means updating the ruleset too.
- Never commit straight to `test` or `main`. The only exception was the one-time bootstrap commit.
- `main` stays the GitHub default branch, so visitors see the README of the released version.

## Commit convention → versioning

Commits use [Conventional Commits](https://www.conventionalcommits.org/):
- `feat:` bumps the minor version.
- `fix:`, `perf:`, `refactor:` and everything else bump the patch version.
- `feat!:` or a `BREAKING CHANGE:` footer bumps the major version. Before 1.0 it bumps the minor version instead.

**Version calculation:** `cargo xtask release-version --channel rc|stable` (`xtask/src/version.rs`, unit-tested):
1. The base is the newest stable tag `vX.Y.Z` (rc tags are ignored), or `0.0.0` if there is none.
2. The commits `vBASE..HEAD` (merge commits skipped) decide the bump, as above.
3. **rc:** the next free `-rc.N` for that version (`rc.1` first). **stable:** the plain version; it fails if that tag exists.

`release.yml` passes the version to `cargo xtask dist --version V`, which:
- compiles it into the app through `PHOS_VERSION` (`phos_core::VERSION`; local builds show the Cargo version, `0.0.0`),
- writes `PhosVersion = V`, `CFBundleShortVersionString = X.Y.Z` and `CFBundleVersion = <run number>` into the Info.plist.

Nothing is committed for a version bump. `gh release create` makes the tag on the released commit.

**Release notes:** `cargo xtask release-notes` lists the commits since the last stable tag under `### New`, `### Fixes`, `### Performance` and `### Under the hood`, one `- Text (hash)` bullet each. The workflow appends a `---` line and first-install instructions. The update dialog shows everything above that line.

**Back-merge:** after a stable release, the job "Sync main into dev" merges `main` into `dev` and pushes (`dev` is not protected). If the merge conflicts, it opens a PR instead. `test` is not synced directly: it catches up with the next `dev` → `test` PR (ADR-015).

## Build artefacts (per release)

| File | Use |
|---|---|
| `Phos-<v>-macos-arm64.dmg` | First install (drag to Applications) |
| `Phos-<v>-macos-arm64.zip` | In-app updater payload (zipped `Phos.app`, made with `ditto -c -k --keepParent`) |
| `Phos-<v>-macos-arm64.zip.minisig` | minisign signature of the zip |
| `SHA256SUMS.txt` | Checksums |

## Signing (no Apple Developer account; see ADR-003)

**One-time setup** (done 2026-12-12): `cargo xtask setup-signing` (`xtask/src/signing.rs`).
1. Makes a self-signed code-signing certificate "ProBS Self-Signed Code Signing" (RSA 4096, 10 years) with the system LibreSSL, and packs it into a p12 that `security import` accepts.
2. Makes an Ed25519 minisign key pair for update signatures. The public key is committed as `packaging/update-signing.pub` and compiled into the app.
3. Uploads the four secrets with `gh secret set` (from stdin, never printed), using random passwords.
4. Leaves a backup folder (default `~/Desktop/Phos-signing-backup`) with the p12, the minisign secret key and the passwords. **Move it into a password manager and delete the folder.** Without these files no future update can be installed over existing copies.

`--dry-run` writes everything to the backup folder only. It refuses to run when the secrets exist, unless `--force` is given (a new certificate breaks permission continuity for installed copies).

**In CI** (`release.yml`): `.github/scripts/import-signing-cert.sh` imports the p12 into a temporary keychain and exports `PHOS_SIGN_IDENTITY` (the certificate's SHA-1) and `PHOS_SIGN_KEYCHAIN`. `cargo xtask dist` signs with `codesign --force --timestamp=none --sign <identity> --keychain <keychain>`, checks `codesign --verify --deep --strict`, and signs the zip with minisign. The keychain is deleted at the end. The user's keychain search list is never changed.

The designated requirement then pins the certificate: `identifier "io.github.samuel-fc.probs" and certificate leaf = H"…"`. macOS ties permissions (camera, screen recording, local network) to it, so every release signed with the same certificate keeps them.

Local `cargo xtask bundle` builds are signed ad hoc unless `--sign-identity` is given.

The hardened runtime is not used: it is only required for notarization, and it would complicate loading the DeckLink and NDI libraries.

**Upgrading later to Developer ID:** set `MACOS_DEVELOPER_ID`, `APPLE_ID`, `APPLE_TEAM_ID` and `APPLE_APP_PASSWORD` in secrets. `xtask` then switches to `--options runtime` plus notarization with `xcrun notarytool` and stapling.

## First install (end users)

1. Download the `.dmg` from GitHub Releases and drag **Phos** to **Applications**.
2. Open Phos. macOS says it "cannot verify" the developer. Click **Done**.
3. Open **System Settings → Privacy & Security**, scroll down, and click **Open Anyway** next to Phos. Confirm.
4. Alternative (Terminal): `xattr -dr com.apple.quarantine /Applications/Phos.app`

Later updates installed from inside Phos don't need these steps.

## In-app updater (`phos-updater`, ADR-004)

- **Channel setting** (Phos → Settings…, or the cards in the update dialog): *Stable* (releases only) or *Release Candidate* (releases and `-rc.N` pre-releases). Until the user picks one, rc builds use Release Candidate and releases use Stable. Stored with the skipped version in `~/Library/Application Support/Phos/settings.json`.
- **When it checks:** about 30 s after launch (skipped if outputs are engaged, or if automatic checks are off in Settings), and through **Phos → Check for Updates…**. An automatic check that finds something only shows an "Update available" badge in the toolbar (on the start screen, under the version).
- **API call:** `GET https://api.github.com/repos/Samuel-FC/Phos/releases?per_page=30` with `ureq` (rustls, certificates checked by macOS). It is unauthenticated and well inside the limit of 60 requests per hour. Releases without the zip and its `.minisig` are ignored.
- **Dialog** (mockup board "Update"): the new version and channel, the release notes as NEW/FIX/PERF rows, and **Install & Restart**, **Install on Quit**, **Later** and **Skip This Version**.
- **Live guard:** while any output is engaged, Install & Restart is disabled ("Disengage outputs first") and a red banner explains why. *Install on Quit* stays available. The controller checks again before installing, so a download that finishes during a service waits. Debug builds can simulate engaged outputs with `PHOS_SIMULATE_ENGAGED=1`.
- **Install steps:**
  1. Download the `.minisig` and the zip (with progress) into `~/Library/Caches/Phos/updates/<version>/`.
  2. Verify the minisign signature with the embedded public key, and check that its trusted comment names this zip (`file:<name>`). If either fails, stop.
  3. Unzip with `ditto -x -k`; the zip must hold `Phos.app` only. Check the bundle id `io.github.samuel-fc.probs`, that `PhosVersion` is the offered version, `codesign --verify --deep --strict`, and that the new app satisfies the running app's designated requirement (same certificate).
  4. Swap: copy the new app next to the old one as `.Phos.app.update`, rename `Phos.app` → `.Phos.app.old`, rename the new one into place, and put the old one back if that fails. The new version deletes `.Phos.app.old` when it starts.
  5. If the folder is not writable, the same steps run through an AppleScript `do shell script … with administrator privileges` (paths passed as arguments, quoted by AppleScript).
  6. **Install & Restart** quits Phos; a small shell waits for the process to exit and runs `open` on the app. **Install on Quit** installs when Phos quits, without relaunching.
- A copy that runs from the disk image or from App Translocation refuses to update and says to move Phos to Applications first.
- Phos downloads the update itself, so no quarantine attribute is set (it is removed anyway after copying) and the updated app launches without Gatekeeper prompts. Checked in the M0-16 exit test.
- **From ProBS 1.x to Phos 2.0 (FB-59, ADR-031):** the 1.x updater looks for `ProBS-<v>-macos-arm64.zip` holding `ProBS.app`, so it never offers a Phos release. Install Phos once by hand from the DMG, open it (it copies ProBS's Application Support folder on first launch) and delete ProBS.app. The bundle ID and the certificate are the same, so permissions and Keychain access carry over.

## Workflows

| File | Trigger | Jobs |
|---|---|---|
| `ci.yml` | push to any branch, PRs | **Linux**: fmt, clippy and tests for the platform-independent crates (core, lyrics, bible, api, updater, xtask), `cargo xtask notices --check` · **Route** (`pick-mac.yml`): picks the Mac · **macOS** (Samuel's Mac or `macos-26`): clippy and tests for the whole workspace (including the offscreen GPU render), `cargo xtask bundle --debug` smoke test |
| `pick-mac.yml` | called by `ci.yml` and `release.yml` | **Pick a Mac**: Samuel's Mac if its runner is online, else `macos-26` (see below) |
| `pr-guard.yml` | `pull_request` into `test` or `main` | **PR guard**: fail unless `test` ← `dev` or `main` ← `test` (same repository) |
| `release.yml` | push to `test` or `main` | **Route**, then **Release (rc/stable)** on Samuel's Mac or `macos-26`: version → import certificate → `cargo xtask dist` → notes → `gh release create` (pre-release or latest) · **Sync main into dev** (`main` only) |

Caching uses `Swatinem/rust-cache` on GitHub's runners only. Lint workflow changes locally with `actionlint` (`brew install actionlint`).

## Samuel's Mac as a runner (ADR-020)

GitHub's Mac runners often queue, so the macOS jobs (CI and releases) run on Samuel's Mac when it is online.

- **Install, update, remove:** `.github/runner/setup.sh` (install, or re-apply the hook and PATH after changing them; also after renaming the repository, because the installed hook is a copy that names it) and `.github/runner/setup.sh --remove`. It needs `gh` signed in as the repository's admin. The runner lives in `~/actions-runner` (build output in `_work`, excluded from Time Machine) and runs as the LaunchAgent `actions.runner.Samuel-FC-ProBS.probs-mac` while Samuel is logged in (named when it was installed, before the repository was renamed; a new install would get `…Samuel-FC-Phos…`). Logs: `~/Library/Logs/actions.runner.Samuel-FC-ProBS.probs-mac/` and `~/actions-runner/_diag/`.
- **Pause it:** `cd ~/actions-runner && ./svc.sh stop` (`./svc.sh start` to resume); jobs then go to GitHub. Or set the repository variable `MAC_RUNNER` to `github`.
- **Offline after sleep:** when the Mac sleeps past the runner's token lifetime, the runner can quit ("Runner session is invalid", exit 0) and stay off; jobs then go to `macos-26`. Start it again with `launchctl kickstart gui/$(id -u)/actions.runner.Samuel-FC-ProBS.probs-mac` (`svc.sh start` does nothing while the agent is loaded). CI removes `target/dist` at the end of each job on the Mac, so Spotlight doesn't list CI builds of Phos.app.
- **Routing:** `pick-mac.yml` lists the repository's runners with `RUNNER_STATUS_TOKEN` and picks `[self-hosted, probs-mac]` when that runner is online (busy is fine: the job waits for it), else `macos-26`. `MAC_RUNNER=mine` always picks Samuel's Mac (jobs wait while it is off). Forks always get `macos-26`.
- **Safety:** the hook `~/actions-runner/hooks/job-started.sh` (source: `.github/runner/job-started.sh`) refuses every job but pushes and same-repository pull requests of `Samuel-FC/Phos`, before any step runs. Outside contributors' workflow runs need approval (Settings → Actions → General); never approve one that changes `.github/` without reading it.
- **On Samuel's Mac** the jobs use his Rust toolchain (`~/.cargo`, `~/.rustup`) and Homebrew's `gh`, keep `target/` between jobs (`git clean -ffdx -e /target/`), upload no caches, check for trunk 0.22.2 instead of installing it, and sign in a temporary keychain that stays out of his search list and is deleted afterwards.
- **Keep the lid open while a job runs on Samuel's Mac.** Sleep locks the temporary signing keychain, and signing then fails with `errSecInternalComponent` (seen 2026-12-27). Rerun the failed job: `gh run rerun <id> --failed`.
- **The status token:** github.com → Settings → Developer settings → Fine-grained tokens → Generate: name "Phos runner status", repository access only `Samuel-FC/Phos`, Repository permissions → **Administration: Read-only**, longest expiry. Store it with `gh secret set RUNNER_STATUS_TOKEN --repo Samuel-FC/Phos` (paste when asked). When it expires, the Route job warns and everything runs on GitHub until it is renewed.

## v1.0.0 checklist (M8-05)

Prepared by Claude (2026-12-16); **Samuel decides when to go**. Before 1.0 a breaking change only bumps the minor version, so 1.0.0 is asked for with a `Release-As: 1.0.0` footer (`xtask/src/version.rs`: it only ever raises the version; once `v1.0.0` is tagged the commits since it bump as usual).

1. **Scope.** Every M0–M7 card is in Done on Trello (Testing empty: Samuel tested each), and the "Bugs, Changes and Wishes" list holds nothing that must be in 1.0.
2. **Soak test on the church Mac mini** (M8's goal): the latest rc through the in-app updater, then a full service rehearsal and at least 4 hours with every output engaged, NDI and DeckLink out, sound and a livestream to an unlisted YouTube event. Check Activity Monitor (memory stays flat, CPU steady) and the render statistics (no dropped frames), and that updates wait while outputs or the stream run.
3. **Manual.** `docs/manual/` matches the app, and Help → Phos Manual opens it on `main` (it only exists there after the release).
4. **Hygiene.** `cargo xtask notices --check` passes, no copyrighted texts are in the repo, `cargo clippy` and the tests are green on `dev`, and the secrets below are valid (the signing p12, the minisign key, `RUNNER_STATUS_TOKEN` not expired).
5. **Release notes.** Read and adjust `docs/release-notes/v1.0.0.md` (`### Highlights` and `- ` bullets only: the update dialog shows nothing else). `cargo xtask release-notes --version 1.0.0` puts it before the generated notes; `release.yml` passes the version, so rcs of 1.0.0 show it too.
6. **Release candidate.** On `dev`, commit `chore: release 1.0.0` with the footer `Release-As: 1.0.0` (an empty commit is fine: `git commit --allow-empty`), then the `dev` → `test` PR. The release is `v1.0.0-rc.1`; Samuel installs it on the Mac mini and checks a service.
7. **Stable.** The `test` → `main` PR (only after Samuel's OK). The release is `v1.0.0` (Latest), and "Sync main into dev" merges it back.
8. **After.** Set the church Mac's update channel to stable (Settings → Updates), move M8-04/M8-05 to Done, and note the release in `docs/PROGRESS.md`.

## Secrets checklist

| Secret | Purpose |
|---|---|
| `MACOS_SIGN_P12` | base64 of the self-signed code-signing p12 |
| `MACOS_SIGN_P12_PASSWORD` | p12 password |
| `UPDATE_SIGNING_KEY` | minisign secret key (text, Ed25519, encrypted) |
| `UPDATE_SIGNING_KEY_PASSWORD` | minisign key password |
| `RUNNER_STATUS_TOKEN` | fine-grained token (Administration: read, this repository) so `pick-mac.yml` can see whether Samuel's Mac is online (ADR-020) |
| *(later)* `MACOS_DEVELOPER_ID`, `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` | notarization |
