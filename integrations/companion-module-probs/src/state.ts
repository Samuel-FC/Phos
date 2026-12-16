// What ProBS reports (GET /api/v1/status, or {"event": "status"} on the
// WebSocket), and the plain functions that turn it into Companion
// variables, choices and feedback answers. Nothing here talks to Companion,
// so it is tested on its own (state.test.ts).

export interface Status {
	revision: number
	screens: ScreenStatus[]
	scenes: SceneStatus[]
	sections: SectionStatus[]
	lyrics: LyricsStatus
	bible: BibleStatus
	timers: TimerStatus[]
	messages: MessageStatus[]
	message: string | null
	presenting: 'lyrics' | 'bible'
	outputs_engaged: boolean
	/** The themes, the default one first (FB-20; absent before ProBS 0.8). */
	themes?: ThemeStatus[]
	/** The theme on air. */
	theme?: string
	/** The slideshows, by name (FB-10; absent before ProBS 0.9). */
	slideshows?: SlideshowStatus[]
	/** This Mac's livestreams (L-03; absent before ProBS 0.9). */
	streams?: StreamStatus[]
}

export interface StreamStatus {
	id: string
	name: string
	screen: string
	/** Started (stream.start) and not stopped. */
	streaming: boolean
	/** How it is doing while it runs. */
	report?: { state: 'connecting' | 'live' | 'reconnecting'; since_ms: number; error?: string } | null
}

/** "off", "connecting", "live" or "reconnecting": the best of the streams named (all when `stream` is ""). */
export function streamState(status: Status, stream = ''): 'off' | 'connecting' | 'live' | 'reconnecting' {
	const running = (status.streams ?? []).filter((s) => s.streaming && (stream === '' || matches(s, stream)))
	if (running.length === 0) return 'off'
	if (running.some((s) => s.report?.state === 'live')) return 'live'
	if (running.some((s) => s.report?.state === 'reconnecting')) return 'reconnecting'
	return 'connecting'
}

export interface SlideshowStatus {
	id: string
	name: string
	/** In the slideshow's order: its own name, its image's file name, or "Slide n". */
	slides: { id: string; name: string }[]
	/** The slide shown (in `slides`). */
	slide: number | null
	playing: boolean
	on_air: boolean
}

export interface ThemeStatus {
	id: string
	name: string
}

export interface ScreenStatus {
	id: string
	name: string
	linked: boolean
	mode: string
	program: string | null
	preview: string | null
	panic: 'black' | 'logo' | null
}

export interface SceneStatus {
	id: string
	name: string
	/** "#rrggbb" or "#rrggbbaa". */
	color: string | null
	section: string | null
	hotkey: string | null
}

export interface SectionStatus {
	id: string
	name: string
	color: string | null
	collapsed: boolean
}

export interface Slide {
	label: string
	text: string
}

/** A playlist entry (FB-13): a song or a Bible passage. */
export interface Entry {
	id: string
	title: string
}

export interface LyricsStatus {
	/** The project's song playlist and the entry selected (ProBS 0.8+). */
	playlist?: Entry[]
	entry?: string | null
	song: { id: string; title: string } | null
	arrangement: string | null
	slides: Slide[]
	position: number | null
	on_air: boolean
	current: string | null
	next: string | null
}

export interface BibleStatus {
	/** The project's Bible playlist and the entry selected (ProBS 0.8+). */
	playlist?: Entry[]
	entry?: string | null
	passage: string | null
	translation: string | null
	slides: Slide[]
	position: number | null
	on_air: boolean
	current: string | null
	reference: string | null
}

export interface TimerStatus {
	id: string
	name: string
	text: string
	running: boolean
	ended: boolean
	kind: string
}

export interface MessageStatus {
	id: string
	name: string
	text: string
	on_air: boolean
}

export const EMPTY_STATUS: Status = {
	revision: 0,
	screens: [],
	scenes: [],
	sections: [],
	lyrics: { song: null, arrangement: null, slides: [], position: null, on_air: false, current: null, next: null },
	bible: { passage: null, translation: null, slides: [], position: null, on_air: false, current: null, reference: null },
	timers: [],
	messages: [],
	message: null,
	presenting: 'lyrics',
	outputs_engaged: false,
	themes: [],
	theme: '',
}

/** "Walk-in timer" → "walk_in_timer". */
export function slug(name: string): string {
	const s = name
		.normalize('NFKD')
		.replace(/[̀-ͯ]/g, '')
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, '_')
		.replace(/^_+|_+$/g, '')
	return s || 'unnamed'
}

/** Unique slugs for things with names, in order: "wall", "wall_2". */
export function slugs<T extends { id: string; name: string }>(items: T[]): Map<string, string> {
	const out = new Map<string, string>()
	const taken = new Set<string>()
	for (const item of items) {
		const base = slug(item.name)
		let candidate = base
		for (let n = 2; taken.has(candidate); n++) candidate = `${base}_${n}`
		taken.add(candidate)
		out.set(item.id, candidate)
	}
	return out
}

export interface VariableDefinition {
	id: string
	name: string
}

/** Every variable, with a readable name, for setVariableDefinitions. */
export function variableDefinitions(status: Status): VariableDefinition[] {
	const defs: VariableDefinition[] = [
		{ id: 'lyrics_current', name: 'Lyrics: slide on screen' },
		{ id: 'lyrics_next', name: 'Lyrics: next slide' },
		{ id: 'lyrics_song', name: 'Lyrics: selected song' },
		{ id: 'lyrics_section', name: 'Lyrics: section of the slide on screen ("Chorus")' },
		{ id: 'lyrics_position', name: 'Lyrics: slide number and count ("3/12")' },
		{ id: 'lyrics_on_air', name: 'Lyrics: on screen (true/false)' },
		{ id: 'bible_text', name: 'Bible: verses on screen' },
		{ id: 'bible_reference', name: 'Bible: reference on screen ("John 3:16")' },
		{ id: 'bible_passage', name: 'Bible: selected passage ("John 3:16-18")' },
		{ id: 'bible_translation', name: 'Bible: translation' },
		{ id: 'bible_position', name: 'Bible: slide number and count' },
		{ id: 'bible_on_air', name: 'Bible: on screen (true/false)' },
		{ id: 'playlist_song', name: 'Playlist: selected song' },
		{ id: 'playlist_song_next', name: 'Playlist: the song Next Song selects' },
		{ id: 'playlist_song_position', name: 'Playlist: song number and count ("2/5")' },
		{ id: 'playlist_passage', name: 'Playlist: selected passage' },
		{ id: 'playlist_passage_next', name: 'Playlist: the passage Next Passage selects' },
		{ id: 'playlist_passage_position', name: 'Playlist: passage number and count' },
		{ id: 'message', name: 'Stage message on screen' },
		{ id: 'presenting', name: 'What next/previous steps through (lyrics or bible)' },
		{ id: 'outputs_engaged', name: 'Outputs on air (true/false)' },
		{ id: 'theme', name: 'Theme on air' },
		{ id: 'stream_state', name: 'Livestream: off, connecting, live or reconnecting' },
	]
	const screens = slugs(status.screens)
	for (const screen of status.screens) {
		const s = screens.get(screen.id)
		defs.push({ id: `screen_${s}_program`, name: `${screen.name}: scene on air` })
		defs.push({ id: `screen_${s}_preview`, name: `${screen.name}: scene cued` })
	}
	const timers = slugs(status.timers)
	for (const timer of status.timers) {
		const t = timers.get(timer.id)
		defs.push({ id: `timer_${t}`, name: `Timer ${timer.name}: time shown` })
		defs.push({ id: `timer_${t}_running`, name: `Timer ${timer.name}: running (true/false)` })
	}
	const shows = slugs(status.slideshows ?? [])
	for (const show of status.slideshows ?? []) {
		const s = shows.get(show.id)
		defs.push({ id: `slideshow_${s}_slide`, name: `Slideshow ${show.name}: slide shown` })
		defs.push({ id: `slideshow_${s}_position`, name: `Slideshow ${show.name}: slide number and count ("2/5")` })
		defs.push({ id: `slideshow_${s}_playing`, name: `Slideshow ${show.name}: moves on by itself (true/false)` })
	}
	return defs
}

export type VariableValues = Record<string, string | number | boolean | undefined>

/** The selected entry, the one Next selects, and "2/5" (FB-13). */
export function playlistValues(what: string, list: Entry[] | undefined, entry: string | null | undefined): VariableValues {
	const entries = list ?? []
	const at = entries.findIndex((e) => e.id === entry)
	const next = at < 0 ? entries[0] : entries[Math.min(at + 1, entries.length - 1)]
	return {
		[`playlist_${what}`]: at < 0 ? '' : entries[at].title,
		[`playlist_${what}_next`]: next?.title ?? '',
		[`playlist_${what}_position`]: position(at < 0 ? null : at, entries.length),
	}
}

function position(at: number | null, count: number): string {
	return at === null || count === 0 ? '' : `${at + 1}/${count}`
}

/** The value of every variable now. */
export function variableValues(status: Status): VariableValues {
	const sceneName = (id: string | null) => status.scenes.find((s) => s.id === id)?.name ?? ''
	const lyrics = status.lyrics
	const bible = status.bible
	const values: VariableValues = {
		lyrics_current: lyrics.current ?? '',
		lyrics_next: lyrics.next ?? '',
		lyrics_song: lyrics.song?.title ?? '',
		lyrics_section: lyrics.on_air && lyrics.position !== null ? (lyrics.slides[lyrics.position]?.label ?? '') : '',
		lyrics_position: position(lyrics.position, lyrics.slides.length),
		lyrics_on_air: lyrics.on_air,
		bible_text: bible.current ?? '',
		bible_reference: bible.reference ?? '',
		bible_passage: bible.passage ?? '',
		bible_translation: bible.translation ?? '',
		bible_position: position(bible.position, bible.slides.length),
		bible_on_air: bible.on_air,
		...playlistValues('song', lyrics.playlist, lyrics.entry),
		...playlistValues('passage', bible.playlist, bible.entry),
		message: status.message ?? '',
		presenting: status.presenting,
		outputs_engaged: status.outputs_engaged,
		theme: status.themes?.find((t) => t.id === status.theme)?.name ?? '',
		stream_state: streamState(status),
	}
	const screens = slugs(status.screens)
	for (const screen of status.screens) {
		const s = screens.get(screen.id)
		values[`screen_${s}_program`] = sceneName(screen.program)
		values[`screen_${s}_preview`] = sceneName(screen.preview)
	}
	const timers = slugs(status.timers)
	for (const timer of status.timers) {
		const t = timers.get(timer.id)
		values[`timer_${t}`] = timer.text
		values[`timer_${t}_running`] = timer.running
	}
	const shows = slugs(status.slideshows ?? [])
	for (const show of status.slideshows ?? []) {
		const s = shows.get(show.id)
		values[`slideshow_${s}_slide`] = show.slide === null ? '' : (show.slides[show.slide]?.name ?? '')
		values[`slideshow_${s}_position`] = position(show.slide, show.slides.length)
		values[`slideshow_${s}_playing`] = show.playing
	}
	return values
}

/** Whether `slide` (a name or id) is the one `show` shows now. */
export function slideShown(status: Status, show: string, slide: string): boolean {
	const found = (status.slideshows ?? []).find((s) => matches(s, show))
	if (!found || found.slide === null) return false
	const current = found.slides[found.slide]
	return current !== undefined && matches(current, slide)
}

/**
 * What the action and feedback definitions depend on: when this changes,
 * the dropdowns, variables and presets are sent again.
 */
export function definitionKey(status: Status): string {
	return JSON.stringify([
		status.screens.map((s) => [s.id, s.name]),
		status.scenes.map((s) => [s.id, s.name, s.color, s.section]),
		status.sections.map((s) => [s.id, s.name, s.color]),
		status.timers.map((t) => [t.id, t.name]),
		status.messages.map((m) => [m.id, m.name]),
		(status.themes ?? []).map((t) => [t.id, t.name]),
		(status.slideshows ?? []).map((s) => [s.id, s.name, s.slides.map((sl) => sl.name)]),
		(status.streams ?? []).map((s) => [s.id, s.name]),
	])
}

export interface Choice {
	id: string
	label: string
}

/** Scenes for a dropdown, labelled with their section ("Worship › Song 1"). */
export function sceneChoices(status: Status): Choice[] {
	return status.scenes.map((scene) => {
		const section = status.sections.find((s) => s.id === scene.section)
		return { id: scene.id, label: section ? `${section.name} › ${scene.name}` : scene.name }
	})
}

/** A reference to something by id, or a name typed by hand. */
export function matches(item: { id: string; name: string }, wanted: string): boolean {
	const w = wanted.trim().toLowerCase()
	return item.id === wanted || item.name.trim().toLowerCase() === w
}

/** Whether `scene` is live (or cued) on `screen`, or on any screen when it is empty. */
export function sceneOn(status: Status, scene: string, screen: string, where: 'program' | 'preview'): boolean {
	const target = status.scenes.find((s) => matches(s, scene))
	if (!target) return false
	return status.screens.some((s) => (screen === '' || matches(s, screen)) && s[where] === target.id)
}

/** "#c62a2f" → 0xc62a2f (alpha ignored); null when not a colour. */
export function rgb(color: string | null): number | null {
	const m = color?.match(/^#([0-9a-f]{6})([0-9a-f]{2})?$/i)
	return m ? parseInt(m[1], 16) : null
}

/** Black or white, whichever reads better on `bg`. */
export function textOn(bg: number): number {
	const r = (bg >> 16) & 255
	const g = (bg >> 8) & 255
	const b = bg & 255
	return 0.299 * r + 0.587 * g + 0.114 * b > 150 ? 0x000000 : 0xffffff
}

/** Where to connect: from the Bonjour choice ("10.0.0.5:7070") or by hand. */
export function target(config: { bonjour_host?: string | null; host?: string; port?: number }): {
	host: string
	port: number
} | null {
	const found = config.bonjour_host?.trim()
	if (found) {
		const at = found.lastIndexOf(':')
		const port = Number(found.slice(at + 1))
		if (at > 0 && Number.isInteger(port)) {
			return { host: found.slice(0, at).replace(/^\[|\]$/g, ''), port }
		}
	}
	const host = config.host?.trim()
	if (!host) return null
	return { host, port: config.port || 7070 }
}

/** "http://host:port", with IPv6 addresses in brackets. */
export function baseUrl(t: { host: string; port: number }): string {
	const host = t.host.includes(':') ? `[${t.host}]` : t.host
	return `http://${host}:${t.port}`
}
