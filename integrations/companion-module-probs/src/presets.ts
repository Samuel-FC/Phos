// Presets: ready-made buttons to drag onto a page. A button per scene
// (grouped like the ProBS scene list, in the scene's colour, red on air
// and green when cued), Transition All, lyrics and Bible stepping with the
// text on the button, timers that count, and the stage messages.

import type {
	CompanionPresetDefinitions,
	CompanionPresetSection,
	CompanionSimplePresetDefinition,
} from '@companion-module/base'
import { ACTIVE, CUED, LIVE, WARN } from './feedbacks.js'
import type { ModuleSchema } from './main.js'
import { rgb, slugs, textOn, type Status } from './state.js'

const DARK = 0x202226
const WHITE = 0xffffff

type Presets = CompanionPresetDefinitions<ModuleSchema>
type Section = CompanionPresetSection<ModuleSchema>

/** `label` is the connection's name in Companion, for variables: $(label:lyrics_current). */
export function presetDefinitions(status: Status, label: string): { structure: Section[]; presets: Presets } {
	const presets: Presets = {}
	const simplePresets = new Map<string, CompanionSimplePresetDefinition<ModuleSchema>>()
	const v = (id: string) => `$(${label}:${id})`
	const button = (
		id: string,
		name: string,
		text: string,
		actionId: string,
		options: Record<string, string | number> = {},
		bgcolor = DARK,
		size: 'auto' | '7' | '14' | '18' = 'auto',
	) => {
		const preset: CompanionSimplePresetDefinition<ModuleSchema> = {
			type: 'simple',
			name,
			style: { text, size, color: textOn(bgcolor), bgcolor, show_topbar: false },
			steps: [{ down: [{ actionId, options }], up: [] }],
			feedbacks: [],
		}
		presets[id] = preset
		simplePresets.set(id, preset)
		return id
	}
	const light = (id: string, feedbackId: string, options: Record<string, string | number>, bgcolor: number) => {
		simplePresets.get(id)?.feedbacks.push({ feedbackId, options, style: { bgcolor, color: WHITE } })
	}

	// Scenes, grouped by section.
	const groups: { id: string; name: string; presets: string[] }[] = []
	const group = (section: string | null) => {
		const id = section ?? 'none'
		let g = groups.find((x) => x.id === id)
		if (!g) {
			const name = status.sections.find((s) => s.id === section)?.name ?? 'Scenes'
			g = { id, name, presets: [] }
			groups.push(g)
		}
		return g
	}
	for (const scene of status.scenes) {
		const id = `scene_${scene.id}`
		button(id, scene.name, scene.name, 'scene_take', { scene: scene.id, screen: '' }, rgb(scene.color) ?? DARK)
		light(id, 'scene_cued', { scene: scene.id, screen: '' }, CUED)
		light(id, 'scene_live', { scene: scene.id, screen: '' }, LIVE)
		group(scene.section).presets.push(id)
	}

	const transitions = [button('transition_all', 'Transition All', 'TAKE\nALL', 'transition_all', {}, 0x7a1d20)]
	const screens = slugs(status.screens)
	for (const screen of status.screens) {
		const s = screens.get(screen.id)
		transitions.push(
			button(`screen_take_${screen.id}`, `Take ${screen.name}`, `TAKE\n${screen.name}\n${v(`screen_${s}_preview`)}`, 'screen_take', { screen: screen.id }, DARK, '14'),
		)
	}

	const lyrics = [
		button('lyrics_previous', 'Lyrics: previous', '◀ LYRICS', 'lyrics_previous'),
		button('lyrics_next', 'Lyrics: next', 'LYRICS ▶', 'lyrics_next'),
		button('lyrics_clear', 'Lyrics: clear', 'CLEAR\nLYRICS', 'lyrics_clear'),
		button('lyrics_current', 'Lyrics: slide on screen (next on press)', v('lyrics_current'), 'lyrics_next', {}, DARK, '7'),
	]
	lyrics.push(
		button('playlist_song_previous', 'Playlist: previous song', '◀ SONG', 'playlist_song_previous'),
		button('playlist_song_next', 'Playlist: next song', `SONG ▶\n${v('playlist_song_next')}`, 'playlist_song_next', {}, DARK, '14'),
	)
	light('lyrics_clear', 'lyrics_on_air', {}, ACTIVE)
	light('lyrics_current', 'lyrics_on_air', {}, ACTIVE)
	const bible = [
		button('bible_previous', 'Bible: previous', '◀ BIBLE', 'bible_previous'),
		button('bible_next', 'Bible: next', 'BIBLE ▶', 'bible_next'),
		button('bible_clear', 'Bible: clear', 'CLEAR\nBIBLE', 'bible_clear'),
		button('bible_reference', 'Bible: reference on screen (next on press)', v('bible_reference'), 'bible_next', {}, DARK, '14'),
	]
	bible.push(
		button('playlist_passage_previous', 'Playlist: previous passage', '◀ PASSAGE', 'playlist_passage_previous'),
		button('playlist_passage_next', 'Playlist: next passage', `PASSAGE ▶\n${v('playlist_passage_next')}`, 'playlist_passage_next', {}, DARK, '14'),
	)
	light('bible_clear', 'bible_on_air', {}, ACTIVE)
	light('bible_reference', 'bible_on_air', {}, ACTIVE)

	const timers: string[] = []
	const timerSlugs = slugs(status.timers)
	for (const timer of status.timers) {
		const t = timerSlugs.get(timer.id)
		const id = button(`timer_${timer.id}`, `${timer.name}: start/stop`, `${timer.name}\n${v(`timer_${t}`)}`, 'timer_toggle', { timer: timer.id }, DARK, '14')
		light(id, 'timer_running', { timer: timer.id }, CUED)
		light(id, 'timer_ended', { timer: timer.id }, LIVE)
		timers.push(id, button(`timer_reset_${timer.id}`, `${timer.name}: reset`, `RESET\n${timer.name}`, 'timer_reset', { timer: timer.id }, DARK, '14'))
	}

	// Slideshows (FB-10): previous, play/pause with the slide shown, next,
	// and a button per slide, lit while it shows.
	const shows = status.slideshows ?? []
	const showSlugs = slugs(shows)
	const slideshowGroups = shows.map((show) => {
		const s = showSlugs.get(show.id)
		const ids = [
			button(`slideshow_prev_${show.id}`, `${show.name}: previous slide`, `◀\n${show.name}`, 'slideshow_previous', { slideshow: show.id }, DARK, '14'),
			button(`slideshow_toggle_${show.id}`, `${show.name}: play or pause`, `${show.name}\n${v(`slideshow_${s}_slide`)}`, 'slideshow_toggle', { slideshow: show.id }, DARK, '14'),
			button(`slideshow_next_${show.id}`, `${show.name}: next slide`, `${show.name}\n▶`, 'slideshow_next', { slideshow: show.id }, DARK, '14'),
		]
		light(ids[1], 'slideshow_playing', { slideshow: show.id }, CUED)
		for (const slide of show.slides) {
			const id = button(`slide_${show.id}_${slide.id}`, `${show.name}: show ${slide.name}`, slide.name, 'slideshow_go_to', { slideshow: show.id, slide: slide.name }, DARK, '14')
			light(id, 'slideshow_slide', { slideshow: show.id, slide: slide.name }, ACTIVE)
			ids.push(id)
		}
		return { id: show.id, name: show.name, presets: ids }
	})

	const messages: string[] = []
	for (const message of status.messages) {
		const id = button(`message_${message.id}`, `Show ${message.name}`, message.name, 'message_show', { message: message.id }, DARK, '14')
		light(id, 'message_on_air', { message: message.id }, WARN)
		messages.push(id)
	}
	messages.push(button('message_hide', 'Hide the stage message', 'HIDE\nMESSAGE', 'message_hide'))
	light('message_hide', 'message_on_air', { message: '' }, WARN)

	// Themes (FB-20), once there is more than the default one.
	const themes: string[] = []
	for (const theme of (status.themes ?? []).length > 1 ? (status.themes ?? []) : []) {
		const id = button(`theme_${theme.id}`, `Theme: ${theme.name}`, theme.name, 'theme_set', { theme: theme.id }, DARK, '14')
		light(id, 'theme_on_air', { theme: theme.id }, ACTIVE)
		themes.push(id)
	}

	const panic = [
		button('panic_black', 'Panic: black on every screen', 'BLACK', 'screen_panic', { screen: '', to: 'black' }, 0x000000),
		button('panic_logo', 'Panic: logo on every screen', 'LOGO', 'screen_panic', { screen: '', to: 'logo' }),
		button('panic_restore', 'Panic: restore', 'RESTORE', 'screen_restore', { screen: '' }),
	]
	light('panic_black', 'panic', { screen: '' }, LIVE)
	light('panic_logo', 'panic', { screen: '' }, LIVE)

	// Livestreams: start and stop on buttons of their own, so one press
	// never ends a stream by mistake.
	const streams: string[] = []
	if ((status.streams ?? []).length > 0) {
		streams.push(button('stream_start', 'Livestream: go live', 'GO LIVE', 'stream_start', { stream: '' }))
		light('stream_start', 'stream_trying', { stream: '' }, WARN)
		light('stream_start', 'stream_live', { stream: '' }, LIVE)
		streams.push(button('stream_stop', 'Livestream: end', 'END STREAM', 'stream_stop', { stream: '' }))
	}

	const simple = (id: string, name: string, ids: string[]) => ({ id, name, type: 'simple' as const, presets: ids })
	const structure: Section[] = [
		{ id: 'scenes', name: 'Scenes', definitions: groups.map((g) => simple(`scenes_${g.id}`, g.name, g.presets)) },
		{ id: 'transition', name: 'Transition', definitions: [simple('transition', 'Transition', transitions)] },
		{ id: 'lyrics', name: 'Lyrics', definitions: [simple('lyrics', 'Lyrics', lyrics)] },
		{ id: 'bible', name: 'Bible', definitions: [simple('bible', 'Bible', bible)] },
		{ id: 'timers', name: 'Timers', definitions: [simple('timers', 'Timers', timers)] },
		{ id: 'slideshows', name: 'Slideshows', definitions: slideshowGroups.map((g) => simple(`slideshow_${g.id}`, g.name, g.presets)) },
		{ id: 'messages', name: 'Stage messages', definitions: [simple('messages', 'Stage messages', messages)] },
		{ id: 'themes', name: 'Themes', definitions: [simple('themes', 'Themes', themes)] },
		{ id: 'stream', name: 'Livestream', definitions: [simple('stream', 'Livestream', streams)] },
		{ id: 'panic', name: 'Panic', definitions: [simple('panic', 'Panic', panic)] },
	]
	return { structure, presets }
}
