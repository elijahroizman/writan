import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkRepoFiles } from '../../scripts/check-repo-files.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))

test('check-repo-files passes on the real repo', () => {
  assert.deepEqual(checkRepoFiles({ root: REPO_ROOT }), [])
})

