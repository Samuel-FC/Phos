# ProBS — UI Concept & Mockups

## Sources of inspiration
- **The original sketch:** `Mockup/ProBS - v0.jpeg`. It has four columns (LED wall, Side screen, Stage, Livestream). Each column has **Live** at the top, a **Transition** button, **Preview** below it, and a lower split with the **scene list** on the left and the **elements/layers** of the selected scene on the right. The livestream column shows a slideshow with child slides and background audio.
- **OBS Studio:** Studio Mode (preview and program with a transition in between), the Scenes and Sources docks (source order = z-order), transform handles on the preview, dockable panels.
- **ProPresenter:**
  - A slide grid coloured by group (Verse, Chorus, Bridge), clicked to go live.
  - Clear buttons for each layer.
  - Timers and Messages panels.
  - Stage display layouts with current/next lyrics, clock and countdown.
  - A library with search.

We take *patterns* from these apps, never their branding, artwork or exact layouts.

## Main window anatomy
```
┌ Toolbar ─────────────────────────────────────────────────────────────────────────────┐
│ ProBS ▸ project   [Studio | Direct]  Transition: Fade 0.5s  [TRANSITION ALL]  [Clear▾] │
│                                                 outputs ● engaged   CPU 18%  ⟳ update │
├──────────────┬──────────────┬──────────────┬──────────────┬──────────────────────────┤
│ LED wall  🔗 │ Side screen🔗│ Stage     🔗 │ Livestream 🔗│  Inspector (contextual)  │
│ 3840×1080·50 │ 1920×1080·50 │ 1920×1080·50 │ DeckLink 1·50│  Transform / Source /    │
│ ┌ LIVE ────┐ │ ┌ LIVE ────┐ │ ┌ LIVE ────┐ │ ┌ LIVE ────┐ │  Style (● overridden     │
│ └──────────┘ │ └──────────┘ │ └──────────┘ │ └──────────┘ │          ○ inherited)    │
│ [Transition] │ [Transition] │  (direct)    │ [Transition] │                          │
│ ┌ PREVIEW ─┐ │ ┌ PREVIEW ─┐ │              │ ┌ PREVIEW ─┐ │                          │
│ └──────────┘ │ └──────────┘ │              │ └──────────┘ │                          │
│ Scenes│Layers│ Scenes│Layers│ Scenes│Layers│ Scenes│Layers│                          │
├──────────────┴──────────────┴──────────────┴──────────────┴──────────────────────────┤
│ Dock tabs: [Lyrics] [Bible] [Media] [Timers & Messages] [Audio]                       │
│ e.g. Lyrics: song search │ slide grid coloured by group │ current/next preview        │
└───────────────────────────────────────────────────────────────────────────────────────┘
```
- **Column header:** screen name, output badge (Placeholder, Display name, DeckLink port, NDI), canvas size and fps, link toggle 🔗, mode override (Inherit/Studio/Direct), output engaged state. *Simplified by FB-12: see "Implemented (FB-12: UI simplifications)".*
- **Monitors:** Live has a red frame and Preview a green frame, matching the sketch's colour hints. Double-clicking opens the canvas editor.
- **Scene list:** the scene live on this screen is shown red, the preview scene green. Excluded scenes are greyed out with a strike-through.
- **Layer stack:** ordered top to bottom (top = front). Each layer has eye and lock toggles. Components show a badge (⏱ timer, ♪ lyrics, ✝ Bible, 💬 message). Slideshows expand to their child slides.
- **Global controls:** Studio/Direct toggle, global transition, **TRANSITION ALL**, Clear menu (clear lyrics, clear Bible, clear messages, clear all to black or logo).

## Key flows
1. **Switch scene (linked, Studio):** click "Prayer" in any linked column. Every linked studio screen shows Prayer in Preview, and direct screens cut live. Press TRANSITION ALL (or the Stream Deck button) to take everything live.
2. **Edit an element on one screen:** select a layer. The inspector shows its properties: inherited ones with a hollow dot, overridden ones with a filled dot. Changing the font size on Stage only creates an override, and "Reset" goes back to global.
3. **Lyrics:** in the Lyrics tab, search for a song and click a slide. The Current and Next lyric components update on every screen where they are placed. No scene change happens (see REQUIREMENTS).
4. **Bible:** type `Joh 3:16-18`, pick a translation and click a verse. The Verse and Reference components update.
5. **Stage message:** type "5 min" and click Show. It appears only where a Stage Message component is placed.
6. **Update:** a badge appears in the toolbar. The dialog shows the changelog, and Install is disabled while outputs are engaged.

## Implemented (M0: app shell, updates, licences)
- **Theme:** `crates/probs-app/src/theme.rs` holds the mockup palette (backgrounds `#0f1115`/`#171a20`/`#1d2128`, border `#2f3540`, text `#e6e8eb`/`#a3abb7`, accent `#8ab4f8`, live `#c62a2f`, preview `#6fdc9f`, warning `#f2c94c`). Always dark (ADR-014).
- **Menu bar:** ProBS (About, Check for Updates…, Settings… ⌘,, Services, Hide…, Quit ⌘Q), Window (Minimize, Zoom, Full Screen, Bring All to Front), Help (ProBS on GitHub, Reveal Logs in Finder).
- **Window:** placeholder workspace with the name and version, and a status bar (status dot, "Update available: X" badge when a check found one, GPU, version).
- **About ProBS:** icon, version, licence line, GitHub link, GPU, and **Licences…**: ProBS's GPL-3.0 and SDK exception, the NDI and DeckLink trademark notices, the font licences, and every Rust crate under its licence text (collapsed entries).
- **Update dialog** (mockup board 5, M0-13): title with LATEST or PRE-RELEASE chip, "You have X · channel · published date", Stable/Release Candidate channel cards (clicking one re-checks), WHAT'S NEW rows with NEW/FIX/PERF/MISC chips, the red live-guard banner while outputs are engaged, and the buttons Skip This Version, Later, Install on Quit and **Install & Restart** (blue; grey and disabled while engaged). It also has states for checking, up to date, downloading (progress bar, Hide) and errors (Try Again).
- **Settings… (⌘,):** for now only Updates: the channel cards, "Check for updates automatically after launch", Check Now and a link to all releases. The full Settings board (screens, outputs) arrives with M2.
- **Fonts:** Inter 4.1 for the UI (Regular, and SemiBold through `fonts::semibold()` for titles, because egui's `strong()` only changes the colour) and JetBrains Mono NL 2.304 for numbers, versions and timecodes (`fonts::mono()`). Text sizes: body and buttons 13 pt, small 11 pt, headings 18 pt semibold, monospace 12 pt.
- **Feedback 2026-12-12:** Samuel checked the menu bar and dialogs in the running app: everything works as described.

## Implemented (M1: operator workspace)
- **Toolbar:** project name with "Edited", Studio/Direct, **TRANSITION ALL**, Clear All, and on the right Open…, Save, Undo and Redo. *Changed by FB-12.*
- **Screen columns** (resizable with the handle between columns, scroll sideways; each column scrolls vertically): name, Linked/Unlinked chip, Settings (name, canvas, frame rate, mode Project/Studio/Direct, move left/right, delete), "Placeholder · size · fps · mode", the LIVE monitor (red), Transition and the PREVIEW monitor (green) on Studio screens, then Scenes and Layers. "+ Screen" after the last column. *Changed by FB-12.*
- **Monitors** show a wireframe of the scene until M2 renders it: colour elements filled, text and media as outlined boxes with their text or name.
- **Scenes:** click cues (preview on Studio screens, program at once on Direct screens, on every linked screen), double-click takes. The live scene is red, the preview scene green, excluded scenes struck through. Context menu: Rename…, Colour, Move Up/Down, Exclude/Include on This Screen, Delete Scene.
- **Layers:** top of the stack first, visibility checkbox, select to inspect, drop elements from the library. Context menu: Bring Forward, Send Backward, Lock, Copy Layers to Screen ▸, Remove Layer. Backspace removes the selected layer.
- **Inspector:** transform (X, Y, W, H, rotation), opacity, Properties with a filled dot (overridden here) or hollow dot (inherited) and Reset, then the element's Global defaults.
- **Bottom dock** (egui_dock, layout kept): Elements (library: "+ New Element" for colour, text, lyrics, Bible, stage message, image…, video…; drag onto a layer stack; rename and delete), and placeholder tabs for Lyrics, Bible, Media, Timers & Messages and Audio.
- **File menu:** New Project ⌘N, Open… ⌘O, Save ⌘S, Save As… ⇧⌘S. ⌘Z and ⇧⌘Z undo and redo when no text field has focus. The window title shows the project and "Edited".
- **Status bar:** refused commands show for a few seconds in yellow; "API on port 7070".

## Implemented (M2 so far: render engine and outputs)
- **Monitors** show the real rendered canvases (the render thread's textures, no copies). Above the live monitor: frames drawn per second, CPU and GPU time and dropped frames, or "Idle" when nothing changes.
- **Toolbar:** "Transition: Fade · 0.5 s" picks the default transition (Cut, Fade, Dip to colour, with duration and colour); **To Black** and **To Logo** cut every screen at once and **Restore** (yellow) fades back; **Engage Outputs** / **OUTPUTS LIVE** (red) puts every output on or off air. *Changed by FB-12.*
- **Screen columns:** the info line names the outputs ("Placeholder" without any); a chip next to Settings shows **On air** (red), **Off** or **Not connected** (yellow) and toggles the screen's outputs. Under the live monitor: To Black / To Logo for that screen (Restore while it is cleared; the monitor label reads LIVE · BLACK or LOGO), and the screen's own transition if it has one. *Changed by FB-12.*
- **Screen settings:** Transition (Project default or Own, with kind, duration and dip colour), Logo (an image element, for To Logo), and Output: each output with On air / Off / Not connected, Engage/Disengage and Remove, plus "Add display…" listing connected displays (the one with this window is marked).
- **Outputs menu:** Engage All Outputs ⌘1, Disengage All Outputs ⌘. (also the way back when an output covers the control window).
- **Canvas editor** (double-click a Live or Preview monitor, or "Edit Canvas…" on a scene): replaces the columns with the scene at full size, its layer stack on the left (drop elements there) and the inspector on the right. Click selects, drag moves, eight handles resize (the opposite corner stays put, also on rotated layers; ⇧ keeps proportions), the knob above rotates (straightens within 3° of a quarter turn; ⇧ 15° steps), arrows nudge 1 px (⇧ 10 px). Moving snaps the layer's edges and centre to the canvas edges and centre and to the other layers (pink guide lines); ⌘ while dragging places freely; Snap can be turned off. "Safe areas" shows action safe (93 %), title safe (90 %) and the centre. A red ON AIR badge warns when the scene is live on that screen, because every change shows at once. The footer shows X, Y, size and rotation. Esc or Done closes it. Locked layers can be selected but not moved.
- **Audio:** "+ New Element" → Audio… (mp3, m4a, aac, wav, aiff, flac, caf). It has the same controls as a video and plays on the sound outputs of the screens where its scene is on air. Screen settings → Audio has a gain slider (−60 to +12 dB; double-click for 0 dB) and Mute. Output → "Add Sound Output" lists the Mac's audio devices, and they engage with the displays.
- **Video:** "+ New Element" → Video… (mp4, mov, m4v). The inspector shows position and length ("0:12 / 1:30"), Play/Pause, Restart and Loop, and the reason when a file cannot play (also on the element card). A video starts from the beginning when its scene goes on air.
- **Slideshows** (as first built in M2-12; FB-10 below replaced the Inspector): "+ New Element" → Slideshow from Folder… (follows the folder: new files join in name order) or Slideshow from Images…. The inspector shows the folder or the number of images, "Slide 3 of 12: name", Previous / Pause (Play) / Next, Each slide (seconds), Dissolve (seconds, 0 cuts), and a Slides list where a click shows that slide. Element cards warn "Folder not found" or "No images yet". The same slideshow shows the same slide on every screen.
- **Images:** element cards and the inspector show a file's problem in yellow (File not found, Online-only in Dropbox, Cannot read). The inspector shows the file name and "Change…" picks another file.

## Implemented (M3: shared components)
- **Timers & Messages** dock tab. Left, **Timers**: each timer's time in large digits (red once a countdown reaches zero), its name and kind ("Countdown · 5:00", "Until 10:30", "Stopwatch"), and Start/Stop, Reset, −1 min, +1 min, **Presets** (1 to 60 minutes, for countdowns) and "…" (Edit…, Delete). "+ New Timer" makes a Countdown, Countdown to a time or Stopwatch and opens its form: Name, Kind, Length ("5:00" or minutes) or Time ("10:30"), and "Count into overtime past 0:00". A countdown to a time has no Start or Stop: it follows the clock.
- Right, **Stage messages**: a quick message field with Show and Save, the hint about `{Timer name}`, the message on air (ON AIR, as the screens show it, with Hide), and Saved messages, each with its name, its text (edited in place), Show/Hide and "…" (Rename, Delete). "+ New Message" adds one.
- **New Element** gains **Clock** and **Timer ▸** (one entry per timer). A timer element's inspector has "Shows [timer]"; clock and stage message elements explain what they show.
- **Text style** inspector section for every text-based element (text, timer, clock, stage message, lyrics, Bible), in groups: Font (family from this Mac's fonts, size, colour, bold, italic), Layout (align, vertical, line height, shrink to fit), Outline, Shadow, Box, and per kind Timer (format, colour at zero), Clock (format) or When it changes (crossfade). On a layer, a filled dot marks a value overridden for that placement, with Reset and **Use Everywhere** (make it the element's default); on an element, the values are the global defaults.

## Implemented (M4: lyrics)
- **Lyrics** dock tab, in three columns:
  - **Songs:** a search field (title, authors and lyrics; accents don't matter; Enter picks the first match) and the song list ("Title · Authors"). Click selects a song (nothing goes on air), double-click opens the editor, right-click has Edit…, Export as OpenLyrics… and Delete (with a confirmation). Below: **+ New Song** and **Import…** (Song Files… or Folder…, which starts in ProPresenter's Libraries folder). An import shows a progress bar and then "Imported N songs. M were already in the library, K could not be read", listing the files that failed.
  - **Slides:** the song title, the **arrangement** picker (its arrangements and "Each section once") and Edit…. The slide grid follows the arrangement, repeats included: each tile has a bar in the section colour with its label ("Verse 1 · 2") and its number in the order, and the slide text. The slide on air has a red border; after Clear it keeps a grey one. Clicking a tile shows it.
  - **On air:** CURRENT and NEXT as text, and ◀ Previous, Next ▶ and Clear. Clicking a slide changes only the lyric elements, never the scene.
- **Keys:** →, ↓, Space and Page Down show the next slide; ←, ↑ and Page Up the previous one, anywhere in the workspace, except while typing, in the canvas editor, or when a control has keyboard focus (Esc clears it).
- **Song editor** window: Title, Authors, Copyright, CCLI number; Lyrics as tagged text (`[Verse 1]`, a blank line starts a new slide); Arrangements, one per line ("Default: Verse 1, Chorus, Verse 2, Chorus"); "Starts in" (the arrangement a song opens in); and a live preview of the sections and slides in their colours. Errors (no title, an arrangement naming a section that doesn't exist) show under the fields.
- **Elements:** New Element has Lyrics (current) and Lyrics (next); their inspector says what they show. Next lyrics has a Text style group "Next lyrics → Shows: The whole next slide / The first line of the next slide", per placement.

## Implemented (M5: Bible)
- **Bible** dock tab, in three columns:
  - **Passage:** a Reference field ("Joh 3:16-18 · 1 Kor 13 · Ps 23"; Dutch or English book names). While typing it shows what it finds ("Johannes 3:16-18 · 3 verses · press Enter") or why not ("Psalm 151 is not in the Statenvertaling"), and Enter picks it (nothing goes on air yet). Below: the **Translation** picker (remembered between launches; switching while a verse is on air shows the same verse in the other translation), **Slides** (One verse per slide, or Combine verses up to N characters), and **Search** (words, accents don't matter; click a result to pick that verse). **Translations…** at the bottom.
  - **Verses:** the passage title and translation, and a tile per slide with its short reference ("Joh 3:16") and text. The slide on air has a red border, a grey one after Clear. Clicking a tile shows it.
  - **On air:** CURRENT and NEXT with the full reference and translation, and ◀ Previous, Next ▶ and Clear.
- **Keys:** the arrow keys, Space and the page keys step the Bible or the lyrics, whichever was picked or shown last.
- **Translations** window: each translation with its abbreviation, name, language and rights (hover); bundled ones are marked and can't be deleted. **Import File…** (Zefania XML, OSIS, USFM) and **Import USFM Folder…** read on their own thread, then a form asks for the name, abbreviation and language before adding it.
- **Elements:** New Element has Bible verse and Bible reference. The reference has a Text style group "Reference": Book name (Full "Johannes 3:16" / Short "Joh 3:16") and Show the translation, per placement.
- **About → Licences** lists the bundled Bible texts with their sources and rights.

## Implemented (feedback batch A)
- **Canvas editor:** Done and Esc no longer crash (FB-01).
- **Elements tab:** every tile has the same size and wraps to the next row; long names end in "…" with the full name on hover (FB-02).
- **Screen columns:** each column keeps its own width (drag the handle on its right; saved per screen in `workspace.json`). Screen, scene and layer names are cut off at the column width, with the full name on hover (FB-03).
- **Scenes:** right-click → **Duplicate** ("<name> copy" below it, with every screen's layers) and Colour → **None** (FB-04, FB-06). **Drag a scene** up or down in any column; a blue line shows where it lands, and every column follows (FB-07).
- **Layers:** **drag a layer** to restack it on that screen; the top of the list is the front (FB-07). This also works in the canvas editor's layer list.
- **Inspector:** hidden when nothing is selected; × closes it and clears the selection; selecting a layer or element brings it back. **Inspector** in the status bar and **⌥⌘I** show or hide it (FB-05).

## Implemented (feedback batch B)
- **Selection:** a click on an empty spot of the screen columns (or of the Elements tab) clears the selection, so the inspector closes, as in the canvas editor (FB-05 follow-up).
- **Canvas editor:** with **Safe areas** and **Snap** on, layers also snap to the action-safe and title-safe borders, with the guide line shown (FB-11).
- **Sections (FB-08):** **+ Section** under a scene list adds a header at the end (and asks for its name); a scene's right-click → **New Section Here** puts a header right above it. A header shows its colour, ▸/▾, title and scene count. Click it to fold its scenes away in every column; while folded, a red or green dot says one of its scenes is live or in preview on that screen. Right-click a header: Rename, Colour (with None), **New Scene Here**, Delete Section (the scenes stay and join the section above). Drag a header to move the section with its scenes: onto another header, or **between any two scenes**, where the scenes below the drop line (up to the next header) join it (2026-12-14); drag a scene onto another section's rows or onto a header to move it there (just below a header: first in it; just above: last in the section before). A scene's right-click also has **Move to Section ▸**. **+ Scene** now puts the new scene right below the scene the column shows, in its section.
- **Scene items (FB-09):** the **+** next to LAYERS makes a new element and places it in that scene at once: Text, Colour, Image…, Video…, Audio…, Slideshow from Folder…/Images…, Timer ▸, and the built-in ones. **From Library ▸** places an existing element. **Built-in elements**: Current and Next lyrics, Bible verse and reference, Clock and Stage message exist once per project, are no longer in the Elements tab or under + New Element, and are placed with +; their style stays per placement. Older projects with more than one of them are merged on opening, each placement keeping its look.
- **Copy and paste (FB-09):** **⌘C** copies the selected layer; **⌘V** pastes it as the same element (same position, scaled to the canvas, size and style) into the scene of the column worked in last, or of the canvas editor; **⇧⌘V** pastes an independent copy ("<name> copy"). Both are undoable, and also in the layer's right-click menu and the + menu. There is no Edit menu on purpose (it would take ⌘C/⌘V from text fields).
- **Elements tab (FB-09):** chips All · Text · Image · Video · Audio · Slideshow · Colour · Timer, and a search field.

## Implemented (M6: API and control)
- **Settings → Remote control:** the **web remote's address** on this Mac's network with Copy and Open (with the token on, both carry it, so the link connects at once), **Companion: Download** (the module package of this version, from its GitHub release), the port (Apply restarts the API) with a link to the API docs, and **Require token** (off by default) with the token, Copy, **Edit** (type your own, e.g. an easy password; 1–64 characters, no spaces) and New Token.
- **API docs** at `http://<Mac>:7070/api/docs`: every route and command, with Send/Run buttons. A thumbnail shows as the picture.
- **Web remote** at `http://<Mac>:7070/remote/` (or just `http://<Mac>:7070`), as in the mockup's Remote board: scenes (tap to put on air, also in Studio mode since FB-17; red LIVE, green PREVIEW for a scene cued at the desk), Transition All, lyrics Prev/Next/Clear and the selected song's slides to tap, Bible Prev/Next/Clear, timers Start/Stop/Reset, saved stage messages and a typed one. One column on a phone; two on an iPad (scenes, timers and messages left; lyrics and Bible right). It asks for the token when one is required, shows refusals at the bottom, and reconnects by itself (at once when a phone wakes).
- **Companion module:** import `companion-probs-<version>.tgz` from the release on Companion's Modules page, add a ProBS connection, and drag the presets onto a page (`integrations/companion-module-probs/companion/HELP.md`).

## Implemented (FB-12: UI simplifications)
- **Column header:** a dot, the name, a chain-link icon and a gear. The dot is green while the screen's outputs are on air, and a red ring with a black middle when off (placeholders too); a click puts them on air or takes them off. On a placeholder the click opens the screen's settings, where a display is added. Amber with "Not connected" means it is on air but a display is unplugged. The chain is lit while the screen is linked; a click links or unlinks it. The gear opens the screen's settings.
- **Screen settings → Details:** what the header used to show: outputs, canvas, fps and mode, and the render figures (fps, CPU, GPU, dropped frames).
- **Toolbar:** title, Transition All, Clear All, the transition, Open/Save/Undo/Redo. Studio/Direct, To Black, To Logo and Engage Outputs are gone. Restore still appears while a screen is in panic (started from Companion or the API, which keep To Black and To Logo).
- **View menu** in the menu bar: Studio and Direct for the project (checked: the one in use). A screen can still have its own mode in its settings. *(First a Settings tab; moved after Samuel's test, 2026-12-14.)*
- **Settings** has tabs: Remote Control, Updates and Permissions.
- **Fewer texts (2026-12-14):** explanations are tooltips on the control they explain (Require token, the web remote's address, Check automatically, an element's kind in the inspector, Global defaults, the song editor's Lyrics and Arrangements, the stage message field, Import File in Bibles) or placeholders in empty fields; the rest went (the permissions note, the update signature note, the Elements hint, the canvas editor's help while a layer is selected).
- **Outputs menu** in the menu bar: Engage All Outputs (⌘1) and Disengage All Outputs (⌘.), for an emergency.

## Implemented (feedback batch E)
- **Rename elements (FB-15):** Rename… is on a layer's right-click menu as well as in the Elements library, and the inspector's title (layer or element) renames on click: Enter or clicking away saves, Esc cancels. Each renames the element, so every layer showing it changes.
- **Follow-ups after testing rc.3 (2026-12-14):**
  - Elements library: a click selects an element (Inspector), dragging still adds it to a scene, and right-click opens Rename…, Duplicate (`source.duplicate`), Used in (the scenes using it; click shows that scene's layers) and Delete. A dragged element's name follows the pointer.
  - Song Library: after + or Enter the search field takes the keyboard again with its text selected, so the next title replaces it; ↑/↓ move an outline through the results and Enter adds that one; Esc closes the window (and the Bible windows: Translations… first, then + Passage and Bible Settings).
  - Slide tiles show the section ("Couplet 1") on the left and the slide number on the right, without "· 2".
  - A passage can have **its own translation** (right-click → Translation); the abbreviation shows beside it, and Bible Settings' translation leaves it alone (`playlist.set_translation`).
  - Web remote: **Lyrics and Bible tabs** (music note, book) instead of both sections one under the other, so the scenes stay in view. The remote stays on the tab tapped; it opens on what the Mac presents and a red dot marks a tab with something on screen. Prev/Next Song and Passage are gone from the remote (the playlist is enough; Companion keeps them). Song slides carry their section's colour band and number, as on the Mac.
- **Playlists (FB-13):** the Lyrics and Bible tabs show the project's **playlist** on the left instead of the whole library: click an entry to select it (its slides appear; nothing changes on screen), drag to reorder, right-click to remove (the song stays in the library) or edit the song. A song missing from this Mac's library shows in amber (it is found by title when possible). **+ Song** opens the **Song Library** window: search, **+** adds a song (Enter adds the best match), click previews its slides, double-click or right-click edits, exports or deletes; New Song and Import… are there too. Changing the arrangement of a song from the playlist keeps it for that entry. **+ Passage** opens **Add Passage**: a reference with a live preview and Add (or Enter), and a word search whose hits have **+** (a click puts the verse in the reference field). The **gear** beside the Bible playlist (with the translation in use) opens **Bible Settings**: translation, one verse per slide or combined, Translations…. The web remote shows both playlists with ◀ Prev / Next ▶ Song and Passage and tappable entries, and now the passage's verses too; Companion has the same actions, variables and presets; REST: `POST /api/v1/playlist/{songs|passages}/{next|previous}`.
- **Duplicate… (FB-14):** a scene's right-click Duplicate… opens a dialog with the new name (empty: "<name> copy") and each element of the scene with the screens it is on, set to **Shared** (the same element) or **Copy** (a new element of its own for the duplicate, on every screen that showed it). Built-in elements can only be shared. API: `scene.duplicate` with `copies`.

## Implemented (M7, rc 1: cameras, screen capture, NDI)
- **New elements:** the + of a scene's layers and **+ New Element** have **Camera ▸** (each connected camera or capture card), **Screen capture ▸** (each display, and **Window ▸** with the windows on screen, "App — Title") and **NDI source ▸** (the sources found on the network). Without the NDI Runtime the NDI menu says "NDI Runtime not installed" with **Download…**; without Screen Recording access the window list says so with **Open System Settings**. The Elements tab has an **Inputs** filter.
- **Inspector → Input:** a camera's device and **format** ("Device default", or e.g. "1920×1080 · 50 fps"); a capture's display or window and **Show pointer**; an NDI input's source. Below it, the state: a green dot with the picture size when live, or Starting…, No signal, Not connected, Camera / Screen Recording access is off (with **Open System Settings**), NDI Runtime not installed (with **Download…**), Not in a scene (an input runs while it is placed in a scene). Choosing another device renames an element still named after the old one.
- **NDI out:** a screen's settings have **Add NDI** (once per screen): the output is "NDI · ProBS – <screen>", engaged and disengaged like a display; on air it shows how many receivers watch.

## Implemented (L-01: MCP server, v0.9.0-rc.6)
- **Settings → Remote control:** a row **AI assistants (MCP):** with the address (`http://<this Mac>:7070/mcp`) and **Copy**; hover explains what it is and that the token is needed when "Require token" is on.
- An assistant connected there sees a tool per ProBS command (`scene_take`, `lyrics_next`, …) and `get_status`, and the resources `probs://status` and `probs://state`.

## Implemented (FB-10b: slide tiles, v0.9.0-rc.6)
- **Inspector of a slideshow → SLIDES:** a grid of tiles, as many to a row as fit (at least 104 pt each), at the slideshow's aspect. Each tile shows the slide's picture (a designed slide as designed; a folder or images slide's first image), its number top left, its name and its time below. The slide on air has a red edge and a red number; the selected one a blue edge. Hover shows its kind, time and what a click does.
- Click shows the slide and selects it, double-click edits a designed slide, right-click opens its menu, and a drag reorders (a blue line left or right of the tile shows where it goes).
- Past 60 slides the rest show as rows (number, name, kind and time).

## Implemented (L-02: a strip per sound source, v0.9.0-rc.5)
- **Audio tab:** after the screens' strips and a divider, a strip for each element with sound, in library order: its name, kind (and "· playing" while it sounds somewhere), a meter, a level fader (−60 to +12 dB, double-click for 0 dB), the level in dB and **Mute** (red when on; the meter keeps showing the input so a muted mic can be checked). Live sound and inputs also have **Delay** (ms). Without such elements a line explains which elements get a strip.
- The strip and the Inspector's Sound controls (FB-41) are the same setting (`source.set_sound`), so the API, Companion and the web remote see one value.

## Implemented (FB-42: projects between Macs, v0.9.0-rc.5)
- **Settings → Media:** this Mac's media folder (Choose…, Clear), e.g. the church Dropbox. Set it on every Mac: a project saved on one opens on another with every file under it found.
- **Missing files:** when a project opens with files that aren't on this Mac, a window lists the folders they were in with how many are missing ("12 missing") and **Locate…** per folder. The folder's new place fixes its files and every other missing file found in the same place under it ("16 files found"); the list updates. **Replace File Paths…** and **Not now** close it.
- **File → Replace File Paths…:** From and To (typed or Choose…), "n paths will change", Replace (one undo step).

## Implemented (feedback batch Q, v0.9.0-rc.4)
- **Live sound element (FB-41):** + ▸ Live sound adds an element that plays a Mac sound input in the scenes it is placed in (Dante Virtual Soundcard: pick "Dante Virtual Soundcard" and the channel pair, or one channel for mono). Its Inspector: Input, Channels (pairs first, then single channels), its status, a meter, Level (−60 to +12 dB), Mute and Delay (0–1000 ms, to line the sound up with the cameras). The Elements filter Audio includes it.
- **Livestream (L-03):** Screens & Outputs → **+ Stream** adds a STREAM row (YouTube's RTMPS server prefilled) with Name, Server, Stream key (a hidden field: paste and press Enter; it is saved in the Keychain and a ✓ shows), Size (1280×720, 1920×1080, 3840×2160), Video kbps and Sound kbps. **Start stream** goes live; the row shows "Connecting…", then a green "Live 12:34" with the bitrate sent (orange with "Bad connection" after dropped packets), or a red "Reconnecting" (with why on hover), or "No stream key". **Stop stream** asks "Stop the livestream?" first. Engage and Disengage leave streams alone, and a running stream can't be removed. *Since rc.7 (Samuel's feedback), instead of the toolbar's Go live / LIVE:* a **stream icon** in the screen's header, left of the chain, only on screens with a stream: grey when off (a click starts it), green while it streams well, orange on a bad connection (packets dropped in the last 10 s), red without one; hover shows the time on air and the bitrate, a click shows the same with **Stop stream** at the bottom. The screen's **dot** starts the stream with the outputs and stays green while it runs; turning it off while streaming asks "Take … off air and stop the livestream?" and **Off air and stop stream** does both. The web remote has a LIVESTREAM card (state, GO LIVE, Stop with a confirm); Companion has start and stop actions, Live and Connecting feedbacks, `stream_state`, and GO LIVE / END STREAM presets on separate buttons.

## Implemented (feedback batch P, v0.9.0-rc.3)
- **The Inspector keeps the clicked column in view (FB-40):** a click in a screen's column that opens the Inspector scrolls the columns just far enough that this column ends against the Inspector, so it no longer slides under it. A column already in view doesn't move.
- **DeckLink top left, 1:1 (FB-43):** a DeckLink output's row in Screens & Outputs has a placement next to its mode: **Scaled to fit** (as before) or **Top left, 1:1**.
  - With Top left, the screen goes out pixel for pixel from the top left corner of the picture, with black to the right and below. An LED processor then takes its part of a standard signal.
  - With the "Screen's" mode, it plays the smallest mode at the screen's rate that holds the whole screen. A 3072×1152 wall at 50 fps plays 2160p50.
  - The row says "On air · 2160p50 · top left". It warns **Cut off** when the screen is bigger than the chosen mode.

## Implemented (FB-10: slides as mini scenes, v0.9.0-rc.2)
- **Making one:** + ▸ **Slideshow ▸ Empty** (a scene's + only), From Folder… or From Images… (scenes' + and + New Element). A folder dropped from Finder still makes a slideshow of that folder. Old slideshows open unchanged, as one folder or images slide.
- **Inspector of a slideshow:** "Slide 2 of 5: Welcome" (with the image's name for a folder), Previous / Pause (Play) / Next, **Slide size** (1920 × 1080 by default; each layer fits the slides into its box), **Each slide** (seconds) and **Transition** (Cut, Fade, Dip to colour, with its duration and colour). Then **SLIDES** with **+** (Empty Slide, Folder…, Images…): a row per slide with its number and name, what it is ("Designed · 2 layers", "Folder · 12 images", "3 images") and its time; a red dot marks the slide shown. **Click** shows that slide everywhere; **double-click** a designed slide to edit it; **drag** to reorder; right-click for Edit…, Rename…, Duplicate, Change… (folder or images) and Delete Slide.
- **The selected slide:** **Shows for** the slideshow's time, its own time, or (designed slides) **until its video ends** (the first video on the slide, from its cut-in to its cut-off point); **Comes in with** the slideshow's transition or its own; **Shows** what it is, with Edit… or Change….
- **Edit Slide:** the canvas editor at the slideshow's size: "Edit Slide · Announcements · 1. Welcome · 1920×1080", ON AIR while that slide is live, ‹ › to step to the designed slide before or after, Safe areas, Snap and Done. Its LAYERS have eye, lock, drag to restack and a right-click menu (Rename…, format, Bring Forward, Send Backward, Remove Layer), and a **+** like a scene's (no slideshow inside a slide). Library elements and files from Finder can be dropped on the layers or the canvas (folders are skipped there). A selected layer shows in the Inspector like a scene's layer.
- **On air:** each slide's videos start from their cut-in point when the slide comes up; the next slide's videos and live inputs are opened ahead. Themes change nothing on a slideshow.
- **Web remote and Companion:** a SLIDESHOWS panel on the remote (per slideshow: the slide shown, ◀ Prev, Play/Pause, Next ▶, and a chip per slide, lit while shown). Companion: actions next, previous, show slide by name, play, pause, play or pause; feedbacks "Slideshow shows a slide" and "Slideshow moves on by itself"; variables `slideshow_<name>_slide`, `_position`, `_playing`; a preset page per slideshow.
- *Since rc.6 (FB-10b):* the slides show as tiles (see below).

## Implemented (feedback batch O, v0.9.0-rc.1)
- **Empty text (FB-38):** a text element's text, and a layer's text override, can be cleared. Then nothing shows.
- **Text from outside (FB-38):** a text element's properties have **From URL**, **Value** (a JSON path such as `number`; empty: the whole answer) and **Every** (5 s). ProBS fetches the URL in the background and shows the value; under the rows: "Now: 12", or why it can't read the URL (the last value stays up). Other systems can push text with `PUT /api/v1/text/<element>` (plain text body) or `text.feed`. The newest value shows; the element's own text shows until one arrives.
- **Padding (FB-38):** Text style ▸ Layout ▸ **Padding** (all sides) and **Each side**, which shows Left, Right, Top and Bottom. It works like the other style keys, on the element or overridden per layer, for every text kind.
- **Return saves a rename (FB-39):** in the rename popup and Duplicate…, Return is OK (and Escape cancels). Renaming a theme in Manage Themes saves on Return too.

## Implemented (feedback batch N, rc.18 and v0.8.0)
- **Hide after, follow-up (FB-36):** once a layer has faded out on air, its row in the layer list is greyed and italic, like a layer the theme hides. Its tooltip says "Faded out on air: it hides 30 s after its scene went on air" (before that: "Fades out 30 s after its scene goes on air").
- **Video countdown of any video (FB-29):** + ▸ Timer ▸ Video countdown ▸ **Any video on air**, and the same choice at the top of the Inspector's "Shows". It counts down whichever video is on air; with several, the one with the most time left.

## Implemented (feedback batch M, rc.17)
- **Hide after (FB-36):** a layer's Inspector, under Opacity: **Hide after** [30.0 s] fade [1.0 s]. On air, the layer fades out that long after its scene went on air, and the rest of the scene stays. The next time the scene goes on air it shows again. Preview, the monitors' preview and Edit Canvas always show it. Every kind of layer has it.
- **Web remote in Direct mode (FB-37):** no TRANSITION ALL while no screen is in Studio mode, and no PREVIEW tag from screens in Direct mode.

## Implemented (feedback batch L, rc.16)
- **Copy Format (FB-32):** right-click a layer or an element: **Copy Format** (⌥⌘C) and **Paste Format** (⌥⌘V). From a layer it copies the style (font, size, colours, outline, shadow, box, alignment, time format, …) and its X, Y, width, height, rotation, crop, opacity and blend; from an element only the style. The text and the file stay. It fits the same type; the text kinds (text, lyrics, Bible, timers, clocks, the stage message, the video countdown) share their style, except a clock's format and a timer's. Picked layers and picked elements have "Paste Format to n Layers/Elements" (one undo step); ones of another type are skipped with a notice. Paste Format is greyed out with a tooltip when the type doesn't fit.
- **Scene selection on linked screens (FB-33):** clicking a scene on a linked screen selects it on every linked screen that has it, so all Layers panes show it. Takes from elsewhere leave the selections alone.
- **Transition All (FB-34):** hidden while no screen is in Studio mode.
- **Built-in elements in the library (FB-35):** every project has Lyrics (current, next), Bible verse, Bible reference, Stage message and Clock from the start. The Elements library lists them (Text filter; the Clock and video countdowns under Timer), without Duplicate or Delete.
- **Fix:** the video countdown's Inspector shows its Text style (Format) again; rc.14 left it out.

## Implemented (feedback batch K, rc.15)
- **Canvas editor (FB-31):** the layer selected in the Layers pane is grabbed first: a drag inside it moves it even when another layer (a PNG with transparency) is on top. Its handles work as before. A **locked** layer is no longer picked by a click in the canvas: clicks reach the layer under it, and a locked layer is selected only in the Layers pane. A layer moved off the canvas stays in view: the editor zooms out just enough to show every layer, so it can be dragged back. The zoom stays put during a drag.

## Implemented (feedback batch J, rc.14)
- **Video Inspector (FB-29):** under the file, a **timeline** of the whole file: the part that plays in blue between two handles, and where it is. Drag anywhere to move through the video (the monitors show that frame); drag a handle to set where it starts or stops (one undo step when let go). Below, the position and the length that plays ("0:18 / 2:48"), the trim range, **Set In** and **Set Out** at the playhead, and × to play the whole file again. Then Play/Pause, Restart and Loop. Without Loop: **At the end**: Hold last frame, Fade to clear, or Fade to black, with the fade's length (1.0 s by default); the sound fades with the picture. Trim and end are per element, so every scene and screen plays the same part.
- **Video countdown (FB-29):** + ▸ Timer ▸ Video countdown ▸ (a video), in a scene's + and in Elements → + New Element. It shows the video's time left to its stop point while the video is on air on any screen, and nothing otherwise. The Inspector's "Shows" picks another video; Text style → Timer → Format as for timers.
- **Time formats (FB-30):** Text style → Format lists presets: for timers and the video countdown 4:59 (auto), 04:59, 64:59 (minutes), 0:04:59, 00:04:59, 299 (seconds), 4m 59s, 5 min (rounded); for clocks 14:05, 14:05:32, 14.05, 2:05 PM, 2:05:32 PM, 2:05. **Custom…** shows a pattern field (hover it for the letters: H, h, m, s, a; 'text in quotes'). A timer that used the old "64:59 (minutes only)" now shows 04:59 below ten minutes; pick "64:59 (minutes)" for 4:59.

## Implemented (feedback batch I, rc.13)
- **Visibility per theme (FB-25):** when the project has themes, every element's Inspector shows PER THEME with **Visible on all themes** (on). Off, a tick per theme (Default, then each theme), all ticked at first; untick the themes it shouldn't show on. It applies in every scene that uses the element. On air, a theme switch that shows or hides an element crossfades like a file change; a hidden video stops and its sound goes quiet. In LAYERS, a layer whose element is hidden in the theme that scene shows in is greyed out in italics, with "Not shown in the theme …" on hover. With no theme ticked, the Inspector warns "Shows on no theme". Deleting a theme takes it out of the ticks.
- **Beblia Bibles (FB-26):** Bible → Translations → Import File… also reads Beblia's XML Bibles (github.com/Beblia/Holy-Bible-XML-Format). "English KJV" in the file gives language English and name and abbreviation KJV; the form still asks before adding. Checked with Beblia's public-domain KJV: 66 books, 31,102 verses, in 55 ms.
- **Files from Finder (FB-27):** drag images, videos, sound files or folders from Finder onto a scene's row in a column, a scene's LAYERS, or the canvas editor: they are added on top as new layers (and new elements), the last one on top, and picked. A folder becomes a slideshow of that folder. Dropped on the Elements tab they become elements only. The place under the mouse lights up blue while dragging. Other files are skipped with a notice; a drop elsewhere says where to drop. One ⌘Z removes the whole drop. Files stay where they are (referenced, never copied) and still reload live when they change.

## Implemented (feedback batch H, rc.12)
- **Screens & Outputs (M7-09, made to look like the Settings mockup):** a larger window on the app's ground colour, with cards. On the left, **SCREENS** (a row per screen: dot, name, outputs; the chosen one outlined in blue; a dashed **+ Screen**) and **THIS MAC** (the displays as macOS arranges them, each box with its number and the screen it shows, then a row per display with its size and rate on the right, and Sound outputs, NDI Runtime and Desktop Video as name–value rows). On the right, one card for the chosen screen: its dot, name and outputs with **Move Left**, **Move Right** and **Delete Screen**; the fields with their labels above them (Name, Canvas, Frame rate, **Mode** as joined buttons Project / Studio / Direct; then **Transition** Project default / Own with its editor, and Logo); **OUTPUTS** as rows (a kind badge DISPLAY, NDI, DECKLINK or SOUND, the device, its detail: the display's size and rate, the NDI picture, or the DeckLink **Mode** picker; the state "● On air" in green, "○ Off", or a warning in amber; **Engage**/**Disengage**; **×** removes), or a dashed "Placeholder" row; the buttons **+ Display**, **+ DeckLink**, **+ NDI**, **+ Sound Output**; then **AUDIO** (fader and Mute) next to **SCENES SKIPPED ON THIS SCREEN** (a chip per scene, struck through when skipped); then DETAILS.
- **Layers (FB-23):** the name on the left, an eye and a lock on the right, both clickable (with picked layers, all of them follow). Visible is a dim eye, hidden a bright struck-through eye with the name greyed out; unlocked is an almost transparent open lock, locked an amber closed lock. No "locked" text any more.
- **Font family (FB-24):** with the list open, typing jumps to the first family that starts with the letters typed (a pause of a second starts over, Space counts); ↑ and ↓ move, Return picks. The list opens scrolled to the current family. While any menu or list is open, the keys don't reach the slides (Space and the arrows no longer step lyrics behind an open list).
- **+ menus (FB-28):** **Slideshow ▸** (From Folder…, From Images…) in both + menus; in a scene's +, **Lyrics ▸** (Current, Next) and **Bible ▸** (Verse, Reference), then Clock and Stage message.
- **Copy and paste of several layers (FB-18 follow-up):** with layers picked, ⌘C (or right-click → Copy n Layers) copies them all; ⌘V pastes them as the same elements, ⇧⌘V as copies, in their order on top of the scene worked in, as one undo step, and the pasted layers are picked. The + and right-click menus say "Paste n Layers". Several scenes don't copy and paste (Samuel, 2026-12-15).

## Implemented (M7, rc 3: DeckLink)
- **Screens & Outputs → a screen's outputs:** **Add DeckLink…** (**+ DeckLink** since rc.12) lists the DeckLink connectors that can play out and aren't an output yet ("DeckLink 8K Pro (1)"); "No DeckLink outputs free" when none is (tooltip: Desktop Video Setup decides which connectors are inputs and outputs), "Desktop Video not installed" with **Download…**, or why the driver can't be used (older than 14). A DeckLink output row is engaged and disengaged like a display; on air it shows "On air · 1080p50", and in yellow how many frames it missed, Not connected, In use by another app, or the driver's problem. Under it, indented, **Mode**: "Screen's (1080p50)", the mode that fits the screen's canvas and frame rate, or any mode the connector offers (scaled to fit).
- **THIS MAC:** "Desktop Video 14.2.1 · n DeckLink connectors" (tooltip: each connector with input and/or output), or "Desktop Video not installed" with **Download…**.
- **Inspector → INPUT:** a **DECKLINK** group in the picker, with the connectors that can capture; the element shows "DeckLink 8K Pro (3)", its picture size when live, or No signal. **Play its sound** plays SDI channels 1 and 2.

## Implemented (FB-18: multi-select)
- In a column's **scenes**, a scene's **layers**, the **song and passage playlists** and the **Elements** library: **⌘-click** adds or removes a row, **Shift-click** picks the rows from the last one clicked. A plain click works as before (cue, select, Inspector) and picks that row alone. Picking in one list clears the others.
- **Scenes** (right-click a picked one): Duplicate, Move to Section ▸, Exclude/Include on This Screen, Delete n Scenes. Dragging a picked scene moves them all there, in their order.
- **Layers:** right-click: Show, Hide, Lock, Unlock, Remove n Layers. The visibility box of a picked layer sets all of them. In the canvas editor the picked layers are outlined; dragging or nudging (arrow keys) one moves them all.
- **Playlists:** right-click: Remove n from Playlist; drag to move them together.
- **Elements:** right-click: Add to "<scene being edited>", Delete n Elements. The Inspector shows "n elements", their names, and for text elements one style editor that changes all of them.
- Every batch action is one undo step.

## Implemented (FB-21: live video)
- **+ Live video** (in + New Element and in a scene's + menu) replaces Camera ▸, Screen capture ▸ and NDI source ▸. It adds an element named "Live video" with no input yet; it shows black and is selected, so the Inspector opens on it.
- **Inspector → INPUT:** one picker with **No input**, then CAMERAS, DISPLAYS, WINDOWS and NDI SOURCES (and DECKLINK since M7 rc 3). It shows "Camera · <device>", "Display · <name>", "Window · <app>" or "NDI input · <source>". Picking one switches the element in place: it stays in its scenes with the same position and crop, keeps its name and "Play its sound", and on air the switch is a cut. Below it: the camera's format, or Show pointer for a display or window; then its status and Play its sound.
- **Elements tab:** the "Inputs" filter is now **Live video** (Video shows only files). Live tiles have a red **LIVE** badge, then a green dot while live and "type · device", or what is wrong (No signal, Not connected, access off, NDI Runtime missing), or "No input".

## Implemented (M7, rc 2: sound and Screens & Outputs)
- **Audio tab:** a strip per screen, in column order: its meter (left and right; green, yellow from −12 dB, red from −3 dB), a fader (−60 to +12 dB, double-click for 0 dB), its level in dB, **Mute** (red when on), and its sound outputs with a dot (green on air). **+** adds a sound device. "No sound output" when it has none.
- **Mini meter:** a thin meter on the right edge of each screen's LIVE monitor, when the screen has a sound output or NDI.
- **NDI out** carries the screen's sound, after its fader and mute.
- **Inspector → Input:** **Play its sound** for cameras, NDI sources and screen captures. For a camera, a picker of the Mac's sound inputs, "Matching: <name>" by default; it warns when no input has the camera's name, or when Microphone access is off (with **Open System Settings**). Settings → Permissions lists Microphone.
- **Screens & Outputs** (the gear of a column): the screens on the left (state dot, name, outputs; click to choose; **+ Screen**), THIS MAC under them (the displays as macOS arranges them, numbered, the chosen screen's lit and ProBS's own marked; each with its size, rate and the screens it shows; the number of sound outputs; the NDI Runtime), and on the right the chosen screen's name, settings, outputs, details, Move Left/Right, Delete Screen and SCENES SKIPPED ON THIS SCREEN (click a scene to skip it or not).

## Implemented (FB-20: themes and scene actions)
- **Theme on air:** the toolbar's **Theme: <name> ▾** lists Default and the project's themes (the one on air checked) and **Manage Themes…**. The **Themes** tab in the dock shows a big button per theme, the one on air lit, and **Manage Themes…**. Switching crossfades each screen with its own transition.
- **Manage Themes** (a window): add by typing a name and Enter, rename by double-clicking, ↑↓ to order, × to delete (its files and Set theme actions go too). Default is listed first and cannot change.
- **Inspector:** an image, video or slideshow element shows **PER THEME** under its File once the project has themes: a row per theme with its file (or "Own file"), **Choose…**/**Change…** and × (back to the element's own file).
- **ACTIONS** under a scene's LAYERS, with **+**: **Set theme ▸** a theme, or **Timer ▸** a timer ▸ Start, Stop, Reset or Set to. Each action is two lines: × and its kind, then its pickers (for Set to, the minutes). They run when the scene goes on air (the click in Direct mode, the Transition in Studio mode); Preview already shows the cued scene in its theme.
- **Web remote and Companion:** theme chips on the remote (when there is more than one theme, the one on air lit); a Companion action "Set theme", the feedback "Theme on air", the variable `theme`, and a Themes preset per theme.

## Implemented (feedback batch F)
- **Transition swaps (FB-16):** in Studio mode, Transition (the screen's button, Transition All, Space, Companion's Take) puts the scene that was live into Preview, so a second Transition goes back. Double-clicking a scene, or taking a named scene over the API, leaves Preview alone.
- **The web remote takes at once (FB-17):** a tap on a scene puts it on air, also on Studio screens; a scene cued at the desk still shows PREVIEW, and Transition All stays.
- **Song editor (FB-19):** the lyrics and the slide preview fill the window, so a taller window shows more without scrolling.

## Mockups
The interactive design canvas is a private Claude artifact: https://claude.ai/artifact/FixLoxogVqaK9v888kCkm9 (slug `773b8a8f-55a1-4dd7-b9c1-184c6ee15214`). Its sources are copied to `mockups/canvas/`, and the design language is in `mockups/README.md`. It has these boards:
1. **Main** (interactive): toolbar, four screen columns (LED wall, Side screen, Stage, Livestream) with Live/Preview monitors, scene list and layer stack. It also has the Studio/Direct toggle with per-screen override, Transition All, an excluded scene, an inspector with inherited/overridden properties, and the lyrics dock driving the Current/Next components.
2. **Components:** global defaults vs per-screen overrides for timers, lyrics and Bible.
3. **Bible** (interactive): reference input and translation switch (SV/WEB/KJV), with the verse grid as slides.
4. **Settings** (interactive): Screens & Outputs, with **several outputs per screen** (ADR-011), the mode, and detected hardware.
5. **Update** (interactive): the update dialog, Stable/RC channel switch, and the guard that blocks installing while outputs are engaged.
6. **Remote** (phone, interactive): the web remote.

All texts in the mockups are public domain (e.g. *Amazing Grace*, SV/KJV/WEB).

## Feedback log
Record Samuel's mockup feedback here, with dates, and the changes it leads to. Feedback on the app itself arrives on Trello (list "Bugs, Changes and Wishes"; PLAN.md "Feedback").
- **2026-12-13, first app test (FB-01–FB-10):** crash on Done in the canvas editor, squished element tiles, linked column widths and long names shifting the layout, no way to clear a scene colour, the inspector takes room when nothing is selected, no Duplicate, no drag-and-drop reordering, plus wishes: scene sections, a + per scene with built-in fixed items and copy/paste, and slides as stacks of components. Batch A is built (see "Implemented (feedback batch A)").
- **2026-12-13, test of v0.6.1-rc.1:** FB-01–FB-07 work. FB-05 follow-up: a click on an empty spot of the main screen should deselect, as in the canvas editor. New wish FB-11: snap to the safe-area borders. Built in batch B with FB-08 and FB-09 (see "Implemented (feedback batch B)").
- **2026-12-14, test of v0.8.0-rc.1 and M6:** FB-08: drag a section header anywhere between scenes. FB-12: Studio/Direct into a View menu in the menu bar (Settings keeps its tabs), and far fewer explanation texts. M6-02: Edit to type an own token. M6-03: show thumbnails as pictures in the API docs. M6-04: where is the Companion package? All built for the next rc.
- **2026-12-13, FB-12 (inbox):** a calmer screen header (dot, icons; details into the screen's settings), no panic or engage buttons in the toolbar, Studio/Direct into Settings → View. Decisions in REQUIREMENTS "Later decisions"; built in batch D (see "Implemented (FB-12: UI simplifications)").
