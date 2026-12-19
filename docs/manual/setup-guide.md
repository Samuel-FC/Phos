# Setup guide

This guide is for the person who sets up the church Mac: installing Phos, connecting screens, cards, cameras and sound, and setting up remote control. For running a service, see the [Operator guide](operator-guide.md). If something doesn't work, see [Troubleshooting](troubleshooting.md).

## Before you start

You need:

- A Mac with **Apple Silicon** (M1 or newer) running **macOS 26 or newer**. Intel Macs are not supported.
- The displays, LED processors or projectors, connected to the Mac.

Depending on what you use, you may also need:

| For | Install |
|---|---|
| NDI in and out | The **NDI Runtime** (version 6). Phos shows a **Download…** button when it is missing. |
| DeckLink cards (SDI in and out) | Blackmagic **Desktop Video**, version 14 or newer. Phos shows a **Download…** button when it is missing. |
| Dante audio | **Dante Virtual Soundcard**, so Dante shows up on the Mac as a sound device. |
| Stream Deck buttons | **Bitfocus Companion** and the Phos module (see [Bitfocus Companion](#bitfocus-companion)). |

## Install Phos

1. Go to the Phos releases page on GitHub (`github.com/Samuel-FC/Phos/releases`) and download the `.dmg` file of the newest release.
2. Open the `.dmg` and drag **Phos** into **Applications**.
3. Open Phos from Applications. macOS says it cannot verify the developer. Click **Done**.
4. Open **System Settings → Privacy & Security**, scroll down, and click **Open Anyway** next to Phos. Confirm.

You only do steps 3 and 4 once. Updates installed from inside Phos open without these questions.

> Always run Phos from the **Applications** folder. A copy that runs from the disk image cannot update itself.

### Coming from ProBS

Phos was called ProBS until version 2.0. ProBS does not offer Phos as an update, so install Phos once with the steps above. The first time Phos opens, it takes over everything ProBS had on that Mac: settings, the song and Bible libraries, the outputs, the window layout, and the stream key and integration keys. Then delete **ProBS** from Applications.

- Your `.probs` project files open in Phos. When you save one, Phos writes a `.phos` file next to it and works on that from then on. The `.probs` file stays as it was.
- NDI outputs you already had keep their name "ProBS – …", so the receivers still find them. New NDI outputs are called "Phos – …".
- In Bitfocus Companion, import the Phos module (see "Bitfocus Companion" below). It takes over the ProBS connections and buttons.

## First launch

The first time, Phos opens a new project with one screen ("Screen 1", 1920×1080 at 50 fps) and one scene ("Scene 1").

Later launches reopen the project you used last. If Phos stopped without saving (for example after a crash), it restores your unsaved changes and says: "Phos restored the unsaved changes from your last session. Save them to keep them."

**Outputs always start off.** After every launch the screens show only on the monitors inside Phos. Press **⌘1** (**Outputs → Engage All Outputs**) or click a screen's dot to put it on air. This way Phos never surprises the room with a picture after a restart.

Save your project with **File → Save** (**⌘S**). A project is a `.phos` file that you can keep anywhere, also in Dropbox.

## Permissions

macOS asks for permission the first time Phos needs something:

| Permission | When Phos asks |
|---|---|
| **Camera** | When a camera or capture card is first used in a scene. |
| **Microphone** | When a camera's sound or a **Live sound** element (for example Dante) is first used. |
| **Screen Recording** | When you capture a display or a window, or list the windows. |
| **Local Network** | When Phos first uses the local network: NDI, Companion and the web remote. |

**Settings → Permissions** (**⌘,**) lists Camera, Microphone and Screen Recording with their state: **Allowed**, **Not asked yet** (with **Ask**), **Not allowed** or **Blocked by a profile** (with **Open System Settings**). Local Network is in **System Settings → Privacy & Security → Local Network**.

If you clicked "Don't Allow" by mistake, click **Open System Settings**, switch Phos on, and if macOS asks, quit and reopen Phos.

## Updates

Phos checks GitHub for a new version about 30 seconds after it starts, and whenever you choose **Phos → Check for Updates…**. When it finds one, the toolbar shows **Update available: X.Y.Z** (left of Undo and Redo). Click it to see **WHAT'S NEW** and the buttons:

- **Install & Restart**: installs now and opens the new version.
- **Install on Quit**: installs the next time you quit Phos.
- **Later**, or **Skip This Version**.

**Phos never installs during a service.** While any output is engaged or a livestream runs, **Install & Restart** is greyed out ("Disengage outputs first") and a red banner explains why. **Install on Quit** still works. The automatic check is also skipped while outputs are engaged.

**Channels.** In **Settings → Updates** pick a channel:

- **Stable**: finished releases. Use this on the church Mac.
- **Release Candidate**: test builds that come before a release, for trying out new features.

The same tab has **Check for updates automatically after launch**, **Check Now** and a link to **All releases**. Nothing installs without your click.

## Screens and canvases

A **screen** is one picture Phos makes. Make one for each different picture you need, for example "LED wall", "Side screens", "Stage" and "Livestream". Two projectors that show the same picture can share one screen (a screen can have several outputs).

- Add a screen with **+ Screen** after the last column, or in the Screens & Outputs window.
- Each screen has a **Canvas**: the size in pixels you design its scenes at, such as 1920 × 1080, or 3072 × 1152 for a wide LED wall. Use the size of the display or LED processor input it goes to.
- Each screen has a **Frame rate**: 25, 29.97, 30, 50 (the default), 59.94 or 60. Match the display or the video system.
- Each screen is **Studio** or **Direct**. Studio screens have a PREVIEW monitor and a **Transition** button; Direct screens go live on the click. The project's mode is in the **View** menu; a screen can override it in its settings (**Mode**: Project, Studio or Direct).
- Each column header has a **chain icon**. A lit chain means the screen is **linked**: clicking a scene switches every linked screen together. Click the chain to link or unlink a screen.
- Drag the handle to the right of a column to make it wider or narrower.

## The Screens & Outputs window

Click the **gear** in a screen's column header to open **Screens & Outputs** at that screen. (Clicking the dot of a screen that has no outputs opens it too.)

- **Left, SCREENS:** a row per screen with its dot, name and outputs. Click one to choose it. **+ Screen** adds one.
- **Left, THIS MAC:** the displays as macOS arranges them, numbered, with their size and refresh rate and the screen each one shows. Below them: the number of **Sound outputs**, whether the **NDI Runtime** is installed, and the **Desktop Video** version with the number of DeckLink connectors.
- **Right, the chosen screen:**
  - **Move Left**, **Move Right** and **Delete Screen** at the top.
  - **Name**, **Canvas**, **Frame rate** and **Mode**.
  - **Transition**: **Project default**, or **Own** (Cut, Fade or Dip to colour, with a duration).
  - **Logo**: the image this screen shows when someone cuts to the logo from Companion or the API.
  - **OUTPUTS**: a row per output, then the buttons **+ Display**, **+ DeckLink**, **+ NDI**, **+ Stream** and **+ Sound Output**.
  - **AUDIO**: the screen's sound level (−60 to +12 dB; double-click the slider for 0 dB) and **Mute**.
  - **SCENES SKIPPED ON THIS SCREEN**: click a scene to skip it here. When the linked screens switch to a skipped scene, this screen stays as it is. Click again to include it.
  - **DETAILS**: the outputs, canvas, frame rate and mode, and how fast the screen draws.

Each output row shows a kind badge (**DISPLAY**, **DECKLINK**, **NDI**, **SOUND** or **STREAM**), the device, its state (**● On air** in green, **○ Off**, or a warning in amber), **Engage** or **Disengage**, and **×** to remove it.

**Outputs belong to this Mac,** not to the project. If you open the project on another Mac, its screens are placeholders there until you add that Mac's outputs.

### Putting outputs on air

- **One screen:** click the dot in its column header. Green means on air; a red ring means off.
- **One output:** **Engage** or **Disengage** on its row.
- **Everything:** **⌘1** (**Outputs → Engage All Outputs**) and **⌘.** (**Outputs → Disengage All Outputs**).

Livestreams are separate: engaging and disengaging leaves them alone (see [Stream to YouTube](#stream-to-youtube)).

### Send a screen to a display

1. Connect the display, projector or LED processor to the Mac.
2. In Screens & Outputs, choose the screen and click **+ Display**. The menu lists the connected displays this screen doesn't use yet; the one with the Phos window says "(this window's display)".
3. Click **Engage** (or the screen's dot).

The output fills the whole display, without a menu bar or pointer. If you engage the display the Phos window is on, the output covers it: press **⌘.** to take every output off air.

If a display is unplugged while on air, the screen's dot turns amber with **Not connected**. When you plug it back in, the picture comes back by itself.

### Send a screen over NDI

1. Install the NDI Runtime if THIS MAC says "NDI Runtime not installed" (**Download…**).
2. Choose the screen and click **+ NDI** (one per screen).
3. Click **Engage**.

The screen appears on the network under its own name: the screen "Stage" becomes **Phos – Stage**. While on air, the row shows how many receivers are watching ("2 watching"). NDI carries the screen's sound too, after its level and mute.

### Send a screen to a DeckLink card

1. Install Blackmagic **Desktop Video** 14 or newer. THIS MAC then shows "Desktop Video 14.x · n connectors".
2. In **Desktop Video Setup** (Blackmagic's app), set which connectors are inputs and which are outputs.
3. Choose the screen and click **+ DeckLink**. It lists the connectors that can play out and aren't used yet, such as "DeckLink 8K Pro (1)". Each connector can play one screen.
4. Pick the **Mode** (the video format on the cable):
   - **Screen's (1080p50)** follows the screen's canvas and frame rate. This is the usual choice.
   - Or any mode the connector offers. Phos scales the screen into it.
5. Pick the placement:
   - **Scaled to fit**: the whole screen, scaled into the mode.
   - **Top left, 1:1**: pixel for pixel from the top left corner, black to the right and below. Use this for an LED processor that takes its part of a standard signal. With the "Screen's" mode it picks the smallest mode that holds the whole screen (a 3072×1152 wall at 50 fps plays 2160p50). **Cut off** warns when the screen is bigger than the mode.
6. Click **Engage**. The row shows "On air · 1080p50" (and "· top left" for 1:1).

Good to know:

- DeckLink outputs carry the **picture only**. Sound over SDI is not available yet: use a sound output or NDI for sound.
- Fill and key (a separate transparency signal for a keyer) is not available yet.
- In amber the row can show **n frames missed**, **Not connected**, **In use by another app**, or a driver problem.

### Sound outputs

A screen's sound is the sound of what is on air on that screen: videos, sound files, cameras with **Play its sound**, and **Live sound** elements.

1. Choose the screen and click **+ Sound Output**. It lists the Mac's sound devices (built-in output, USB interfaces, Dante Virtual Soundcard…).
2. It goes on air with the screen's displays (the dot, **Engage**, or **⌘1**).

Set the level with the screen's **AUDIO** fader here or in the **Audio** tab of the main window. Preview is always silent.

### Stream to YouTube

Phos can stream a screen and its sound straight to YouTube (or another RTMP or RTMPS server).

1. In **YouTube Studio → Go live**, copy the **Stream key**.
2. In Screens & Outputs, choose the screen to stream (for example "Livestream") and click **+ Stream**. A **STREAM** row appears, named "YouTube", with YouTube's server filled in (`rtmps://a.rtmps.youtube.com:443/live2`).
3. Click the **Stream key** field, paste the key and press **Enter**. The field says **Saved in the Keychain** and a ✓ appears. The key stays in this Mac's Keychain: it is never saved in the project or sent to the remotes.
4. Check the settings:
   - **Name**: what the stream icon's popup and the remotes call it.
   - **Server**: the address without the key.
   - **Size**: 1280×720, 1920×1080 (the default) or 3840×2160.
   - **Video**: the picture's bitrate, 6000 kbps by default. YouTube suggests 4500–9000 kbps for 1080p and 2500–6000 for 720p.
   - **Sound**: 96 to 320 kbps, 160 by default.

To test, click **Start stream** on the row. It shows **Connecting…**, then a green **Live 12:34** with the bitrate sent. Click **Stop stream** and confirm **Stop the livestream**.

Good to know:

- A stream starts with **Start stream** here, the screen's **stream icon** or its **dot**, Companion or the API. It stops with **Stop stream** (here or in the stream icon's popup), the dot (after a question, together with the outputs), Companion or the API. The web remote only shows a stream icon in its colour. **Engage**, **⌘1** and **⌘.** don't touch it.
- The server, size and bitrates can't change while it runs, and a running stream can't be removed ("Stop the stream before removing it.").
- Removing the STREAM row also removes its key from the Keychain.
- While a stream runs, Phos won't install updates.

Operators start and stop the stream from the screen's stream icon: see [Go live on YouTube](operator-guide.md#go-live-on-youtube).

## Inputs

Cameras, capture cards, DeckLink inputs, NDI sources and screen captures are all **Live video** elements. Sound inputs (such as Dante) are **Live sound** elements.

To add one: click **+** next to **LAYERS** in a scene (or **+ New Element** in the Elements tab) and choose **Live video**. It starts black with **No input**. Then pick its **Input** in the Inspector, which lists, grouped: **CAMERAS**, **DISPLAYS**, **WINDOWS**, **NDI SOURCES** and **DECKLINK**.

An input only runs while its element is placed in a scene. The Inspector shows its state: a green dot and the picture size when live, or **Starting…**, **No signal**, **Not connected**, **Not in a scene**, or a missing permission with **Open System Settings**.

You can switch an element to another input at any time. It stays in its scenes with the same position and crop; on air the switch is a cut.

**Sound from video inputs:** cameras, capture cards, NDI sources, DeckLink inputs and screen captures have **Play its sound** (off by default). When on, their sound plays on the screens where they are on air, like a video's sound.

### Cameras and capture cards

- Pick the camera under **CAMERAS**. Capture cards (USB or Thunderbolt) appear here too.
- **Format**: **Device default**, or a size and frame rate such as "1920×1080 · 50 fps".
- With **Play its sound** on, Phos uses the Mac sound input with the same name as the camera (shown as **Matching:** and that name). Pick another sound input if needed. This needs the Microphone permission.

### DeckLink inputs

- Pick the connector under **DECKLINK**, such as "DeckLink 8K Pro (3)". Desktop Video Setup decides which connectors are inputs.
- Phos detects the incoming format by itself. **No signal** means nothing arrives on the cable.
- **Play its sound** plays SDI channels 1 and 2.

### NDI sources

- Install the NDI Runtime. Without it the picker says **NDI Runtime not installed** with **Download…**.
- Pick the source under **NDI SOURCES**. Sources on the same network appear by themselves. If the list says **No NDI sources found**, see [Troubleshooting](troubleshooting.md#decklink-and-ndi).

### Screen capture

- Pick a whole display under **DISPLAYS**, or one app's window under **WINDOWS** ("App — Title").
- **Show pointer** shows or hides the mouse pointer in the capture.
- This needs the **Screen Recording** permission. Without it the window list says so, with **Open System Settings**.

### Live sound and Dante Virtual Soundcard

A **Live sound** element plays a Mac sound input, such as **Dante Virtual Soundcard**, a USB audio interface or a microphone. It is heard on a screen **only while a scene with it is on air there**, so place it in every scene that should have the band or the pastor's microphone.

1. Install and start **Dante Virtual Soundcard**, and route the Dante channels to it in Dante Controller.
2. In a scene, click **+** next to **LAYERS** and choose **Live sound**.
3. In the Inspector:
   - **Sound input**: for example "Dante Virtual Soundcard".
   - **Channels**: a pair for stereo (left and right), or one channel for mono.
   - **Level** (−60 to +12 dB), **Mute** and a meter.
   - **Delay** (0–1000 ms): delays the sound to line it up with the cameras.

It needs the Microphone permission. If the input is unplugged, the Inspector says **The input is not connected**. Every Live sound element also gets a strip in the **Audio** tab.

## Songs and Bibles

Songs and Bible translations are stored **on this Mac**, not in the project. The project's playlists only point to them.

**Songs.** In the **Lyrics** tab, click **+ Song** to open the **Song Library**, then **Import…**:

- **Song Files…**: pick ProPresenter 7 `.pro` files, OpenLyrics, ChordPro or text files.
- **Folder (e.g. a ProPresenter library)…**: imports a whole folder. ProPresenter 7 usually keeps its libraries in `Documents/ProPresenter/Libraries`, where this dialog starts.

Phos reports "Imported N songs. M were already in the library, K could not be read". To copy a song to another Mac, right-click it and choose **Export as OpenLyrics…**, then import that file there.

**Bibles.** The **Statenvertaling**, **KJV** and **WEB** are built in. To add a translation the church is allowed to use (for example a licensed HSV file), open the **Bible** tab, click the **gear** (Bible Settings) and then **Translations…**:

- **Import File…** reads Zefania XML, OSIS, Beblia XML or USFM files.
- **Import USFM Folder…** reads a folder of USFM files.

A form asks for the name, abbreviation and language before adding it. ProPresenter's downloaded Bibles can't be imported.

## Voordienst and Vertaling

The **Lyrics** and **Bible** playlists can be filled from the church's own apps (see the [Operator guide](operator-guide.md#import-the-playlists-from-voordienst-and-vertaling)). Set them up once per Mac in **Phos → Settings → Integrations**:

1. **Voordienst** (song setlists). In Voordienst, a church admin makes a key under **Instellingen → API-sleutels**. Voordienst shows it once: copy it.
2. In Phos, paste it into **API key** next to Voordienst and press **Tab**. A **✓** means it is saved in this Mac's Keychain. Click **Test**: "Connected (N found)" means it works.
3. **Vertaling** (a sermon's Bible references). On Vertaling's admin page, make a token under **API tokens**, then paste and test it the same way.

The **Address** fields hold `https://voordienst.samuelcoste.nl` and `https://vertaling.samuelcoste.nl`. Change them only to use a test server. **Remove** takes a key out of the Keychain. A key that was revoked shows "refused the API key": make a new one.

## The media folder and moving projects between Macs

Phos never copies your media. A project remembers where each image, video, sound file and slideshow folder is, and shows changes to those files at once. That's why the same files must be reachable on every Mac that opens the project.

**Set the media folder on every Mac:**

1. Open **Settings → Media** (**⌘,**).
2. Click **Choose…** and pick the folder where this Mac keeps the church's media, for example the church Dropbox folder.

A project saved on one Mac then opens on another with every file under that folder found, wherever each Mac keeps it. **Clear** removes the setting.

**Missing files.** When a project opens with files that aren't on this Mac, the **Missing files** window lists them, one row per file: its name and the folder it was in. Hover over a row to see the whole path.

1. Click **Replace…** next to a file. Finder opens in the folder where the file was (or the closest folder this Mac still has). Pick the file; it may have another name.
2. Phos uses it, and finds every other missing file in the same place next to it ("16 files found"). The list updates. One **⌘Z** undoes it.
3. Close the window with **Not now**, or use **Replace File Paths…**.

**Files that are often missing on purpose**, such as a file that rotates every week: click **Ignore** next to it. Phos doesn't list it again on this Mac, for any project. **Settings → Media → Ignored missing files** lists them; **Warn Again** brings a file back.

**File → Replace File Paths…** moves every file and folder of the project from one folder to another in one step:

1. Type or choose the old folder in **From** and the new folder in **To** (whole folders, starting with `/`).
2. Phos shows "n paths will change".
3. Click **Replace**. One **⌘Z** undoes it.

## Bitfocus Companion

The Companion module puts Phos on a Stream Deck: scenes, transitions, lyrics, Bible, slideshows, timers, messages, themes, panic and the livestream, with buttons that light up when what they control is on air.

**Install the module:**

1. In Phos open **Settings → Remote control (API)**. Next to **Companion:** it shows the package for this version (`companion-phos-<version>.tgz`). Click **Download**.
2. In Companion, open the **Modules** page and import that file.

Update the module whenever you update Phos, so they stay in step.

**Add the connection:**

1. In Companion, add a **Phos** connection.
2. Pick the Mac under **Phos on the network**, or leave it empty and type the **Address** and **Port** (7070 unless you changed it; `127.0.0.1` when Companion runs on the same Mac).
3. If **Require token** is on in Phos, paste the token in **Token (only when Phos requires one)**.

The connection turns green once it has the first status from Phos. If Phos quits or the network drops, it keeps trying to reconnect.

**Presets** are built from the open project and update when it changes. Drag them onto a page:

- **Scenes**: a button per scene, grouped like the scene list, in the scene's colour. Red while on air, green while cued.
- **Transition**: Transition All, and a Take button per screen.
- **Lyrics** and **Bible**: previous, next, clear, the text on screen, and previous or next song or passage of the playlist.
- **Timers**: start/stop showing the time, and reset.
- **Slideshows**: previous, play/pause, next, and a button per slide.
- **Stage messages**: each saved message, and hide.
- **Themes**: a button per theme.
- **Panic**: black, logo and restore.
- **Livestream**: **GO LIVE** and **END STREAM** on separate buttons, so one press never ends a stream by mistake.

**Actions** include: scene take and cue, Transition All, take a screen's cued scene, clear a screen, panic and restore; lyrics and Bible next, previous, clear and show a slide; select a song or passage from the playlist; timers start, stop, reset and add time; show or hide a stage message or a typed text; put a theme on air; slideshow next, previous, show a slide by name, play and pause; livestream start and stop. **Any Phos command (JSON)** sends any command from the API docs.

Buttons store scenes, screens, timers and messages by their id, so they keep working after a rename.

**Feedbacks:** scene on air, scene cued, lyrics on screen, a given lyrics slide on screen, Bible on screen, timer running, timer at zero, stage message on screen, theme on air, slideshow slide shown, slideshow playing, panic active, outputs on air, livestream live, livestream connecting or reconnecting.

**Variables** you can show on buttons:

- `lyrics_current`, `lyrics_next`, `lyrics_song`, `lyrics_section`, `lyrics_position` ("3/12"), `lyrics_on_air`
- `bible_text`, `bible_reference`, `bible_passage`, `bible_translation`, `bible_position`, `bible_on_air`
- `playlist_song`, `playlist_song_next`, `playlist_song_position`, and the same for `playlist_passage`
- `message`, `presenting` (lyrics or bible), `outputs_engaged`, `theme`, `stream_state` (off, connecting, live or reconnecting)
- per screen `screen_<name>_program` and `screen_<name>_preview`
- per timer `timer_<name>` and `timer_<name>_running`
- per slideshow `slideshow_<name>_slide`, `slideshow_<name>_position` and `slideshow_<name>_playing`

Names become lower case with underscores: the screen "LED Wall" gives `screen_led_wall_program`.

## The web remote

Any phone, tablet or computer on the same network can control Phos from a web browser. Nothing to install.

1. Open **Settings → Remote control (API)**. Next to **Web remote:** it shows the address, such as `http://192.168.1.20:7070/remote/`.
2. Click **Copy** and send the link to the phone, or **Open** to try it on the Mac. Typing just the Mac's address and port (`http://192.168.1.20:7070`) works too.
3. On an iPhone or iPad, **Share → Add to Home Screen** keeps it one tap away.

When **Require token** is on, the copied link carries the token, so it connects at once. Only send it to people who may control Phos. Without the token in the link, the remote asks for it ("This Phos requires a token").

The remote shows, top right, **● Connected**, **● Connecting…**, **● Token needed** or **● Offline**, and reconnects by itself (at once when a phone wakes). Top left, before its name, each livestream has a small stream icon: green while live, orange while it connects, red while it reconnects, grey when off. Touch or hover it for its name and state. Streams start and stop on the Mac (or from Companion or the API), not from the remote. It has:

- **SCENES**: tap one to put it on air (also on Studio screens). Red **LIVE**, green **PREVIEW** for a scene cued at the desk.
- **TRANSITION ALL** (when a screen is in Studio mode).
- **THEME** chips, **TIMERS** (Start/Stop, Reset) and **STAGE MESSAGE** (saved messages, a typed one with **Show**, and **Hide**).
- **Lyrics** and **Bible** tabs: the playlist, the slides to tap, and **◀ Prev**, **Next ▶** and **Clear**.
- **Slideshows** tab: the slideshows used in scenes, in the order the scenes come (then screens from the left, then layers from the top). A slideshow on air has a red box. Tap one to pick it on this remote. It starts on the one on air, or else the first. Below the list:
  - **◀ Prev**, **Play**/**Pause** and **Next ▶** for the picked slideshow only;
  - its slides from top to bottom, each a picture with its name. The slide it shows is marked, in red while the slideshow is on air. Tap a slide to go to it.

A red dot marks a tab with something on screen.

A phone shows one column; an iPad two.

## The HTTP API

Everything you can do in Phos can also be done over its API, for your own scripts or other systems.

- **Address:** `http://<Mac address>:7070` (change the port in **Settings → Remote control (API)**, then **Apply**).
- **Docs:** `http://<Mac address>:7070/api/docs` lists every route and command, with buttons to try them. **Open the API docs** in Settings opens it. The OpenAPI description is at `/api/openapi.json`.
- **Token:** off by default. With **Require token** on, every request needs the header `Authorization: Bearer <token>` (a WebSocket can pass `?token=` instead). The docs page and the web remote's files need no token.
- **Main routes:** `GET /api/v1/status` and `/api/v1/state` (what is on air), `POST /api/v1/command` (any command as JSON, such as `{"type": "transition.all"}`), `GET /api/v1/ws` (live updates over a WebSocket), and short routes such as `POST /api/v1/scenes/<scene>/take` and `POST /api/v1/transition`. A scene, screen or element can be named by its id or its name.
- **Text from other systems:** `PUT /api/v1/text/<element>` with plain text as the body sets what a text element shows.
- Phos announces itself on the network (Bonjour), which is how Companion finds it.
- **AI assistants (MCP):** an AI assistant such as Claude can connect to `http://<Mac address>:7070/mcp` (shown in Settings with **Copy**). It can then read what the screens show and run every command, so treat it like any other remote control. With **Require token** on, it needs the token as a bearer token.

## The Settings window

Open it with **Phos → Settings…** (**⌘,**). It has five tabs:

| Tab | What's in it |
|---|---|
| **Remote control (API)** | The web remote's address with **Copy** and **Open**; **Companion:** **Download**; **AI assistants (MCP):** the address with **Copy**; the **Port** with **Apply** and **Open the API docs**; **Require token** with the token, **Copy**, **Edit** (type your own, 1–64 characters without spaces) and **New Token**. A new token locks out everything that used the old one. |
| **Media** | The **Media folder** with **Choose…** and **Clear**. |
| **Integrations** | **Voordienst** and **Vertaling**: the **Address**, the **API key** (✓ when saved, **Remove**) and **Test**. See [Voordienst and Vertaling](#voordienst-and-vertaling). |
| **Updates** | The channel (Stable or Release Candidate), **Check for updates automatically after launch**, **Check Now**, **All releases**. |
| **Permissions** | Camera, Microphone and Screen Recording, with **Ask** or **Open System Settings**. |

Screens and outputs are not in Settings: they are in the [Screens & Outputs window](#the-screens--outputs-window).

## What is saved where

| What | Where |
|---|---|
| Screens, scenes, elements, playlists, timers, messages, themes | The project (`.phos` file), wherever you save it |
| Which display, DeckLink connector, NDI, sound device or stream each screen uses | This Mac (`~/Library/Application Support/Phos`) |
| Songs and Bible translations | This Mac, same folder |
| Settings (update channel, API port and token, media folder, integration addresses) | This Mac, same folder |
| Stream keys and the Voordienst and Vertaling API keys | This Mac's Keychain |
| Logs and crash reports | `~/Library/Logs/Phos` (**Help → Reveal Logs in Finder**) |
| Images, videos, sound files and slideshow folders | Where they already are: Phos never copies them |
