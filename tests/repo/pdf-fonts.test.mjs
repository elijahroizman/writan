import assert from 'node:assert/strict'
import module from 'node:module'
import { test } from 'node:test'

// The TypeScript loader needs Node 22.15 or newer.
test('PDF system font requests', { skip: !module.registerHooks }, async (t) => {
  await import('../properties/ts-loader.mjs')
  // The shared loader gives asset imports an empty URL. Bundled fonts need a nonempty one.
  module.registerHooks({
    resolve(specifier, context, next) {
      if (specifier.endsWith('.woff2?url')) return { url: 'data:text/javascript,export default "font.woff2"', shortCircuit: true }
      return next(specifier, context)
    },
  })
  const calls = []
  let reply
  globalThis.window = {
    __TAURI_INTERNALS__: {
      invoke(command, args) {
        calls.push({ command, ...args })
        return reply(args)
      },
    },
  }
  await import('@tauri-apps/api/core')
  const { packFonts, loadFontsForDocument } = await import('../../src/lib/pdf/fonts.ts')
  const pack = (name) => packFonts([], new Map([[`system/${name.toLowerCase()}:regular`, name]]))
  const count = (bytes) => new DataView(bytes.buffer).getUint32(0, true)

  await t.test('parallel variants share pending and completed requests across exports', async () => {
    t.mock.method(globalThis, 'fetch', async () => new Response(new Uint8Array([1])))
    const gate = Promise.withResolvers()
    reply = () => gate.promise
    const styles = ['12pt Example, Carlito', 'bold italic 12pt Example, Carlito', '12pt EXAMPLE, Carlito'].map((font) => ({ font }))
    const first = loadFontsForDocument(styles, [])
    const second = loadFontsForDocument(styles, [])
    await new Promise((resolve) => setImmediate(resolve))
    gate.resolve(new Uint8Array([2, 3]).buffer)
    const expected = [
      { command: 'system_font', family: 'Example', bold: true, italic: true },
      { command: 'system_font', family: 'EXAMPLE', bold: false, italic: false },
    ]
    assert.deepEqual(calls, expected)
    assert.deepEqual(await first, await second)
    assert.equal(count(await pack('example')), 1)
    assert.deepEqual(calls, expected)
  })

  await t.test('empty replies expire after a minute, failed commands retry immediately', async (t) => {
    calls.length = 0
    let now = 0
    t.mock.method(Date, 'now', () => now)
    reply = () => new ArrayBuffer(0)
    assert.equal(count(await pack('Absent')), 0)
    assert.equal(count(await pack('Absent')), 0)
    assert.equal(calls.length, 1)
    now += 60_000
    reply = () => { throw Error('IPC failure') }
    assert.equal(count(await pack('Absent')), 0)
    reply = () => new ArrayBuffer(2)
    assert.equal(count(await pack('Absent')), 1)
    assert.equal(calls.length, 3)
  })

  await t.test('128 entries include misses and keep the most recently used face', async () => {
    calls.length = 0
    reply = () => new ArrayBuffer(0)
    for (let i = 0; i < 128; i++) await pack(`Miss${i}`)
    await pack('Miss0')
    await pack('Miss128')
    await pack('Miss0')
    await pack('Miss1')
    assert.deepEqual(calls.slice(128).map((c) => c.family), ['Miss128', 'Miss1'])
  })

  await t.test('the 32 MiB budget evicts large faces before reaching the entry limit', async () => {
    calls.length = 0
    reply = () => new ArrayBuffer(12 * 1024 * 1024)
    for (const name of ['A', 'B', 'A', 'C', 'A', 'B']) await pack(name)
    assert.deepEqual(calls.map((c) => c.family), ['A', 'B', 'C', 'B'])
  })
})
