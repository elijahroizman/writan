import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkRepoFiles } from '../../scripts/check-repo-files.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))

function withFixture(files, trackedOverride, fn) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-check-repo-files-'))
  try {
    for (const [rel, content] of Object.entries(files)) {
      const full = join(dir, rel)
      mkdirSync(dirname(full), { recursive: true })
      writeFileSync(full, content)
    }
    return fn(dir, trackedOverride ?? Object.keys(files))
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

test('check-repo-files passes on the real repo', () => {
  assert.deepEqual(checkRepoFiles({ root: REPO_ROOT }), [])
})

