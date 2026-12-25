// The engine modules checkouts on one computer share (scripts/engine-cache.mjs). A copy must only ever
// stand in for a build of exactly the same code, and a damaged one must not be used.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, utimesSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { cacheFolder, cratesOf, keep, moduleKey, restore, toolsKey } from '../../scripts/engine-cache.mjs'

const temp = (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'writan-engine-cache-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  return dir
}
const sha = (text) => createHash('sha256').update(text).digest('hex')

/** A module as scripts/engine.mjs leaves it. */
function built(dir, code = 'wasm') {
  const job = { out: join(dir, 'wasm'), stampPath: join(dir, 'wasm', 'x.stamp.json') }
  mkdirSync(job.out, { recursive: true })
  writeFileSync(join(job.out, 'x_bg.wasm'), code)
  writeFileSync(job.stampPath, JSON.stringify({ profile: 'release', outputs: { 'x_bg.wasm': sha(code) } }))
  return job
}

test('any change to what a module is built from, or how, changes its key', (t) => {
  const crates = temp(t)
  const write = (file, text) => {
    mkdirSync(join(crates, file, '..'), { recursive: true })
    writeFileSync(join(crates, file), text)
  }
  write('Cargo.toml', '[workspace]')
  write('Cargo.lock', '')
  write('office-a/Cargo.toml', '[dependencies]\noffice-b.workspace = true\n# office-c is not used\n')
  write('office-a/src/lib.rs', 'a')
  write('office-b/Cargo.toml', '')
  write('office-b/src/data.bin', 'b')
  write('office-c/Cargo.toml', '')
  write('office-c/src/lib.rs', 'c')
  assert.deepEqual([...cratesOf(crates, 'office-a')], ['office-a', 'office-b'])
  const key = (recipe = { profile: 'release' }) => moduleKey(crates, 'office-a', recipe)
  const first = key()
  assert.equal(key(), first)
  write('office-c/src/lib.rs', 'changed')
  assert.equal(key(), first, 'a crate it is not built from')
  assert.notEqual(key({ profile: 'wasm-fast' }), first)
  for (const [file, text] of [['office-a/src/lib.rs', 'a'], ['office-b/src/data.bin', 'b'], ['Cargo.lock', ''], ['Cargo.toml', '[workspace]'], ['office-c/Cargo.toml', '']]) {
    write(file, `${text} `)
    assert.notEqual(key(), first, file)
    write(file, text)
    assert.equal(key(), first)
  }
  write('office-b/src/new.rs', '')
  assert.notEqual(key(), first, 'a new file')
})

test('the key follows the tools and their settings', (t) => {
  const crates = temp(t)
  const node = [process.execPath, '--version']
  const env = { PATH: process.env.PATH, CARGO_HOME: crates }
  const plain = toolsKey(crates, [node], env)
  assert.equal(toolsKey(crates, [node], { ...env, CARGO_TARGET_DIR: '/elsewhere', EDITOR: 'vi' }), plain)
  assert.notEqual(toolsKey(crates, [node], { ...env, RUSTFLAGS: '-C debuginfo=1' }), plain)
  writeFileSync(join(crates, 'config.toml'), '[build]')
  assert.notEqual(toolsKey(crates, [node], env), plain)
  assert.equal(toolsKey(crates, [[process.execPath, '-e', 'process.exit(1)']], env), null)
  // Windows takes these in any case.
  const windows = (more) => toolsKey(crates, [node], { ...env, ...more }, 'win32')
  assert.equal(windows({ rustflags: '-C debuginfo=1' }), windows({ RUSTFLAGS: '-C debuginfo=1' }))
  assert.notEqual(windows({ rustflags: '-C debuginfo=1' }), windows({}))
})

test('a kept module is copied, unless it is damaged or not good enough', (t) => {
  const dir = temp(t)
  const folder = join(dir, 'cache')
  keep(folder, 'key', built(join(dir, 'one')))
  const other = { out: join(dir, 'two'), stampPath: join(dir, 'two', 'x.stamp.json') }
  assert.equal(restore(folder, 'missing', other, () => true), false)
  assert.equal(restore(folder, 'key', other, () => false), false)
  assert.equal(existsSync(other.stampPath), false)
  assert.equal(restore(folder, 'key', other, (stamp) => stamp.profile === 'release'), true)
  assert.equal(readFileSync(join(other.out, 'x_bg.wasm'), 'utf8'), 'wasm')
  assert.deepEqual(readdirSync(other.out).sort(), ['x.stamp.json', 'x_bg.wasm'])

  writeFileSync(join(folder, 'key', 'x_bg.wasm'), 'wasn')
  writeFileSync(join(other.out, 'x_bg.wasm'), 'mine')
  t.mock.method(console, 'warn', () => {})
  assert.equal(restore(folder, 'key', other, () => true), false)
  assert.equal(readFileSync(join(other.out, 'x_bg.wasm'), 'utf8'), 'mine')
  assert.equal(existsSync(join(folder, 'key')), false, 'so the next build is kept')
})

test('the modules used longest ago go once there are too many', (t) => {
  const dir = temp(t)
  const folder = join(dir, 'cache')
  const job = built(dir, 'x'.repeat(1000))
  for (const [i, key] of ['a', 'b', 'c'].entries()) {
    keep(folder, key, job, 1e9)
    utimesSync(join(folder, key), 1000 + i, 1000 + i)
  }
  assert.equal(restore(folder, 'a', job, () => true), true)
  keep(folder, 'd', job, 2500)
  assert.deepEqual(readdirSync(folder).sort(), ['a', 'd'])
})

test('a kept module that lost a file is replaced by the next build', (t) => {
  const dir = temp(t)
  const folder = join(dir, 'cache')
  const job = built(dir)
  keep(folder, 'key', job)
  rmSync(join(folder, 'key', 'x_bg.wasm'))
  t.mock.method(console, 'warn', () => {})
  assert.equal(restore(folder, 'key', job, () => true), false)
  keep(folder, 'key', job)
  assert.equal(restore(folder, 'key', job, () => true), true)
  // Nor does one without its stamp keep the next from its place.
  rmSync(join(folder, 'key', 'stamp.json'))
  keep(folder, 'key', job)
  assert.equal(restore(folder, 'key', job, () => true), true)
})

test('a checkout that can\'t be written to leaves the kept module alone', (t) => {
  const dir = temp(t)
  const folder = join(dir, 'cache')
  keep(folder, 'key', built(dir))
  writeFileSync(join(dir, 'file'), '')
  t.mock.method(console, 'warn', () => {})
  assert.equal(restore(folder, 'key', { out: join(dir, 'file'), stampPath: join(dir, 'file', 'x.stamp.json') }, () => true), false)
  assert.equal(existsSync(join(folder, 'key', 'stamp.json')), true)
})

test('other files, and modules being kept by another checkout, are left out of the limit', (t) => {
  const dir = temp(t)
  const folder = join(dir, 'cache')
  const job = built(dir, 'x'.repeat(1000))
  keep(folder, 'old', job)
  utimesSync(join(folder, 'old'), 1000, 1000)
  writeFileSync(join(folder, '.DS_Store'), 'y'.repeat(5000))
  for (const name of ['.staging-now', '.staging-stopped']) {
    mkdirSync(join(folder, name))
    writeFileSync(join(folder, name, 'x_bg.wasm'), 'y'.repeat(5000))
  }
  utimesSync(join(folder, '.staging-stopped'), 1000, 1000)
  keep(folder, 'new', job, 1500)
  assert.deepEqual(readdirSync(folder).sort(), ['.DS_Store', '.staging-now', 'new'])
})

test('CI and WRITAN_ENGINE_CACHE=0 turn it off', () => {
  assert.equal(cacheFolder({ CI: 'true' }, 'linux', '/home/a'), null)
  assert.equal(cacheFolder({ WRITAN_ENGINE_CACHE: '0' }, 'linux', '/home/a'), null)
  assert.equal(cacheFolder({}, 'linux', '/home/a'), join('/home/a', '.cache', 'writan-dev', 'engine'))
})

test('every module engine.mjs builds has its crates in crates/', () => {
  const crates = fileURLToPath(new URL('../../crates', import.meta.url))
  assert.ok(cratesOf(crates, 'office-word-wasm').has('office-math'))
  assert.ok(cratesOf(crates, 'office-convert-wasm').has('office-math'))
})
