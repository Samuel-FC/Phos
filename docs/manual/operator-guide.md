# Operator guide

This guide is for the volunteer who runs the screens during the service. It assumes the screens and outputs are already set up (see the [Setup guide](setup-guide.md)). If something goes wrong, see [Troubleshooting](troubleshooting.md).

## Sunday checklist

1. Open Phos. It opens the project used last.
2. Check that every screen column shows what you expect.
3. Press **⌘1** to put every screen on air (or click each screen's dot). A green dot means on air. **⌘1** doesn't start the livestream, but the livestream screen's dot does: leave that one for step 6 if the stream should start later.
4. In the **Lyrics** and **Bible** tabs, check that the playlists hold today's songs and passages. To fetch them, click the **round arrow** next to each playlist ([from Voordienst and Vertaling](#import-the-playlists-from-voordienst-and-vertaling)).
5. Start the walk-in countdown in the **Timers** tab, if you use one.
6. For the livestream, click the grey **stream icon** (**((•))**) in the livestream screen's header when it is time. It turns green.
7. After the service: click the green stream icon and **Stop stream**, press **⌘.** to take every screen off air, and save with **⌘S** if you changed anything.

**In an emergency**, **⌘.** (**Outputs → Disengage All Outputs**) takes every screen off air at once. It does not stop a livestream.

## The main window

### Toolbar

From left to right:

- The **project name**. A small grey dot after it means there are unsaved changes (the window's close button has a dot too).
- **TRANSITION ALL** (red): takes every scene waiting in PREVIEW live at once. It only shows when a screen is in Studio mode. With the [scene bar](#the-scene-bar) on, it sits at the top of the bar instead.
- **Clear All**: empties LIVE and PREVIEW on every screen.
- The **transition** button (a square with an arrow): the transition every screen uses unless it has its own. Click to choose **Cut**, **Fade** or **Dip to colour** and the **Duration**; hover it to see the current one.
- The **theme** button (a palette): the theme on air (see [Switch themes](#switch-themes)).
- **Restore** (yellow): only while a screen was cut to black or to its logo.
- On the right: **Undo** and **Redo** (arrows). **Open…** and **Save** are in the **File** menu (**⌘O**, **⌘S**).

Most buttons are icons: hover one to see what it does.

### Screen columns

Each screen has a column. From top to bottom:

- **The header:** a dot, the screen's name, a stream icon (only on a screen with a livestream), a chain icon and a gear.
  - The **dot** is green while the screen is on air and a red ring while it is off. Amber means it is on air but a display is unplugged (hover it for details). Click the dot to put the screen on air or take it off.
  - On a screen with a livestream, the dot starts the stream too, and it stays green while the stream runs. Turning it off while streaming asks **Take … off air and stop the livestream?** first; **Off air and stop stream** does both, a click elsewhere cancels.
  - The **stream icon** **((•))** is grey while the stream is off: click it to start only the stream. While it runs it is **green** (streaming well), **orange** (bad connection: the network can't keep up) or **red** (no connection: trying again). Hover it for the time on air and the bitrate; click it for the same with **Stop stream** at the bottom. See [Go live on YouTube](#go-live-on-youtube).
  - A lit **chain** means the screen is linked: it switches scenes together with the other linked screens. Click to link or unlink it.
  - The **gear** opens the screen's settings in Screens & Outputs.
- **LIVE** (red frame): what the screen shows now, with the scene's name in a small red tag. A thin sound meter runs along its right edge when the screen has sound.
- **PREVIEW** (green frame): only on Studio screens. It shows the scene waiting to go live. On a screen that is **not linked**, a slim **TRANSITION** bar between PREVIEW and LIVE takes this screen's preview live; linked screens go live together with **TRANSITION ALL**.
- **SCENES** on the left and **LAYERS** on the right, with **ACTIONS** under the layers.

Every monitor in every column has the same height, and LIVE and PREVIEW are equally tall. Drag the bottom edge of any monitor to make them all taller or shorter. **View ▸ Previews ▸ Fit** (the default) shows the whole picture; **Fill** fills the monitor and crops the sides.

Scroll sideways to see more columns. Drag the line to the right of a column to change its width. Double-click a LIVE or PREVIEW monitor to edit that scene's layout.

### The scene bar

**View ▸ Scene Bar** puts one scene list on the left, the full height of the window, for all linked screens. In Studio mode **TRANSITION ALL** is at its top. Drag its right edge to make it wider or narrower.

- A click on a scene cues it on every linked screen; a double-click takes it live, as in a column.
- Linked columns then drop their own scene list: LIVE, PREVIEW, LAYERS and ACTIONS use the whole column, for the scene picked in the bar.
- Screens that are not linked keep their own scene list.
- If a linked screen skips the picked scene, its column says **This scene is not on this screen**, with **Include on This Screen** to add it.

### Scenes and sections

- The scene live on this screen is **red**, the one in preview **green**. A scene skipped on this screen is struck through.
- The **+** next to SCENES has **New Scene** (right below the one the column shows; every screen gets the new scene) and **New Section**.
- **New Section** adds a section header at the end of the list, such as "Worship" or "Sermon". Every scene below a header belongs to it, up to the next header. Click a header to fold its scenes away in every column. While it is folded, a red or green dot says one of its scenes is live or in preview.
- Drag a scene or a section header to move it. Every column follows.
- Right-click a scene for **Edit Canvas…**, **Rename…**, **Duplicate…**, **Colour**, **Move Up**, **Move Down**, **Move to Section**, **New Section Here**, **Exclude on This Screen** (or **Include on This Screen**) and **Delete Scene**.
- Right-click a section header for **Rename…**, **Colour**, **New Scene Here** and **Delete Section** (its scenes stay and join the section above).

### Layers

The layers of the selected scene on this screen. The top of the list is the front.

- Click a layer to see it in the Inspector. Drag it up or down to restack it.
- An icon before its name shows the kind of element (text, image, video, …).
- The **eye** shows or hides it; the **lock** stops it from moving in the canvas editor (amber when locked).
- A layer in grey italics is hidden right now: either its element doesn't show in the theme on air, or it has faded out on air (see **Hide after** under [Change an element](#change-an-element)). Hover it to see why.
- **Backspace** removes the selected layer.
- Right-click a layer for **Rename…**, **Copy**, **Paste**, **Paste as Copy**, **Copy Format**, **Paste Format**, **Full Screen**, **Center on Screen**, **Reset to Original** (images and videos), **Bring Forward**, **Send Backward**, **Lock**, **Copy Layers to Screen** (copies all of this scene's layers onto another screen, on top of what is there) and **Remove Layer**.

### Actions

Under the layers, **ACTIONS** lists what a scene does when it goes on air. Click **+** to add:

- **Set theme** ▸ a theme.
- **Timer** ▸ a timer ▸ **Start**, **Stop**, **Reset** or **Set to** (minutes).

An action runs when its scene really goes live: on the click in Direct mode, on the Transition in Studio mode. Click **×** to remove one.

### Bottom tabs

| Tab | Use it to |
|---|---|
| **Elements** | See every element of the project, make new ones and drag them into scenes. |
| **Lyrics** | Show song lyrics. |
| **Bible** | Show Bible passages. |
| **Timers** | Run timers. |
| **Messages** | Show stage messages. |
| **Themes** | Switch the theme on air. |
| **Audio** | Set the sound level of each screen and each sound source. |

Each tab has an icon before its name. You can drag the tabs to rearrange them; Phos remembers the layout.

### Inspector

The Inspector opens on the right when you select a layer or an element, and shows its settings. Its title is **Inspector · name**: click the name to rename the element. Click **×** to close it, or press **⌥⌘I** (or **View ▸ Inspector**) to show or hide it. A click on an empty spot of the columns also closes it.

The settings are in sections (**Transform**, **Font**, **Layout**, **Outline**, …). Click a section's title to fold it; Phos remembers which are open. On a layer, the element's own settings are in the **Element** section, folded at first.

Many settings have a dot in front of them: a **filled dot** means "changed for this layer only", a **hollow dot** means "the same as the element everywhere". Click a filled dot for **Reset to Element** (back to the element's value) or **Use for Every Layer** (this layer's value becomes the element's value). On an element, a filled dot offers **Reset to Default**.

Number fields: type a value and press **Return** (or click elsewhere); **Esc** cancels. **↑** and **↓** change it by a step, with **⇧** ten steps. The letters **X**, **Y**, **W** and **H** can be dragged sideways to change the value.

### Messages and updates

When something is refused, a short message pops up at the bottom centre for a few seconds. When a new version is out, **Update available: X.Y.Z** shows in the toolbar, left of Undo and Redo. The API port is in **Settings → Remote**; the Phos version and the graphics chip are in **Phos ▸ About Phos**.

## Put a scene on the screens

### Studio and Direct

Each screen works in one of two ways:

- **Studio:** a click on a scene puts it in **PREVIEW** (green). Nothing changes on the screen until you click **Transition** under the LIVE monitor, or **TRANSITION ALL** in the toolbar.
- **Direct:** a click on a scene puts it on air at once.

Choose the project's way in the **View** menu (**Studio** or **Direct**). A screen can have its own in its settings.

**Double-click** a scene to put it live at once, also on a Studio screen.

In Studio mode, **Transition swaps**: the scene that was live goes into PREVIEW. Press Transition again to go back to it.

### Linked screens

Clicking a scene on a **linked** screen switches every linked screen: Studio screens get it in PREVIEW, Direct screens go live at once. Then **TRANSITION ALL** takes all of them live together.

An **unlinked** screen (chain not lit) only switches when you click scenes in its own column.

A scene **skipped** on a screen (struck through) leaves that screen as it is when the others switch to it. Right-click a scene and choose **Exclude on This Screen** or **Include on This Screen**.

### Transitions

The toolbar's **Transition** sets the default for every screen: **Cut**, **Fade**, or **Dip to colour**, with a duration. A screen can have its own transition (Screens & Outputs → **Transition** → **Own**); it is shown under that screen's LIVE monitor.

### Clear All, panic and Restore

- **Clear All** empties LIVE and PREVIEW on every screen. Click a scene again to bring it back. Lyrics, Bible and stage messages have their own **Clear** and **Hide** buttons.
- **Panic** (Companion's and the API's "to black" and "to logo") cuts screens to black or to their logo at once. The LIVE monitor then reads **BLACK** or **LOGO**.
- **Restore** (yellow, in the toolbar) fades every screen back to what it showed. A **Restore** under a screen's LIVE monitor does it for that screen only. Taking a scene also ends the panic.

## Put a song on the screens

Lyrics only change the **lyrics elements**, never the scene. So first put a scene on air that has a **Lyrics (current)** element in it (and **Lyrics (next)** on the stage screen, if you like).

The **Lyrics** tab has three parts:

- **Playlist** (left): today's songs. Click one to select it: its slides appear, and nothing changes on screen yet.
- **Slides** (middle): a tile per slide in the order of the arrangement, with the section's colour, its name (such as "Verse 1") and its number. The slide on air has a red border; after **Clear** it keeps a grey one.
- **On air** (right): **CURRENT** and **NEXT**, with **◀ Previous**, **Next ▶** and **Clear**.

To show a song:

1. Click the song in the playlist.
2. Click the first slide. It appears on every screen with a lyrics element.
3. Press **→** or **Page Down** for the next slide, and **←** or **Page Up** for the previous one. Press **↓** for the next song in the playlist and **↑** for the previous one: its first slide goes on air at once. At the end of the playlist ↓ does nothing, so the slide on air stays.
4. Click **Clear** to take the lyrics off.

The arrow keys work anywhere in the window, except while you type in a field or work in the canvas editor. If they don't respond, press **Esc** first.

**Add songs to the playlist:** click **+ Song** to open the **Song Library**. Type in the search field (title, authors or words; accents don't matter), then click **+** next to a song, or press **Enter** to add the best match. **↑** and **↓** move through the results. Drag playlist entries to reorder them; right-click to **Remove from Playlist** (the song stays in the library). A song shown in amber is not in this Mac's library.

**Import the setlist from Voordienst:** click the **round arrow** next to **Playlist**. See [Import the playlists](#import-the-playlists-from-voordienst-and-vertaling).

**The arrangement** picks the order of the sections, with repeats, such as "Verse 1, Chorus, Verse 2, Chorus". Right-click the song in the playlist → **Arrangement** ▸ and pick one; **Each section once** shows each section once in order. A change of arrangement is kept for that playlist entry.

**Make or edit a song:** in the Song Library click **+ New Song**, or double-click a song (or right-click it in the playlist → **Edit…**). Fill in:

- **Title**, **Authors**, **Copyright** and **CCLI number**.
- **Lyrics**: start a section with a tag such as `[Verse 1]` or `[Chorus]`. A blank line starts a new slide.
- **Arrangements**: one per line, such as `Default: Verse 1, Chorus, Verse 2, Chorus`.
- **Starts in**: the arrangement the song opens in.

The preview beside the lyrics shows the sections and slides in their colours.

## Show a Bible passage

Like lyrics, a verse only changes the **Bible verse** and **Bible reference** elements, never the scene.

The **Bible** tab has three parts:

- **Playlist** (left): today's passages, with **+ Passage** and a **gear** showing the translation in use.
- **Verses** (middle): a tile per slide with its short reference (such as "John 3:16") and its text. The verse on air has a red border, a grey one after **Clear**.
- **On air** (right): **CURRENT** and **NEXT** with the full reference, and **◀ Previous**, **Next ▶** and **Clear**.

To show a passage:

1. Click the passage in the playlist.
2. Click a verse tile.
3. Use **→** and **←** or the page keys to step through the verses. **↓** and **↑** go to the next or previous passage in the playlist, with its first verse on air.
4. Click **Clear** to take it off.

The arrow keys work on whatever you showed last: the lyrics or the Bible.

**Add a passage:** click **+ Passage**. Type a reference such as `John 3:16-18`, `Ps 23` or `1 Kor 13` (English or Dutch book names). Phos previews what it found, such as "John 3:16-18 · 3 verses". Press **Enter** or click **Add**. You can also search for words and click **+** next to a verse.

**Import the sermon's passages from Vertaling:** click the **round arrow** next to the gear. See [Import the playlists](#import-the-playlists-from-voordienst-and-vertaling).

**Bible Settings** (the gear): the **Translation**, and **Slides**: **One verse per slide**, or **Combine verses up to** a number of characters. **Translations…** manages the installed translations. Switching the translation while a verse is on air shows the same verse in the new translation.

To give one passage its own translation, right-click it in the playlist and choose **Translation**. Its abbreviation then shows beside it.

The **Bible reference** element shows the book's full or short name (**Book name**: **Full (Johannes 3:16)** or **Short (Joh 3:16)**) and, if you like, the translation (**Show the translation**). Set these per layer in the Inspector, under Text style → **Reference**.

## Import the playlists from Voordienst and Vertaling

Phos can fetch today's songs from **Voordienst** and the sermon's Bible passages from **Vertaling**. Each needs its API key in **Phos → Settings → Integrations** (see the [Setup guide](setup-guide.md#voordienst-and-vertaling)).

**Songs (Lyrics tab).** Click the **round arrow** next to **Playlist**. The window lists Voordienst's released setlists from today on, with date, time, kind of service and leader. Click one to see its songs:

- A song found in this Mac's library shows in white. Phos finds it by title (case, accents and punctuation don't matter), or else by Voordienst's original title.
- A song shown in **amber with "closest match · Voordienst: …"** has no exact title in the library, so Phos took the most similar title (for example "Tienduizend redenen" for "Opwekking 733 - Tienduizend redenen"). It is imported: check it.
- A song shown in amber with **not in this Mac's library: skipped** has nothing similar and is not imported.
- **Change…** (or **Choose…**) next to a song opens a search of the library: type, then click a song (or press **Enter** for the first). **Don't Import** leaves the song out; **Back to the Match** undoes your choice. A song picked by hand says "picked by hand · Voordienst: …".

**Bible passages (Bible tab).** Click the **round arrow** next to the gear. The window lists Vertaling's services, newest first. Click one to see its sermon files (if it has only one, it is picked for you), then click a file:

- Under each file, **changed** says when it was uploaded or last changed, and how many days ago, so you can tell last week's sermon from the new one.
- The first time, Vertaling reads the sermon. This takes 10 to 30 seconds; the window waits.
- Every Bible reference in the sermon is listed once, with **reading**, **quote** or **mention**. The **readings** are ticked; tick or untick the others as you like. **Select All** ticks every reference; **Readings Only** goes back to just the readings.
- Passages are shown and imported in the translation in use (shown under the list). One that translation doesn't have is shown in amber and can't be ticked.

**Import.** **Import and Replace** makes the playlist exactly these songs or passages, in this order. **Add at End** keeps the playlist and adds them after it. Either way **⌘Z** undoes the whole import at once. Nothing changes on screen until you show a slide.

If the window says the key is missing or refused, check it in **Settings → Integrations** and click **Test**.

## Run a slideshow

A slideshow is one element with slides. Every slide is a small scene with its own layers (text, images, videos). A slide starts **empty**, to design yourself, or with **an image**: adding a folder or picked images makes one slide per image, with the image filling the slide. You can move or resize that image and add text on top, like on any slide.

A slideshow **follows** a folder you add: new images in it join as slides, in name order, after that folder's other slides. When an image is taken out of the folder, its slide goes too, unless you added layers to it; then the slide stays and says **File not found**.

**Make one:** click **+** next to a scene's LAYERS → **Slideshow** ▸ **Empty**, **From Folder…** or **From Images…**. Dragging a folder from Finder onto a scene also makes a slideshow.

**Run it:** select the slideshow's layer (or the element in the Elements tab). The Inspector shows:

- **Slideshow**: **previous**, **pause** (or **play**) and **next** as small icons, with "Slide 2 of 5". While playing, the slideshow moves on by itself. Then **Slide size** (1920 × 1080 by default; each layer fits the slides into its box), **Each slide** (seconds) and **Transition** (**Cut**, **Fade** or **Dip**, with its duration and, for Dip, its colour).
- **Slides**, with the **pencil** (Edit Slideshow, below) and **+** to add an **Empty Slide**, a **Folder…** (a slide per image, and the slideshow follows the folder) or **Images…** (a slide per image). A new slide is selected and scrolled into view.

Each slide is a tile with its picture and its number. An amber warning sign means a file is missing; hover a tile for its content and time. The slide on air has a red edge and a red number; the selected one a blue edge.

- **Click** a tile to show that slide on every screen (and select it).
- **Double-click** a tile to edit it in the slideshow editor.
- **Drag** a tile to reorder; a blue line shows where it goes.
- **Right-click** for **Edit…**, **Rename…**, **Duplicate** and **Delete Slide**.

Below the tiles, each followed folder has a row "Follows Photos" with **Stop Following**: its slides stay, and new images no longer join. Then the selected slide's section, **Slide 2**:

- **Duration**: **Default** (the slideshow's time), **Video** (until its video ends, for a slide with a video) or **Custom**, with its own time.
- **Transition**: **Default** (the slideshow's), **Cut**, **Fade** or **Dip**.

**Edit a slideshow:** click the **pencil** next to SLIDES in the Inspector, or right-click the slideshow's layer or its element in the Elements tab → **Edit Slideshow…**. The slideshow editor is the canvas editor at the slide size, titled with the slideshow and the slide, such as "Edit Slideshow · Announcements · Slide 1 of 5". On the left are the edited slide's **LAYERS**, and below them its **SLIDES** as a column of tiles:

- **Click** a slide to edit it. Its layers show above, and the canvas shows it. This doesn't change what is on air.
- **+** adds an Empty Slide (after the edited one, and opens it), a Folder… or Images….
- **Drag** to reorder. **Right-click** for **Show Now** (put that slide on air), **Rename…**, **Duplicate** and **Delete Slide**.

Add layers with the **+** next to LAYERS or drop elements and files on the canvas, move and resize them, then click **Done** (or press **Esc**). Opened from the canvas editor, Done takes you back to that canvas. A slideshow can't go on a slide: it is greyed out in the + menu. **ON AIR** warns that the slide is live and every change shows at once. The Inspector shows the selected layer, or the slideshow and the edited slide.

The same slideshow shows the same slide on every screen. Themes don't change slideshows. The web remote (its **Slideshows** tab, with a picture of every slide) and Companion can step slideshows too.

## Timers and stage messages

### Timers

The **Timers** tab shows each timer as a card: its time in large digits (red once a countdown reaches zero), its name, and under the name the **Length** of a countdown or the time a countdown-to-a-time counts to (**Until 10:30**). Click that value to type another one, such as `5:00`, `90` (minutes) or `10:30`, and press **Return**.

On the card, icon buttons: **start**/**pause**, **reset**, **one minute less** and **one minute more** (hover for their names). A countdown to a time follows the clock, so it has none.

- **+ New Timer** makes a **Countdown**, **Countdown to a time** or **Stopwatch** and selects it.
- **Click** a card to edit it in the Inspector: **Name**, **Kind**, **Length** or **Time**, and **Count into overtime past 0:00** (otherwise it stops at 0:00).
- **Right-click** a card → **Delete**.

To show a timer on a screen, place it in a scene: **+** → **Timer** ▸ the timer. The **Clock** (**+** → **Clock**) shows the time of day. Change their look in the Inspector's **Text style**, including the **Format**: for example **4:59 (auto)**, **04:59** or **5 min (rounded)** for timers, **14:05** or **2:05 PM** for the clock, or **Custom…**.

**Video countdown** (**+** → **Timer** ▸ **Video countdown**) shows the time left of a video while it is on air, or of **Any video on air**. It shows nothing while no such video plays. The Inspector's **Timer** section starts with **Shows**: the timer (or the video) it shows.

### Stage messages

Open the **Messages** tab. A stage message shows only where a **Stage message** element is placed (usually the stage screen). One message is on air at a time.

- Type in the quick field and click **Show**. **Save** keeps it in the list.
- Write a timer's name in braces, such as `{Walk-in}`, to show that timer's time in the message.
- **ON AIR** shows the message on screen, with **Hide**.
- **Saved messages** each have their text (edit it in place), **Show**/**Hide**, and **…** (**Rename…**, **Delete**). **+ New Message** adds one.

## Switch themes

A **theme** changes the files that images, videos and slideshows show, for example another background for the sermon. "Default" is each element's own file.

- Switch with **Theme: …** in the toolbar, or with the big buttons in the **Themes** tab. The one on air is lit. Each screen crossfades with its own transition.
- **Manage Themes…**: type a name and press **Enter** to add one; double-click to rename; **↑**/**↓** to order; **×** to delete.
- To give an element a file per theme, select it and open the Inspector's **Per theme** section (folded at first, at the bottom). Tick **Own file per theme**: each theme gets a row with the folder button (**Choose…** or **Change…**) and **×** (back to the element's own file). Unticking it takes all those files away again (**⌘Z** brings them back).
- To show an element only in some themes, turn off **Visible on all themes** and tick the themes it should show in.
- A scene can switch the theme when it goes on air: **ACTIONS** → **+** → **Set theme**.

## Sound: the Audio tab

The **Audio** tab has a strip per screen, then a strip per sound source.

- **Screen strips:** a meter (green, yellow from −12 dB, red from −3 dB), a fader (−60 to +12 dB; double-click for 0 dB), the level in dB, **Mute** (red when on), and the screen's sound outputs with a dot (green while on air). **+** adds a sound output. "No sound output" means the screen has none.
- **Source strips:** one for each element with sound, from A to Z: videos, sound files, **Live sound** (such as Dante), and cameras or other inputs with **Play its sound** on. Each has its name and kind ("· playing" while it sounds), a meter, a level fader, the level in dB and **Mute**. Live sound and inputs also have **Delay** (ms), to line the sound up with the picture. A muted source's meter keeps moving, so you can check a muted microphone.

Only what is on air plays: PREVIEW is always silent. A sound source is heard on the screens where its scene is on air.

## Go live on YouTube

The livestream is set up once in Screens & Outputs (see [Stream to YouTube](setup-guide.md#stream-to-youtube)). During the service:

1. Put the right scene on the livestream screen.
2. Click the grey **stream icon** **((•))** in that screen's header, next to the chain and the gear. (Or click the screen's dot: it puts the outputs on air and starts the stream.)
3. The icon turns orange for a moment while it connects, then **green**. Hover it to see the time on air and the bitrate.
4. To stop, click the green icon and then **Stop stream** at the bottom.

The stream carries the screen's picture and sound. **⌘.** never stops it. Turning the screen's dot off asks first and then stops both the outputs and the stream.

If the icon turns **orange** while live, the network can't keep up and some of the stream is dropped; **red** means there is no connection and Phos keeps trying. Click the icon to see what is wrong, and see [Troubleshooting](troubleshooting.md#livestream).

## Build and edit scenes

### Add elements to a scene

Click **+** next to **LAYERS**. The new element is placed on this scene at once:

- **Text**, **Colour**, **Image…**, **Video…**, **Audio…**
- **Slideshow** ▸ **Empty**, **From Folder…**, **From Images…**
- **Timer** ▸ a timer, or **Video countdown**
- **Live video** (a camera, capture card, DeckLink input, NDI source, display or window) and **Live sound** (see [Inputs](setup-guide.md#inputs))
- **Lyrics** ▸ **Current** or **Next**, **Bible** ▸ **Verse** or **Reference**, **Clock** and **Stage message**. These built-in elements exist once per project; each layer has its own look.
- **From Library** ▸ any element the project already has.

You can also:

- **Drag an element** from the Elements tab onto a scene's layers ("Drag elements here").
- **Drag files from Finder** (images, videos, sound files or folders) onto a scene's row, its LAYERS or the canvas editor. They become new layers on top; a folder becomes a slideshow. Dropped on the Elements tab they become elements only. Files stay where they are: Phos never copies them, and a changed file shows at once.

Supported files: images (PNG, JPEG, HEIC, GIF, TIFF, WebP, BMP), videos (MP4, MOV, M4V) and sound (MP3, M4A, AAC, WAV, AIFF, FLAC, CAF).

A new image or video layer keeps the picture's own shape: as large as fits the screen (or the slide), centred and upright. It is never stretched. Pasted layers keep the layout they were copied with. If Phos can't read the picture's shape, for example for a Dropbox file that is only in the cloud, the layer covers the screen and the picture is fitted inside it.

### The Elements tab

Every element of the project, as small one-line tiles: the built-in elements first, then the others from A to Z (numbers by value, so "Element 2" comes before "Element 10"). Each tile has an icon for its kind and its name. On one line above them: the filter icons (**All**, text, image, video, audio, slideshow, colour, timer and live video; hover one for its name), **Search** and **+ New Element** (makes an element without placing it).

A greyed tile is not used in any scene or slide ("Not used in any scene" on hover). An amber warning sign after the name means a problem, such as a missing file; hover it for what is wrong.

Click a tile to see it in the Inspector. Right-click for **Rename…**, **Duplicate**, **Used in** (the scenes using it), **Copy Format**, **Paste Format** and **Delete Element** (which also removes it from every scene).

Renaming an element (here, on a layer, or by clicking the Inspector's title) renames it everywhere it is used.

### Change an element

Select a layer and use the Inspector:

- **Transform**: **Position** (X, Y), **Size** (W, H; the chain between them keeps the proportions while it is lit, as it is for images and videos), **Rotation**, **Align** and **Opacity** (drag the bar or type a percentage).
- **Align**: six buttons line the layer up with the screen's left, centre, right, top, middle or bottom. With several layers selected (⌘-click), they line up with each other instead.
- **Scale** (images, videos and live video): **Fit** shows the whole picture in its own shape inside the layer's box, **Fill** covers the box and crops what sticks out, and **Stretch** fills the box exactly. New images and videos use Fit; layers from older projects keep Stretch. The element's own Scale (under Global defaults) applies to its layers that don't have their own.
- **Reset to Original** (images and videos; also on the layer's right-click menu): the picture's own proportions again, upright and without crop. The layer keeps its centre and width.
- **Hide after**: on air, the layer fades out this many seconds after its scene went on air (with a **fade** time). It shows again the next time the scene goes on air. Preview and the canvas editor always show it.
- **Text style** for every text kind (text, lyrics, Bible, timers, clock, stage message): **Font** (family; typeface, such as Light, SemiBold or Bold Italic, as this Mac has them, variable fonts included; **B**, **I**, **U** and **S** for bold, italic, underline and strikethrough, with the size; colour), **Layout** (align, vertical, line height, shrink to fit, **Padding**), **Outline**, **Shadow** and **Box**.
- **Images:** the **File** with the folder button to pick another one.
- **Videos:** the **Playback** section: a timeline where you drag to move through the video and drag the blue handles to set where it starts and stops; **Time**; **Plays** with the part that plays and the **set in** and **set out** icons (at the playhead; **×** plays the whole file again); **Controls**: play/pause, restart and loop (lit while it loops). Without Loop, **At the end**: **Hold last frame**, **Fade to clear** or **Fade to black**. A video starts from its start point each time its scene goes on air.
- **Live video** (cameras, screen capture, NDI, DeckLink): the **Input** section with **Source**, **Format** (cameras), **Status**, and **Sound** (**Play its sound**, and for a camera the sound input it comes from).
- **Text:** the text itself. **From URL** shows what a web address returns (with **Value** for one value of a JSON answer, and **Every** for how often it looks). "Now: …" shows the value it read.

### The canvas editor

Double-click a LIVE or PREVIEW monitor, or right-click a scene → **Edit Canvas…**. The scene fills the window, with its layers on the left and the Inspector on the right.

Above the layers are the **screen** and the **scene** you edit. **◀ ▶** go to the screen before or after it (in column order, same scene), **▲ ▼** to the scene before or after it (same screen). The arrows are grey at the ends. On a screen that leaves the scene out, the editor says "Not on this screen" with **Include on This Screen**.

- **Click** a layer to select it; **drag** to move it.
- Drag one of the eight **handles** to resize (hold **⇧** to keep its proportions). Drag the knob above it to rotate (hold **⇧** for 15° steps).
- **Arrow keys** nudge 1 pixel, with **⇧** 10 pixels.
- **Snap** makes layers snap to the canvas edges and centre and to other layers (pink lines). Hold **⌘** while dragging to place freely. **Safe areas** shows the action-safe and title-safe borders and the centre.
- A **locked** layer can only be selected in the layer list, and doesn't move.
- A red **ON AIR** badge means the scene is live on this screen: every change shows on the outputs at once.
- The Inspector shows the selected layer's position, size and rotation. **Done** or **Esc** closes the editor.

### Select several items

In a column's scenes, a scene's or a slide's layers, the playlists and the Elements tab, **⌘-click** adds or removes a row and **⇧-click** selects a range. Right-click a selected row for actions on all of them, such as **Delete n Scenes**, **Show**, **Hide**, **Lock**, **Unlock**, **Remove n Layers** or **Remove n from Playlist**. Dragging moves them together. Selected text elements share one style editor in the Inspector. Each batch action is one undo step.

### Copy and paste layers

- **⌘C** copies the selected layer (or all selected layers).
- **⌘V** pastes them into the scene you worked in last (in the slideshow editor: onto the slide you are editing), at the same position and style, as the **same elements**: changing the element changes both.
- **⇧⌘V** pastes them as **independent copies** (their names end in "copy").

The **+** menu and the layer's right-click menu have the same commands. Layers go from scenes to slides and back, scaled to the new size. A slideshow can't go on a slide.

**Copy Format** (**⌥⌘C**) and **Paste Format** (**⌥⌘V**) copy the look of a layer (font, colours, outline, size, position…) onto other layers or elements of the same type, without changing their text or file. All text kinds share their style.

### Full screen and center

Select one or more layers, on the main screen, in the canvas editor or in the slideshow editor:

- **⌘F** (**Full Screen**) makes each layer exactly as large as the screen, without rotation or crop. A picture's **Scale** still decides how it sits in there: **Fit** shows all of it, **Fill** covers the screen.
- **⌘D** (**Center on Screen**) moves the layer to the middle of the screen. Several layers move together and keep their places relative to each other.

Both are in the right-click menu too. Locked layers stay where they are.

### Duplicate a scene

Right-click a scene → **Duplicate…**. Type a name (left empty, the name ends in "copy") and choose, for each element of the scene, **Shared** (the copy shows the same element) or **Copy** (the copy gets its own element). Built-in elements are always shared.

### Undo and save

**⌘Z** undoes and **⇧⌘Z** redoes (also the arrow buttons at the right of the toolbar). **⌘S** saves the project. If Phos ever stops unexpectedly, it restores your unsaved changes at the next launch.

## Keyboard shortcuts

| Keys | What they do |
|---|---|
| **⌘N** | New Project |
| **⌘O** | Open… |
| **⌘S** | Save |
| **⇧⌘S** | Save As… |
| **⌘,** | Settings… |
| **⌘Q** | Quit Phos |
| **⌘1** | Engage All Outputs |
| **⌘.** | Disengage All Outputs |
| **⌘Z** / **⇧⌘Z** | Undo / Redo (when no text field is active) |
| **⌥⌘I** | Show or hide the Inspector |
| **→**, **Page Down** | Next lyrics slide or Bible verse (whichever you showed last) |
| **Space** | Transition All: Preview to Program on every Studio screen (does nothing in Direct mode) |
| **←**, **Page Up** | Previous lyrics slide or Bible verse |
| **↓** / **↑** | Next / previous song or passage in the playlist, with its first slide on air |
| **Esc** | Leave a text field or control, so the keys above step slides again; close the canvas editor and most windows |
| **⌘C** | Copy the selected layers |
| **⌘V** | Paste them as the same elements |
| **⇧⌘V** | Paste them as independent copies |
| **⌥⌘C** / **⌥⌘V** | Copy Format / Paste Format |
| **⌘F** | Full Screen: the selected layers fill the screen |
| **⌘D** | Center the selected layers on the screen |
| **Backspace** or **Delete** | Remove the selected layer |
| **⌘-click** / **⇧-click** | Add a row to the selection / select a range |
| In the canvas editor: **arrow keys** | Nudge 1 pixel (**⇧** 10 pixels) |
| In the canvas editor: **⇧** while resizing or rotating | Keep proportions / turn in 15° steps |
| In the canvas editor: **⌘** while dragging | Place freely, without snapping |

The slide keys don't work while you type in a field, while a menu or list is open, or in the canvas editor.
