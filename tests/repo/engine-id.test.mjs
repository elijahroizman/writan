// The engine id that decides who may edit together (scripts/engine-id.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { engineFiles, engineId } from '../../scripts/engine-id.mjs'

const root = fileURLToPath(new URL('../..', import.meta.url))

/** A copy of the files the id is made from, each through `change`. */
function copy(t, change = (_file, bytes) => bytes) {
  const to = mkdtempSync(join(tmpdir(), 'writan-engine-id-'))
  t.after(() => rmSync(to, { recursive: true, force: true }))
  for (const file of engineFiles(root)) {
    mkdirSync(dirname(join(to, 'crates', file)), { recursive: true })
    writeFileSync(join(to, 'crates', file), change(file, readFileSync(join(root, 'crates', file))))
  }
  return to
}

const lf = (bytes) => bytes.toString('latin1').replaceAll('\r\n', '\n')

test('a checkout with Windows line endings has the same id', (t) => {
  const id = engineId(root)
  assert.match(id, /^[0-9a-f]{16}$/)
  assert.equal(engineId(copy(t, (_, b) => Buffer.from(lf(b), 'latin1'))), id)
  assert.equal(engineId(copy(t, (_, b) => Buffer.from(lf(b).replaceAll('\n', '\r\n'), 'latin1'))), id)
})

// CI runs this on Windows as well, where git may write the files with other line endings: every
// build of a commit, the app's on any system and the web's, then has the committed files' id.
test('this checkout has the id of the files as committed', { skip: !process.env.CI && 'a checkout being worked on differs' }, () => {
  const committed = engineId(root, (file) => execFileSync('git', ['cat-file', 'blob', `HEAD:crates/${file}`], { cwd: root, maxBuffer: 1 << 28 }))
  assert.equal(engineId(root), committed)
})

test('a change to any engine source, or to what it is built with, changes the id', (t) => {
  const id = engineId(root)
  for (const changed of ['office-engine/src/collab.rs', 'office-core/src/lib.rs', 'office-engine/src/geometry/presets.dat', 'office-word-wasm/src/lib.rs', 'Cargo.lock']) {
    assert.notEqual(engineId(copy(t, (file, b) => (file === changed ? Buffer.concat([b, Buffer.from('x')]) : b))), id, changed)
  }
})

test('files that are not the engine leave the id alone', (t) => {
  const to = copy(t)
  const id = engineId(to)
  mkdirSync(join(to, 'crates/office-core/src/formats/test_data'), { recursive: true })
  writeFileSync(join(to, 'crates/office-core/src/formats/test_data/new.docx'), 'x')
  writeFileSync(join(to, 'crates/office-core/src/.DS_Store'), 'x')
  cpSync(join(root, 'package.json'), join(to, 'package.json'))
  assert.equal(engineId(to), id)
})

test('it covers every crate the editors are built from', () => {
  const crates = new Set(engineFiles(root).map((f) => f.split('/')[0]))
  for (const name of ['office-core', 'office-engine', 'office-math', 'office-wasm', 'office-word', 'office-slides', 'office-sheets']) assert.ok(crates.has(name), name)
})
