// The ProBS module for Bitfocus Companion (5.0 and later, module API 2.1).
// It connects to ProBS's control API, keeps the last status, and gives
// Companion actions, feedbacks, variables and presets built from it.

import {
	InstanceBase,
	InstanceStatus,
	type CompanionActionSchemaWithoutResult,
	type CompanionFeedbackSchema,
	type CompanionOptionValues,
	type CompanionVariableValues,
	type SomeCompanionConfigField,
} from '@companion-module/base'
import { actionDefinitions } from './actions.js'
import { Link, type LinkState } from './connection.js'
import { feedbackDefinitions } from './feedbacks.js'
import { presetDefinitions } from './presets.js'
import { definitionKey, EMPTY_STATUS, target, variableDefinitions, variableValues, type Status } from './state.js'
import { UpgradeScripts } from './upgrades.js'

export type Config = {
	bonjour_host?: string | null
	host?: string
	port?: number
}

export type Secrets = {
	token?: string
}

export type ModuleSchema = {
	config: Config
	secrets: Secrets
	actions: Record<string, CompanionActionSchemaWithoutResult<CompanionOptionValues>>
	feedbacks: Record<string, CompanionFeedbackSchema<CompanionOptionValues>>
	variables: CompanionVariableValues
}

export { UpgradeScripts }

export default class ProbsInstance extends InstanceBase<ModuleSchema> {
	config: Config = {}
	secrets: Secrets = {}
	status: Status = EMPTY_STATUS
	link: Link | null = null
	/** What the current definitions were made from. */
	#defined: string | null = null
	#label = ''

	constructor(internal: unknown) {
		super(internal)
	}

	async init(config: Config, _isFirstInit: boolean, secrets: Secrets): Promise<void> {
		this.config = config
		this.secrets = secrets ?? {}
		this.#define(true)
		this.#connect()
	}

	async destroy(): Promise<void> {
		this.link?.close()
		this.link = null
	}

	async configUpdated(config: Config, secrets: Secrets): Promise<void> {
		this.config = config
		this.secrets = secrets ?? {}
		// The connection may have been renamed: presets name it in variables.
		this.#define(true)
		this.#connect()
	}

	getConfigFields(): SomeCompanionConfigField[] {
		return [
			{
				type: 'static-text',
				id: 'info',
				label: 'ProBS',
				width: 12,
				value:
					'Pick the Mac running ProBS, or type its address. The port is in ProBS under Settings → Remote control (7070 unless changed). If "Require token" is on there, copy the token here.',
			},
			{
				type: 'bonjour-device',
				id: 'bonjour_host',
				label: 'ProBS on the network',
				width: 12,
			},
			{
				type: 'textinput',
				id: 'host',
				label: 'Address',
				width: 8,
				default: '127.0.0.1',
				isVisibleExpression: '!$(options:bonjour_host)',
			},
			{
				type: 'number',
				id: 'port',
				label: 'Port',
				width: 4,
				default: 7070,
				min: 1,
				max: 65535,
				isVisibleExpression: '!$(options:bonjour_host)',
			},
			{
				type: 'secret-text',
				id: 'token',
				label: 'Token (only when ProBS requires one)',
				width: 12,
			},
		]
	}

	#connect(): void {
		this.link?.close()
		this.link = null
		const where = target(this.config)
		if (!where) {
			this.updateStatus(InstanceStatus.BadConfig, 'Pick ProBS on the network or type its address')
			return
		}
		this.link = new Link(where, this.secrets.token?.trim() ?? '', {
			state: (state) => this.#linkState(state),
			status: (status) => this.#received(status),
			refused: (command, message) => this.log('warn', `ProBS refused ${command || 'a command'}: ${message}`),
		})
	}

	#linkState(state: LinkState): void {
		switch (state.kind) {
			case 'connecting':
				this.updateStatus(InstanceStatus.Connecting)
				break
			case 'connected':
				this.updateStatus(InstanceStatus.Ok)
				break
			case 'unauthorized':
				this.updateStatus(InstanceStatus.AuthenticationFailure, 'ProBS requires a token: copy it from Settings → Remote control')
				break
			case 'failed':
				this.updateStatus(InstanceStatus.ConnectionFailure, state.message)
				break
		}
	}

	#received(status: Status): void {
		this.status = status
		this.#define(false)
		this.setVariableValues(variableValues(status))
		this.checkAllFeedbacks()
	}

	/** Sends the definitions again when the scenes, screens, timers or messages changed. */
	#define(force: boolean): void {
		const key = definitionKey(this.status)
		if (!force && key === this.#defined && this.label === this.#label) return
		this.#defined = key
		this.#label = this.label
		this.setActionDefinitions(actionDefinitions(this, this.status))
		this.setFeedbackDefinitions(feedbackDefinitions(this, this.status))
		const variables: Record<string, { name: string }> = {}
		for (const v of variableDefinitions(this.status)) variables[v.id] = { name: v.name }
		this.setVariableDefinitions(variables)
		const { structure, presets } = presetDefinitions(this.status, this.label)
		this.setPresetDefinitions(structure, presets)
	}
}
