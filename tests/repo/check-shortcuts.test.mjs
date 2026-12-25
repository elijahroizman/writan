import { test } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { checkRepo } from '../../scripts/check-shortcuts.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))

test('the repo writes no Mac keys into text every platform sees', () => {
  assert.deepEqual(checkRepo(root), [])
})

