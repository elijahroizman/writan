import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkDocs } from '../../scripts/check-docs.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))

test('check-docs passes on the real repo', () => {
  assert.deepEqual(checkDocs({ root: REPO_ROOT }), [])
})

