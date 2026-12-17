# ProBS — Requirements & Decision Record

This file records what the product owner (Samuel) asked for and every answer given in the planning Q&A on 2026-12-11/12.
**Treat it as the source of truth for scope.** If a later decision changes something here, update this file and add an ADR in `DECISIONS.md`.

## 1. Original brief (summary)

- **What it is:** a fully Rust desktop app called **ProBS**, a fusion of ProPresenter and OBS built for the church's workflow.
- **Platform:** macOS first, assuming **macOS 26+**. Windows may come later.
- **Background:**
  - The church used OBS, then switched to ProPresenter because it needed several outputs at once.
  - Samuel had previously run **4 OBS instances** at once, controlled by a Stream Deck. He liked that way of working.
  - The downsides were scene setup duplicated 4 times and unreliable audio and video routing.
  - ProPresenter is better, but it does not give full freedom per screen.
- **Core concept** (see `Mockup/ProBS - v0.jpeg`):
  - Several **screens** sit side by side as columns, e.g. LED wall, Side screen, Stage, Livestream.
  - Each screen is assigned either a **placeholder** (dimensions only) or a **real output** (a connected display, or a DeckLink port such as a DeckLink 8K/Duo card).
  - **Scenes** work like in OBS. Creating a scene gives *every* screen that scene. Each screen then gets its own stack of **elements**, and the stack order is the z-order.
  - Elements can be **reused** on the same screen or across screens.
- **Media must update live.** When an image file changes on disk (the Dropbox folder the media team maintains), the output must update almost instantly, as OBS does. ProPresenter's opaque caching is the anti-pattern to avoid.
- **Shared components** (countdowns, timers, …) are configured globally and then adjusted per screen: position, font, size, etc.
- **Lyrics:** Current Lyrics and Next Lyrics are reusable components with per-screen styling.
- **Bible:** Verse and Scripture (reference) components, freely positioned per screen and per scene.
- **API:** the API must be able to do practically everything: Stream Deck control now, an MCP server later.
- **Layout modes:** OBS-style **Studio Mode** (Preview → Transition → Live) for each screen, as in the sketch, or a **Single Canvas** mode where clicking a scene puts it live straight away.
- **Distribution:**
  - The app is downloadable from GitHub Releases, with **rc tags**.
  - The installed app can easily check for and install updates.
  - Branches are **Dev** (local testing), **Test** (deploy and build for testing features) and **Main** (actual releases).
- **Process:** ask multiple-choice questions about functionality and UI. Document everything so a later session can take over.

## 2. Q&A answers

### Round 1: live operation
| Question | Answer |
|---|---|
| What happens when a scene is clicked? | **Linked + unlink.** Clicking a scene switches every *linked* screen at once (as the Stream Deck multi-OBS button did). Each screen has a link toggle to take it out of the group. |
| Studio vs Single Canvas | **A global toggle plus per-screen override.** Each screen has its own Transition button, and there is a global **Transition All**. |
| Clicking a lyric while a non-lyrics scene is live | **Only update the text.** The operator switches scenes by hand. |
| Order of service / playlist | **No.** Scenes plus the song and Bible libraries are enough; the operator picks items directly. *Replaced 2026-12-14 (FB-13): a song playlist and a Bible playlist per project, see Later decisions.* |

### Round 2: I/O
| Question | Answer |
|---|---|
| Outputs for v1 | **Displays, DeckLink (SDI/HDMI), NDI output.** Placeholders are always available. *Not* Syphon. |
| Live inputs for v1 | **Cameras/capture devices, NDI input, screen capture** (ScreenCaptureKit). *Not* a browser source. |
| Audio scope | **Media audio now, mixer later.** v1 covers video audio and background audio, routed per screen and embedded in DeckLink/NDI. The architecture must allow a full mixer later. |
| Built-in streaming | **Output only in v1** (a clean feed over DeckLink/NDI to an external encoder). Built-in RTMP/SRT and recording come in a later phase. |

### Round 3: technology and distribution
| Question | Answer |
|---|---|
| UI toolkit | **egui + wgpu** |
| Apple Developer account / signing | **No, stay unsigned.** (Our approach: a stable self-signed certificate. See ADR-003.) |
| Release automation | **Fully automatic.** A merge to test publishes `vX.Y.Z-rc.N` as a pre-release; a merge to main publishes `vX.Y.Z`. Versions come from conventional commits. |
| Updater behaviour | **Check, ask, never install while live.** Checks on launch and on demand, shows the changelog, and installs only on "Install & Restart". Blocked while outputs are live. The channel can be Stable or RC. |

### Round 4: content
| Question | Answer |
|---|---|
| Lyrics sources | **ProPresenter import, paste/type text, OpenLyrics/ChordPro.** *Not* CCLI SongSelect. |
| Bible sources | **Imported Bible files** (Zefania XML, OSIS, USFM) **plus bundled public-domain translations.** *Not* an online API. |
| App language | **English UI** with i18n hooks. Bible references parse **Dutch and English** book names. |
| Trello structure | **Workflow lists and labels.** Lists: Backlog / To Do / In Progress / Testing / Done. Labels mark category and milestone. |

### Round 5: control, hardware, components, storage
| Question | Answer |
|---|---|
| Control integrations (on top of the HTTP + WebSocket API) | **Bitfocus Companion module, web remote (phone or iPad).** *Not* a native Elgato plugin or OSC/MIDI in v1. |
| Church Mac | **Mac mini (Apple Silicon).** Build arm64 only. |
| Extra shared components for v1 | **Stage messages** (on top of countdowns, clock, current/next lyrics, verse and reference). |
| Where the show configuration lives | **A project file plus a local library.** A `.probs` project (screens, scenes, elements) can be saved anywhere, including Dropbox. Songs and Bibles are kept in a local SQLite library. Media is referenced by path and **never copied**. |

### Round 6: repo and CI
| Question | Answer |
|---|---|
| Repo visibility | **Make ProBS public.** Releases and the updater then work without tokens, and Actions minutes are free. |
| CI runners | Samuel asked whether their always-on home **Linux server** could be a self-hosted runner, with GitHub-hosted runners as the fallback. **Decision: GitHub-hosted** (see ADR-008). The macOS app cannot be built on Linux, and self-hosted runners on public repos are a security risk. |
| Licence | **GPL-3.0**, with a section 7 permission for the DeckLink and NDI SDKs (`COPYING.EXCEPTION`). |
| Trello board visibility | **Private.** |

### Later decisions
| Date | Question | Answer |
|---|---|---|
| 2026-12-12 | UI font: bundle the mockup fonts or keep egui's built-in font? | **Ship the fonts:** Inter for the UI and JetBrains Mono for numbers and timecodes, as in the mockups. Both are SIL OFL 1.1 and are bundled with their licence texts. |
| 2026-12-12 | Signing keys: who creates the certificate and the update key, and how do the passwords stay out of the chat? | **A setup task:** `cargo xtask setup-signing` generates both with random passwords, uploads the four GitHub secrets without printing them, commits only the public key, and leaves a backup folder that Samuel moves into the password manager (ADR-015). |
| 2026-12-12 | Who merges the release PRs (`dev` → `test`, `test` → `main`) during M0? | **Claude**, once CI is green: the two rc releases and v0.1.0 for the M0 exit test. Samuel does the checks that need a person (clean user account, Open Anyway, permissions). |
| 2026-12-12 | Does the M0-03 menu bar work? | **Yes.** Samuel checked the ProBS, Window and Help menus, both dialogs, the GitHub link and ⌘Q in the running app. |
| 2026-12-12 | Who merges the release PRs during M1, M2, M3, M4 and M5? | **Claude**, once CI is green (asked again per milestone; M5: Samuel answered "continu" on 2026-12-13 to the question that asked for the go-ahead and the merge permission). |
| 2026-12-12 | A Direct screen in a linked group: switch on the click, or wait for Transition All? | **Switch on the click.** Studio screens in the group cue to Preview; Direct screens go live at once. |
| 2026-12-12 | Several outputs per screen? | **Yes** (ADR-011): a screen can drive several displays, DeckLink ports and NDI senders, each engaged separately. |
| 2026-12-12 | Frame rates of the real screens? | **Mixed / not sure yet.** New screens default to 50 fps; every screen sets its own. |
| 2026-12-12 | The panic logo: one for the project or one per screen? | **One per screen** (e.g. a wide logo for the LED wall). Each screen picks an image element as its logo; "Clear to logo" shows it fitted and centred on black. |
| 2026-12-12 | Stage messages: what happens when a second message is shown while one is up? | **It replaces the first.** One message is on air at a time; showing another crossfades to it, and Hide clears it. |
| 2026-12-12 | What does a countdown do at 0:00 by default? | **It stops at 0:00** until reset. Each timer has an overrun switch that makes it count on into overtime (shown as -0:12 in the overrun colour). |
| 2026-12-12 | The clock's default format? | **14:05** (24-hour, hours and minutes). Each placement can change the format. |
| 2026-12-12 | Can a stage message contain a live timer? | **Yes, in M3.** A timer's name in braces (`{Countdown}`) in a message is replaced on screen by its running time. |
| 2026-12-12 | Which ProPresenter holds the songs to import? | **ProPresenter 7 on a Mac** (libraries usually in `~/Documents/ProPresenter/Libraries`). The importer reads `.pro` files one by one or a whole library folder. |
| 2026-12-12 | What does a new "Next lyrics" element show? | **The whole next slide**, like ProPresenter's stage display. "First line of the next slide" is a per-placement option. |
| 2026-12-12 | How do the slide grid and the arrow keys treat an arrangement? | **Follow the arrangement:** the grid lists the slides in song order with repeats, and arrows and space walk through that order. A picker switches arrangements, or turns them off to show each section once. |
| 2026-12-12 | Lyrics in two languages at once? | **No, one language per song.** A translation is a separate song. |
| 2026-12-13 | Which Bible translations does the church read from? | **HSV, plus English (KJV and WEB).** KJV, WEB and the Statenvertaling are bundled (public domain). The HSV is licensed: it can't be bundled, and ProPresenter's downloaded Bibles can't be imported, so the church needs an HSV file it is allowed to use (§4). |
| 2026-12-13 | How is a Bible passage split into slides? | **One verse per slide** by default, the same on every screen; a long verse shrinks to fit. The Bible tab can switch to combining short verses up to a length. |
| 2026-12-13 | What does a new Reference element show? | **"Johannes 3:16"**: the full book name in the translation's language, without the translation. Each placement can add the translation or abbreviate the book. |
| 2026-12-13 | What do the arrow keys step through once lyrics and Bible both exist? | **Whatever was shown last**, like ProPresenter: picking or showing a verse makes the keys step the Bible; picking or showing a lyric slide makes them step the lyrics. |
| 2026-12-13 | In what order is Samuel's first app feedback (Trello "Bugs, Changes and Wishes", FB-01–FB-10) done? | **Batch A** (bugs and quick fixes: FB-01–FB-07), then **batch B** (sections FB-08, scene items FB-09), then **M6**, then the **slideshow redesign** (FB-10) once its design is agreed. The list stays as Samuel's inbox, and Claude classifies new cards each session. |
| 2026-12-13 | Scene sections: what happens in the other columns when one collapses? | **They collapse everywhere.** Sections, their order and their collapsed state are shared by all screens and saved with the project. |
| 2026-12-13 | How does a scene join a section? | **A header row in the scene list:** every scene below it belongs to it until the next header. |
| 2026-12-13 | What does the + at the scene level do? | **A menu that creates any element kind and places it at once**, plus "From library…" for an existing element. |
| 2026-12-13 | How do fixed items (Bible verse/reference, Current/Next lyrics, Clock) work? | **Built in, exactly one each**, hidden from the library and placed with +. The style stays per placement. |
| 2026-12-13 | What does ⌘C/⌘V of a layer paste? | **The same element** with the copied position, size and style. **⌘⇧V** "Paste as copy" makes an independent element. |
| 2026-12-13 | When does a closed inspector come back? | **On the next selection** (or with the toggle / ⌥⌘I). With nothing selected it is hidden. |
| 2026-12-13 | FB-05 follow-up: how does a selected layer or element get deselected on the main screen? | **Clicking an empty spot** (in the screen columns or the Elements tab) clears the selection, so the inspector closes, as in the canvas editor. |
| 2026-12-13 | FB-11: what does snapping use when the safe areas are shown? | **The safe-area borders too** (action safe and title safe), on top of the canvas edges and centre and the other layers. |
| 2026-12-13 | With sections, where does **+ Scene** put a new scene? | **Right below the scene the column shows**, so it joins that section. A section header's menu has **New scene here** (at the end of that section). |
| 2026-12-13 | How do batch B and M6 ship? | Batch B (FB-05 fix, FB-08, FB-09, FB-11) goes to **test as an rc**, and M6 starts without waiting for that test. **M6 go-ahead with merge permission for test and main** (as for M1–M5). |
| 2026-12-13 | M6: how is the API protected? | **Token off by default.** Settings gets the API port and a **Require token** switch with a generated token to copy into Companion and the web remote. |
| 2026-12-13 | M6: how far does the Companion module go? | **Build and package it** in the repo; Samuel loads it into Companion as a developer module. Submitting it to Bitfocus comes later, after use. The church runs **Companion 5.0.1**. |
| 2026-12-13 | M6: what does the web remote have? | Scenes, Transition All, lyrics next/prev/clear, timers and messages (plan), plus **Bible next/prev/clear** and the **current song's slide list** to tap. No thumbnails or panic buttons in the remote. |
| 2026-12-13 | FB-12 (UI simplifications): when? | **Next, before FB-10**, built on dev and released to test as an rc (like batches A and B). |
| 2026-12-13 | FB-12: does panic leave the API too? | **App UI only.** To Black/To Logo leave the toolbar and screen columns; the API, Companion and the per-screen logo keep panic. A screen in panic still shows BLACK/LOGO and a **Restore** button in the app. |
| 2026-12-13 | FB-12: per-screen Studio/Direct? | **Keep it.** Settings → View sets the mode for all screens; a screen's own Settings can still override it. *Changed 2026-12-14: a View menu, see below.* |
| 2026-12-13 | FB-12: one action for all outputs? | **Menu item only:** no toolbar button; the menu bar's **Outputs** menu keeps Engage All Outputs (⌘1) and Disengage All Outputs (⌘.). Each screen's dot toggles that screen. |
| 2026-12-14 | FB-12 (test of v0.8.0-rc.1): where does Studio/Direct go? | A **View menu in the menu bar** (next to File), with Studio and Direct. Settings keeps its tabs, without View. |
| 2026-12-14 | FB-12: explanation texts? | **Fewer texts:** the UI shows names, values and state. An explanation becomes the tooltip of the control it explains (or a placeholder in an empty field), or goes. Errors, warnings, empty-list prompts, confirmations and the About/licence texts stay. |
| 2026-12-14 | M6-02: a token of one's own? | An **Edit** button next to Copy and New Token: type any token, an easy password included. Rule (Claude's default): 1–64 visible characters without spaces, so it fits in a header and a link. |
| 2026-12-14 | M6-03: thumbnails in the API docs? | The docs page shows an image response as the picture, with its type and size. |
| 2026-12-14 | FB-08: drag a section anywhere? | A section header can be dropped **between any two scenes**: its scenes come along, and the scenes below the drop line up to the next header join it (as with a new header there). |
| 2026-12-14 | M6-04: where is the Companion package? | Attached to every GitHub release (`companion-probs-<version>.tgz`); Settings → Remote Control gets a **Download** button for the running version. |
| 2026-12-14 | FB-13: where do the playlists live? | **In the project:** each project has one song playlist and one Bible playlist, saved in the `.probs` file, changed through commands (undo, API). Songs stay in the Mac's library; an entry keeps the song's id and title, and a song missing on another Mac is matched by title or shown as missing. |
| 2026-12-14 | FB-13: what do Next Song / Previous Song do? | **Select only:** the next or previous song in the playlist is selected and its slides appear; nothing changes on screen until a slide is picked (or Next slide is pressed). The same for Bible passages. |
| 2026-12-14 | FB-13: adding and managing | **One Library window:** "+ Song" under the playlist opens the Song Library window (search, + per song to add it, New, Import, Edit, Export, Delete). Bible: "+ Passage" opens a window with the reference field and text search; a settings button holds the translation, how slides are built and translation management. Removing an entry from a playlist never deletes the song. |
| 2026-12-14 | FB-14: duplicating a scene | A dialog lists the scene's elements, each **Shared** (the same element, as before) or **Copy** (a new element of its own, used by every layer of the copy that showed it). Everything starts as Shared; built-in elements (clock, stage message, lyrics, Bible) can only be shared. A timer element can be copied (the copy can then pick another timer). |
| 2026-12-14 | FB-15: what does renaming from a layer rename? | **The element, everywhere** (Claude's default): right-click Rename in the Elements library or on a layer, or clicking the inspector's title, all rename the element, so every layer that shows it gets the new name. |
| 2026-12-14 | FB-13 follow-up: the web remote's Lyrics and Bible | **Two tabs** (a music note for Lyrics, a book for Bible), each showing its section as before, so the scene buttons stay in view. Prev/Next Song and Prev/Next Passage are removed from the remote; Companion keeps them. The remote **stays on the tab you tapped**; it opens on what the Mac presents, and a red dot marks the other tab while it is on air. |
| 2026-12-14 | FB-13 follow-up: a passage in another translation | Right-click a passage in the playlist to give it **its own translation**; it shows the abbreviation beside it. The translation in Bible Settings applies to every other passage and never changes those with their own. |
| 2026-12-14 | FB-15 follow-up: the Elements library | Click selects an element (Inspector), dragging still adds it to a scene, right-click opens **Rename…, Duplicate, Used in… (the scenes using it; click selects one) and Delete**. |
| 2026-12-14 | M7: where DeckLink is tested | **On the church Mac mini only** (this MacBook has no card or Desktop Video). Claude builds against the SDK; Samuel tests there with a checklist. The card is a **DeckLink 8K Pro** (four 12G-SDI connectors, each input or output). |
| 2026-12-14 | M7: finding NDI | ProBS loads the **NDI Runtime** from its standard place (`/usr/local/lib/libndi.dylib`, or `NDI_RUNTIME_DIR_V6`) and shows an install hint (ndi.link/NDIRedistV6Apple) when it is missing. It does not borrow the copies inside other apps. |
| 2026-12-14 | M7: sound from live inputs | Camera/capture, NDI, DeckLink and screen-capture elements get **"Play its sound"**, off by default; when on, the sound joins the program audio of the screens it is on air on (and their DeckLink/NDI embedding), like a video's sound. |
| 2026-12-14 | M7: releases | **An rc per batch:** (1) camera, screen capture, NDI out and in; (2) audio routing and embedding, input sound, Screens & Outputs settings; (3) DeckLink. |
| 2026-12-14 | FB-16: Studio mode Transition | **Always swap:** taking the preview (Transition, Transition All, Space, Companion's Take without a scene) puts the scene that was on program into Preview, so a second Transition goes back. Taking a named scene (double-click, `scene.take` with `scene`) leaves Preview alone. |
| 2026-12-14 | FB-18: multi-select, where | **Scenes, the layers of a scene, the playlists and the Elements library** (Shift selects a range, ⌘ adds or removes one). The batch actions per list are asked when FB-18 is built. |
| 2026-12-14 | FB-20: themes, what changes | **The media file first:** an image, video or slideshow folder element can have a version per theme; an element without one keeps its default. Built so other properties can follow later. A screen's own value (override) still wins over the theme's. |
| 2026-12-14 | FB-20: themes, where they are switched | **Both:** a toolbar indicator ("Theme: Sermon ▾", with Manage Themes…) and a Themes tab in the dock with a button per theme. |
| 2026-12-14 | FB-20: scene actions, first version | **Set theme and Timers** (start, stop, reset, set). An action runs when its scene goes live on program (Direct: on the click; Studio: on the Transition), once per take, also across linked screens. In Studio mode, Preview shows a cued scene in the theme it sets. A theme change crossfades with each screen's transition. |
| 2026-12-14 | Order after M7 rc 1 | **rc A:** FB-16, FB-17 (remote always Direct), FB-19 (song editor without a height limit); **rc B:** FB-20 themes and scene actions; then **M7 rc 2**; then **FB-18** multi-select. |
| 2026-12-14 | M7-08: sound controls and meters | **The Audio tab and a mini meter:** the Audio tab in the dock gets a strip per screen (level meter, fader, mute, its sound outputs); each screen column shows a thin meter beside its LIVE monitor. |
| 2026-12-14 | M7-08: sound over NDI | An NDI output **always** carries its screen's program sound, after the screen's fader and mute; a receiver can ignore it. |
| 2026-12-14 | M7-08: where a camera's sound comes from | With "Play its sound" on, a camera or capture-card element uses the **Mac sound input with the same name** as the camera (capture cards appear as both); the Inspector can choose any other sound input. |
| 2026-12-14 | M7-09: Screens & Outputs | **One window, like the Settings mockup:** the screen list on the left, the devices detected on this Mac, then the chosen screen's settings and outputs. A column's gear opens it at that screen; the small per-screen window goes away. |
| 2026-12-14 | Inbox: "Switching Video input source" | Described on the card by Samuel and planned as FB-21 (below). |
| 2026-12-14 | FB-21: adding and switching live video | **Add, then pick the input:** "+ Live video" adds an element named "Live video" with no input yet (black until one is chosen). Its Inspector has one **Input** picker listing everything this Mac has, grouped: Cameras, Displays & windows, NDI sources, DeckLink inputs. Switching keeps the element's name, its places in scenes, its position and crop, and "Play its sound"; on air the switch is a cut. |
| 2026-12-14 | FB-21: live vs recorded in the Elements tab | The "Inputs" filter becomes **Live video**, next to Video (files only). Live tiles show a LIVE badge, the input type and the device, with its signal state. |
| 2026-12-14 | FB-21: order | **Next, before FB-18**, as its own rc, so the DeckLink input (M7 rc 3) is built straight into the Input picker. |
| 2026-12-14 | FB-18: batch actions | **Scenes:** Delete, Duplicate, Move to a section, Skip or Include on this screen, drag to reorder. **Layers:** Delete, Show or Hide, Lock or Unlock, move together on the canvas (mouse or arrow keys). **Playlists:** Remove, drag to reorder. **Elements:** Delete, Add to the current scene, change a shared property at once (for example one font for several text elements). |
| 2026-12-14 | M7 rc 3: DeckLink connectors | **Outputs and inputs:** any connector of the 8K Pro can be a ProBS output (a screen over SDI) or an input (a camera as a Live video element), as Desktop Video Setup's profile allows. |
| 2026-12-14 | M7 rc 3: fill and key | **Fill only for now.** Fill and key (the picture on one connector, its transparency on another, for keying lyrics over cameras in an ATEM) is planned as **M7-10**: the church will soon switch to an ATEM for the livestream. |
| 2026-12-14 | M7 rc 3: DeckLink video mode | **The screen's, changeable:** an output follows its screen's canvas and frame rate (1920×1080 at 50 fps → 1080p50); its settings can pick another mode the card offers, and ProBS scales the picture to it. |
| 2026-12-14 | M7 rc 3: SDI audio | **No SDI audio yet:** DeckLink outputs carry pictures only. Embedding a screen's sound is planned as **M7-11**. |
| 2026-12-14 | FB-22: DeckLink driver versions | The church runs Desktop Video **14.x** (about 14.6); ProBS must work from 14.0 on, while Samuel's Mac has the 16.6 SDK. |
| 2026-12-15 | Order after M7 rc 3 | **Two batches.** Batch H (rc.12): M7-09 redesigned to look like the Settings mockup, FB-18 copy and paste of several layers, FB-23 layer icons, FB-24 font type-to-jump, FB-28 the + submenus. Batch I (rc.13): FB-25 visibility per theme, FB-26 Beblia XML Bibles, FB-27 drag-and-drop from Finder. M7-10 (fill and key) waits for the DeckLink test at church. |
| 2026-12-15 | M7-09 look | "Functionally this seems to work, but visually it really sucks." Screens & Outputs must look like the HTML mockup (Settings board): clearer structure, more room for the elements, clearer distinctions everywhere. |
| 2026-12-15 | FB-18: copy and paste of several items | Several **layers** copy and paste together (⌘C, ⌘V shares the elements, ⇧⌘V copies them, as for one layer). **No copy and paste of several scenes:** "not workable", dropped. |
| 2026-12-15 | FB-25: visibility per theme | **Per element**, in the Inspector next to the PER THEME files: visible on all themes (default) or only on the themes ticked. It applies in every scene that uses the element. |
| 2026-12-15 | FB-27: dropping files from Finder | Each image or video becomes its own element, and a folder becomes a slideshow; files stay referenced by path. Dropped on a scene (its row, its layers or the canvas) they are added on top, fitted to the canvas; dropped on Elements they go to the library only. |
| 2026-12-15 | FB-29: end of a video | A video that doesn't loop ends by **holding its last frame** (as now), **fading to clear** or **fading to black**, with an **adjustable fade, 1 s by default**, per video element. |
| 2026-12-15 | FB-29: trim | The cut-in and cut-off points (a timeline in the Inspector) are **per element**: every scene and screen that uses the video plays the trimmed part, like Loop and the file. |
| 2026-12-15 | FB-29: video countdown | A new element linked to one video counts down the time left (to the cut-off point) while the video is on air on any screen. While it is **not** on air it shows **nothing**. |
| 2026-12-15 | FB-30: time formats | **Presets + custom** for timers, clocks and the video countdown: a list of common formats (4:59, 04:59, 0:04:59, 00:04:59, seconds only, 4m 59s, 14:05, 14.05, 2:05 PM, 12-hour without AM/PM, …) plus "Custom…" with a pattern such as hh:mm:ss or h.mm a. |
| 2026-12-15 | FB-31: grabbing layers in the canvas editor | The **selected** layer acts as the top layer for grabbing (not visually): a drag inside it moves it, even when another layer (a PNG with transparency) is on top. Nothing else changes about which layer a click picks ("Only the selected one"). |
| 2026-12-15 | FB-31: locked layers | A **locked** layer can't be selected by clicking in the canvas, only in the Layers pane. |
| 2026-12-15 | FB-31: layers off the canvas | The canvas editor **zooms out just enough to show every layer**, with the canvas outlined, so a layer moved off the canvas can be grabbed and moved back. |
| 2026-12-15 | FB-32: what Copy Format copies | **Style + size + position**: every style property (font, size, colours, outline, shadow, box, alignment, time format, …) and, from a layer, its X, Y, width, height, rotation, crop, opacity and blend. Its text and file stay. Pasted onto an element in the library only the style applies (elements have no position). |
| 2026-12-15 | FB-32: which items take it | The same type (image to image, video to video, …), and **the text kinds share** one style: text, lyrics, Bible, timers, clocks, the stage message and the video countdown. Settings only one kind has (a clock's format on a timer, lyrics' lines) are left out. |
| 2026-12-15 | FB-33: scene selection on linked screens | **Follow on click only**: clicking a scene on a linked screen selects it on every linked screen that has it (not excluded), so all Layers panes show it. Takes from elsewhere (Transition, Companion, web remote) leave the selections as they are. |
| 2026-12-15 | FB-34: Transition All in Direct mode | Hidden while no screen is in Studio mode (each screen's own mode, or the project's): in Direct mode a click already goes live. |
| 2026-12-15 | FB-35: built-in elements in the library | **All built-ins** always exist in every project and show in the Elements library: Lyrics (current, next), Bible (verse, reference) and the Stage message under Text, the Clock under Timer. None can be newly made, duplicated or deleted. |
| 2026-12-15 | FB-36: hide after x seconds | **Per layer**, for **every kind**. On air, the layer **fades out** (adjustable, 1 s by default) the set time after its scene went on air; the rest of the scene stays. The next time the scene goes on air it shows again. Preview and Edit Canvas always show it. |
| 2026-12-15 | FB-37: web remote in Direct mode | As FB-34 on the remote: no Transition All while no screen is in Studio mode, and no PREVIEW tag from a screen in Direct mode. |
| 2026-12-15 | FB-36 follow-up (Samuel's test of rc.17) | Once a layer has faded out on air, its row in the layer list is greyed and italic like a layer the theme hides, and its tooltip says it hides x s after its scene went on air. |
| 2026-12-15 | FB-29 follow-up (Samuel's test of rc.17) | A video countdown can count down **any video on air** instead of one video. With several on air, it counts down the one with the most time left. |
| 2026-12-15 | Release v0.8.0 | Samuel tested everything but the DeckLink items (those he tests at church). After the two follow-ups: release to `test` and straight on to `main` as stable **v0.8.0**. |
| 2026-12-15 | Order after v0.8.0 | Batch O (FB-38, FB-39) to test first, then FB-10. **M7-10 (fill and key) goes to the end of the list:** the ATEM key isn't needed for at least two months. |
| 2026-12-15 | FB-38: outside text | **Both ways:** ProBS fetches a URL (plain text or one JSON value, every 5 s by default), and other systems can push text through the API. The newest value shows, and the element's own text shows until one arrives. Padding: one value or each side, as a text style key. |
| 2026-12-15 | FB-10: slideshow redesign | (1) A slide is a **mini scene** with its own layers, edited in Edit Canvas; the slideshow stays one element. (2) Slides have a **size set on the slideshow** (1920×1080 default) and are fitted into each layer's box. (3) Each slide shows for the slideshow's interval, its **own time**, or **until its video ends**. (4) A **folder** is a slide entry: one slide per image, live. Old slideshows convert by themselves. (5) One **transition** for the show (Fade 1 s; Cut, Fade, Dip), with a per-slide override. (6) **Same slide everywhere** (one playhead). (7) **Inspector + Edit Canvas:** slide tiles to add, duplicate, reorder, delete and time; double-click edits; a click on air jumps. (8) Derived: slide layers use elements as scene layers do. The plan is on the Trello card. |
| 2026-12-16 | Order after Samuel's cards "Prioritise L-03" and "Dante Audio" | **Finish FB-10 first** (its core was half built), then **L-03 (RTMP streaming to YouTube) and Dante audio** as the next batch, ahead of M8 and the other cards ("M-08" on the card read as milestone M8). |
| 2026-12-16 | Working rules (Samuel moved to a new Claude account) | **Same as before:** Claude commits and pushes to `dev` and `feat/*`/`fix/*`, merges its own PRs into `dev`, merges `dev` → `test` PRs to publish an rc per batch, and updates Trello. Promoting to `main` only after Samuel has tested and said OK. |
| 2026-12-16 | Dante: how the sound reaches the Mac | Through **Dante Virtual Soundcard** on the Mac, so it is a normal macOS sound device with many channels. |
| 2026-12-16 | Dante (FB-41): how the sound is used | **An element placed in scenes** (a "Live sound" element, like a camera's sound): heard only while a scene with it is on air. Not an always-on input per screen. |
| 2026-12-16 | L-03: starting the stream | A **Stream output** on the screen that goes to YouTube (Screens & Outputs: server, stream key, 1080p H.264 at 6 Mbps by default), with **its own Start/Stop** (toolbar, API, Companion), separate from the screen's on/off dot. Recording to a file is not asked for now. |
| 2026-12-16 | Order of the other new cards | FB-10, then **batch P** (FB-40 inspector scroll, FB-43 DeckLink top left), then **batch Q** (FB-41 Dante, L-03 streaming), then FB-42 (paths). |
| 2026-12-16 | Working while Samuel is away | Finish FB-10, then every To Do card, then the Backlog (not the **Icebox**: an Icebox card comes back only when a To Do item needs it, with an explanation). **Release to `test` per finished feature batch**, and move its cards to Testing with a comment: what was built, how to test it and the rc it is in. Don't stop for questions; decide with the recommended option and record it. |
| 2026-12-16 | L-02 scope | Only a **strip per sound source** in the Audio tab (video, Live sound/Dante, camera, NDI…): level, mute, meter, delay, next to each screen's master. No routing matrix and no filters for now. |
| 2026-12-16 | FB-10 and themes | **Themes change nothing on a slideshow.** Folder and images slides look the same in every theme; designed slides follow themes through their own layers' elements. (Before FB-10 a theme could swap a slideshow's folder; that is dropped.) |
| 2026-12-16 | M8-04 user manual | **English, Markdown in the repo** (`docs/manual/`: operator guide and setup guide), opened from Help → ProBS Manual (on GitHub). |
| 2026-12-16 | FB-42: projects moving between Macs | **Both:** a **media folder per Mac** (paths inside it are saved relative to it) and a **replace dialog** for missing files (and File → Replace File Paths…), one undo step. |
| 2026-12-16 | L-03 feedback (Samuel's Trello remark after rc.4) | The stream lives **on its screen, not in the toolbar**: a small **stream icon** next to the screen's link and settings icons, only on screens with a stream output. Grey when off (a click starts the stream); **green** while it streams well, **orange** on a bad connection, **red** with no connection. Hover shows the time on air and the bitrate; a click shows the same with **Stop stream** at the bottom. The screen's **on-air dot** also starts the stream and turns green while it runs; turning the dot off while streaming asks *Stop the livestream?* and then **stops both** (outputs and stream). ⌘. still never stops a stream. |
| 2026-12-16 | Slideshow feedback (inbox card "Slideshow bugs & fixes") | **Every slide is a mini scene, one per image.** A folder or picked images become **one slide per image**, each starting with its image as one full-slide layer (movable, with room for text on top); these image elements stay **out of the Elements library**. A slideshow **keeps following** its folders: new images join as new slides (name order, after that folder's slides); slides of deleted images go, unless layers were added to them (then they stay and show *File not found*); slides deleted by hand don't come back. No slideshow inside a slide (greyed out in the slide's +). **Edit Slideshow** (Inspector button, right-click in the library or on a layer) opens the canvas editor with **SLIDES** (vertical thumbnails) where ACTIONS are; a click edits that slide. Adding an empty slide keeps the Inspector open. Replaces FB-10 decision (4) ("a folder is a slide entry"). |
| 2026-12-16 | FB-44: scale to fit as the default for media (inbox) | **Own shape, fitted.** A new image or video layer (in a scene, on a slide, on a screen) takes the media's own proportions, as large as fits the canvas, centred, rotation 0. The picture never stretches: a per-layer **Scale** setting is **Fit** (default for new media: fitted inside its box if the box is reshaped), **Fill** (cropped to fill the box) or **Stretch**. **Reset to Original** (layer right-click and the Inspector's Transform) puts back the media's proportions and 0° rotation, keeping the layer's centre and width. Copy/paste keeps the copied layout. Layers in existing projects keep their look (Stretch) until changed. |
| 2026-12-16 | FB-45: alphabetical order (inbox) | **A–Z only**, in natural order ("Element 2" before "Element 10", case ignored), wherever there is no fixed order: the Elements tab, the Audio tab's strips, From Library, element pickers. In the Elements tab **the built-in elements stay first**, then the project's elements A–Z. Lists with an order of their own (screens, scenes, themes, playlists, slides) keep it. |
| 2026-12-16 | FB-46: ↑/↓ between songs (inbox) | ↓/↑ go to the next/previous song or passage of the playlist **and show its first slide** (Samuel). ← → keep stepping slides. `playlist.next`/`.previous` get `show`. |
| 2026-12-16 | FB-47: simpler web remote (inbox) | No stream Start/Stop in the remote: a small coloured stream icon top left. Slideshows become a third tab (slideshows used in scenes, in scene/screen/layer order; on air in red), the picked one with Prev/Play-Pause/Next and its slides as thumbnails top to bottom; **tapping a thumbnail goes to that slide** (Samuel). |
| 2026-12-16 | FB-48: vertical video shows horizontal (inbox, bug) | A video's track rotation (phones store portrait video as landscape frames with a quarter turn) is applied: the size and every frame come out upright, as in Finder/QuickTime, so new layers and Reset to Original get the portrait shape. Layers turned by hand before keep their rotation (Reset to Original fixes them). |
| 2026-12-16 | FB-49: Lyrics and Bible playlist integration (inbox) | A round-arrow button next to each playlist imports from Samuel's apps: Voordienst's released setlists from today on (songs matched by title, then original title; **missing songs skipped and listed**), and Vertaling's services → **one sermon file** → its references (**readings ticked**, quotes and mentions optional, duplicates once, read in the translation in use). **Import and Replace** is the default, **Add at End** the plainer option; one undo step (`playlist.import`). Settings → Integrations: **editable addresses** (prefilled) and API keys in the Keychain, with Test (ADR-029). |
| 2026-12-16 | FB-49 tweaks (Samuel's test of rc.12) | (1) A title without an exact match takes the **closest library title** (similar spelling, words in common, or one title holding the other; at least 0.6 alike), shown in **amber with the Voordienst title**, and is imported. (2) **Change…/Choose…** per song searches the library by hand, with Don't Import and Back to the Match. (3) **Select All** (and Readings Only) for the references. (4) Each sermon file shows **when it was uploaded or last changed**, in local time with "N days ago". |
| 2026-12-17 | FB-50: keep the file path, even when the file moves (inbox, bug) | **The path is the reference, never the file.** A file moved, renamed or deleted is not followed: its picture goes (layers transparent) and the Inspector's File row shows a warning sign whose tooltip says "File not found at <path>". A new file at the same path shows by itself (Samuel's workflow: images in Afbeeldingen, archived when done, new ones with the same names). |
| 2026-12-17 | FB-51: Space as the Transition key (inbox; answers the M8-04 question) | **Space = Transition All**, only while a screen is in Studio mode; in Direct mode it does nothing. Space no longer steps lyrics or Bible slides (→ ← and the page keys still do). |
| 2026-12-17 | FB-52: missing font options (inbox) | **As in ProPresenter:** pick the family, then its typeface (weight and italic) from a dropdown per family, with quick toggles for bold, italic, underline and strikethrough and the size below. Bold makes the text at least Bold (700); old projects look the same. |
| 2026-12-17 | FB-53 major UI overhaul: look (round 1) | **macOS dark controls** (grey filled rounded buttons and fields, segmented pills, the accent for what is selected) in a ProPresenter-like layout, one shared widget set. **SF Symbols** drawn by macOS, **SF Pro** (SF Mono for numbers) from the system (ADR-030). **Icon-only with tooltips** for common actions (add, remove, settings, play/pause, reset, lock, eye, undo/redo, align, link); text stays where an icon would be a guess (Transition, Clear All, Restore). **Dark only**; the **Mac's accent colour**, Live red and Preview green fixed. |
| 2026-12-17 | FB-53: Inspector (rounds 2–3, Samuel's points 1–6) | Sections with **thin lines and foldable** (chevron, remembered per section). Header **"Inspector · <layer name>"** (the element's name when the layer has none; click to rename); no kind or file line. Transform: **X Y / W H** in equal fields with right-aligned digits, a **chain icon** between W and H locking proportions, **Rotation** below with the same width, labels in one left column; **six align icons** (left, centre, right, top, middle, bottom): one layer to the screen, several to **the selection's outline** (no distribute or match size). Scale: a **segmented pill** (Fit · Fill · Stretch) lined up with the fields. **Opacity**: label left, slider lined up, its track **white fading in over a checkerboard** filled up to the value, a % field at the right. Overrides: **the blue dot is the button** (menu: Reset to element / Use for every layer); no Reset/Use Everywhere buttons in rows. Raw property keys disappear: every setting gets a label in its own section; the element's settings (file, video, slideshow) are an **"Element" section, folded by default on a layer**. |
| 2026-12-17 | FB-53: screen columns (round 4, checklist item 1) | **One preview height for every column**, so everything below lines up. A screen wider than its column: **View ▸ Previews: Fit (default) / Fill** (Fill cuts the sides; the area's height is the same either way). The height is changed by **dragging the bottom edge** of a preview (any column, all follow); column width stays separate. **Live and Preview equally tall**, one handle. |
| 2026-12-17 | FB-53: one scene column (round 5, checklist item 2) | A View option: a **scene bar left of the screens, full height**, every scene and section, width draggable, **Transition All on top in Studio mode**. **Linked screens** drop their own scene list (Live/Preview, Layers and Actions full width); unlinked screens keep scenes and layers side by side. With the bar, linked columns have **no Transition button of their own**. A column whose screen leaves the selected scene out says **"Not on this screen"** in its Layers, with a button to add it. |
| 2026-12-17 | FB-53: rest of the app (round 6–7) | Toolbar: **Undo/Redo arrow icons**; **Open/Save only in the File menu**; Transition and Theme as **icon pop-up buttons**; no "— Edited": a **dim dot after the project name** while unsaved (tooltip "Unsaved changes") plus the close button's dot. Dock: **tab icons + label**, **kind icons on element tiles** and an icon segmented filter, **timer buttons as icons**, **+ Scene / + Section as one + menu**. Column header: **no "Not connected" text** (the dot's colour, details on hover), **smaller LIVE/PREVIEW pills** with only the scene name, and the per-screen **Transition only in Studio mode, only for unlinked screens, as a slim bar between Preview and Live**. Also: a **quieter status bar** (dot, API state, Inspector toggle; GPU and version move to About), **kind icons on layer rows**, **Settings with an icon sidebar** like System Settings, **SF Symbols in menus**. Rollout: **one big release** (no mockup first). |

## 3. Derived functional rules

1. **Scene creation:** creating a scene adds an empty scene instance to every screen.
   - A screen can mark a scene as **excluded**. Linked switches to that scene then leave the screen on whatever it is showing.
2. **Linked groups:** clicking a scene in any linked column cues it on all linked screens.
   - Studio-mode screens put it in **Preview**. Direct-mode screens take it **Live** immediately.
   - **Transition All** takes every linked studio screen's preview live together.
   - Each screen's own Transition button affects that screen only.
   - *Open point:* confirm with Samuel whether direct-mode screens in a linked group should instead wait for Transition All.
3. **Elements and sources:** a source (image, video, timer, …) is defined once and can be placed in any scene on any screen.
   - Each placement has its own transform (position, size, crop, rotation, opacity) and optional **property overrides**.
   - A video placed on several screens shares one decoder, so it stays frame-synced.
4. **Component inheritance:** each property of a placed component is either *inherited* from the global definition or *overridden* for that placement.
   - Changing the global value updates every placement that inherits it.
   - "Reset to global" removes the override.
5. **Live media:** image, video and slideshow sources watch their files or folders.
   - On change, the new content is decoded off-thread and swapped in on the next frame.
   - A half-written file keeps the last good frame and is retried.
   - Dropbox online-only placeholders trigger a visible warning.
6. **Lyrics:** clicking a slide updates the Current/Next lyric components everywhere. It never switches scenes.
   - Commands: show slide N, next, previous, clear.
7. **Bible:** a selected passage is split into slides (one verse each, or fitted by length).
   - Verse text and reference components update together.
8. **Stage messages:** messages are defined and shown or hidden globally. They appear only where a Stage Message component is placed.
9. **API parity:** every user action is a serializable command, and the UI uses the same command bus as the API.
10. **Updates:** never install while outputs are engaged. The channel is selectable (Stable or RC).

## 4. Still to collect from Samuel

- [ ] The real resolution and refresh rate of each screen: LED wall, side screens, stage, livestream. (2026-12-12: mixed / not sure yet; new screens default to 50 fps and each screen is set individually.)
- [x] The exact DeckLink model and connectors in use ("8K Duo" could be the DeckLink 8K Pro or the Duo 2). Is it in a Thunderbolt enclosure? **Answer (2026-12-14): DeckLink 8K Pro.**
- [x] Bible translations: HSV, KJV and WEB (decided 2026-12-13, see Later decisions).
- [ ] **HSV file:** the church reads from the HSV, which is licensed (Gereformeerde Bijbelstichting). ProBS needs it as a Zefania XML, OSIS or USFM file the church may use (ask the GBS for a presentation licence and file). Until then the bundled Statenvertaling is the Dutch text.
- [x] ProPresenter version: 7 on a Mac (decided 2026-12-12, see Later decisions).
- [ ] The current livestream chain (ATEM? a separate encoder PC?), to confirm the DeckLink/NDI output setup.
- [ ] Should outputs come back on air by themselves after ProBS restarts (e.g. after a crash)? For now every launch starts with outputs off and ⌘1 engages them all (ADR-017).
- [ ] Video playback (provisional default, M2-06, the usual OBS/ProPresenter behaviour): a video starts from the beginning when its scene goes on air on some screen, keeps playing while it stays on air (also while a scene with the same video replaces it), and stands on its first frame in Preview. Looping is per video (default on). `media.play`, `media.pause` and `media.restart` work over the API. Confirm, or say what the church needs (e.g. keep the position when a scene comes back).
- [x] Direct-mode screens in a linked group take scenes live immediately (decided 2026-12-12, see Later decisions).
- [x] **Several outputs per screen** confirmed (2026-12-12, ADR-011).
- [ ] Review the mockup canvas and give feedback (it goes in the `UI.md` feedback log).
- [x] UI font: decided 2026-12-12, ship Inter and JetBrains Mono (see Later decisions in §2).
