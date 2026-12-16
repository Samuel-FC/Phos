// Actions: each sends one ProBS command over the WebSocket. Scenes,
// screens, timers and messages are picked from what ProBS reports, by id
// (so buttons survive renames); a name can be typed instead.

import type {
	CompanionActionDefinitions,
	CompanionInputFieldDropdown,
	SomeCompanionActionInputField,
} from '@companion-module/base'
import type ProbsInstance from './main.js'
import type { ModuleSchema } from './main.js'
import { sceneChoices, type Status } from './state.js'

type Options = Record<string, unknown>

const str = (options: Options, key: string): string => String(options[key] ?? '').trim()
const num = (options: Options, key: string): number => Number(options[key] ?? 0)
// FB-46: also put the first slide on air, like ↓ and ↑ in the app.
const SHOW_FIRST = {
	id: 'show',
	type: 'checkbox' as const,
	label: 'Show its first slide at once',
	default: false,
}
const showFirst = (options: Options): boolean => options.show === true

export function sceneField(status: Status, label = 'Scene'): CompanionInputFieldDropdown {
	const choices = sceneChoices(status)
	return {
		id: 'scene',
		type: 'dropdown',
		label,
		choices,
		default: choices[0]?.id ?? '',
		allowCustom: true,
		minChoicesForSearch: 8,
		tooltip: 'Pick a scene, or type its name.',
	}
}

export function screenField(status: Status, anyLabel: string): CompanionInputFieldDropdown {
	return {
		id: 'screen',
		type: 'dropdown',
		label: 'Screen',
		choices: [{ id: '', label: anyLabel }, ...status.screens.map((s) => ({ id: s.id, label: s.name }))],
		default: '',
		allowCustom: true,
	}
}

function listField(id: string, label: string, items: { id: string; name: string }[]): CompanionInputFieldDropdown {
	return {
		id,
		type: 'dropdown',
		label,
		choices: items.map((i) => ({ id: i.id, label: i.name })),
		default: items[0]?.id ?? '',
		allowCustom: true,
		minChoicesForSearch: 8,
	}
}

/** `screen` for a command: absent means the scene's linked screens (or all). */
function onScreen(options: Options): { screen?: string } {
	const screen = str(options, 'screen')
	return screen ? { screen } : {}
}

export function actionDefinitions(self: ProbsInstance, status: Status): CompanionActionDefinitions<ModuleSchema['actions']> {
	const send = async (command: Record<string, unknown>) => {
		await self.link?.send(command)
	}
	const timer = listField('timer', 'Timer', status.timers)
	const stream: CompanionInputFieldDropdown = {
		id: 'stream',
		type: 'dropdown',
		label: 'Stream',
		choices: [{ id: '', label: 'Every stream' }, ...(status.streams ?? []).map((s) => ({ id: s.id, label: s.name }))],
		default: '',
	}
	const onStream = (options: Options): { output?: string } => {
		const wanted = str(options, 'stream')
		return wanted === '' ? {} : { output: wanted }
	}
	const message = listField('message', 'Message', status.messages)
	const slideshows = status.slideshows ?? []
	const slideshow = listField('slideshow', 'Slideshow', slideshows)
	// Every slide name once, for the dropdown; another can be typed.
	const slideNames = [...new Set(slideshows.flatMap((s) => s.slides.map((sl) => sl.name)))]
	const slide: CompanionInputFieldDropdown = {
		id: 'slide',
		type: 'dropdown',
		label: 'Slide',
		choices: slideNames.map((name) => ({ id: name, label: name })),
		default: slideNames[0] ?? '',
		allowCustom: true,
		minChoicesForSearch: 8,
		tooltip: 'A slide by its name in the slideshow (an image slide is named after its file).',
	}
	const show = (options: Options) => ({ source: str(options, 'slideshow') })
	const position: SomeCompanionActionInputField = {
		id: 'position',
		type: 'number',
		label: 'Slide (1 is the first)',
		default: 1,
		min: 1,
		max: 999,
		asInteger: true,
		clampValues: true,
	}
	return {
		scene_take: {
			name: 'Scene: take (put on air)',
			description: 'With Studio mode the scene goes straight to program, like a double-click.',
			options: [sceneField(status), screenField(status, 'Its linked screens')],
			callback: async ({ options }) => send({ type: 'scene.take', scene: str(options, 'scene'), ...onScreen(options) }),
		},
		scene_cue: {
			name: 'Scene: cue (preview)',
			options: [sceneField(status), screenField(status, 'Its linked screens')],
			callback: async ({ options }) => send({ type: 'scene.cue', scene: str(options, 'scene'), ...onScreen(options) }),
		},
		transition_all: {
			name: 'Transition All (take every cued scene)',
			options: [],
			callback: async () => send({ type: 'transition.all' }),
		},
		screen_take: {
			name: 'Screen: take its cued scene',
			options: [screenField(status, '(pick a screen)')],
			callback: async ({ options }) => send({ type: 'scene.take', ...onScreen(options) }),
		},
		screen_clear: {
			name: 'Screen: clear program and preview',
			options: [screenField(status, 'Every screen')],
			callback: async ({ options }) => send({ type: 'screen.clear', ...onScreen(options) }),
		},
		screen_panic: {
			name: 'Panic: cut to black or logo',
			options: [
				screenField(status, 'Every screen'),
				{
					id: 'to',
					type: 'dropdown',
					label: 'Show',
					choices: [
						{ id: 'black', label: 'Black' },
						{ id: 'logo', label: 'Logo' },
					],
					default: 'black',
				},
			],
			callback: async ({ options }) => send({ type: 'screen.panic', to: str(options, 'to') || 'black', ...onScreen(options) }),
		},
		screen_restore: {
			name: 'Panic: restore the program',
			options: [screenField(status, 'Every screen')],
			callback: async ({ options }) => send({ type: 'screen.restore', ...onScreen(options) }),
		},
		lyrics_next: {
			name: 'Lyrics: next slide',
			options: [],
			callback: async () => send({ type: 'lyrics.next' }),
		},
		lyrics_previous: {
			name: 'Lyrics: previous slide',
			options: [],
			callback: async () => send({ type: 'lyrics.previous' }),
		},
		lyrics_clear: {
			name: 'Lyrics: clear',
			options: [],
			callback: async () => send({ type: 'lyrics.clear' }),
		},
		lyrics_slide: {
			name: 'Lyrics: show slide number',
			options: [position],
			callback: async ({ options }) => send({ type: 'lyrics.show_slide', position: Math.max(0, num(options, 'position') - 1) }),
		},
		lyrics_section: {
			name: 'Lyrics: show section ("Chorus")',
			description: 'Shows the next time this section starts, from the current slide on.',
			options: [{ id: 'section', type: 'textinput', label: 'Section', default: 'Chorus', useVariables: true }],
			callback: async ({ options }) => send({ type: 'lyrics.show_section', section: str(options, 'section') }),
		},
		song_select: {
			name: 'Lyrics: select song',
			description: 'Selects a song by title; Lyrics: next shows its first slide.',
			options: [{ id: 'song', type: 'textinput', label: 'Song title', default: '', useVariables: true }],
			callback: async ({ options }) => send({ type: 'lyrics.select_song', song: str(options, 'song') }),
		},
		playlist_song_next: {
			name: 'Playlist: next song',
			description:
				'Selects the next song of the playlist; nothing changes on screen until a slide is shown, unless "Show its first slide" is on.',
			options: [SHOW_FIRST],
			callback: async ({ options }) => send({ type: 'playlist.next', list: 'songs', show: showFirst(options) }),
		},
		playlist_song_previous: {
			name: 'Playlist: previous song',
			options: [SHOW_FIRST],
			callback: async ({ options }) => send({ type: 'playlist.previous', list: 'songs', show: showFirst(options) }),
		},
		playlist_song_number: {
			name: 'Playlist: select song number',
			options: [{ id: 'number', type: 'number', label: 'Song (1 is the first)', default: 1, min: 1, max: 999 }],
			callback: async ({ options }) => {
				const entry = self.status.lyrics.playlist?.[num(options, 'number') - 1]
				if (entry) await send({ type: 'playlist.select', entry: entry.id })
			},
		},
		playlist_passage_next: {
			name: 'Playlist: next Bible passage',
			options: [SHOW_FIRST],
			callback: async ({ options }) => send({ type: 'playlist.next', list: 'passages', show: showFirst(options) }),
		},
		playlist_passage_previous: {
			name: 'Playlist: previous Bible passage',
			options: [SHOW_FIRST],
			callback: async ({ options }) =>
				send({ type: 'playlist.previous', list: 'passages', show: showFirst(options) }),
		},
		playlist_passage_number: {
			name: 'Playlist: select Bible passage number',
			options: [{ id: 'number', type: 'number', label: 'Passage (1 is the first)', default: 1, min: 1, max: 999 }],
			callback: async ({ options }) => {
				const entry = self.status.bible.playlist?.[num(options, 'number') - 1]
				if (entry) await send({ type: 'playlist.select', entry: entry.id })
			},
		},
		bible_show: {
			name: 'Bible: show passage',
			options: [
				{ id: 'reference', type: 'textinput', label: 'Reference ("Joh 3:16-18")', default: '', useVariables: true },
				{ id: 'translation', type: 'textinput', label: 'Translation (empty: the one used last)', default: '', useVariables: true },
			],
			callback: async ({ options }) => {
				const translation = str(options, 'translation')
				await send({ type: 'bible.show', reference: str(options, 'reference'), ...(translation ? { translation } : {}) })
			},
		},
		bible_next: {
			name: 'Bible: next slide',
			options: [],
			callback: async () => send({ type: 'bible.next' }),
		},
		bible_previous: {
			name: 'Bible: previous slide',
			options: [],
			callback: async () => send({ type: 'bible.previous' }),
		},
		bible_clear: {
			name: 'Bible: clear',
			options: [],
			callback: async () => send({ type: 'bible.clear' }),
		},
		bible_slide: {
			name: 'Bible: show slide number',
			options: [position],
			callback: async ({ options }) => send({ type: 'bible.show_slide', position: Math.max(0, num(options, 'position') - 1) }),
		},
		timer_start: {
			name: 'Timer: start',
			options: [timer],
			callback: async ({ options }) => send({ type: 'timer.start', timer: str(options, 'timer') }),
		},
		timer_stop: {
			name: 'Timer: stop',
			options: [timer],
			callback: async ({ options }) => send({ type: 'timer.stop', timer: str(options, 'timer') }),
		},
		timer_toggle: {
			name: 'Timer: start or stop',
			options: [timer],
			callback: async ({ options }) => {
				const wanted = str(options, 'timer')
				const running = self.status.timers.find((t) => t.id === wanted || t.name.toLowerCase() === wanted.toLowerCase())?.running
				await send({ type: running ? 'timer.stop' : 'timer.start', timer: wanted })
			},
		},
		timer_reset: {
			name: 'Timer: reset',
			options: [timer],
			callback: async ({ options }) => send({ type: 'timer.reset', timer: str(options, 'timer') }),
		},
		timer_adjust: {
			name: 'Timer: add or take off time',
			options: [
				timer,
				{ id: 'seconds', type: 'number', label: 'Seconds (negative takes off)', default: 60, min: -35999, max: 35999, asInteger: true },
			],
			callback: async ({ options }) => send({ type: 'timer.adjust', timer: str(options, 'timer'), seconds: num(options, 'seconds') }),
		},
		slideshow_next: {
			name: 'Slideshow: next slide',
			options: [slideshow],
			callback: async ({ options }) => send({ type: 'slideshow.next', ...show(options) }),
		},
		slideshow_previous: {
			name: 'Slideshow: previous slide',
			options: [slideshow],
			callback: async ({ options }) => send({ type: 'slideshow.previous', ...show(options) }),
		},
		slideshow_go_to: {
			name: 'Slideshow: show slide by name',
			description: 'Shows the slide with this name, on every screen.',
			options: [slideshow, slide],
			callback: async ({ options }) => send({ type: 'slideshow.go_to', ...show(options), name: str(options, 'slide') }),
		},
		slideshow_play: {
			name: 'Slideshow: play (move on by itself)',
			options: [slideshow],
			callback: async ({ options }) => send({ type: 'slideshow.play', ...show(options) }),
		},
		slideshow_pause: {
			name: 'Slideshow: pause (stay on the slide shown)',
			options: [slideshow],
			callback: async ({ options }) => send({ type: 'slideshow.pause', ...show(options) }),
		},
		slideshow_toggle: {
			name: 'Slideshow: play or pause',
			options: [slideshow],
			callback: async ({ options }) => {
				const wanted = str(options, 'slideshow')
				const found = (self.status.slideshows ?? []).find(
					(s) => s.id === wanted || s.name.toLowerCase() === wanted.toLowerCase(),
				)
				await send({ type: found?.playing ? 'slideshow.pause' : 'slideshow.play', source: wanted })
			},
		},
		message_show: {
			name: 'Stage message: show',
			options: [message],
			callback: async ({ options }) => send({ type: 'message.show', message: str(options, 'message') }),
		},
		message_show_text: {
			name: 'Stage message: show text',
			options: [{ id: 'text', type: 'textinput', label: 'Text', default: '', useVariables: true }],
			callback: async ({ options }) => send({ type: 'message.show_text', text: str(options, 'text') }),
		},
		message_hide: {
			name: 'Stage message: hide',
			options: [],
			callback: async () => send({ type: 'message.hide' }),
		},
		stream_start: {
			name: 'Livestream: start',
			description: 'Goes live on the stream\'s server. Engage and Disengage leave streams alone.',
			options: [stream],
			callback: async ({ options }) => send({ type: 'stream.start', ...onStream(options) }),
		},
		stream_stop: {
			name: 'Livestream: stop',
			description: 'Ends the livestream: viewers see it end. Put it on a button of its own, away from others.',
			options: [stream],
			callback: async ({ options }) => send({ type: 'stream.stop', ...onStream(options) }),
		},
		theme_set: {
			name: 'Theme: put on air',
			options: [listField('theme', 'Theme', status.themes ?? [])],
			callback: async ({ options }) => send({ type: 'theme.set', theme: str(options, 'theme') }),
		},
		command: {
			name: 'Any ProBS command (JSON)',
			description: 'Every command is listed in the ProBS API docs (Settings → Remote control → Open the API docs).',
			options: [
				{ id: 'json', type: 'textinput', label: 'Command', default: '{"type": "transition.all"}', useVariables: true },
			],
			callback: async ({ options }) => {
				try {
					await send(JSON.parse(str(options, 'json')) as Record<string, unknown>)
				} catch (e) {
					self.log('warn', `ProBS command is not valid JSON: ${e instanceof Error ? e.message : String(e)}`)
				}
			},
		},
	}
}
