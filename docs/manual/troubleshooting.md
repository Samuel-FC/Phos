# Troubleshooting

Common problems, what Phos shows, and what to do. For setting things up, see the [Setup guide](setup-guide.md); for daily use, the [Operator guide](operator-guide.md).

**In an emergency during a service:** press **⌘.** to take every screen off air. It leaves a livestream running.

## Logs

Phos writes a log file per day (the last 14 days are kept) and, if it ever crashes, a crash report (`crash-<time>.log`). They are in `~/Library/Logs/Phos`. Choose **Help → Reveal Logs in Finder** to open that folder.

When you report a problem (**Help → Phos on GitHub**), attach the newest log, and say what you did and what you saw.

If something you clicked was refused, a message at the bottom centre of the window shows the reason for a few seconds.

If Phos stopped unexpectedly, it says at the next launch: "Phos restored the unsaved changes from your last session. Save them to keep them." Press **⌘S**.

## Screens and outputs

**A Phos output covers the control window.** Press **⌘.** (**Outputs → Disengage All Outputs**). Then, in Screens & Outputs, use a display that doesn't hold the Phos window (the menu marks that one "(this window's display)").

**The monitor in Phos shows a picture, but the display stays dark.**
- Look at the screen's dot. A red ring means it is off air: click the dot, or press **⌘1**. Every launch starts with outputs off.
- If the screen has no outputs (a placeholder), clicking the dot opens its settings: add a display there with **+ Display**.
- If you opened the project on another Mac, add that Mac's outputs: outputs are saved per Mac.

**The dot is amber and says "Not connected".** A display of this screen is on air but unplugged or switched off. Check its cable and power. When it comes back, the picture shows again by itself.

**+ Display says "No other display is connected."** Every connected display is already used by this screen, or macOS doesn't see the display. Check **System Settings → Displays**.

**A click on a scene doesn't change a screen.**
- On a **Studio** screen the scene went into **PREVIEW** (green). Click **Transition**, or **TRANSITION ALL**.
- The screen is **not linked** (its chain icon isn't lit): click scenes in its own column, or click the chain.
- The scene is **skipped** on that screen (struck through). Right-click it → **Include on This Screen**.

**There is no TRANSITION ALL button.** No screen is in Studio mode, so every click already goes live.

**A yellow Restore button appears.** A screen was cut to black or to its logo from Companion or the API. Click **Restore** to fade back.

**The lyrics, Bible verse, timer or stage message doesn't show.** Clicking a lyric, verse or message never changes the scene. The scene on air must contain the matching element: **Lyrics (current)**, **Bible verse**, the timer, or **Stage message**. Add it with **+** next to LAYERS.

**The arrow keys don't step the lyrics or verses.** A text field or control has the keyboard: press **Esc**. They also pause while a menu or list is open and in the canvas editor. Pick or show a slide first. **↓** and **↑** need songs or passages in the playlist.

**A layer is grey and in italics.** It is hidden right now: its element doesn't show in the theme on air, or it has faded out (**Hide after**). Hover the layer to see which.

**There is no sound.**
- The screen needs a sound output: the **Audio** tab says "No sound output" when it has none. Add one with **+**.
- Check the screen's fader and **Mute**, and the source's own strip.
- Only what is on air plays; PREVIEW is always silent. A **Live sound** element plays only while a scene that contains it is on air.
- DeckLink outputs carry no sound yet. Use a sound output or NDI.

## Media files

Phos shows these messages on the element's tile in the Elements tab and in the Inspector.

| Message | What to do |
|---|---|
| **File not found** | The file was moved, renamed or deleted. Phos keeps the path and never follows a moved file: its layers are transparent until a file is at that path again, then it shows by itself. In the Inspector a warning sign next to the file name says where it looks (hover it). To use another file, click **Change…**; if a whole folder moved, use **File → Replace File Paths…**. |
| **Online-only in Dropbox: make it available offline** | Dropbox keeps only a placeholder on this Mac. In Finder, right-click the file or folder and make it available offline. On the church Mac, do this for the whole media folder. |
| **Cannot read the file: …** | The file is damaged or not a supported format. Export it again as PNG, JPEG, MP4 or MOV. |
| **Cannot play: …** (videos) | The reason follows. Try re-exporting the video as MP4 (H.264) or MOV. |
| **Folder not found** (slideshows) | The folder the slideshow follows moved or isn't synced yet. Its slides stay. Fix the path with **File → Replace File Paths…**, or **Stop Following** it and add the folder again with **+** → **Folder…**. |
| **File not found** (on a slide) | The slide's image was taken out of its folder, but the slide stays because you added layers to it. Delete the slide, or put the image back. |
| **Nothing to show yet (its folders have no images)** | Add images to the folder; they appear by themselves. |
| **No slides yet** | Add a slide with **+** next to Slides. |

**A video filmed upright on a phone looks turned.** Since v0.9.0-rc.11, Phos shows phone videos upright, the way Finder and QuickTime do. If you turned such a layer by hand in an older version, it now looks turned the other way: select the layer and click **Reset to Original**.

**I changed an image, but the screen still shows the old one.** Phos waits until the file is completely written and keeps the last good picture meanwhile. If the file is online-only in Dropbox, make it available offline.

## Voordienst and Vertaling

| Message | What to do |
|---|---|
| **Add your … API key in Phos → Settings → Integrations** | Make a key in that app and paste it in **Settings → Integrations** (see the [Setup guide](setup-guide.md#voordienst-and-vertaling)). |
| **… refused the API key** | The key was revoked or mistyped. Make a new one, paste it, and click **Test**. |
| **Could not reach …** | The Mac is offline, the address is wrong, or the app is down. Check the **Address** and click **Test**. |
| **Vertaling is still reading the sermon: try again in a minute** | A long sermon took more than 3 minutes. Click **Try Again** a little later. |

**A song stays amber with "not in this Mac's library: skipped".** Phos looks for a song with the same or a similar title, or Voordienst's original title, ignoring case, accents and punctuation. Click **Choose…** next to it and search the library, or import the song into the Song Library first.

**A song is matched to the wrong one ("closest match").** Click **Change…** next to it and pick the right song, or **Don't Import**.

## Projects from another Mac

**The Missing files window opens.** The project uses files that aren't at the same place on this Mac. Click **Replace…** next to a file and pick it: Phos uses it and finds the other missing files in the same place next to it. A file that is often missing on purpose: click **Ignore** (undo in **Settings → Media**). To avoid this, set the same media folder (for example the church Dropbox) on every Mac in **Settings → Media**. See [The media folder](setup-guide.md#the-media-folder-and-moving-projects-between-macs).

**A song in the playlist is amber.** "This song is not in this Mac's library." Songs are stored per Mac. On the other Mac, right-click the song in the Song Library → **Export as OpenLyrics…**, then import that file here with **Import… → Song Files…**. Phos finds the song again by its title.

**A passage needs a translation this Mac doesn't have.** Import that translation here (Bible Settings → **Translations…** → **Import File…**).

**The screens have no outputs.** Outputs are saved per Mac. Add this Mac's displays, DeckLink connectors, NDI and streams in Screens & Outputs. A livestream's key must also be pasted again, because it is kept in each Mac's Keychain.

## Livestream

| What you see | What to do |
|---|---|
| **No stream key** | Open Screens & Outputs, paste the key from YouTube Studio in the **Stream key** field and press **Enter**. A ✓ shows when it is saved. |
| **Connecting…** for a long time | Check the Mac's internet connection, the **Server** address and the key. Check in YouTube Studio that the stream is waiting for a signal. |
| **Reconnecting** | The connection dropped and Phos keeps trying. Hover the word to see why. Check the network; if the upload is too slow, stop the stream, lower **Video** (kbps) or the **Size**, and start again. |
| **Orange stream icon**, "Bad connection" | The network can't keep up, so some of the stream is dropped (viewers see stutter). Check the Mac's upload: pause big uploads on the same network, such as Dropbox syncing. If it stays orange, stop the stream, lower **Video** (kbps) or the **Size**, and start again. |
| **Red stream icon** | No connection: click the icon to see why (**Reconnecting**, **No stream key** or **Stream failed**), and see the rows above. |
| **Stream failed** (the stream icon's popup), or an error on the row | Read the message on the row in Screens & Outputs. Fix it, then start the stream again. |

**I can't change the stream's settings.** Server, size and bitrates are fixed while it runs. Stop it first.

**I can't remove the stream.** "Stop the stream before removing it."

**Viewers hear nothing.** The stream sends the sound of its screen. Make sure the scene on air on that screen contains the sound (a **Live sound** element for the band or microphones, or a video), and that the screen's fader isn't muted.

**I took the outputs off air, but the stream is still live.** **⌘.** and **Disengage** in Screens & Outputs never stop a stream, on purpose. Stop it with the stream icon's **Stop stream**, or turn the screen's dot off and confirm **Off air and stop stream**.

## DeckLink and NDI

| What you see | What to do |
|---|---|
| **Desktop Video not installed** | Click **Download…**, install Blackmagic Desktop Video and follow its instructions. Phos finds it by itself. |
| A message that the driver is too old | Install Desktop Video 14 or newer, then quit and reopen Phos. |
| **No DeckLink outputs free** | Each connector plays out one screen, and it may be in use already. **Desktop Video Setup** decides which connectors are inputs and which are outputs. |
| **No DeckLink inputs** | No connector is set up as an input in Desktop Video Setup. |
| **In use by another app** | Quit the other app that uses that connector. |
| **Not connected** (DeckLink output) | Phos can't find that connector: check that the card (or its Thunderbolt enclosure) is on and connected. |
| **n frames missed** | The card showed frames late or dropped them. Look at the screen's DETAILS in Screens & Outputs, and close other heavy apps. |
| **Cut off** | With **Top left, 1:1**, the screen is bigger than the chosen mode. Pick the "Screen's" mode or a larger one. |
| **No signal** (DeckLink input) | Nothing arrives on the cable: check the source and the cable. |
| **NDI Runtime not installed** | Click **Download…** and install the NDI Runtime. Phos finds it by itself. |
| **No NDI sources found** | Make sure the source is on and on the same network as the Mac, and that Phos may use the local network (**System Settings → Privacy & Security → Local Network**). |
| An NDI input shows **Not connected** or **No signal** | The source is gone or sends nothing. Phos keeps trying and picks it up again when it is back. |

**Another computer doesn't see Phos's NDI output.** Check that the output is engaged (green **● On air**), that both are on the same network, and that Phos is allowed in **Local Network**. Look for its name: the screen "Stage" is **Phos – Stage**.

## Cameras, screen capture and sound inputs

| What you see | What to do |
|---|---|
| **Camera access is off**, **Microphone access is off** or **Screen Recording access is off** | Click **Open System Settings** and switch Phos on. **Settings → Permissions** shows all three. For Screen Recording, macOS may ask you to quit and reopen Phos. |
| **Not in a scene** | An input only runs while it is placed in a scene. |
| **Starting…** for a long time, or **No signal** | The device is connected but sends no picture. Check the camera or the HDMI source, or pick another **Format**. |
| **Not connected** | The device is unplugged. Phos keeps looking and starts it again when it is back. |
| **No sound input with this camera's name: choose one** | Pick the camera's sound input by hand under **Play its sound**. |
| **The input is not connected** (Live sound) | The sound device is unplugged, or Dante Virtual Soundcard isn't running. |
| **No sound inputs on this Mac** | Connect an audio interface or start Dante Virtual Soundcard. |

**The sound is ahead of the picture.** Set a **Delay** on the Live sound element or the input (in the Inspector or its strip in the Audio tab), up to 1000 ms.

## Remote control

**The web remote says "● Offline" or "Not connected to Phos".**
- Check that Phos is running and that the phone is on the same network as the Mac (not a guest Wi-Fi).
- The Mac's address may have changed: copy the address again from **Settings → Remote control (API)**.

**The web remote says "● Token needed".** **Require token** is on. Copy the link again from Settings (it carries the token), or type the token. After **New Token** or **Edit**, every remote and Companion need the new token.

**Companion's connection stays red.** Check the Mac, address and port in the connection, and the token if Phos requires one. "Pick Phos on the network or type its address" means neither is filled in.

**"The API could not start on port 7070 … Another app may use this port; pick another below."** Choose another **Port** in Settings → Remote control (API) and click **Apply**. Then update Companion's port and send the remote link again.

## Installing and updating

**macOS says it cannot verify the developer.** Click **Done**, then **System Settings → Privacy & Security → Open Anyway**. You only need this for the first install.

**Install & Restart is greyed out ("Disengage outputs first").** Outputs are on air or a livestream runs. After the service, press **⌘.** and stop the stream, or choose **Install on Quit**.

**"Phos is running from the disk image."** Drag Phos to the Applications folder, open it from there, and update again.

**"Could not check for updates" or "The update could not be installed".** Check the internet connection and click **Try Again**, or download the new version from GitHub Releases yourself.

**"The song library could not be opened" or "The Bible library could not be opened".** See the log (**Help → Reveal Logs in Finder**) and report the problem with it.
