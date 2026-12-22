// A PDF's layers (optional content groups). PDFium draws the layers a file shows, but can't list or
// switch them, or say what's in one. They're listed from the file's own bytes (readLayers). To
// switch them, pages are drawn from a second document that reads the first one's bytes where they
// are, followed by what changed since and a state for each switched layer (LayeredFile). The open
// document is never changed, so neither is a save. A flattened copy keeps the states on screen
// (keepLayers), and a conversion leaves out what they hide (hideLayers).

import { streamCipher } from './crypt.ts'
import { isDict, isRef, isStr, Pdf, valueOf, type Decrypt, type Dict, type Inflate, type Value } from './fontScan.ts'
import type { Layer, Layers } from './protocol'
import { decodeString, entries, get, parse, put, readDict, refOf, rewrite, scanDict, type Text } from './relink.ts'

/** The dictionary entries that say what shows. */
const LAYER_KEYS = 'OCProperties OCGs D Configs ON OFF BaseState Order Name Intent Usage View ViewState OC P VE RBGroups Locked Names EmbeddedFiles Kids Limits Annots FS EF F UF DOS Mac Unix'.split(' ')
/** A combination's rule (/VE) with more parts than this counts as hidden: its parts can refer to each other over and over. */
const MAX_RULE = 2000
/** At most this many layers in groups together, each with each. */
const MAX_PAIRS = 2_000_000
/** More than this many aren't listed. */
const MAX_LAYERS = 1000
/** What hideLayers puts on a layer that's hidden, for the worker to find its content by (takeOutHidden). */
export const HIDDEN_KEY = 'WritanHidden'

const text = (s: string): Text => ({ text: s, mask: s })
const num = (v: Value | undefined) => (isRef(v) ? v.r : 0)
const nums = (v: Value | undefined) => (Array.isArray(v) ? v.map(num).filter((n) => n > 0) : [])

/** A reader of a PDF's objects, for its layers. `password` opens an encrypted one's streams and strings. */
export async function openReader(file: Uint8Array, inflate: Inflate, password: string): Promise<Pdf | null> {
  const before = Math.max(0, latin1(file.subarray(0, 1024)).indexOf('%PDF-'))
  const bytes = file.subarray(before)
  const load = async (decrypt?: Decrypt) => {
    const pdf = new Pdf(bytes, inflate, { keys: LAYER_KEYS, decrypt })
    pdf.before = before
    return (await pdf.load()) || pdf.repair() ? pdf : null
  }
  const plain = await load()
  if (!plain?.trailer.has('Encrypt')) return plain
  const dictAt = (at: number) => (bytes[at] >= 0x30 && bytes[at] <= 0x39 ? readDict(bytes, at, bytes.length) : scanDict(bytes, bytes.indexOf(0x3c, at), bytes.length))
  const trailer = dictAt(plain.trailerAt)
  const encrypt = trailer ? get(trailer, 'Encrypt') : undefined
  const at = plain.entries.get(refOf(encrypt))
  const dict = at && 'at' in at ? dictAt(at.at) : encrypt?.mask.startsWith('<<') ? encrypt : null
  const crypt = trailer && dict ? await streamCipher(trailer, dict, password).catch(() => null) : null
  return crypt ? load((num, gen, data) => crypt.decipher(num, gen, data as Uint8Array<ArrayBuffer>)) : plain
}

/** Which layers show, worked out as PDFium does (CPDF_OCContext), with `changes` on top. */
export class States {
  private readonly shown = new Map<number, Promise<boolean>>()
  private readonly pdf: Pdf
  private readonly changes: Layers
  readonly groups: number[]
  private readonly known: Set<number>
  readonly config: Dict | undefined
  readonly order: Value | undefined
  private lists: Promise<{ on: Set<number>; off: Set<number>; base: boolean }> | undefined
  private readonly combined = new Map<number, boolean>()
  private constructor(pdf: Pdf, groups: number[], config: Dict | undefined, order: Value | undefined, changes: Layers) {
    this.pdf = pdf
    this.groups = groups
    this.known = new Set(groups)
    this.config = config
    this.order = order
    this.changes = changes
  }

  /** Null when the file has no layers. */
  static async read(pdf: Pdf, changes: Layers = {}): Promise<States | null> {
    const root = await pdf.get(pdf.trailer.get('Root'))
    const all = isDict(root) ? await pdf.get(root.get('OCProperties')) : undefined
    const groups = isDict(all) ? [...new Set(nums(await pdf.get(all.get('OCGs'))))] : []
    if (!isDict(all) || !groups.length) return null
    const main = await pdf.get(all.get('D'))
    let config = isDict(main) ? main : undefined
    const others = await pdf.get(all.get('Configs'))
    for (const c of Array.isArray(others) ? others : []) {
      const other = await pdf.get(c)
      if (!isDict(other) || !other.has('Intent') || !(await forViewing(pdf, other))) continue
      config = other
      break
    }
    return new States(pdf, groups, config, config?.get('Order') ?? (isDict(main) ? main.get('Order') : undefined), changes)
  }

  /** Whether the layer with this object number shows. */
  layer(id: number): Promise<boolean> {
    let known = this.shown.get(id)
    if (!known) this.shown.set(id, (known = Object.hasOwn(this.changes, id) ? Promise.resolve(this.changes[id]) : this.atOpen(id)))
    return known
  }

  private async atOpen(id: number): Promise<boolean> {
    const { pdf, config } = this
    const d = await pdf.get({ r: id })
    if (!isDict(d) || !(await forViewing(pdf, d))) return true
    const usage = await pdf.get(d.get('Usage'))
    const view = isDict(usage) ? await pdf.get(usage.get('View')) : undefined
    const state = isDict(view) ? await pdf.get(view.get('ViewState')) : undefined
    if (state !== undefined) return state !== '/OFF'
    if (!config || !this.known.has(id)) return true
    this.lists ??= (async () => ({
      on: new Set(nums(await pdf.get(config.get('ON')))),
      off: new Set(nums(await pdf.get(config.get('OFF')))),
      base: (await pdf.get(config.get('BaseState'))) !== '/OFF',
    }))()
    const { on, off, base } = await this.lists
    return !off.has(id) && (on.has(id) || base)
  }

  /** Whether content in `v` shows: a layer, or a combination of layers (/OCMD). */
  async visible(v: Value | undefined): Promise<boolean> {
    const d = await this.pdf.get(v)
    if (!isDict(d)) return true
    if (((await this.pdf.get(d.get('Type'))) ?? '/OCG') === '/OCG') return this.layer(num(v))
    const known = this.combined.get(num(v))
    if (known !== undefined) return known
    const shown = await this.combination(d)
    if (isRef(v)) this.combined.set(v.r, shown)
    return shown
  }

  private async combination(d: Dict): Promise<boolean> {
    const rule = await this.pdf.get(d.get('VE'))
    if (Array.isArray(rule)) return this.rule(rule, 0, { left: MAX_RULE })
    const of = await this.pdf.get(d.get('OCGs'))
    if (isDict(of)) return this.layer(num(d.get('OCGs')))
    const states: boolean[] = []
    for (const one of nums(of)) if (isDict(await this.pdf.get({ r: one }))) states.push(await this.layer(one))
    if (!states.length) return true
    const policy = (await this.pdf.get(d.get('P'))) ?? '/AnyOn'
    if (policy === '/AllOn') return states.every(Boolean)
    if (policy === '/AnyOff') return !states.every(Boolean)
    if (policy === '/AllOff') return !states.some(Boolean)
    return states.some(Boolean)
  }

  /** Whether a layer hides annotation `id`. PDFium shows an annotation whatever its layer. */
  async hides(id: number, bytes: Uint8Array): Promise<boolean> {
    this.pdf.use(bytes)
    const d = await this.pdf.get({ r: id })
    return isDict(d) && d.has('OC') && !(await this.visible(d.get('OC')))
  }

  private async rule(rule: Value[], depth: number, parts: { left: number }): Promise<boolean> {
    if (depth > 32) return false
    const values: boolean[] = []
    for (const v of rule.slice(1)) {
      if (--parts.left < 0) return false
      const d = await this.pdf.get(v)
      if (isDict(d)) values.push(await this.layer(num(v)))
      else if (Array.isArray(d)) values.push(await this.rule(d, depth + 1, parts))
    }
    if (rule[0] === '/Not') return values.length > 0 && !values[0]
    if (rule[0] === '/And') return values.length > 0 && values.every(Boolean)
    return rule[0] === '/Or' && values.some(Boolean)
  }
}

/** Whether a layer or a configuration is meant for viewing, by its /Intent. */
async function forViewing(pdf: Pdf, d: Dict): Promise<boolean> {
  const intent = await pdf.get(d.get('Intent'))
  return intent === undefined || [intent].flat().some((i) => i === '/View' || i === '/All')
}

export const hasLayers = async (pdf: Pdf): Promise<boolean> => !!(await States.read(pdf))

/** The layers in the order the file lists them for its readers, each with its name and whether it shows when the file opens. */
export async function readLayers(pdf: Pdf): Promise<Layer[]> {
  const states = await States.read(pdf)
  if (!states) return []
  const known = new Set(states.groups)
  // /Order holds nested arrays, some with a label first.
  const order = new Set<number>()
  const seen = new Set<number>()
  const walk = async (v: Value | undefined, depth: number) => {
    if (known.has(num(v))) return void order.add(num(v))
    if (depth > 32 || (isRef(v) && seen.has(v.r))) return
    if (isRef(v)) seen.add(v.r)
    const list = await pdf.get(v)
    if (Array.isArray(list)) for (const one of list) await walk(one, depth + 1)
  }
  await walk(states.order, 0)
  const locked = new Set(nums(await pdf.get(states.config?.get('Locked'))))
  // Turning on a layer turns off the others in a group with it, as languages do.
  const others = new Map<number, Set<number>>()
  const groups = await pdf.get(states.config?.get('RBGroups'))
  let pairs = 0
  for (const g of new Set(Array.isArray(groups) ? groups.map((v) => (isRef(v) ? v.r : v)) : [])) {
    const members = [...new Set(nums(await pdf.get(typeof g === 'number' ? { r: g } : g)))].filter((id) => known.has(id))
    // A file with more than this only means to take long.
    if ((pairs += members.length ** 2) > MAX_PAIRS) break
    for (const id of members) others.set(id, new Set([...(others.get(id) ?? []), ...members]))
  }
  const out: Layer[] = []
  // One the file leaves out of its order is still listed, last.
  for (const id of [...new Set([...order, ...states.groups])].slice(0, MAX_LAYERS)) {
    const d = await pdf.get({ r: id })
    if (!isDict(d)) continue
    const name = await pdf.get(d.get('Name'))
    const bytes = isStr(name) ? await pdf.stringOf(id, name) : ''
    const rest = [...(others.get(id) ?? [])].filter((other) => other !== id)
    out.push({ id, ...(rest.length && { others: rest }), ...(locked.has(id) && { locked: true }), name: (decodeString(`<${Array.from(bytes, (c) => c.charCodeAt(0).toString(16).padStart(2, '0')).join('')}>`) ?? '').trim(), shown: await states.layer(id) })
  }
  return out
}

const viewState = (shown: boolean) => `<</ViewState/${shown ? 'ON' : 'OFF'}>>`

/** Edits a file PDFium saved. `write` gives the file with the dictionaries that were changed. */
function editing(bytes: Uint8Array) {
  const p = parse(bytes)
  const changed = new Set<number>()
  /** Calls `fn` with the dictionary under `key` of `owner`, wherever it's kept, or a new one. */
  const within = (owner: Text, key: string, fn: (d: Text) => void) => {
    const at = refOf(get(owner, key))
    const own = at ? p.dictOf(at) : null
    if (own) {
      changed.add(at)
      return fn(own)
    }
    const direct = get(owner, key)
    const d = direct?.mask.startsWith('<<') ? direct : text('<<>>')
    fn(d)
    put(owner, key, d)
  }
  return { p, changed, within, write: () => rewrite(bytes, p, (o) => (changed.has(o.num) ? o.dict!.text : undefined)) }
}

/** An annotation in a hidden layer isn't shown, so it's marked hidden: flattening then leaves it out. */
async function hideMarks(e: ReturnType<typeof editing>, states: States) {
  for (const o of e.p.objects) {
    const d = e.p.dictOf(o.num)
    const layer = d && get(d, 'OC')
    if (!d || !layer || !entries(d).has('Rect') || (await states.visible(valueOf(layer.text, LAYER_KEYS)))) continue
    put(d, 'F', text('2'))
    e.changed.add(o.num)
  }
}

/**
 * A file PDFium saved, for a copy that looks as the pages do now: with `changes` as the layers'
 * states in every reader, and the marks in hidden layers hidden.
 */
export async function keepLayers(bytes: Uint8Array, pdf: Pdf, changes: Layers): Promise<Uint8Array> {
  const states = await States.read(pdf, changes)
  if (!states) return bytes
  const e = editing(bytes)
  const { p, changed, within } = e
  const switched = states.groups.filter((id) => Object.hasOwn(changes, id) && p.dictOf(id))
  for (const id of switched) {
    const d = p.dictOf(id)!
    changed.add(id)
    put(d, 'Intent', text('/View'))
    // PDFium goes by this state first, and readers that set states by themselves by it as well. It's the
    // layer's own from now on: several can share one. Strings moved from another object can't be read when encrypted.
    const at = refOf(get(d, 'Usage'))
    const from = at ? p.dictOf(at) : get(d, 'Usage')
    const usage = text('<<>>')
    if (from?.mask.startsWith('<<')) for (const key of entries(from).keys()) if (!at || !p.encrypted || !/[(<](?!<)/.test(get(from, key)!.mask.replaceAll('<<', ''))) put(usage, key, get(from, key)!)
    put(usage, 'View', text(viewState(changes[id])))
    put(d, 'Usage', usage)
  }
  if (switched.length && p.catalog) {
    changed.add(refOf(get(p.trailer, 'Root')))
    within(p.catalog, 'OCProperties', (all) =>
      within(all, 'D', (config) => {
        for (const [key, on] of [['ON', true], ['OFF', false]] as const) {
          const list = p.listOf(get(config, key)).filter((id) => !switched.includes(id))
          list.push(...switched.filter((id) => changes[id] === on))
          put(config, key, text(`[${list.map((id) => `${id} ${p.byNum.get(id)?.gen ?? 0} R`).join(' ')}]`))
        }
      }),
    )
  }
  await hideMarks(e, states)
  return changed.size ? e.write() : bytes
}

/**
 * A file PDFium saved, for reading only what shows: a picture or form in a hidden layer is one PDFium
 * doesn't know, marks in one are hidden, and each hidden layer or combination says so (HIDDEN_KEY),
 * which its content on a page leads to.
 */
export async function hideLayers(bytes: Uint8Array, pdf: Pdf, changes: Layers): Promise<Uint8Array> {
  const states = await States.read(pdf, changes)
  if (!states) return bytes
  const e = editing(bytes)
  /** Marks the hidden combinations written out in a dictionary, such as a page's /Properties. */
  const mark = async (d: Text): Promise<boolean> => {
    let found = false
    for (const key of entries(d).keys()) {
      const inner = get(d, key)!
      if (!inner.mask.startsWith('<<') || !/\/OCMD(?![^\s/<>[\](){}%])/.test(inner.mask)) continue
      if (get(inner, 'Type')?.mask.trim() === '/OCMD') {
        if (await states.visible(valueOf(inner.text, LAYER_KEYS))) continue
        put(inner, HIDDEN_KEY, text('1'))
      } else if (!(await mark(inner))) continue
      put(d, key, inner)
      found = true
    }
    return found
  }
  for (const o of e.p.objects) {
    const own = e.p.dictOf(o.num)
    const d = own ?? o.dict
    if (!d || !/\/OC(?![^\s/<>[\](){}%])|\/OCMD|\/OCG(?![^\s/<>[\](){}%])/.test(d.mask)) continue
    const type = get(d, 'Type')?.mask.trim()
    const layer = get(d, 'OC')
    if (!own && layer && !(await states.visible(valueOf(layer.text, LAYER_KEYS)))) {
      put(d, 'Subtype', text(`/${HIDDEN_KEY}`))
      e.changed.add(o.num)
    }
    if ((type === '/OCG' || type === '/OCMD') && !(await states.visible({ r: o.num }))) {
      put(d, HIDDEN_KEY, text('1'))
      e.changed.add(o.num)
    } else if (type !== '/OCMD' && (await mark(d))) e.changed.add(o.num)
  }
  await hideMarks(e, states)
  return e.changed.size ? e.write() : bytes
}

// ── Attached files PDFium doesn't find

/**
 * The data of an attached file, for one PDFium doesn't find: it looks only under the key the file's
 * specification names it with (/UF, then /F…), and some name it in /UF but keep it under /F. `pdf`
 * is a file PDFium saved. The file is the document's `index`th, or the `nth` on a mark of page `key`.
 */
export async function attachedFile(pdf: Pdf, { index, key, nth }: { index?: number; key?: number; nth?: number }, limit: number): Promise<Uint8Array | null> {
  const specs: (Value | undefined)[] = []
  if (index !== undefined) {
    // In the order of the name tree, as PDFium counts them.
    const root = await pdf.get(pdf.trailer.get('Root'))
    const names = isDict(root) ? await pdf.get(root.get('Names')) : undefined
    const seen = new Set<number>()
    const walk = async (v: Value | undefined, depth: number) => {
      if (depth > 32 || specs.length > index || (isRef(v) && seen.has(v.r))) return
      if (isRef(v)) seen.add(v.r)
      const node = await pdf.get(v)
      if (!isDict(node)) return
      const list = await pdf.get(node.get('Names'))
      const kids = await pdf.get(node.get('Kids'))
      if (Array.isArray(list)) for (let i = 1; i < list.length; i += 2) specs.push(list[i])
      else if (Array.isArray(kids)) for (const kid of kids) await walk(kid, depth + 1)
    }
    if (isDict(names)) await walk(names.get('EmbeddedFiles'), 0)
  } else {
    const page = await pdf.get({ r: key ?? 0 })
    const annots = isDict(page) ? await pdf.get(page.get('Annots')) : undefined
    for (const a of Array.isArray(annots) ? annots : []) {
      const annot = await pdf.get(a)
      if (isDict(annot) && annot.get('Subtype') === '/FileAttachment' && annot.has('FS')) specs.push(annot.get('FS'))
    }
  }
  const spec = await pdf.get(specs[index ?? nth ?? 0])
  const files = isDict(spec) ? await pdf.get(spec.get('EF')) : undefined
  if (!isDict(files)) return null
  for (const key of ['UF', 'F', 'DOS', 'Mac', 'Unix']) {
    const data = files.has(key) ? await pdf.stream(files.get(key), limit) : null
    if (data) return data
  }
  return null
}

// ── The second document

type Part = { start: number; length: number; data: Uint8Array } | { start: number; length: number; from: number }

/** Streams shorter than this aren't looked for in the file. */
const SHARE_FROM = 1024

const latin1 = (b: Uint8Array) => Array.from(b, (c) => String.fromCharCode(c)).join('')
const ascii = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))

/** The newest cross-reference section of `b`, a file or what follows one: its place, whether it's a stream, and its trailer. */
function lastSection(b: Uint8Array, from: number): { at: number; stream: boolean; trailer: Text } | null {
  const tail = latin1(b.subarray(Math.max(0, b.length - 2048)))
  const at = Number(/startxref\s+(\d+)(?![^]*startxref)/.exec(tail)?.[1])
  let i = at - from
  if (!(i >= 0 && i < b.length)) return null
  while (b[i] === 0x20 || b[i] === 0x0a || b[i] === 0x0d) i++
  const stream = b[i] !== 0x78 // x
  if (stream) {
    const trailer = readDict(b, i, b.length)
    return trailer && { at, stream, trailer }
  }
  for (let k = b.indexOf(0x74, i); k !== -1; k = b.indexOf(0x74, k + 1)) {
    if (latin1(b.subarray(k, k + 7)) !== 'trailer') continue
    let d = k + 7
    while (d < b.length && b[d] !== 0x3c) d++
    const trailer = scanDict(b, d, b.length)
    return trailer && { at, stream, trailer }
  }
  return null
}

/**
 * A file with layers switched, made of the open one's bytes, `added` (what PDFium writes after them
 * for the changes since it was opened, empty when there are none), and a section of its own with
 * the switched layers' states. PDFium writes every stream it has read once more in `added`, so
 * those that are still as in the file are read from there instead: `read` gives bytes of any part.
 */
export class LayeredFile {
  private readonly parts: Part[] = []
  length = 0

  static async make(pdf: Pdf, added: Uint8Array, changes: Layers): Promise<LayeredFile | null> {
    const { b: file, before } = pdf
    const out = new LayeredFile()
    out.length = before + file.length
    out.parts.push({ start: 0, length: out.length, from: 0 })
    await out.share(pdf, added)
    const last = added.length ? lastSection(added, file.length) : lastSection(file, 0)
    if (!last) return null
    if (Object.keys(changes).length) out.states(last, changes, before)
    return out
  }

  private push(data: Uint8Array) {
    if (!data.length) return
    this.parts.push({ start: this.length, length: data.length, data })
    this.length += data.length
  }

  /** Adds `added`, with the streams the file already has taken from it. */
  private async share(pdf: Pdf, added: Uint8Array) {
    let done = 0
    for (let at = 0; at < added.length; ) {
      const head = /^\s*(\d+) (\d+) obj/.exec(latin1(added.subarray(at, at + 32)))
      const d = head && readDict(added, at, added.length)
      if (!d) {
        // Not a dictionary: on to the next object, or the table at the end.
        const next = find(added, 'endobj', at)
        if (!head || next === -1) break
        at = next + 6
        continue
      }
      at = d.end
      if (d.stream) {
        const from = find(added, 'stream', d.end) + 6 + (added[find(added, 'stream', d.end) + 6] === 0x0d ? 2 : 1)
        const length = Number(get(d, 'Length')?.mask.trim())
        if (!(length >= 0) || from + length > added.length) break
        const there = length >= SHARE_FROM ? await pdf.sameStream(Number(head![1]), Number(head![2]), added.subarray(from, from + length)) : -1
        if (there >= 0) {
          this.push(added.slice(done, from))
          this.parts.push({ start: this.length, length, from: pdf.before + there })
          this.length += length
          done = from + length
        }
        at = from + length
      }
      const next = find(added, 'endobj', at)
      if (next === -1) break
      at = next + 6
    }
    this.push(added.slice(done))
  }

  /** Adds a section with the switched layers' states, of the kind the last one is: PDFium doesn't follow one kind to the other. */
  private states(last: { at: number; stream: boolean; trailer: Text }, changes: Layers, before: number) {
    const ids = Object.keys(changes).map(Number)
    const size = Math.max(Number(get(last.trailer, 'Size')?.mask) || 0, ...ids.map((id) => id + 1))
    let body = '\r\n'
    const base = this.length - before
    const places = ids.map((id) => {
      const at = base + body.length
      body += `${id} 0 obj\r\n<</Type/OCG/Intent/View/Usage<</View${viewState(changes[id])}>>>>\r\nendobj\r\n`
      return at
    })
    const at = base + body.length
    const kept = ['Root', 'Info', 'ID', 'Encrypt'].map((k) => [k, get(last.trailer, k)?.text] as const).filter(([, v]) => v)
    const trailer = `${kept.map(([k, v]) => `/${k} ${v}`).join('')}/Prev ${last.at}`
    if (last.stream) {
      const rows = [...places, at].map((n) => [1, n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255, 0])
      body += `${size} 0 obj\r\n<</Type/XRef/Size ${size + 1}/W[1 4 1]/Index[${ids.map((id) => `${id} 1`).join(' ')} ${size} 1]${trailer}/Length ${rows.length * 6}>>stream\r\n`
      this.push(ascii(body))
      this.push(Uint8Array.from(rows.flat()))
      body = '\r\nendstream\r\nendobj\r\n'
    } else body += `xref\r\n${ids.map((id, i) => `${id} 1\r\n${String(places[i]).padStart(10, '0')} 00000 n\r\n`).join('')}trailer\r\n<</Size ${size}${trailer}>>\r\n`
    this.push(ascii(`${body}startxref\r\n${at}\r\n%%EOF\r\n`))
  }

  /** Puts `length` bytes from `at` into `heap` at `to`. The open file's bytes are in `heap` too, from `file`. */
  read(heap: Uint8Array, file: number, at: number, to: number, length: number): boolean {
    if (at + length > this.length) return false
    // The last part that starts at or before `at`.
    let lo = 0
    let hi = this.parts.length - 1
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1
      if (this.parts[mid].start <= at) lo = mid
      else hi = mid - 1
    }
    for (let i = lo; length > 0; i++) {
      const part = this.parts[i]
      const skip = at - part.start
      const n = Math.min(length, part.length - skip)
      if ('data' in part) heap.set(part.data.subarray(skip, skip + n), to)
      else heap.copyWithin(to, file + part.from + skip, file + part.from + skip + n)
      at += n
      to += n
      length -= n
    }
    return true
  }

  /** The bytes this takes besides the open file's. */
  get own(): number {
    return this.parts.reduce((n, p) => n + ('data' in p ? p.length : 0), 0)
  }
}

/** Where `word` (ASCII) next is in a file, from `from`, or -1. */
export function find(file: Uint8Array, word: string, from = 0): number {
  const codes = Array.from(word, (c) => c.charCodeAt(0))
  // By its second letter: the first is often a slash, which PDFs are full of.
  for (let i = file.indexOf(codes[1], from + 1); i !== -1; i = file.indexOf(codes[1], i + 1)) {
    if (codes.every((c, k) => file[i - 1 + k] === c)) return i - 1
  }
  return -1
}
