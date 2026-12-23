// PDFium copies a page with everything it uses, its layers (/OCG) too. The document's list of layers
// (/OCProperties) doesn't know those copies: they always show, whatever the file and the switches say
// about the layer they're copies of, and in a saved file they still do. So the layers a page uses are
// listed before it's copied, in an order that only depends on the page, and again on its copy: the
// two lists say which is a copy of which. A page from another PDF brings layers the document
// doesn't have, which join its list.

import { isDict, isRef, valueAt, type Dict, type Pdf, type Value } from './fontScan.ts'
import type { Layer } from './protocol'
import { get, parse, put, readDict, refOf, rewrite, scanDict, type Text } from './relink.ts'

/** The dictionary entries that lead to a page's layers. */
export const COPY_KEYS = 'Parent Properties Pattern OC OCGs VE'.split(' ')
const MAX_DEPTH = 32
/** More objects than this on a page aren't looked through. */
const MAX_SEEN = 100_000
const text = (s: string): Text => ({ text: s, mask: s })

/** Reads an open document's objects: the file's, but for those that changed since, which are in what an incremental save adds. */
export class LiveObjects {
  private readonly pdf: Pdf
  private readonly added: Uint8Array
  private readonly keys: string[]
  /** Where each changed object's value starts in `added`. */
  private readonly places = new Map<number, number>()

  constructor(pdf: Pdf, added: Uint8Array, keys: string[]) {
    this.pdf = pdf
    this.added = added
    this.keys = keys
    for (let at = 0; at < added.length; ) {
      const head = /^\s*(\d+) \d+ obj\s*/.exec(String.fromCharCode(...added.subarray(at, at + 40)))
      if (!head) break
      const start = at + head[0].length
      this.places.set(Number(head[1]), start)
      const d = readDict(added, at, added.length)
      let end = start
      if (d?.start === start) {
        end = d.end
        if (d.stream) end = indexOf(added, 'stream', d.end) + 6 + (Number(get(d, 'Length')?.mask.trim()) || 0)
      }
      const next = indexOf(added, 'endobj', end)
      if (next < 0) break
      at = next + 6
    }
  }

  get trailer(): Dict {
    return this.pdf.trailer
  }

  use(file: Uint8Array) {
    this.pdf.use(file)
  }

  async get(v: Value | undefined, all = false): Promise<Value | undefined> {
    for (let hops = 0; isRef(v) && hops < 8; hops++) {
      const at = this.places.get(v.r)
      if (at === undefined) return this.pdf.get(v, all)
      v = valueAt(this.added, at, this.keys, all)
    }
    return v
  }

  string: Pdf['string'] = (v, num) => this.pdf.string(v, num)
}

function indexOf(b: Uint8Array, word: string, from: number): number {
  const first = word.charCodeAt(0)
  for (let i = b.indexOf(first, from); i >= 0; i = b.indexOf(first, i + 1)) {
    let k = 1
    while (k < word.length && b[i + k] === word.charCodeAt(k)) k++
    if (k === word.length) return i
  }
  return -1
}

/** Reads one PDF's objects: Pdf, or LiveObjects. */
export type Objects = Pick<Pdf, 'get'>

/** The layers a page uses, once for each place that names one, and the objects those places are in. */
export interface PageLayers {
  layers: number[]
  holders: number[]
}

/** Lists a page's layers. The order is the same for a copy of the page, however its dictionaries are written. */
export async function layersOn(pdf: Objects, page: number): Promise<PageLayers> {
  const layers: number[] = []
  const holders: number[] = []
  const seen = new Set<number>()
  /** Whether `v` leads somewhere new, and the object what's in it is in. */
  const enter = (v: Value | undefined, holder: number): number | null => {
    if (!isRef(v)) return holder
    if (seen.has(v.r) || seen.size > MAX_SEEN) return null
    seen.add(v.r)
    return v.r
  }
  /** What /OC or an entry of /Properties names: a layer, or a combination of layers. */
  const layer = async (v: Value | undefined, holder: number, depth = 0): Promise<void> => {
    const d = await pdf.get(v)
    if (!isDict(d) || depth > MAX_DEPTH) return
    const type = (await pdf.get(d.get('Type'))) ?? (d.has('OCGs') || d.has('VE') ? '/OCMD' : '/OCG')
    if (type === '/OCG') {
      if (!isRef(v)) return
      layers.push(v.r)
      holders.push(holder)
      return
    }
    if (type !== '/OCMD') return
    const own = enter(v, holder)
    if (own === null) return
    await members(d.get('OCGs'), own, depth + 1)
    await members(d.get('VE'), own, depth + 1)
  }
  const members = async (v: Value | undefined, holder: number, depth: number): Promise<void> => {
    const list = await pdf.get(v)
    if (depth > MAX_DEPTH) return
    if (isDict(list)) return layer(v, holder, depth)
    if (!Array.isArray(list)) return
    const own = isRef(v) ? v.r : holder
    for (const one of list) if (isRef(one) || Array.isArray(one)) await members(one, own, depth + 1)
  }
  const each = async (v: Value | undefined, holder: number, fn: (v: Value | undefined, holder: number) => Promise<void>) => {
    const own = enter(v, holder)
    const d = own === null ? undefined : await pdf.get(v, true)
    if (isDict(d)) for (const key of [...d.keys()].sort()) await fn(d.get(key), own!)
  }
  const resources = async (v: Value | undefined, holder: number, depth: number): Promise<void> => {
    const own = enter(v, holder)
    const d = own === null || depth > MAX_DEPTH ? undefined : await pdf.get(v)
    if (!isDict(d)) return
    await each(d.get('Properties'), own!, layer)
    for (const key of ['XObject', 'Pattern']) await each(d.get(key), own!, (x, at) => drawing(x, at, depth + 1))
  }
  /** A form, a picture or a pattern: its own layer, and what it uses. */
  const drawing = async (v: Value | undefined, holder: number, depth: number): Promise<void> => {
    const own = enter(v, holder)
    const d = own === null ? undefined : await pdf.get(v)
    if (!isDict(d)) return
    await layer(d.get('OC'), own!)
    await resources(d.get('Resources'), own!, depth)
  }
  const d = await pdf.get({ r: page })
  if (!isDict(d)) return { layers, holders }
  // A page can have its resources from a node above it. Its copy has them itself.
  let from: Dict = d
  for (let up = 0; !from.has('Resources') && up < MAX_DEPTH; up++) {
    const parent = await pdf.get(from.get('Parent'))
    if (!isDict(parent)) break
    from = parent
  }
  await resources(from.get('Resources'), page, 0)
  const marks = await pdf.get(d.get('Annots'))
  const list = isRef(d.get('Annots')) ? (d.get('Annots') as { r: number }).r : page
  for (const mark of Array.isArray(marks) ? marks : []) {
    const own = isRef(mark) ? mark.r : list
    const m = await pdf.get(mark)
    if (!isDict(m)) continue
    await layer(m.get('OC'), own)
    const looks = await pdf.get(m.get('AP'))
    const normal = isDict(looks) ? looks.get('N') : undefined
    const n = await pdf.get(normal, true)
    // A drawing, or one for each state.
    if (isDict(n) && !n.has('Subtype') && !n.has('Resources')) await each(normal, own, (x, at) => drawing(x, at, 0))
    else await drawing(normal, own, 0)
  }
  return { layers, holders }
}

/** A layer that came in with a page from another PDF, as the document's list gets it. */
export interface NewLayer {
  name: string
  shown: boolean
  /** Its place among the new ones: they keep the order of the list they're from. */
  place: number
}

/** A list of layers as `join` takes them, by their number, after `from` others. */
export const newLayers = (list: Layer[], from = 0) => new Map<number, NewLayer>(list.map(({ id, name, shown }, i) => [id, { name, shown, place: from + i }]))

/** Which layers of a document are copies, and which of them it hasn't got otherwise. */
export class LayerCopies {
  /** The layer each copy stands for. */
  readonly of = new Map<number, number>()
  /** The layers of inserted pages, by the first copy of each. */
  readonly added = new Map<number, NewLayer>()
  /** The objects that name copies. */
  readonly holders = new Set<number>()

  /** Whether there are any: most files have no layers, and most with some no copied page. */
  get any(): boolean {
    return this.of.size > 0 || this.added.size > 0
  }

  /** The layer `id` stands for: itself, when it isn't a copy. */
  original(id: number): number {
    return this.of.get(id) ?? id
  }

  /** Notes that `copy` has copies of the layers in `source`. False when they don't match, which leaves the copy's as they are. */
  match(copy: PageLayers, source: number[]): boolean {
    if (copy.layers.length !== source.length) return false
    copy.layers.forEach((id, i) => {
      const to = this.original(source[i])
      if (id !== to) this.of.set(id, to)
    })
    for (const holder of copy.holders) this.holders.add(holder)
    return true
  }

  /** The same for a page from another PDF, whose layers `known` has as the document's, by their number there. */
  join(copy: PageLayers, source: number[], known: Map<number, number>, layer: (id: number) => NewLayer | undefined): boolean {
    if (copy.layers.length !== source.length) return false
    copy.layers.forEach((id, i) => {
      if (known.has(source[i])) return
      known.set(source[i], id)
      const joins = layer(source[i])
      if (joins) this.added.set(id, joins)
    })
    return this.match(copy, source.map((id) => known.get(id)!))
  }

  /** The new layers `live` has, in order. */
  joined(live: (id: number) => boolean): [id: number, layer: NewLayer][] {
    return [...this.added].filter(([id]) => live(id)).sort((a, b) => a[1].place - b[1].place)
  }

  /** The states of `changes`, for the copies as well. `shown` says how a layer of the file shows when it opens. */
  async states(changes: Record<number, boolean>, shown: (id: number) => Promise<boolean>): Promise<Record<number, boolean>> {
    const out = { ...changes }
    for (const [id, { shown: open }] of this.added) out[id] = changes[id] ?? open
    for (const [id, of] of this.of) out[id] = out[of] ?? (await shown(of))
    return out
  }

  /**
   * In a file PDFium saved, has every place that names a copy name the layer itself, in place, and
   * adds the layers of inserted pages to the document's, those `live` has. compact.ts drops the copies.
   */
  place(bytes: Uint8Array, live: (id: number) => boolean = () => true): Uint8Array {
    if (!this.any) return bytes
    try {
      const p = parse(bytes)
      for (const num of this.holders) {
        const o = p.byNum.get(num)
        if (!o) continue
        const d = readDict(bytes, o.start, o.end)
        // Its layers aren't in a string. An array of its own has none either.
        const from = d ? d.start : o.start + /^\s*\d+\s+\d+\s+obj/.exec(String.fromCharCode(...bytes.subarray(o.start, o.start + 40)))![0].length
        const mask = d ? d.mask : String.fromCharCode(...bytes.subarray(from, o.end))
        for (const m of mask.matchAll(/(?<![\d.])(\d+)(?=\s+\d+\s+R(?![^\s/<>[\](){}%]))/g)) {
          const to = this.of.get(Number(m[1]))
          // A copy has a higher number than what it's a copy of, so that fits.
          if (to !== undefined) for (let i = 0; i < m[1].length; i++) bytes[from + m.index + i] = String(to).padEnd(m[1].length).charCodeAt(i)
        }
      }
      const used = this.joined((id) => live(id) && p.byNum.has(id))
      const catalog = p.catalog
      if (!used.length || !catalog) return bytes
      return addToList(bytes, used)
    } catch {
      return bytes
    }
  }
}

/** Adds layers to a file's /OCProperties, made when it has none. */
function addToList(bytes: Uint8Array, added: [number, NewLayer][]): Uint8Array {
  const p = parse(bytes)
  const root = refOf(get(p.trailer, 'Root'))
  const changed = new Set([root])
  /** Changes a dictionary under `parent`, in its place or in an object of its own. */
  const within = (parent: Text, key: string, fn: (d: Text) => void) => {
    const v = get(parent, key)
    const own = refOf(v)
    const d = own ? p.dictOf(own) : v?.mask.startsWith('<<') ? v : text('<<>>')
    if (!d) return
    fn(d)
    if (own) changed.add(own)
    else put(parent, key, d)
  }
  const refs = (ids: number[]) => ids.map((id) => `${id} ${p.byNum.get(id)?.gen ?? 0} R`).join(' ')
  /** Adds to an array, which moves into the dictionary when it's an object of its own. */
  const append = (d: Text, key: string, ids: number[]) => {
    let list = get(d, key)
    const own = p.byNum.get(refOf(list))
    if (own) {
      const raw = String.fromCharCode(...bytes.subarray(own.start, own.end)).replace(/^\s*\d+\s+\d+\s+obj/, '').replace(/endobj[^]*$/, '')
      // An encrypted string can't move to another object: the layers are listed without a place in the order.
      if (p.encrypted && /[(<]/.test(raw)) return
      const wrapped = `<</A ${raw}>>`
      list = get(scanDict(Uint8Array.from(wrapped, (c) => c.charCodeAt(0)), 0, wrapped.length) ?? text('<<>>'), 'A')
    }
    const inside = (s: string | undefined) => (s?.trim().startsWith('[') ? s.trim().slice(1, -1) : '')
    put(d, key, { text: `[${inside(list?.text)} ${refs(ids)}]`, mask: `[${inside(list?.mask)} ${refs(ids)}]` })
  }
  const ids = added.map(([id]) => id)
  const hidden = added.flatMap(([id, l]) => (l.shown ? [] : [id]))
  within(p.catalog!, 'OCProperties', (all) => {
    const first = !get(all, 'OCGs')
    append(all, 'OCGs', ids)
    within(all, 'D', (config) => {
      if (get(config, 'BaseState')?.mask.trim() === '/OFF') append(config, 'ON', ids.filter((id) => !hidden.includes(id)))
      if (hidden.length) append(config, 'OFF', hidden)
      // Without an order, readers list them all: one with only these would hide the others.
      if (first || get(config, 'Order')) append(config, 'Order', ids)
    })
  })
  return rewrite(bytes, p, (o) => (changed.has(o.num) ? o.dict!.text : undefined))
}
