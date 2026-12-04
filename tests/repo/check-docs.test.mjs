import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkDocs } from '../../scripts/check-docs.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))
const SCRIPT = join(REPO_ROOT, 'scripts/check-docs.mjs')

function withFixture(files, fn) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-check-docs-'))
  try {
    for (const [rel, content] of Object.entries(files)) {
      const full = join(dir, rel)
      mkdirSync(dirname(full), { recursive: true })
      writeFileSync(full, content)
    }
    return fn(dir, Object.keys(files))
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

test('check-docs passes on the real repo', () => {
  const errors = checkDocs({ root: REPO_ROOT })
  assert.deepEqual(errors, [])
  const run = spawnSync(process.execPath, [SCRIPT], { cwd: REPO_ROOT, encoding: 'utf8' })
  assert.equal(run.status, 0, run.stderr)
})

test('check-docs catches broken relative links and broken anchors', () => {
  withFixture(
    {
      'README.md': [
        '# Home',
        'See [ok](docs/guide.md#getting-started).',
        'See [missing](docs/nope.md).',
        'See [bad anchor](docs/guide.md#wrong-heading).',
        'See [bad self](#no-such-section).',
        'See [external](https://example.com/404) and [mail](mailto:a@b.c).',
      ].join('\n'),
      'docs/guide.md': '# Guide\n\n## Getting started\n\nHello.\n',
    },
    (root, tracked) => {
      const errors = checkDocs({ root, tracked })
      assert.equal(errors.length, 3)
      assert.match(errors[0], /README\.md:3: broken link "docs\/nope\.md"/)
      assert.match(errors[1], /README\.md:4: broken anchor "#wrong-heading"/)
      assert.match(errors[2], /README\.md:5: broken anchor "#no-such-section"/)
    },
  )
})

test('check-docs catches missing backticked repo paths and allows wildcards, line suffixes and generated dirs', () => {
  withFixture(
    {
      'AGENTS.md': [
        'Valid file `src/app.ts:42` and anchor `docs/internals/dev.md#top` and dir `src/`.',
        'Valid command `scripts/run.mjs --flag`.',
        'Valid wildcard `src/*.ts`, template `plugins/<id>/index.ts`, brace `src/{a,b}.ts`, ellipsis `src/...`.',
        'Valid generated output `src/engine/wasm`.',
        'Broken path `src/deleted.ts:10`.',
        '```',
        'Ignore fenced `src/not-real.ts`',
        '```',
      ].join('\n'),
      'docs/internals/dev.md': '# Top\n\nBroken ref `scripts/gone.mjs`.\n',
      'docs/user/guide.md': 'User docs are not backtick-path-checked: `src/fake.ts`.\n',
      'src/app.ts': 'export {}\n',
      'scripts/run.mjs': '',
    },
    (root, tracked) => {
      const errors = checkDocs({ root, tracked })
      assert.equal(errors.length, 2)
      assert.match(errors[0], /AGENTS\.md:5: missing path `src\/deleted\.ts:10`/)
      assert.match(errors[1], /docs\/internals\/dev\.md:3: missing path `scripts\/gone\.mjs`/)
    },
  )
})

test('check-docs skips CHANGELOG.md and tests/stress/samples/', () => {
  withFixture(
    {
      'CHANGELOG.md': 'Old [dead](does/not/exist.md).\n',
      'tests/stress/samples/S1.md': 'Sample [dead](missing.md).\n',
    },
    (root, tracked) => {
      assert.deepEqual(checkDocs({ root, tracked }), [])
    },
  )
})
