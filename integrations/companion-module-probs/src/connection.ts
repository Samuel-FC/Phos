// The link to ProBS: a WebSocket to /api/v1/ws that subscribes to the
// status and sends commands. It reconnects by itself. Node 22 has
// WebSocket and fetch built in, so the module needs nothing else.

import { baseUrl, type Status } from './state.js'

export type LinkState =
	| { kind: 'connecting' }
	| { kind: 'connected' }
	| { kind: 'unauthorized' }
	| { kind: 'failed'; message: string }

export interface LinkEvents {
	state(state: LinkState): void
	status(status: Status): void
	/** A command ProBS refused, or one that could not be sent. */
	refused(command: string, message: string): void
}

/** The answer to a command. */
export interface Ack {
	ok: boolean
	message?: string
	created?: string | null
}

const COMMAND_TIMEOUT_MS = 5000
const RETRY_MIN_MS = 1000
const RETRY_MAX_MS = 10000

export class Link {
	#target: { host: string; port: number }
	#token: string
	#events: LinkEvents
	#socket: WebSocket | null = null
	#retry: ReturnType<typeof setTimeout> | null = null
	#retryMs = RETRY_MIN_MS
	#nextId = 1
	#pending = new Map<number, { resolve: (ack: Ack) => void; timer: ReturnType<typeof setTimeout> }>()
	#closed = false

	constructor(target: { host: string; port: number }, token: string, events: LinkEvents) {
		this.#target = target
		this.#token = token
		this.#events = events
		void this.#connect()
	}

	get connected(): boolean {
		return this.#socket?.readyState === WebSocket.OPEN
	}

	/** Sends a command; the promise answers with ProBS's ack. */
	send(command: Record<string, unknown>): Promise<Ack> {
		const name = String(command.type ?? '')
		const socket = this.#socket
		if (!socket || socket.readyState !== WebSocket.OPEN) {
			const message = 'not connected to ProBS'
			this.#events.refused(name, message)
			return Promise.resolve({ ok: false, message })
		}
		const id = this.#nextId++
		return new Promise<Ack>((resolve) => {
			const timer = setTimeout(() => {
				this.#pending.delete(id)
				const message = 'ProBS did not answer'
				this.#events.refused(name, message)
				resolve({ ok: false, message })
			}, COMMAND_TIMEOUT_MS)
			this.#pending.set(id, {
				resolve: (ack) => {
					if (!ack.ok) this.#events.refused(name, ack.message ?? 'refused')
					resolve(ack)
				},
				timer,
			})
			socket.send(JSON.stringify({ id, command }))
		})
	}

	close(): void {
		this.#closed = true
		if (this.#retry) clearTimeout(this.#retry)
		this.#socket?.close()
		this.#socket = null
		for (const [, pending] of this.#pending) {
			clearTimeout(pending.timer)
			pending.resolve({ ok: false, message: 'closed' })
		}
		this.#pending.clear()
	}

	async #connect(): Promise<void> {
		if (this.#closed) return
		this.#events.state({ kind: 'connecting' })
		const base = baseUrl(this.#target)
		// Ask over HTTP first: a WebSocket refused for a wrong token only
		// says "error", HTTP says 401.
		try {
			const headers: Record<string, string> = {}
			if (this.#token) headers.Authorization = `Bearer ${this.#token}`
			const response = await fetch(`${base}/api/v1/status`, {
				headers,
				signal: AbortSignal.timeout(3000),
			})
			if (response.status === 401) {
				this.#events.state({ kind: 'unauthorized' })
				this.#later()
				return
			}
			if (!response.ok) throw new Error(`HTTP ${response.status}`)
			this.#events.status((await response.json()) as Status)
		} catch (e) {
			this.#events.state({ kind: 'failed', message: `cannot reach ProBS at ${base}: ${errorText(e)}` })
			this.#later()
			return
		}
		if (this.#closed) return
		const query = this.#token ? `?token=${encodeURIComponent(this.#token)}` : ''
		const socket = new WebSocket(`${base.replace(/^http/, 'ws')}/api/v1/ws${query}`)
		this.#socket = socket
		socket.addEventListener('open', () => {
			this.#retryMs = RETRY_MIN_MS
			socket.send(JSON.stringify({ id: 0, subscribe: ['status'] }))
			this.#events.state({ kind: 'connected' })
		})
		socket.addEventListener('message', (event) => this.#receive(String(event.data)))
		socket.addEventListener('close', () => {
			if (this.#socket !== socket) return
			this.#socket = null
			for (const [, pending] of this.#pending) {
				clearTimeout(pending.timer)
				pending.resolve({ ok: false, message: 'the connection closed' })
			}
			this.#pending.clear()
			if (!this.#closed) {
				this.#events.state({ kind: 'failed', message: 'the connection to ProBS closed' })
				this.#later()
			}
		})
		// 'error' is always followed by 'close', which reconnects.
		socket.addEventListener('error', () => {})
	}

	#receive(text: string): void {
		let message: Record<string, unknown>
		try {
			message = JSON.parse(text) as Record<string, unknown>
		} catch {
			return
		}
		if (message.event === 'status' && message.status) {
			this.#events.status(message.status as Status)
			return
		}
		if (typeof message.id === 'number' && message.id > 0) {
			const pending = this.#pending.get(message.id)
			if (pending) {
				clearTimeout(pending.timer)
				this.#pending.delete(message.id)
				pending.resolve({
					ok: message.ok === true,
					message: typeof message.message === 'string' ? message.message : undefined,
					created: typeof message.created === 'string' ? message.created : null,
				})
			}
		}
	}

	#later(): void {
		if (this.#closed || this.#retry) return
		const wait = this.#retryMs
		this.#retryMs = Math.min(this.#retryMs * 2, RETRY_MAX_MS)
		this.#retry = setTimeout(() => {
			this.#retry = null
			void this.#connect()
		}, wait)
	}
}

function errorText(e: unknown): string {
	if (e instanceof Error) {
		const cause = (e as Error & { cause?: unknown }).cause
		return cause instanceof Error ? cause.message : e.message
	}
	return String(e)
}
