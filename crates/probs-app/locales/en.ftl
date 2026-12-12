# ProBS English UI text. Keys are looked up by `i18n::t`.
# Syntax: the simple-message subset of Fluent (key = text, placeables { $name }).

## Project and files
untitled = Untitled
edited = Edited
open = Open…
save = Save
recovered-notice = ProBS restored the unsaved changes from your last session. Save them to keep them.
open-failed = Could not open the project: { $error }
save-failed = Could not save the project: { $error }
project-file = ProBS project
unsaved-title = Save changes to “{ $name }”?
unsaved-body = Your changes will be lost if you don’t save them.
dont-save = Don’t Save
cancel = Cancel
ok = OK

## Toolbar
mode-studio = Studio
mode-direct = Direct
mode-inherit = Project
transition-all = TRANSITION ALL
clear-all = Clear All
undo = Undo
redo = Redo

## Screen columns
add-screen = + Screen
screen-default-name = Screen { $n }
screen-settings = Settings
screen-settings-title = Screen: { $name }
linked = Linked
unlinked = Unlinked
linked-hint = Linked screens switch scenes together
placeholder = Placeholder
live = LIVE
preview = PREVIEW
transition = Transition
nothing = Nothing
name = Name
canvas = Canvas
frame-rate = Frame rate
mode = Mode
output = Output
move-left = Move Left
move-right = Move Right
delete-screen = Delete Screen

## Scenes
scenes = SCENES
add-scene = + Scene
scene-default-name = Scene { $n }
rename = Rename…
colour = Colour
move-up = Move Up
move-down = Move Down
exclude-here = Exclude on This Screen
include-here = Include on This Screen
delete-scene = Delete Scene

## Layers
layers = LAYERS
drop-elements-here = Drag elements here
visible = Visible
locked = locked
lock = Lock
unlock = Unlock
bring-forward = Bring Forward
send-backward = Send Backward
copy-layers-to = Copy Layers to Screen
remove-layer = Remove Layer
remove = Remove

## Inspector
inspector = Inspector
inspector-empty = Select a layer or an element to see its properties.
transform = Transform
rotation = Rotation
opacity = Opacity
properties = Properties
no-properties = This element has no style properties.
overridden = Overridden on this layer
inherited = Inherited from the element
reset = Reset
reset-hint = Go back to the element’s global value
global-defaults = Global defaults
global-defaults-hint = Changing these updates every layer that does not override them.

## Dock and element library
tab-elements = Elements
tab-lyrics = Lyrics
tab-bible = Bible
tab-media = Media
tab-timers = Timers & Messages
tab-audio = Audio
tab-lyrics-later = Songs and the lyric slide grid arrive in M4.
tab-bible-later = Bible search and verses arrive in M5.
tab-media-later = The media browser arrives in M3.
tab-audio-later = Audio routing arrives in M6.
elements-hint = Drag an element onto a layer stack to place it.
new-element = + New Element
no-elements = No elements yet. Use “+ New Element”.
delete-element = Delete Element
delete-element-hint = Also removes it from every scene
kind-colour = Colour
kind-text = Text
kind-image = Image
kind-video = Video
kind-lyrics-current = Lyrics (current)
kind-lyrics-next = Lyrics (next)
kind-bible-verse = Bible verse
kind-bible-reference = Bible reference
kind-stage-message = Stage message

## API
api-listening = API on port { $port }
api-off = API off

## App shell, About, Settings, Licences, permissions and updates
update-up-to-date = ProBS { $version } is up to date
update-available-title = ProBS { $version } is available
update-downloading = Downloading… { $received } of { $total } MB
update-on-quit = Downloaded and verified. ProBS { $version } will be installed when you quit.
update-version-line = You have { $version } · channel: { $channel }
update-published = published { $date }
update-you-have = You have ProBS { $version }.
update-last-checked = Last checked { $ago }: { $result }
ago-minutes = { $n } min ago
ago-hours = { $n } h ago
ago-just-now = just now
update-checking-short = Checking…
update-check-failed-short = the check failed
update-up-to-date-short = up to date
update-title = Software Update
check-now = Check Now
update-checking = Checking for updates…
update-asking = Asking GitHub Releases
update-install-failed = The update could not be installed
update-check-failed = Could not check for updates
try-again = Try Again
chip-prerelease = PRE-RELEASE
chip-latest = LATEST
whats-new = WHAT’S NEW
hide = Hide
installing = Installing…
update-download-manually = Download it from GitHub Releases
install-restart = Install & Restart
disengage-first = Disengage outputs first
install-on-quit = Install on Quit
later = Later
skip-version = Skip This Version
no-release-notes = No release notes.
channel-stable-hint = Releases from main
channel-rc-hint = rc builds from test
close = Close
updates = Updates
check-automatically = Check for updates automatically after launch
check-automatically-hint = Never while outputs are engaged. Nothing installs without your click.
all-releases = All releases
update-badge = Update available: { $version }
version = Version { $version }
settings = Settings
ready = Ready
early-build = This is an early build. Screens, scenes and outputs arrive in the next milestones.
about-tagline = Scenes, lyrics, Bible and multiple outputs for church services.
about-licence = Licensed under GPL-3.0 with an exception for the DeckLink and NDI SDKs.
licences-button = Licences…
permissions = Permissions
perm-allowed = Allowed
perm-not-asked = Not asked yet
perm-denied = Not allowed
perm-restricted = Blocked by a profile
perm-ask = Ask
open-system-settings = Open System Settings
licences = Licences
trademarks = Trademarks
not-affiliated = ProBS is not affiliated with or endorsed by these companies.
fonts = Fonts
open-source-components = Open-source components
update-verified-note = The download is verified with the ProBS update signature before installing. Camera, screen recording and network permissions are kept.
update-engaged-banner = Outputs are engaged. Installing is blocked during a service: disengage all outputs first, or choose “Install on Quit”.
licence-free-software = ProBS is free software: you can redistribute it and change it under the terms of the GNU General Public License, version 3. It comes with no warranty.
licence-exception = An additional permission allows linking ProBS with the Blackmagic DeckLink SDK and the NDI® SDK.
permissions-note = Permissions belong to the app’s signature, so updates keep them. Changes in System Settings may need a restart of ProBS.

## Render engine (M2)
render-idle = Idle · { $target } fps
render-stats = { $fps } fps · CPU { $cpu } ms · GPU { $gpu } ms · { $dropped } dropped

## Transitions and panic (M2)
transition-default = Default transition
transition-picker = Transition: { $summary }
transition-default-hint = The transition every screen uses unless it has its own (Screen settings).
transition-own-hint = This screen has its own transition.
transition-inherit = Project default
transition-custom = Own
transition-cut = Cut
transition-fade = Fade
transition-dip = Dip
transition-dip-to = Dip to colour
transition-duration = Duration
transition-summary = { $kind } · { $seconds } { $unit }
seconds-unit = s
panic-black = To Black
panic-black-hint = Cut every screen to black at once. Program and preview are kept.
panic-logo = To Logo
panic-logo-hint = Cut every screen to its logo at once (black where no logo is set).
panic-restore = Restore
panic-restore-hint = Fade every screen back to its program.
panic-status-black = BLACK
panic-status-logo = LOGO
logo = Logo
logo-none = None
logo-hint = The image "To Logo" shows on this screen. Add images in the Elements dock.
logo-missing-hint = Pick a logo in Screen settings first.

## Media files (M2-05)
file = File
change-file = Change…
media-loading = Loading…
media-missing = File not found
media-online-only = Online-only in Dropbox: make it available offline
media-unreadable = Cannot read the file: { $reason }

## Outputs (M2-07, M2-15)
output-none-hint = No outputs: this screen is a placeholder (monitors only).
output-add-display = Add display…
output-no-displays = No other display is connected.
output-display-control = { $display } (this window's display)
output-on-air = On air
output-off = Off
output-not-connected = Not connected
output-engage = Engage
output-disengage = Disengage
output-engage-hint = Put this screen's outputs on air.
output-disengage-hint = Take this screen's outputs off air.
output-missing-hint = A display of this screen is not connected: it shows again when it is plugged back in.
outputs-engage = Engage Outputs
outputs-engage-hint = Put every output on air.
outputs-live = OUTPUTS LIVE
outputs-live-hint = Outputs are on air. Click to take them all off air.

## Canvas editor (M2-11)
edit-canvas = Edit Canvas…
edit-canvas-hint = Double-click to edit this scene's layout.
edit-canvas-title = Edit Canvas
edit-canvas-on-air = ON AIR
edit-canvas-on-air-hint = This scene is live on this screen: every change shows on the outputs at once.
edit-canvas-in-preview = In preview
edit-canvas-snap = Snap
edit-canvas-snap-hint = Snap to the canvas edges and centre and to the other layers. Hold ⌘ while dragging to place freely.
edit-canvas-safe-areas = Safe areas
edit-canvas-safe-areas-hint = Show the action-safe (93 %) and title-safe (90 %) areas and the centre.
edit-canvas-help = Drag to move · handles resize (⇧ keeps proportions) · top handle rotates (⇧ 15° steps) · arrows nudge (⇧ 10 px) · Esc closes
done = Done

## Slideshows (M2-12)
kind-slideshow = Slideshow
kind-slideshow-folder = Slideshow from Folder…
kind-slideshow-images = Slideshow from Images…
slideshow-folder = Folder
slideshow-images = Images
slideshow-count = { $count } images
slideshow-slide = Slide { $n } of { $count }: { $name }
slideshow-previous = Previous
slideshow-next = Next
slideshow-play = Play
slideshow-pause = Pause
slideshow-interval = Each slide
slideshow-fade = Dissolve
slideshow-fade-hint = How long one slide takes to dissolve into the next (0 cuts).
slideshow-slides = Slides ({ $count })
slideshow-folder-missing = Folder not found
slideshow-empty = No images yet

## Video (M2-06)
video-play = Play
video-pause = Pause
video-restart = Restart
video-loop = Loop
video-hint = A video starts from the beginning when its scene goes on air.
video-failed = Cannot play: { $reason }

## Audio (M2-13)
audio = Audio
audio-mute = Mute
audio-hint = The sound of this screen's videos and audio elements on air, on its sound outputs. Double-click the slider for 0 dB.
output-add-sound = Add Sound Output
output-no-sound = No sound outputs found
kind-audio = Audio
audio-element-hint = Plays on the sound outputs of the screens where its scene is on air.

## Timers & Messages (M3)
kind-clock = Clock
kind-timer = Timer
kind-timer-none = Make a timer in Timers & Messages first.
timer-shows = Shows
timer-missing = (deleted timer)
timer-element-hint = Run its timer in Timers & Messages. Its look is set per placement in Text style.
clock-element-hint = The time of day on this Mac.
message-element-hint = Shows the stage message on air. Show and hide messages in Timers & Messages; it appears only where this element is placed.
timers = Timers
timers-empty = No timers yet.
timer-new = + New Timer
timer-kind = Kind
timer-kind-countdown = Countdown
timer-kind-countdown-to = Countdown to a time
timer-kind-stopwatch = Stopwatch
timer-summary-countdown = Countdown · { $length }
timer-summary-until = Until { $time }
timer-start = Start
timer-stop = Stop
timer-reset = Reset
timer-minus-minute = −1 min
timer-plus-minute = +1 min
timer-presets = Presets
timer-preset = { $minutes } min
timer-edit = Edit…
timer-name = Name
timer-duration = Length
timer-time = Time
timer-overrun = Count into overtime past 0:00
timer-bad-duration = Type a length like 5:00 or 90 (minutes).
timer-bad-time = Type a time like 10:30.
delete = Delete
messages = Stage messages
message-quick-hint = Type a message…
message-show = Show
message-hide = Hide
message-save = Save
message-save-hint = Keep this message in the list
message-timer-hint = Write a timer's name in braces, like {"{"}Walk-in{"}"}, to show its time.
message-none = No message on air.
messages-saved = Saved messages
message-new = + New Message
message-default-name = Message { $n }
on-air = ON AIR

## Text style (M3-02, M3-04)
text-style = Text style
style-font = Font
style-family = Family
style-size = Size
style-colour = Colour
style-bold = Bold
style-italic = Italic
style-layout = Layout
style-align = Align
style-valign = Vertical
style-line-height = Line height
style-auto-fit = Shrink to fit
style-outline = Outline
style-width = Width
style-shadow = Shadow
style-on = On
style-blur = Blur
style-offset = Offset
style-box = Box
style-padding = Padding
style-radius = Corners
style-timer = Timer
style-clock = Clock
style-format = Format
style-overrun-colour = Colour at zero
style-change = When it changes
style-fade = Crossfade
style-fonts-loading = Loading fonts…
style-reset-element-hint = Back to the built-in default
style-use-everywhere = Use Everywhere
style-use-everywhere-hint = Make this the element's default, for every placement without its own value
align-left = Left
align-center = Centre
align-right = Right
align-top = Top
align-middle = Middle
align-bottom = Bottom
timer-format-auto = 4:59 (1:04:59 from an hour)
timer-format-hours = 0:04:59
timer-format-minutes = 64:59 (minutes only)
clock-format-24 = 14:05
clock-format-24-seconds = 14:05:32
clock-format-12 = 2:05 PM
clock-format-12-seconds = 2:05:32 PM
