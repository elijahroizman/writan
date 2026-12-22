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

test('check-repo-files catches case collisions', () => {
  const runner = "const all = []\nexport const notInCI = []\n"
  withFixture(
    { 'scripts/test-browser.mjs': runner },
    ['scripts/test-browser.mjs', 'docs/Guide.md', 'docs/guide.md'],
    (root, tracked) => {
      const errors = checkRepoFiles({ root, tracked })
      assert.equal(errors.length, 1)
      assert.match(errors[0], /docs\/guide\.md: collides in case with "docs\/Guide\.md"/)
    },
  )
})

test('check-repo-files catches unlisted stress tests and skips harness.mjs', () => {
  const runner = [
    'const all = [',
    "  'tests/stress/ui/listed.mjs',",
    ']',
    'export const notInCI = [',
    "  ['tests/stress/native/manual.mjs', 'manual check'],",
    ']',
  ].join('\n')
  withFixture(
    { 'scripts/test-browser.mjs': runner },
    [
      'scripts/test-browser.mjs',
      'tests/stress/ui/harness.mjs',
      'tests/stress/ui/listed.mjs',
      'tests/stress/ui/orphan.mjs',
      'tests/stress/native/manual.mjs',
      'tests/stress/native/orphan-native.mjs',
    ],
    (root, tracked) => {
      const errors = checkRepoFiles({ root, tracked })
      assert.equal(errors.length, 2)
      assert.match(errors[0], /tests\/stress\/ui\/orphan\.mjs: not listed in scripts\/test-browser\.mjs/)
      assert.match(errors[1], /tests\/stress\/native\/orphan-native\.mjs: not listed in scripts\/test-browser\.mjs/)
    },
  )
})

test('check-repo-files catches missing reason, overlap, duplicate and missing target', () => {
  const runner = [
    'const all = [',
    "  'tests/stress/ui/a.mjs',",
    "  'tests/stress/ui/a.mjs',",
    ']',
    'export const notInCI = [',
    "  ['tests/stress/ui/a.mjs', 'both places'],",
    "  ['tests/stress/ui/b.mjs', ''],",
    "  ['tests/stress/ui/deleted.mjs', 'no longer there'],",
    ']',
  ].join('\n')
  withFixture(
    { 'scripts/test-browser.mjs': runner },
    ['scripts/test-browser.mjs', 'tests/stress/ui/a.mjs', 'tests/stress/ui/b.mjs'],
    (root, tracked) => {
      const errors = checkRepoFiles({ root, tracked })
      assert.equal(errors.length, 4)
      assert.ok(errors.some((e) => /duplicate "tests\/stress\/ui\/a\.mjs" in `all`/.test(e)))
      assert.ok(errors.some((e) => /"tests\/stress\/ui\/a\.mjs" is in both `all` and `notInCI`/.test(e)))
      assert.ok(errors.some((e) => /`notInCI` entry "tests\/stress\/ui\/b\.mjs" needs a short reason/.test(e)))
      assert.ok(errors.some((e) => /"tests\/stress\/ui\/deleted\.mjs" does not exist/.test(e)))
    },
  )
})

test('check-repo-files takes tests listed in `sharing`, and catches one listed twice', () => {
  const runner = (all) => `const all = [${all}]\nconst sharing = ['tests/stress/ui/a.mjs']\nexport const notInCI = []\n`
  const files = { 'scripts/test-browser.mjs': runner(''), 'tests/stress/ui/a.mjs': '' }
  withFixture(files, null, (root, tracked) => assert.deepEqual(checkRepoFiles({ root, tracked }), []))
  withFixture({ ...files, 'scripts/test-browser.mjs': runner("'tests/stress/ui/a.mjs'") }, null, (root, tracked) => assert.match(checkRepoFiles({ root, tracked }).join('\n'), /duplicate "tests\/stress\/ui\/a\.mjs"/))
})
