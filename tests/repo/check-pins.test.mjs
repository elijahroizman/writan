import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { checkPins } from '../../scripts/check-pins.mjs'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))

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
  assert.deepEqual(checkPins({ root: REPO_ROOT }), [])
})

