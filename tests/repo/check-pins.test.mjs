import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkPins } from '../../scripts/check-pins.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))

test('check-pins passes on the real repo', () => {
  assert.deepEqual(checkPins({ root: REPO_ROOT }), [])
})

