import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkPins } from '../../scripts/check-pins.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))
const SCRIPT = join(REPO_ROOT, 'scripts/check-pins.mjs')

function baseFixture(overrides = {}) {
  return {
    'crates/Cargo.toml': '[workspace.dependencies]\nwasm-bindgen = "=0.2.129"\n',
    'crates/collab-wasm/Cargo.toml': '[dependencies]\nwasm-bindgen = "=0.2.129"\n',
    '.github/workflows/ci.yml': 'env:\n  WASM_BINDGEN: 0.2.129\n',
    '.github/workflows/build.yml': 'tool: wasm-bindgen@0.2.129\n',
    'scripts/build.sh': 'cargo install wasm-bindgen-cli --version 0.2.129\n',
    'docs/dev.md': 'Install `wasm-bindgen-cli` 0.2.129 and wasm-bindgen 0.2.129.\n',
    'package.json': JSON.stringify({ name: 'writan', version: '1.0.0' }, null, 2),
    'package-lock.json': JSON.stringify({ name: 'writan', version: '1.0.0', packages: { '': { version: '1.0.0' } } }, null, 2),
    'src-tauri/tauri.conf.json': JSON.stringify({ version: '1.0.0' }, null, 2),
    'src-tauri/Cargo.toml': '[package]\nname = "writan"\nversion = "1.0.0"\n',
    'src-tauri/Cargo.lock': '[[package]]\nname = "writan"\nversion = "1.0.0"\n',
    ...overrides,
  }
}

function withFixture(files, fn) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-check-pins-'))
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

test('check-pins passes on the real repo', () => {
  const errors = checkPins({ root: REPO_ROOT })
  assert.deepEqual(errors, [])
  const run = spawnSync(process.execPath, [SCRIPT], { cwd: REPO_ROOT, encoding: 'utf8' })
  assert.equal(run.status, 0, run.stderr)
})

test('check-pins passes on an aligned fixture', () => {
  withFixture(baseFixture(), (root, tracked) => {
    assert.deepEqual(checkPins({ root, tracked }), [])
  })
})

test('check-pins catches mismatched wasm-bindgen across workflows, scripts, crates and docs', () => {
  withFixture(
    baseFixture({
      '.github/workflows/ci.yml': 'env:\n  WASM_BINDGEN: 0.2.100\n',
      '.github/workflows/build.yml': 'tool: wasm-bindgen@0.2.101\n',
      'scripts/build.sh': 'cargo install wasm-bindgen-cli --version 0.2.102\n',
      'crates/collab-wasm/Cargo.toml': '[dependencies]\nwasm-bindgen = "=0.2.103"\n',
      'docs/dev.md': 'Install `wasm-bindgen-cli` 0.2.104 or wasm-bindgen 0.2.105.\n',
      'CHANGELOG.md': 'Upgraded wasm-bindgen 0.2.99.\n',
    }),
    (root, tracked) => {
      const errors = checkPins({ root, tracked })
      assert.equal(errors.length, 6)
      assert.ok(errors.some((e) => /ci\.yml:2: wasm-bindgen 0\.2\.100/.test(e)))
      assert.ok(errors.some((e) => /build\.yml:1: wasm-bindgen 0\.2\.101/.test(e)))
      assert.ok(errors.some((e) => /build\.sh:1: wasm-bindgen 0\.2\.102/.test(e)))
      assert.ok(errors.some((e) => /collab-wasm\/Cargo\.toml:2: wasm-bindgen 0\.2\.103/.test(e)))
      assert.ok(errors.some((e) => /dev\.md:1: wasm-bindgen 0\.2\.104/.test(e)))
      assert.ok(errors.some((e) => /dev\.md:1: wasm-bindgen 0\.2\.105/.test(e)))
    },
  )
})

test('check-pins catches mismatched app version across release files', () => {
  withFixture(
    baseFixture({
      'package-lock.json': JSON.stringify({ name: 'writan', version: '0.9.0', packages: { '': { version: '0.9.1' } } }, null, 2),
      'src-tauri/tauri.conf.json': JSON.stringify({ version: '1.0.1' }, null, 2),
      'src-tauri/Cargo.toml': '[package]\nname = "writan"\nversion = "1.0.2"\n',
      'src-tauri/Cargo.lock': '[[package]]\nname = "writan"\nversion = "1.0.3"\n',
    }),
    (root, tracked) => {
      const errors = checkPins({ root, tracked })
      assert.equal(errors.length, 5)
      assert.ok(errors.some((e) => /tauri\.conf\.json:2: app version 1\.0\.1/.test(e)))
      assert.ok(errors.some((e) => /package-lock\.json:3: app version 0\.9\.0/.test(e)))
      assert.ok(errors.some((e) => /package-lock\.json: packages\[""\]\.version \(0\.9\.1\)/.test(e)))
      assert.ok(errors.some((e) => /src-tauri\/Cargo\.toml:3: app version 1\.0\.2/.test(e)))
      assert.ok(errors.some((e) => /src-tauri\/Cargo\.lock:3: app version 1\.0\.3/.test(e)))
    },
  )
})
