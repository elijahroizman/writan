// PDFium copies a page with everything it uses, its layers (/OCG) too. The document's list of layers
// (/OCProperties) doesn't know those copies: they always show, whatever the file and the switches say
// about the layer they're copies of, and in a saved file they still do. So the layers a page uses are
// listed before it's copied, in an order that only depends on the page, and again on its copy: the
// two lists say which is a copy of which. A page from another PDF brings layers the document
// doesn't have, which join its list.

import { isDict, isRef, valueAt, type Dict, type Pdf, type Value } from './fontScan.ts'
import { REMOVED } from './marks.ts'
import type { Layer } from './protocol'
import { get, objectsOf, parse, put, readDict, refOf, rewrite, scanDict, type Text } from './relink.ts'

/** The dictionary entries that lead to a page's layers. */
export const COPY_KEYS = `Parent Properties Pattern ExtGState SMask G D R OC OCGs VE ${REMOVED}`.split(' ')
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

  another() {
    this.pdf.another()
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
export type Objects = Pick<Pdf, 'get' | 'another'>

/** The layers a page uses, once for each place that names one, and the objects those places are in. */
export interface PageLayers {
  layers: number[]
  holders: number[]
}

/**
 * Lists a page's layers. The order is the same for a copy of the page, however its dictionaries are
 * written. `written`: without the marks that were removed, as a copy made from what's written has them.
 */
export async function layersOn(pdf: Objects, page: number, written = false): Promise<PageLayers> {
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
    const own = Array.isArray(list) ? enter(v, holder) : null
    if (own === null || !Array.isArray(list)) return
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
    await each(d.get('ExtGState'), own!, async (x, at) => {
      const state = await pdf.get(x)
      const mask = isDict(state) ? await pdf.get(state.get('SMask')) : undefined
      if (isDict(mask)) await drawing(mask.get('G'), at, depth + 1)
    })
    // The letters of a Type 3 font are drawings.
    await each(d.get('Font'), own!, async (x, at) => {
      const font = await pdf.get(x)
      if (isDict(font) && font.get('Subtype') === '/Type3') await resources(font.get('Resources'), isRef(x) ? x.r : at, depth + 1)
    })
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
    if (!isDict(m) || (written && m.has(REMOVED))) continue
    await layer(m.get('OC'), own)
    const looks = await pdf.get(m.get('AP'))
    // As it is, pressed and pointed at.
    for (const key of ['N', 'D', 'R']) {
      const look = isDict(looks) ? looks.get(key) : undefined
      const l = await pdf.get(look, true)
      // A drawing, or one for each state.
      if (isDict(l) && !l.has('Subtype') && !l.has('Resources')) await each(look, own, (x, at) => drawing(x, at, 0))
      else await drawing(look, own, 0)
    }
  }
  return { layers, holders }
}

/** A layer that came in with a page from another PDF, as the document's list gets it. */
export interface NewLayer {
  name: string
  shown: boolean
  /** The file it's from says it can't be switched. */
  locked?: boolean
  /** The layers that turn off when it's turned on. */
  others?: number[]
  /** The document's numbers for the layers `others` has by those of the PDF they're from. */
  known?: Map<number, number>
  /** Its place among the new ones: they keep the order of the list they're from. */
  place: number
}

/** A list of layers as `join` takes them, by their number. */
export const newLayers = (list: Layer[]) => new Map<number, NewLayer>(list.map(({ id, ...layer }, place) => [id, { ...layer, place }]))

/** Which layers of a document are copies, and which of them it hasn't got otherwise. */
export class LayerCopies {
  /** The layer each copy stands for. */
  readonly of = new Map<number, number>()
  /** The layers of inserted pages, by the first copy of each. */
  readonly added = new Map<number, NewLayer>()
  /** The layers in the document's own list. */
  listed: ReadonlySet<number> | undefined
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

  /**
   * Notes that `copy` has copies of the layers in `source`. Only of those that are listed: what else a
   * page calls by a name, such as a picture's description, can go from the file with the page. False when they
   * don't match, which leaves the copy's as they are.
   */
  match(copy: PageLayers, source: number[]): boolean {
    if (copy.layers.length !== source.length) return false
    copy.layers.forEach((id, i) => {
      const to = this.original(source[i])
      if (id !== to && (this.listed?.has(to) || this.added.has(to))) this.of.set(id, to)
    })
    for (const holder of copy.holders) this.holders.add(holder)
    return true
  }

  /**
   * The same for a page from another PDF. `known` has its layers as the document's, by their number
   * there, and `list` what that PDF says about them, to go after `from` others.
   */
  join(copy: PageLayers, source: number[], known: Map<number, number>, list: Map<number, NewLayer>, from = 0): boolean {
    if (copy.layers.length !== source.length) return false
    copy.layers.forEach((id, i) => {
      if (known.has(source[i])) return
      known.set(source[i], id)
      const joins = list.get(source[i])
      if (!joins) return
      this.added.set(id, { ...joins, place: from + joins.place, known })
    })
    return this.match(copy, source.map((id) => known.get(id)!))
  }

  /** The new layers `live` has, in order. */
  joined(live: (id: number) => boolean): [id: number, layer: Omit<Layer, 'id'>][] {
    return [...this.added]
      .filter(([id]) => live(id))
      .sort((a, b) => a[1].place - b[1].place)
      .map(([id, { place: _, known, others, ...layer }]) => {
        const rest = others?.flatMap((other) => known?.get(other) ?? []).filter(live)
        return [id, { ...layer, ...(rest?.length && { others: rest }) }]
      })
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
      const objects = objectsOf(bytes)
      if (!objects) return bytes
      for (const num of this.holders) {
        const start = objects.start(num)
        if (start < 0) continue
        const d = readDict(bytes, start, bytes.length)
        // Its layers aren't in a string. An array of its own has none either.
        const from = d ? d.start : indexOf(bytes, 'obj', start) + 3
        const mask = d ? d.mask : String.fromCharCode(...bytes.subarray(from, indexOf(bytes, 'endobj', from)))
        for (const m of mask.matchAll(/(?<![\d.])(\d+)(?=\s+\d+\s+R(?![^\s/<>[\](){}%]))/g)) {
          const to = this.of.get(Number(m[1]))
          // A copy has a higher number than what it's a copy of, so that fits.
          if (to !== undefined) for (let i = 0; i < m[1].length; i++) bytes[from + m.index + i] = String(to).padEnd(m[1].length).charCodeAt(i)
        }
      }
      const used = this.joined((id) => live(id) && objects.start(id) >= 0)
      return used.length ? addToList(bytes, used) : bytes
    } catch {
      return bytes
    }
  }
}

/** Adds layers to a file's /OCProperties, made when it has none. */
function addToList(bytes: Uint8Array, added: [number, Omit<Layer, 'id'>][]): Uint8Array {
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
  /** Adds to an array, `together` as an array of their own. It moves into the dictionary when it's an object of its own. */
  const append = (d: Text, key: string, ids: number[], together = false) => {
    if (!ids.length) return
    const more = together ? `[${refs(ids)}]` : refs(ids)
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
    put(d, key, { text: `[${inside(list?.text)} ${more}]`, mask: `[${inside(list?.mask)} ${more}]` })
  }
  const ids = added.map(([id]) => id)
  const hidden = added.flatMap(([id, l]) => (l.shown ? [] : [id]))
  const states = (config: Text) => {
    if (get(config, 'BaseState')?.mask.trim() === '/OFF') append(config, 'ON', ids.filter((id) => !hidden.includes(id)))
    if (hidden.length) append(config, 'OFF', hidden)
  }
  within(p.catalog!, 'OCProperties', (all) => {
    const first = !get(all, 'OCGs')
    append(all, 'OCGs', ids)
    within(all, 'D', (config) => {
      states(config)
      // Without an order, readers list them all: one with only these would hide the others.
      if (first || get(config, 'Order')) append(config, 'Order', ids)
      append(config, 'Locked', added.flatMap(([id, l]) => (l.locked ? [id] : [])))
      const groups = new Set(added.flatMap(([id, l]) => (l.others?.length ? [[id, ...l.others.filter((other) => ids.includes(other))].sort((x, y) => x - y).join(' ')] : [])))
      for (const group of groups) if (group.includes(' ')) append(config, 'RBGroups', group.split(' ').map(Number), true)
    })
    // PDFium can go by another one than the default.
    const others = get(all, 'Configs')
    for (const num of p.listOf(others)) {
      const config = p.dictOf(num)
      if (!config) continue
      states(config)
      changed.add(num)
    }
    // One can be written out in the list, too.
    if (!others?.mask.startsWith('[')) return
    const list = text('')
    for (let at = 0; at < others.mask.length; ) {
      const open = others.mask.indexOf('<<', at)
      const end = open < 0 ? others.mask.length : open
      list.text += others.text.slice(at, end)
      list.mask += others.mask.slice(at, end)
      at = end
      if (open < 0) break
      let depth = 0
      do {
        depth += others.mask.startsWith('<<', at) ? 1 : others.mask.startsWith('>>', at) ? -1 : 0
        at += /^(<<|>>)/.test(others.mask.slice(at, at + 2)) ? 2 : 1
      } while (depth && at < others.mask.length)
      const config = { text: others.text.slice(open, at), mask: others.mask.slice(open, at) }
      states(config)
      list.text += config.text
      list.mask += config.mask
    }
    put(all, 'Configs', list)
  })
  return rewrite(bytes, p, (o) => (changed.has(o.num) ? o.dict!.text : undefined))
}
