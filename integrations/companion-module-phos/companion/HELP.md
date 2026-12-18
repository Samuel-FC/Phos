# Phos

Controls [Phos](https://github.com/Samuel-FC/Phos): scenes on every screen, transitions, lyrics, Bible passages, slideshows, timers and stage messages. Buttons light up when what they control is on air.

## Connecting

1. In Phos, open **Settings → Remote control**. It shows the port (7070 unless changed).
2. In Companion, add a **Phos** connection. Pick the Mac under **Phos on the network**, or choose *Manual* and type its address and port.
3. If **Require token** is on in Phos, copy the token into the connection's **Token** field.

The connection status turns green once Companion has the first status from Phos. If Phos quits or the network drops, the module keeps trying to reconnect.

Phos was called ProBS before 2.0. Connections made with the ProBS module move to this module by themselves, with their buttons.

## Presets

Presets are built from the open Phos project, and update when scenes, screens, timers, messages, themes or slideshows change:

- **Scenes**: one button per scene, grouped like the scene list, in the scene's colour. Red while on air, green while cued.
- **Transition**: Transition All, and a Take button per screen that shows the cued scene.
- **Lyrics** and **Bible**: previous, next, clear, and a button that shows the text on screen (press for next); previous and next song or passage of the playlist, the Next button naming the one it selects.
- **Timers**: start/stop with the time on the button (green while running, red at zero), and reset.
- **Slideshows** (Phos 0.9+): per slideshow, previous, play/pause with the slide shown on the button (green while it moves on by itself), next, and a button per slide, lit while it shows.
- **Stage messages**: show each saved message, and hide.
- **Themes**: a button per theme (when the project has themes), lit while on air.
- **Panic**: black, logo, restore.
- **Livestream** (Phos 0.9+, when this Mac has a Stream output): GO LIVE (amber while it connects, red while live) and END STREAM, on separate buttons so one press never ends a stream by mistake.

## Actions

Scene take and cue (on its linked screens or one screen), Transition All, take a screen's cued scene, clear, panic and restore; lyrics next/previous/clear, show slide number or section, select a song; playlist next/previous song or Bible passage, select song or passage number (Phos 0.8+; selecting shows nothing until a slide is shown); Bible show passage, next/previous/clear, show slide number; timers start, stop, start-or-stop, reset, add time; stage messages show, show text, hide; put a theme on air (Phos 0.8+); slideshow next, previous, show slide by name, play, pause, play-or-pause (Phos 0.9+); livestream start and stop, every stream or one (Phos 0.9+). **Any Phos command (JSON)** sends any command from the Phos API docs.

Scenes, screens, timers and messages are stored by id, so buttons keep working after a rename. A name typed in a dropdown works too.

## Feedbacks

Scene on air, scene cued, lyrics on screen, a lyrics slide on screen, Bible on screen, timer running, timer at zero, stage message on screen, a theme is on air, a slideshow's slide shown, a slideshow playing, panic active, outputs on air, livestream live, livestream connecting or reconnecting.

## Variables

- `lyrics_current`, `lyrics_next`, `lyrics_song`, `lyrics_section`, `lyrics_position` ("3/12"), `lyrics_on_air`
- `bible_text`, `bible_reference`, `bible_passage`, `bible_translation`, `bible_position`, `bible_on_air`
- `playlist_song`, `playlist_song_next` (the song Next Song selects), `playlist_song_position` ("2/5"), and the same for `playlist_passage`
- `message`, `presenting` (lyrics or bible), `outputs_engaged`, `theme` (the theme on air), `stream_state` (off, connecting, live or reconnecting)
- Per screen: `screen_<name>_program` and `screen_<name>_preview` (scene names)
- Per timer: `timer_<name>` (the time as shown) and `timer_<name>_running`
- Per slideshow: `slideshow_<name>_slide` (the name of the slide shown), `slideshow_<name>_position` ("2/5") and `slideshow_<name>_playing`

Names become lower case with underscores: the screen "LED Wall" gives `screen_led_wall_program`.
