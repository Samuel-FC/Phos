// Unit tests of the plain parts: `npm test`.

import { test } from 'node:test'
import assert from 'node:assert/strict'
import { EMPTY_STATUS, definitionKey, playlistValues, rgb, sceneOn, slideShown, streamState, slugs, target, textOn, variableDefinitions, variableValues, type Status } from './state.js'

const status: Status = {
	...EMPTY_STATUS,
	revision: 7,
	screens: [
		{ id: 's1', name: 'LED Wall', linked: true, mode: 'live', program: 'c1', preview: 'c2', panic: null },
		{ id: 's2', name: 'Stage', linked: true, mode: 'live', program: 'c2', preview: null, panic: 'black' },
	],
	scenes: [
		{ id: 'c1', name: 'Welcome', color: '#c62a2f', section: null, hotkey: null },
		{ id: 'c2', name: 'Worship', color: null, section: 'x1', hotkey: null },
	],
	sections: [{ id: 'x1', name: 'Songs', color: null, collapsed: false }],
	lyrics: {
		song: { id: 'g1', title: 'Morning Light' },
		arrangement: null,
		slides: [
			{ label: 'Verse 1', text: 'One' },
			{ label: 'Chorus', text: 'Sing' },
		],
		position: 1,
		on_air: true,
		current: 'Sing',
		next: null,
	},
	timers: [
		{ id: 't1', name: 'Walk-in', text: '4:59', running: true, ended: false, kind: 'countdown' },
		{ id: 't2', name: 'Walk in', text: '0:00', running: false, ended: true, kind: 'countdown' },
	],
}

test('the theme variable names the theme on air', () => {
	const themed: Status = {
		...status,
		themes: [
			{ id: '00000000-0000-0000-0000-000000000000', name: 'Default' },
			{ id: 't1', name: 'Sermon' },
		],
		theme: 't1',
	}
	assert.equal(variableValues(themed).theme, 'Sermon')
	assert.equal(variableValues({ ...themed, themes: undefined }).theme, '', 'an older ProBS sends no themes')
	assert.notEqual(definitionKey(themed), definitionKey(status), 'new themes rebuild the presets')
})

test('variables name screens and timers by readable, unique slugs', () => {
	const ids = variableDefinitions(status).map((d) => d.id)
	assert.ok(ids.includes('screen_led_wall_program'))
	assert.ok(ids.includes('timer_walk_in'))
	assert.ok(ids.includes('timer_walk_in_2'), 'two timers with the same slug both get one')
	const values = variableValues(status)
	assert.equal(values.screen_led_wall_program, 'Welcome')
	assert.equal(values.screen_led_wall_preview, 'Worship')
	assert.equal(values.screen_stage_preview, '')
	assert.equal(values.lyrics_section, 'Chorus')
	assert.equal(values.lyrics_position, '2/2')
	assert.equal(values.timer_walk_in, '4:59')
	assert.equal(values.timer_walk_in_2_running, false)
	assert.equal(slugs([{ id: 'a', name: 'Één — scherm!' }]).get('a'), 'een_scherm')
})

test('scenes are on air on a screen, on any screen, by id or by name', () => {
	assert.ok(sceneOn(status, 'c1', '', 'program'))
	assert.ok(sceneOn(status, 'welcome', 'led wall', 'program'))
	assert.ok(!sceneOn(status, 'c1', 's2', 'program'))
	assert.ok(sceneOn(status, 'Worship', '', 'preview'))
	assert.ok(!sceneOn(status, 'nope', '', 'program'))
})

test('definitions change only when names or the lists change', () => {
	const timerTicked = { ...status, timers: status.timers.map((t) => ({ ...t, text: '4:58' })) }
	assert.equal(definitionKey(timerTicked), definitionKey(status))
	const renamed = { ...status, scenes: [{ ...status.scenes[0], name: 'Hello' }, status.scenes[1]] }
	assert.notEqual(definitionKey(renamed), definitionKey(status))
})

test('colours and addresses', () => {
	assert.equal(rgb('#c62a2f'), 0xc62a2f)
	assert.equal(rgb('#c62a2f80'), 0xc62a2f)
	assert.equal(rgb(null), null)
	assert.equal(textOn(0xffffff), 0x000000)
	assert.equal(textOn(0x202226), 0xffffff)
	assert.deepEqual(target({ bonjour_host: '10.0.0.5:7071' }), { host: '10.0.0.5', port: 7071 })
	assert.deepEqual(target({ bonjour_host: null, host: ' kerk-mac.local ', port: 7070 }), { host: 'kerk-mac.local', port: 7070 })
	assert.deepEqual(target({ bonjour_host: 'fe80::1:7070' }), { host: 'fe80::1', port: 7070 })
	assert.equal(target({}), null)
})

test('playlist variables: the selected entry, the next one and the position', () => {
	const songs = [
		{ id: 'a', title: 'Opening' },
		{ id: 'b', title: 'Offering' },
		{ id: 'c', title: 'Closing' },
	]
	assert.deepEqual(playlistValues('song', songs, null), {
		playlist_song: '',
		playlist_song_next: 'Opening',
		playlist_song_position: '',
	})
	assert.deepEqual(playlistValues('song', songs, 'b'), {
		playlist_song: 'Offering',
		playlist_song_next: 'Closing',
		playlist_song_position: '2/3',
	})
	assert.equal(playlistValues('song', songs, 'c').playlist_song_next, 'Closing', 'stays at the end')
	assert.equal(playlistValues('passage', undefined, null).playlist_passage_next, '', 'an older ProBS')
})

test('slideshows: the slide shown by name, its position and play state (FB-10)', () => {
	const withShows: Status = {
		...status,
		slideshows: [
			{
				id: 'p1',
				name: 'Announcements',
				slides: [
					{ id: 'a', name: 'Welcome' },
					{ id: 'b', name: 'Photos' },
				],
				slide: 1,
				playing: false,
				on_air: true,
			},
		],
	}
	const values = variableValues(withShows)
	assert.equal(values.slideshow_announcements_slide, 'Photos')
	assert.equal(values.slideshow_announcements_position, '2/2')
	assert.equal(values.slideshow_announcements_playing, false)
	assert.ok(variableDefinitions(withShows).some((d) => d.id === 'slideshow_announcements_slide'))
	assert.ok(slideShown(withShows, 'announcements', 'photos'))
	assert.ok(slideShown(withShows, 'p1', 'b'), 'by ids')
	assert.ok(!slideShown(withShows, 'Announcements', 'Welcome'))
	assert.ok(!slideShown(status, 'Announcements', 'Photos'), 'an older ProBS')
	assert.notEqual(definitionKey(withShows), definitionKey(status))
})

test('the stream state is the best of the streams running', () => {
	assert.equal(streamState(status), 'off', 'no streams')
	const streaming: Status = {
		...status,
		streams: [
			{ id: 'o1', name: 'YouTube', screen: 's1', streaming: true, report: { state: 'reconnecting', since_ms: 1, error: 'gone' } },
			{ id: 'o2', name: 'Facebook', screen: 's1', streaming: true, report: null },
			{ id: 'o3', name: 'Spare', screen: 's2', streaming: false },
		],
	}
	assert.equal(streamState(streaming), 'reconnecting')
	assert.equal(streamState(streaming, 'facebook'), 'connecting', 'by name, not started yet')
	assert.equal(streamState(streaming, 'o3'), 'off')
	streaming.streams![1]!.report = { state: 'live', since_ms: 5 }
	assert.equal(streamState(streaming), 'live')
	assert.equal(variableValues(streaming).stream_state, 'live')
})
