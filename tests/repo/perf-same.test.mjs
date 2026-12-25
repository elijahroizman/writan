// Which files of two builds perf-compare.mjs takes for the same code (scripts/perf-same.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { sameCode } from '../../scripts/perf-same.mjs'

/** Two builds from `{ path: content }`, and whether the second's file at a URL is the same code. */
function builds(t, main, here) {
  const [a, b] = [main, here].map((files) => {
    const dir = mkdtempSync(join(tmpdir(), 'writan-perf-same-'))
    t.after(() => rmSync(dir, { recursive: true, force: true }))
    for (const [path, content] of Object.entries(files)) {
      mkdirSync(dirname(join(dir, path)), { recursive: true })
      writeFileSync(join(dir, path), content)
    }
    return dir
  })
  return sameCode(a, b)
}

test('a changed engine is other code, and the files that only name it are not', (t) => {
  const same = builds(
    t,
    { 'index.html': '<script src="/assets/main-AAAAAAAA.js">', 'assets/main-AAAAAAAA.js': 'load("./sheets-BBBBBBBB.wasm")', 'assets/sheets-BBBBBBBB.wasm': 'old' },
    { 'index.html': '<script src="/assets/main-CCCCCCCC.js">', 'assets/main-CCCCCCCC.js': 'load("./sheets-DDDDDDDD.wasm")', 'assets/sheets-DDDDDDDD.wasm': 'new' },
  )
  assert.equal(same('/'), true)
  assert.equal(same('/assets/main-CCCCCCCC.js?v=1'), true)
  assert.equal(same('/assets/sheets-DDDDDDDD.wasm'), false)
})

test('a changed line is other code even when a hash in the file changed too', (t) => {
  const same = builds(
    t,
    { 'index.html': '', 'assets/main-AAAAAAAA.js': 'a();load("./x-BBBBBBBB.js")', 'assets/x-BBBBBBBB.js': '1' },
    { 'index.html': '', 'assets/main-CCCCCCCC.js': 'b();load("./x-DDDDDDDD.js")', 'assets/x-DDDDDDDD.js': '1' },
  )
  assert.equal(same('/assets/main-CCCCCCCC.js'), false)
  assert.equal(same('/assets/x-DDDDDDDD.js'), true)
})

test('text that only looks like a hashed name still counts', (t) => {
  const same = builds(t, { 'index.html': '"./gone-AAAAAAAA.js"' }, { 'index.html': '"./gone-BBBBBBBB.js"' })
  assert.equal(same('/'), false)
})

test('of two files with one name, the one that changed is found, and so is a file that now loads the other', (t) => {
  const main = { 'index.html': '', 'assets/dist-AAAAAAAA.js': 'one', 'assets/dist-BBBBBBBB.js': 'two', 'assets/main-CCCCCCCC.js': '"./dist-AAAAAAAA.js"' }
  const changed = builds(t, main, { 'index.html': '', 'assets/dist-AAAAAAAA.js': 'one', 'assets/dist-DDDDDDDD.js': 'three', 'assets/main-CCCCCCCC.js': '"./dist-AAAAAAAA.js"' })
  assert.equal(changed('/assets/dist-AAAAAAAA.js'), true)
  assert.equal(changed('/assets/dist-DDDDDDDD.js'), false)
  assert.equal(changed('/assets/main-CCCCCCCC.js'), true)
  const swapped = builds(t, main, { ...main, 'assets/main-CCCCCCCC.js': '"./dist-BBBBBBBB.js"' })
  assert.equal(swapped('/assets/main-CCCCCCCC.js'), false)
})

test('a new file, and a path main answers with the page', (t) => {
  const same = builds(t, { 'index.html': 'x' }, { 'index.html': 'x', 'assets/new-AAAAAAAA.js': 'n' })
  assert.equal(same('/assets/new-AAAAAAAA.js'), false)
  assert.equal(same('/no-such-file'), true)
})

test('the engine id alone is not other code', (t) => {
  const id = (engine) => ({ 'index.html': '', 'assets/transport.js': `id="${engine}"`, 'frontend-kit/src/engine/wasm/engine-id.json': JSON.stringify({ engine }) })
  assert.equal(builds(t, id('0123456789abcdef'), id('fedcba9876543210'))('/assets/transport.js'), true)
})

test('a file main has and this build doesn’t, and a path that can’t be read', (t) => {
  const same = builds(t, { 'index.html': 'x', 'assets/gone-AAAAAAAA.js': 'g' }, { 'index.html': 'x' })
  assert.equal(same('/assets/gone-AAAAAAAA.js'), false)
  assert.equal(same('/%E0%A4%A'), false)
})
