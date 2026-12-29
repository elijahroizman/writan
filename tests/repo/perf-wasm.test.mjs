// Deterministic editor WASM size & max-single-function parser and regression guardrails (scripts/perf-wasm.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { canonicalWasmName, compareWasmBuilds, inspectWasmBytes } from '../../scripts/perf-wasm.mjs'

function leb(n) {
  const out = []
  do {
    out.push((n & 127) | (n > 127 ? 128 : 0))
    n >>>= 7
  } while (n)
  return Buffer.from(out)
}

function section(id, body) {
  return Buffer.concat([Buffer.from([id]), leb(body.length), body])
}

/** Synthesizes a valid WASM binary whose Code section has function bodies of `fnSizes` bytes. */
function fakeWasm(fnSizes, extraDataBytes = 0) {
  const header = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00])
  const bodies = fnSizes.map((len) => {
    // 0 locals + `len - 2` nops + end (0x0b)
    const body = Buffer.alloc(Math.max(2, len), 0x01)
    body[0] = 0x00
    body[body.length - 1] = 0x0b
    return Buffer.concat([leb(body.length), body])
  })
  const code = section(10, Buffer.concat([leb(fnSizes.length), ...bodies]))
  const custom = extraDataBytes > 0 ? section(0, Buffer.concat([leb(3), Buffer.from('pad'), Buffer.alloc(extraDataBytes)])) : Buffer.alloc(0)
  return Buffer.concat([header, code, custom])
}

test('inspectWasmBytes reads Code section function counts and max body size', () => {
  const wasm = fakeWasm([12, 4096, 300, 256], 1024)
  const info = inspectWasmBytes(wasm)
  assert.equal(info.bytes, wasm.length)
  assert.equal(info.fnCount, 4)
  assert.equal(info.maxFnBytes, 4096)
  assert.ok(info.codeBytes > 4096)
  assert.throws(() => inspectWasmBytes(Buffer.from('not wasm')), /Not a valid WebAssembly/)
})

test('canonicalWasmName strips Vite 8-character content hashes', () => {
  assert.equal(canonicalWasmName('office_word_wasm_bg-Ab12_xY9.wasm'), 'office_word_wasm_bg.wasm')
  assert.equal(canonicalWasmName('office_word_wasm_bg.wasm'), 'office_word_wasm_bg.wasm')
})

test('compareWasmBuilds catches bundle bloat, max-fn spikes, and budget breaches', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'writan-perf-wasm-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const mainDir = join(root, 'main/assets')
  const headDir = join(root, 'head/assets')
  mkdirSync(mainDir, { recursive: true })
  mkdirSync(headDir, { recursive: true })

  const budgets = {
    'office_word_wasm_bg.wasm': { maxBytes: 500 * 1024, maxFnBytes: 80 * 1024 },
  }

  // Identical builds pass cleanly.
  const base = fakeWasm([1000, 20 * 1024], 100 * 1024)
  writeFileSync(join(mainDir, 'office_word_wasm_bg-AAAAAAAA.wasm'), base)
  writeFileSync(join(headDir, 'office_word_wasm_bg-BBBBBBBB.wasm'), base)
  let result = compareWasmBuilds(join(root, 'main'), join(root, 'head'), budgets)
  assert.equal(result.rows.length, 1)
  assert.deepEqual(result.regressions, [])

  // Growing bundle by >3% and >64 KB triggers a size regression.
  const bloated = fakeWasm([1000, 20 * 1024], 200 * 1024)
  writeFileSync(join(headDir, 'office_word_wasm_bg-BBBBBBBB.wasm'), bloated)
  result = compareWasmBuilds(join(root, 'main'), join(root, 'head'), budgets)
  assert.equal(result.regressions.length, 1)
  assert.match(result.regressions[0], /size:/)

  // Growing max single function by >10% and >16 KB triggers a maxFn regression.
  const giantFn = fakeWasm([1000, 45 * 1024], 75 * 1024)
  writeFileSync(join(headDir, 'office_word_wasm_bg-BBBBBBBB.wasm'), giantFn)
  result = compareWasmBuilds(join(root, 'main'), join(root, 'head'), budgets)
  assert.equal(result.regressions.length, 1)
  assert.match(result.regressions[0], /maxFn:/)

  // Exceeding absolute budget fails even in single-build mode.
  const overBudget = fakeWasm([1000, 90 * 1024], 450 * 1024)
  writeFileSync(join(headDir, 'office_word_wasm_bg-BBBBBBBB.wasm'), overBudget)
  result = compareWasmBuilds(null, join(root, 'head'), budgets)
  assert.equal(result.regressions.length, 2)
  assert.match(result.regressions[0], /exceeds budget/)
  assert.match(result.regressions[1], /exceeds budget/)

  // Missing expected WASM assets fail instead of silently bypassing CI.
  const emptyHead = join(root, 'empty-head')
  mkdirSync(emptyHead, { recursive: true })
  result = compareWasmBuilds(join(root, 'main'), emptyHead, budgets)
  assert.equal(result.rows.length, 1)
  assert.equal(result.rows[0].missing, true)
  assert.equal(result.regressions.length, 1)
  assert.match(result.regressions[0], /missing from/)

  // Expanding an on-demand split passes when the primary module shrinks by at least as much,
  // and still fails when the on-demand module grows on its own.
  const pairBudgets = {
    'office_sheets_wasm_bg.wasm': { maxBytes: 500 * 1024, maxFnBytes: 80 * 1024 },
    'office_sheets_on_demand.wasm': { maxBytes: 500 * 1024, maxFnBytes: 80 * 1024 },
  }
  const primaryMain = fakeWasm([1000, 20 * 1024], 300 * 1024)
  const onDemandMain = fakeWasm([1000, 20 * 1024], 100 * 1024)
  writeFileSync(join(mainDir, 'office_sheets_wasm_bg-AAAAAAAA.wasm'), primaryMain)
  writeFileSync(join(mainDir, 'office_sheets_on_demand-AAAAAAAA.wasm'), onDemandMain)
  writeFileSync(join(headDir, 'office_sheets_wasm_bg-BBBBBBBB.wasm'), fakeWasm([1000, 20 * 1024], 180 * 1024))
  writeFileSync(join(headDir, 'office_sheets_on_demand-BBBBBBBB.wasm'), fakeWasm([1000, 20 * 1024], 200 * 1024))
  result = compareWasmBuilds(join(root, 'main'), join(root, 'head'), pairBudgets)
  assert.deepEqual(result.regressions, [])

  writeFileSync(join(headDir, 'office_sheets_wasm_bg-BBBBBBBB.wasm'), primaryMain)
  result = compareWasmBuilds(join(root, 'main'), join(root, 'head'), pairBudgets)
  assert.equal(result.regressions.length, 1)
  assert.match(result.regressions[0], /office_sheets_on_demand\.wasm size:/)
})
