// Which crates' tests CI runs for a change (scripts/engine-tests.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync, readdirSync } from 'node:fs'
import { OUTSIDE, affectedCrates, engineTestJobs } from '../../scripts/engine-tests.mjs'

const crates = readdirSync(new URL('../../crates', import.meta.url)).filter((d) => d.startsWith('office-'))

test('an Excel change leaves out Word, and tests what is built from Excel', () => {
  const affected = affectedCrates(['crates/office-sheets/src/lib.rs'])
  assert.deepEqual(affected, ['office-convert-wasm', 'office-sheets', 'office-sheets-wasm'])
  assert.deepEqual(engineTestJobs(affected), [
    { name: 'Excel and PowerPoint', packages: '-p office-sheets -p office-sheets-wasm' },
    { name: 'others', packages: '-p office-convert-wasm' },
  ])
})

test('a PowerPoint change also tests Word and Excel, which draw with its code', () => {
  const affected = affectedCrates(['crates/office-slides/src/lib.rs'])
  for (const name of ['office-word', 'office-sheets', 'office-convert-wasm']) assert.ok(affected.includes(name), name)
})

test('a change to the shared core tests every crate built from it', () => {
  const affected = affectedCrates(['crates/office-core/src/lib.rs'])
  for (const name of ['office-word', 'office-sheets', 'office-slides', 'office-math-wasm']) assert.ok(affected.includes(name), name)
})

test('the app’s own code doesn’t add engine tests', () => {
  assert.deepEqual(affectedCrates(['crates/office-pdf/src/lib.rs', 'src/App.tsx', 'docs/x.md']), ['office-pdf', 'office-pdf-wasm'])
})

test('the paths outside crates/ are the ones ci.yml runs the engine’s jobs for', () => {
  const ci = readFileSync(new URL('../../.github/workflows/ci.yml', import.meta.url), 'utf8')
  const filter = /^ {12}engine:\n((?: {14}- '.*'\n)+)/m.exec(ci)[1].match(/(?<=- ').*(?=')/g)
  assert.deepEqual(filter.filter((p) => !p.startsWith('crates/')).sort(), [...OUTSIDE].sort())
})

test('what the tests read outside the crates runs every test, in jobs that cover the workspace', () => {
  for (const path of ['crates/Cargo.lock', 'crates/.config/nextest.toml', '.github/workflows/ci.yml', 'src/engine/fonts/x.woff2', 'tests/stress/samples/x.docx', 'crates/new-crate/src/lib.rs']) {
    assert.equal(affectedCrates(['crates/office-sheets/src/lib.rs', path]), null, path)
  }
  const all = engineTestJobs(null)
  assert.equal(all.length, 3)
  const excluded = all.at(-1).packages.match(/(?<=--exclude )\S+/g).sort()
  assert.deepEqual(all.slice(0, -1).flatMap((j) => j.packages.match(/(?<=-p )\S+/g)).sort(), excluded)
})

test('the crates’ own Cargo.toml files agree with Cargo about what is built from what', (t) => {
  let metadata
  try {
    metadata = JSON.parse(execFileSync('cargo', ['metadata', '--no-deps', '--offline', '--format-version', '1'], { cwd: new URL('../../crates', import.meta.url), encoding: 'utf8', maxBuffer: 1 << 26, stdio: ['ignore', 'pipe', 'ignore'] }))
  } catch {
    return t.skip('no cargo here')
  }
  const names = metadata.packages.map((p) => p.name)
  assert.deepEqual([...names].sort(), [...crates].sort())
  for (const p of metadata.packages) {
    for (const d of p.dependencies) if (names.includes(d.name)) assert.ok(affectedCrates([`crates/${d.name}/src/lib.rs`]).includes(p.name), `${p.name} needs ${d.name}`)
  }
})
