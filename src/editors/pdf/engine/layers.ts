// A PDF's layers (optional content groups), read from and changed in a file PDFium saved. PDFium
// draws the layers the file shows but has no way to list or switch them, so the worker lists them
// from a saved copy, and draws switched ones from a copy of the document changed here (worker.ts,
// switchedView). The open document is never changed.

import type { Layer, Layers } from './protocol'
import { decodeString, get, parse, put, refs, rewrite, type Text } from './relink.ts'

/** More than this many aren't listed. */
const MAX_LAYERS = 1000

type Parsed = ReturnType<typeof parse>

const text = (s: string): Text => ({ text: s, mask: s })
const name = (v: Text | undefined) => /^\s*\/([^\s/<>[\](){}%]+)/.exec(v?.mask ?? '')?.[1]

/** The document's layer settings: every layer's object number, and the default configuration. */
function settings(p: Parsed) {
  const all = p.catalog && p.resolve(get(p.catalog, 'OCProperties'))
  if (!all) return null
  return { groups: [...new Set(p.listOf(get(all, 'OCGs')))].filter((num) => p.dictOf(num)), config: p.resolve(get(all, 'D')) }
}

/** Whether PDFium shows a layer, by the same rules: the layer's own state for viewing, then the configuration's. */
function shownAtOpen(p: Parsed, num: number, base: boolean, on: Set<number>, off: Set<number>): boolean {
  const d = p.dictOf(num)!
  const intent = get(d, 'Intent')
  if (intent && !/\/(View|All)(?![^\s/<>[\](){}%])/.test(p.direct(intent) ?? '')) return true
  const usage = p.resolve(get(d, 'Usage'))
  const view = usage && p.resolve(get(usage, 'View'))
  const state = view && name(get(view, 'ViewState'))
  if (state) return state !== 'OFF'
  if (off.has(num)) return false
  return on.has(num) || base
}

/** The layers in the order the file lists them for its readers, each with its name and whether it shows when the file opens. */
export function readLayers(bytes: Uint8Array): Layer[] {
  const p = parse(bytes)
  const s = settings(p)
  if (!s) return []
  const { groups, config } = s
  const known = new Set(groups)
  const list = (key: string) => new Set(config ? p.listOf(get(config, key)) : [])
  const [on, off] = [list('ON'), list('OFF')]
  const base = !config || name(get(config, 'BaseState')) !== 'OFF'
  // /Order holds nested arrays, whose references may be arrays of their own.
  const order = new Set<number>()
  const seen = new Set<number>()
  const walk = (nums: number[]) => {
    for (const num of nums) {
      if (seen.has(num)) continue
      seen.add(num)
      if (known.has(num)) order.add(num)
      else walk(refs(p.objectMask(num)))
    }
  }
  if (config) walk(p.listOf(get(config, 'Order')))
  // One the file leaves out of its order is still listed, last.
  return [...new Set([...order, ...groups])].slice(0, MAX_LAYERS).map((num) => ({
    id: num,
    name: (decodeString(p.direct(get(p.dictOf(num)!, 'Name')) ?? '') ?? '').trim(),
    shown: shownAtOpen(p, num, base, on, off),
  }))
}

/** The file with some layers shown or hidden: each changed layer gets a state of its own, which goes before the configuration's. */
export function switchLayers(bytes: Uint8Array, changes: Layers): Uint8Array {
  const p = parse(bytes)
  const groups = new Set(settings(p)?.groups)
  return rewrite(bytes, p, (o) => {
    if (!Object.hasOwn(changes, o.num) || !groups.has(o.num)) return undefined
    const d = p.dictOf(o.num)!
    put(d, 'Intent', text('/View'))
    put(d, 'Usage', text(`<</View<</ViewState/${changes[o.num] ? 'ON' : 'OFF'}>>>>`))
    return d.text
  })
}
