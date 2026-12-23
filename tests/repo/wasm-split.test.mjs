// Which functions of Word's engine load on demand (scripts/wasm-tools.mjs, scripts/engine.mjs).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { checkSplit, moveData, onlyThrough, splitModule } from '../../scripts/wasm-tools.mjs'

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

test('leaves what is exported or called through a table, which could be from anywhere', () => {
  const graph = KEY + node('word::split::chart') + call('word::split::chart', 'compare') + call('word::split::chart', 'save') + call('word::split::chart', 'own')
    + node('compare', 'table') + node('save', 'export') + node('own') + '}\n'
  assert.deepEqual(onlyThrough(graph, isEntry).functions.sort(), ['own', 'word::split::chart'])
})

const SPLIT = { source: 'on_demand.rs', entries: 'word::split::', moved: ['slides::chart::'] }
const SOURCE = 'macro_rules! on_demand {}\n\non_demand! {\n    /// A chart.\n    fn chart(n: i32) -> i32, else 0;\n    {\n    }\n}\n'

test('fails when a listed function is not in the module, or none are listed', () => {
  assert.doesNotThrow(() => checkSplit({ entries: ['word[0123456789abcdef]::split::chart'], always: new Set(['text']) }, SPLIT, SOURCE))
  assert.throws(() => checkSplit({ entries: [], always: new Set() }, SPLIT, SOURCE), /no function in the module for chart/)
  assert.throws(() => checkSplit({ entries: [], always: new Set() }, SPLIT, ''), /any of on_demand!/)
})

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

test('fails for a table that is not in the module, or is there twice', () => {
  assert.throws(() => moveData(withData([[4096, 'none here']]), BARE, Buffer.from('TABLE')), /not in the module/)
  assert.throws(() => moveData(withData([[4096, 'TABLE TABLE']]), BARE, Buffer.from('TABLE')), /more than once/)
})

test('a build without Binaryen keeps everything in the first file, and both say so the same way', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'writan-split-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const file = (name) => join(dir, name)
  writeFileSync(file('a.wasm'), Buffer.from('\0asm\x01\0\0\0', 'latin1'))
  splitModule({ first: file('a.wasm'), second: file('b.wasm'), split: {}, tools: null, features: [] })
  const sections = ['a.wasm', 'b.wasm'].map((f) => WebAssembly.Module.customSections(new WebAssembly.Module(readFileSync(file(f))), 'writan-split'))
  assert.equal(sections[0].length, 1)
  assert.deepEqual(new Uint8Array(sections[0][0]), new Uint8Array(sections[1][0]))
})
