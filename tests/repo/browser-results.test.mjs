// When a browser test's pass on main is reused (scripts/browser-results.mjs, trace-inputs.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { resultsFor } from '../../scripts/browser-results.mjs'

const SCRIPT = 'tests/stress/ui/a.mjs'

/** A checkout with one test, whose pass is saved after it read `sample.md` and loaded two files. */
function passed(t, { trace = {}, urls = ['/', '/assets/main-AAAAAAAA.js'] } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'writan-results-test-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const write = (path, text) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), text)
  }
  write(SCRIPT, 'test')
  write('sample.md', 'sample')
  write('scripts/test-browser.mjs', "run()\n  ['tests/stress/ui/a.mjs', 3],\n")
  write('dist/index.html', 'page')
  write('dist/assets/main-AAAAAAAA.js', 'main')
  write('dist/assets/other-AAAAAAAA.js', 'other')
  const file = join(root, 'results.json')
  const open = () => resultsFor(file, { root })
  const results = open()
  writeFileSync(results.start(SCRIPT), JSON.stringify({ files: [SCRIPT, 'sample.md'], unsafe: [], ...trace }))
  results.passed(SCRIPT, new Set(urls))
  results.save()
  return { write, reused: () => open().reusable([SCRIPT]).length === 1 }
}

test('a pass is reused while nothing it used changed', (t) => {
  const { write, reused } = passed(t)
  assert.equal(reused(), true)
  write('dist/assets/other-AAAAAAAA.js', 'not loaded by it')
  write('README.md', 'not read by it')
  write('scripts/test-browser.mjs', "run()\n  ['tests/stress/ui/a.mjs', 9],\n  ['tests/stress/ui/b.mjs', 2],\n")
  assert.equal(reused(), true)
})

for (const [what, path] of [['the test', SCRIPT], ['a file it read', 'sample.md'], ['a file its page loaded', 'dist/assets/main-AAAAAAAA.js'], ['the runner', 'scripts/test-browser.mjs'], ['the packages', 'package-lock.json']]) {
  test(`it runs again when ${what} changed`, (t) => {
    const { write, reused } = passed(t)
    write(path, 'changed')
    assert.equal(reused(), false)
  })
}

test('a pass that can’t be followed isn’t kept', (t) => {
  assert.equal(passed(t, { trace: { unsafe: ['runs collab-relay'] } }).reused(), false)
  assert.equal(passed(t, { trace: { files: ['sample.md'] } }).reused(), false)
  assert.equal(passed(t, { urls: ['/', '/plugins/latex/main.js'] }).reused(), false)
  assert.equal(passed(t, { urls: [] }).reused(), false)
  assert.equal(passed(t, { urls: ['/', '/%E0%A4%A'] }).reused(), false)
})

test('the trace has the files a script read or looked for, and the programs it ran', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'writan-trace-test-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const root = new URL('../../', import.meta.url)
  const trace = (code) => {
    writeFileSync(join(dir, 'a.mjs'), code)
    execFileSync(process.execPath, ['--import', './scripts/trace-inputs.mjs', join(dir, 'a.mjs')], { cwd: root, env: { ...process.env, WRITAN_TRACE: join(dir, 'out.json') } })
    return JSON.parse(readFileSync(join(dir, 'out.json'), 'utf8'))
  }
  const read = trace("import { existsSync, readFileSync } from 'node:fs'\nimport { readFile } from 'node:fs/promises'\nreadFileSync('LICENSE'); existsSync('no-such-file'); await readFile('README.md')")
  assert.deepEqual(read, { files: ['LICENSE', 'README.md', 'no-such-file'], unsafe: [] })
  assert.deepEqual(trace("import { execFileSync } from 'node:child_process'\nexecFileSync('true')").unsafe, ['runs true'])
  assert.deepEqual(trace("import { existsSync } from 'node:fs'\nexistsSync('dist/index.html')").unsafe, ['reads the build itself'])
})
