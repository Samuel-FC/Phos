# ProBS module for Bitfocus Companion

Controls ProBS from Companion 5 or later (module API `@companion-module/base` 2.1). What the module does for an operator is in [`companion/HELP.md`](companion/HELP.md), which Companion shows as the module's help.

## Install

Each ProBS release has `companion-probs-<version>.tgz` attached. In Companion, open the **Modules** page and import the `.tgz` there, then add a **ProBS** connection.

## Develop

Requires Node 22 (or 26).

```bash
npm ci
npm test            # type-check, build and run the unit tests (src/*.test.ts)
npm run package     # build probs-<version>.tgz with companion-module-build
```

To try changes without packaging, point Companion's *Developer modules path* (in the launcher's settings) at the folder that holds this one. Companion then loads `dist/` and reloads it after every `npm run build`.

## Layout

| File | What it does |
|---|---|
| `src/main.ts` | The instance: config fields, connecting, sending definitions when the lists change |
| `src/connection.ts` | WebSocket to `/api/v1/ws`: status subscription, commands with acks, reconnecting |
| `src/state.ts` | The status types and the pure parts: variables, choices, slugs, colours, addresses |
| `src/actions.ts`, `src/feedbacks.ts`, `src/presets.ts` | What Companion shows, built from the status |
| `companion/manifest.json` | Id `probs`, runtime, Bonjour query for `_probs._tcp` |

The ProBS API itself is documented in the app at `/api/docs` (Settings → Remote control → Open the API docs).
