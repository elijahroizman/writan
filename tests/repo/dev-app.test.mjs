// Writan Dev (.github/workflows/dev-app.yml) is installed beside the real Writan, so they can't share a name.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { matrix, PLATFORMS, platforms } from '../../scripts/dev-app.mjs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('Writan Dev’s names in Rust are its bundle’s, and none is the installed Writan’s', () => {
  const rust = read('src-tauri/src/identity.rs')
  const names = (key) => new RegExp(`pub const ${key}: &str = name\\("([^"]+)", "([^"]+)"\\);`).exec(rust).slice(1)
  const writan = JSON.parse(read('src-tauri/tauri.conf.json'))
  const dev = JSON.parse(read('src-tauri/tauri.dev-app.conf.json'))
  for (const [constant, key] of [['APP', 'productName'], ['COMMAND', 'mainBinaryName'], ['IDENTIFIER', 'identifier']]) {
    assert.deepEqual(names(constant), [writan[key], dev[key]])
    assert.notEqual(writan[key], dev[key])
  }
})

test('Writan Dev’s Linux packages leave out every file and script of the installed Writan’s', () => {
  const dev = JSON.parse(read('src-tauri/tauri.dev-app.conf.json')).bundle.linux
  for (const conf of ['src-tauri/tauri.conf.json', 'src-tauri/tauri.linux.conf.json']) {
    for (const [format, settings] of Object.entries(JSON.parse(read(conf)).bundle.linux)) {
      for (const key of Object.keys(settings).filter((k) => !['depends', 'section'].includes(k))) assert.equal(dev[format][key], null, `${format}.${key}`)
    }
  }
})

test('platforms are named one by one or all together, and default to Apple silicon', () => {
  assert.deepEqual(platforms(''), ['mac-arm64'])
  assert.deepEqual(platforms('all'), Object.keys(PLATFORMS))
  assert.deepEqual(platforms('Linux-x64, windows-x64 linux-x64'), ['linux-x64', 'windows-x64'])
  assert.throws(() => platforms('mac-arm64,linux'), /Not a platform: linux\./)
  assert.throws(() => platforms('constructor'), /Not a platform/)
  assert.deepEqual(matrix('linux-x64'), { include: [{ platform: 'linux-x64', target: '', ...PLATFORMS['linux-x64'] }] })
})

test('Writan Dev’s installer has its own icons', () => {
  const icons = (path) => JSON.parse(read(path)).bundle.icon
  const dev = icons('src-tauri/tauri.dev-app.conf.json')
  assert.equal(dev.length, icons('src-tauri/tauri.conf.json').length)
  for (const icon of dev) {
    assert.match(icon, /^icons\/dev-app\//)
    assert.notDeepEqual(readFileSync(new URL(`../../src-tauri/${icon}`, import.meta.url)), readFileSync(new URL(`../../src-tauri/${icon.replace('dev-app/', '')}`, import.meta.url)))
  }
})
