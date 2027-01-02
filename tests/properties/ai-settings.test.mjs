// The AI switches (src/state/ai.ts): what's on at first, after an update, and under the main switch.
//
//   node --test tests/properties/ai-settings.test.mjs
//
// They're read once, when the module loads, so each start here loads a copy of its own.

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { registerHooks } from 'node:module'
import { test } from 'node:test'

// ts-loader.mjs doesn't know an address with a #, which is what makes Node load another copy.
registerHooks({
  load(url, context, next) {
    if (!url.includes('ai.ts#')) return next(url, context)
    return { format: 'module-typescript', source: readFileSync(new URL(url.split('#')[0]), 'utf8'), shortCircuit: true }
  },
})

let kept = new Map()
globalThis.window = { __TAURI_INTERNALS__: {} }
globalThis.localStorage = { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, v), removeItem: (k) => kept.delete(k) }
const { setProvider } = await import('../../src/state/provider.ts')

let starts = 0
const start = async () => (await import(`../../src/state/ai.ts#${++starts}`)).useAi
const read = ({ on, agents, ask, naming, background, token }) => ({ on, agents, ask, naming, background, token })

/** What may run in the app once `stored` was read and `then` ran, which the next start has too. */
async function settings(stored = {}, then = () => {}) {
  kept = new Map(Object.entries(stored))
  const useAi = await start()
  then(useAi.getState())
  const now = read(useAi.getState())
  assert.deepEqual(read((await start()).getState()), now, 'the next start has the same')
  return now
}
const only = ({ token: _token, ...rest }) => rest

const FIRST = { on: true, agents: true, ask: true, naming: false, background: false }
const OFF = { on: false, agents: false, ask: false, naming: false }
const old = (ai, more = {}) => ({ 'workspace.ai': JSON.stringify({ agents: true, token: 'token-from-before-0123', background: false, ...ai }), ...more })

test('at first AI is on, and naming new documents is off', async () => {
  assert.deepEqual(only(await settings()), FIRST)
})

test('an update keeps what was chosen, and naming is off with a provider chosen before', async () => {
  const { token, ...rest } = await settings(old({ background: true }, { 'workspace.provider': 'claude' }))
  assert.deepEqual(rest, { ...FIRST, background: true })
  assert.equal(token, 'token-from-before-0123')
  assert.deepEqual(only(await settings(old({ agents: false }))), { ...FIRST, agents: false })
})

test('choosing a provider doesn’t turn naming on', async () => {
  assert.equal((await settings({}, () => setProvider('claude'))).naming, false)
})

test('the main switch turns every feature off, and back on as they were', async () => {
  const choose = (ai) => (ai.setFeature('naming', true), ai.setFeature('ask', false), ai.setOn(false))
  assert.deepEqual(only(await settings({}, choose)), { ...OFF, background: false })
  assert.deepEqual(only(await settings({}, (ai) => (choose(ai), ai.setOn(true)))), { ...FIRST, naming: true, ask: false })
})

test('letting agents in, as the welcome screen does, turns AI on', async () => {
  assert.deepEqual(only(await settings({}, (ai) => (ai.setOn(false), ai.setAgents(true)))), FIRST)
})
