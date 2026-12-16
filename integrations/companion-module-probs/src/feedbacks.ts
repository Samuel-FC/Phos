// Feedbacks: a button lights up when what it controls is on air. They read
// the last status ProBS sent, so they cost nothing to check.

import type { CompanionFeedbackDefinitions } from '@companion-module/base'
import { sceneField, screenField } from './actions.js'
import type ProbsInstance from './main.js'
import type { ModuleSchema } from './main.js'
import { matches, sceneOn, slideShown, streamState, type Status } from './state.js'

/** The app's own colours: red is on air, green is cued. */
export const LIVE = 0xc62a2f
export const CUED = 0x1f8a4c
export const ACTIVE = 0x2f6fdb
export const WARN = 0xd98c00
const WHITE = 0xffffff

const str = (options: Record<string, unknown>, key: string): string => String(options[key] ?? '').trim()

export function feedbackDefinitions(self: ProbsInstance, status: Status): CompanionFeedbackDefinitions<ModuleSchema['feedbacks']> {
	const now = () => self.status
	const timer = {
		id: 'timer',
		type: 'dropdown' as const,
		label: 'Timer',
		choices: status.timers.map((t) => ({ id: t.id, label: t.name })),
		default: status.timers[0]?.id ?? '',
		allowCustom: true,
	}
	const findTimer = (wanted: string) => now().timers.find((t) => matches(t, wanted))
	const stream = {
		id: 'stream',
		type: 'dropdown' as const,
		label: 'Stream',
		choices: [{ id: '', label: 'Any stream' }, ...(status.streams ?? []).map((s) => ({ id: s.id, label: s.name }))],
		default: '',
	}
	const slideshows = status.slideshows ?? []
	const slideshow = {
		id: 'slideshow',
		type: 'dropdown' as const,
		label: 'Slideshow',
		choices: slideshows.map((s) => ({ id: s.id, label: s.name })),
		default: slideshows[0]?.id ?? '',
		allowCustom: true,
	}
	const slideNames = [...new Set(slideshows.flatMap((s) => s.slides.map((sl) => sl.name)))]
	return {
		scene_live: {
			type: 'boolean',
			name: 'Scene is on air',
			description: 'Red while the scene is on program (on the screen chosen, or on any).',
			defaultStyle: { bgcolor: LIVE, color: WHITE },
			options: [sceneField(status), screenField(status, 'Any screen')],
			callback: ({ options }) => sceneOn(now(), str(options, 'scene'), str(options, 'screen'), 'program'),
		},
		scene_cued: {
			type: 'boolean',
			name: 'Scene is cued',
			description: 'Green while the scene is in preview (Studio mode).',
			defaultStyle: { bgcolor: CUED, color: WHITE },
			options: [sceneField(status), screenField(status, 'Any screen')],
			callback: ({ options }) => sceneOn(now(), str(options, 'scene'), str(options, 'screen'), 'preview'),
		},
		lyrics_on_air: {
			type: 'boolean',
			name: 'Lyrics are on screen',
			defaultStyle: { bgcolor: ACTIVE, color: WHITE },
			options: [],
			callback: () => now().lyrics.on_air,
		},
		lyrics_slide: {
			type: 'boolean',
			name: 'Lyrics: this slide is on screen',
			defaultStyle: { bgcolor: LIVE, color: WHITE },
			options: [{ id: 'position', type: 'number', label: 'Slide (1 is the first)', default: 1, min: 1, max: 999 }],
			callback: ({ options }) => {
				const lyrics = now().lyrics
				return lyrics.on_air && lyrics.position === Number(options.position ?? 0) - 1
			},
		},
		bible_on_air: {
			type: 'boolean',
			name: 'Bible verses are on screen',
			defaultStyle: { bgcolor: ACTIVE, color: WHITE },
			options: [],
			callback: () => now().bible.on_air,
		},
		slideshow_slide: {
			type: 'boolean',
			name: 'Slideshow shows a slide',
			description: 'Lit while the slideshow shows the slide with this name.',
			defaultStyle: { bgcolor: ACTIVE, color: WHITE },
			options: [
				slideshow,
				{
					id: 'slide',
					type: 'dropdown',
					label: 'Slide',
					choices: slideNames.map((name) => ({ id: name, label: name })),
					default: slideNames[0] ?? '',
					allowCustom: true,
				},
			],
			callback: ({ options }) => slideShown(now(), str(options, 'slideshow'), str(options, 'slide')),
		},
		slideshow_playing: {
			type: 'boolean',
			name: 'Slideshow moves on by itself',
			defaultStyle: { bgcolor: CUED, color: WHITE },
			options: [slideshow],
			callback: ({ options }) =>
				now().slideshows?.find((s) => matches(s, str(options, 'slideshow')))?.playing ?? false,
		},
		timer_running: {
			type: 'boolean',
			name: 'Timer is running',
			defaultStyle: { bgcolor: CUED, color: WHITE },
			options: [timer],
			callback: ({ options }) => findTimer(str(options, 'timer'))?.running ?? false,
		},
		timer_ended: {
			type: 'boolean',
			name: 'Timer has reached zero',
			defaultStyle: { bgcolor: LIVE, color: WHITE },
			options: [timer],
			callback: ({ options }) => findTimer(str(options, 'timer'))?.ended ?? false,
		},
		message_on_air: {
			type: 'boolean',
			name: 'Stage message is on screen',
			defaultStyle: { bgcolor: WARN, color: WHITE },
			options: [
				{
					id: 'message',
					type: 'dropdown',
					label: 'Message',
					choices: [{ id: '', label: 'Any message' }, ...status.messages.map((m) => ({ id: m.id, label: m.name }))],
					default: '',
					allowCustom: true,
				},
			],
			callback: ({ options }) => {
				const wanted = str(options, 'message')
				if (!wanted) return now().message !== null
				return now().messages.some((m) => matches(m, wanted) && m.on_air)
			},
		},
		theme_on_air: {
			type: 'boolean',
			name: 'Theme is on air',
			defaultStyle: { bgcolor: ACTIVE, color: WHITE },
			options: [
				{
					id: 'theme',
					type: 'dropdown',
					label: 'Theme',
					choices: (status.themes ?? []).map((t) => ({ id: t.id, label: t.name })),
					default: status.themes?.[0]?.id ?? '',
					allowCustom: true,
				},
			],
			callback: ({ options }) => {
				const wanted = str(options, 'theme')
				const theme = (now().themes ?? []).find((t) => matches(t, wanted))
				return theme !== undefined && theme.id === now().theme
			},
		},
		panic: {
			type: 'boolean',
			name: 'Panic is active',
			defaultStyle: { bgcolor: LIVE, color: WHITE },
			options: [screenField(status, 'Any screen')],
			callback: ({ options }) => {
				const wanted = str(options, 'screen')
				return now().screens.some((s) => (wanted === '' || matches(s, wanted)) && s.panic !== null)
			},
		},
		stream_live: {
			type: 'boolean',
			name: 'Livestream is live',
			defaultStyle: { bgcolor: LIVE, color: WHITE },
			options: [stream],
			callback: ({ options }) => streamState(now(), str(options, 'stream')) === 'live',
		},
		stream_trying: {
			type: 'boolean',
			name: 'Livestream is connecting or reconnecting',
			defaultStyle: { bgcolor: WARN, color: 0x000000 },
			options: [stream],
			callback: ({ options }) => {
				const state = streamState(now(), str(options, 'stream'))
				return state === 'connecting' || state === 'reconnecting'
			},
		},
		outputs_engaged: {
			type: 'boolean',
			name: 'Outputs are on air',
			defaultStyle: { bgcolor: LIVE, color: WHITE },
			options: [],
			callback: () => now().outputs_engaged,
		},
	}
}
