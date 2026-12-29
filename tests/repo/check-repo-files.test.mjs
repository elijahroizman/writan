import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkRepoFiles } from '../../scripts/check-repo-files.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))

test('check-repo-files passes on the real repo', () => {
  assert.deepEqual(checkRepoFiles({ root: REPO_ROOT }), [])
})

test('names that differ only in case collide, also as .ts and .tsx', () => {
  const collisions = (...tracked) => checkRepoFiles({ root: REPO_ROOT, tracked }).filter((e) => e.includes('collides in case')).length
  assert.equal(collisions('src/Shapes.tsx', 'src/shapes.ts'), 1)
  assert.equal(collisions('docs/A.md', 'docs/a.md'), 1)
  assert.equal(collisions('src/shapes.ts', 'src/shapes.tsx', 'src/shapes.css'), 0)
})

