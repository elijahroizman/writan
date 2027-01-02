// Which functions of Word's engine load on demand (scripts/wasm-tools.mjs, scripts/engine.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { addAsyncReset, checkSplit, moveData, onlyThrough } from '../../scripts/wasm-tools.mjs'

const KEY = 'digraph call {\n  subgraph cluster_key {\n    "A" -> "B" [style="filled, rounded", label = "Direct Call"];\n  }\n\n  node [shape=box];\n'
const node = (name, kind = '') => `  "${name}" [style="filled${kind === 'table' ? ', rounded' : ''}"${kind === 'table' ? '' : `, fillcolor="${kind === 'export' ? 'gray' : 'white'}"`}];\n`
const call = (from, to) => `  "${from}" -> "${to}" [];\n`
const isEntry = (name) => name.startsWith('word::split::')

test('takes what only the entries reach, through any number of calls', () => {
  const graph = KEY + node('open', 'export') + call('open', 'word[0123456789abcdef]::split::chart') + call('open', 'text')
    + node('word[0123456789abcdef]::split::chart') + call('word[0123456789abcdef]::split::chart', 'axes') + call('word[0123456789abcdef]::split::chart', 'text')
    + node('axes') + call('axes', 'ticks') + node('ticks') + call('ticks', 'axes') + node('text') + '}\n'
  const { entries, functions, always } = onlyThrough(graph, isEntry)
  assert.deepEqual(entries, ['word[0123456789abcdef]::split::chart'])
  assert.deepEqual(functions.sort(), ['axes', 'ticks', 'word[0123456789abcdef]::split::chart'])
  assert.deepEqual([...always].sort(), ['open', 'text'])
})

const SPLIT = { source: 'on_demand.rs', entries: 'word::split::', moved: ['slides::chart::'] }
const SOURCE = 'macro_rules! on_demand {}\n\non_demand! {\n    /// A chart.\n    fn chart(n: i32) -> i32, else 0;\n    {\n    }\n}\n'

test('fails when moved code can be reached without the entries, methods too', () => {
  const entries = ['word::split::chart']
  for (const back of ['slides[0123456789abcdef]::chart::draw', '<slides[0123456789abcdef]::chart::Axis>::ticks']) {
    assert.throws(() => checkSplit({ entries, always: new Set([back]) }, SPLIT, SOURCE), /back in the module every start downloads/)
  }
  // A generic function the linker merged with another's, whichever's name it kept.
  assert.doesNotThrow(() => checkSplit({ entries, always: new Set(['<alloc::vec::Vec<slides::chart::Axis>>::reserve']) }, SPLIT, SOURCE))
  assert.doesNotThrow(() => checkSplit({ entries, always: new Set(['slides::chart::draw::{closure#2}']) }, SPLIT, SOURCE))
})

const bytes = (...parts) => Buffer.concat(parts.map((p) => (typeof p === 'string' ? Buffer.from(p, 'latin1') : Buffer.from(p))))
const HEADER = '\0asm\x01\0\0\0'
/** A module of two pages of memory, exported, with `segments`: [address, text]. */
const withData = (segments) => {
  const data = bytes([segments.length], ...segments.map(([address, text]) => bytes([0, 0x41, (address & 127) | 128, ((address >> 7) & 127) | 128, address >> 14, 0x0b, text.length], text)))
  return bytes(HEADER, [5, 3, 1, 0, 2], [7, 5, 1, 1], 'm', [2, 0], [12, 1, segments.length], [11, data.length], data)
}
/** A module that only imports that memory. */
const BARE = bytes(HEADER, [2, 12, 1, 5], 'first', [1], 'm', [2, 0, 2])

test('a table that loads on demand is at the same address once the second half starts, and zeros before', () => {
  // 9000 and 12000 would read as negative if written without their sign.
  for (const [address, before, after] of [[4096, 'before ', ' after'], [9000, '', ' after'], [200, 'before ', '']]) {
    const whole = withData([[address, `${before}TABLE${after}`], [12000, 'other']])
    const [first, second] = moveData(whole, bytes(BARE, [10, 1, 0]), Buffer.from('TABLE'))
    const { m } = new WebAssembly.Instance(new WebAssembly.Module(first)).exports
    const at = address + before.length
    const text = (from, n) => Buffer.from(m.buffer, from, n).toString('latin1')
    assert.equal(text(address, before.length + 5 + after.length), `${before}\0\0\0\0\0${after}`)
    new WebAssembly.Instance(new WebAssembly.Module(second), { first: { m } })
    assert.equal(text(at, 5), 'TABLE')
    const original = new WebAssembly.Instance(new WebAssembly.Module(whole)).exports.m
    assert.ok(Buffer.from(original.buffer).equals(Buffer.from(m.buffer)))
  }
})

test('addAsyncReset adds an async reset that uses WebAssembly.instantiate and honors canReset', async () => {
  const js = [
    'let __wbg_instance_id = 0;',
    'let cachedUint8ArrayMemory0 = "stale";',
    'let __wbg_reinit_scheduled = true;',
    'let wasmModule, wasmInstance, wasm;',
    'function __wbg_get_imports() { return {}; }',
    'export function __wbg_reset_state () {',
    '    __wbg_instance_id++;',
    '    cachedUint8ArrayMemory0 = null;',
    '    __wbg_reinit_scheduled = false;',
    '    wasmInstance = new WebAssembly.Instance(wasmModule, __wbg_get_imports());',
    '    wasm = wasmInstance.exports;',
    '    wasm.__wbindgen_start();',
    '}',
  ].join('\n')
  const dts = 'export function __wbg_reset_state(): void;\n'
  const patched = addAsyncReset(js, dts)
  assert.match(patched.dts, /export function __wbg_reset_state_async\(canReset\?: \(\) => boolean\): Promise<boolean>;/)
  assert.match(patched.js, /await WebAssembly\.instantiate\(wasmModule, __wbg_get_imports\(\)\)/)

  // Run the generated function against a real minimal WebAssembly module with an exported start.
  const minimal = bytes(HEADER, [1, 4, 1, 0x60, 0, 0], [3, 2, 1, 0], [7, 20, 1, 16], '__wbindgen_start', [0, 0], [10, 4, 1, 2, 0, 0x0b])
  const mod = await WebAssembly.compile(minimal)
  const run = new Function(
    'mod',
    `${patched.js.replace(/export /g, '')}
     wasmModule = mod;
     return {
       resetAsync: __wbg_reset_state_async,
       state: () => ({ id: __wbg_instance_id, cached: cachedUint8ArrayMemory0, scheduled: __wbg_reinit_scheduled, wasmInstance, wasm }),
     };`,
  )(mod)

  // Aborted reset leaves all state untouched.
  assert.equal(await run.resetAsync(() => false), false)
  assert.deepEqual(run.state(), { id: 0, cached: 'stale', scheduled: true, wasmInstance: undefined, wasm: undefined })

  // Allowed reset installs a fresh instance and clears caches.
  assert.equal(await run.resetAsync(() => true), true)
  const after = run.state()
  assert.equal(after.id, 1)
  assert.equal(after.cached, null)
  assert.equal(after.scheduled, false)
  assert.ok(after.wasmInstance instanceof WebAssembly.Instance)
  assert.equal(after.wasm, after.wasmInstance.exports)

  assert.throws(() => addAsyncReset('export function other() {}', dts), /Expected wasm-bindgen __wbg_reset_state/)
  assert.throws(() => addAsyncReset(js, 'export function other(): void;'), /Expected __wbg_reset_state\(\) declaration/)
})

