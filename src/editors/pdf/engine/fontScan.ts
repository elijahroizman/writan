// Which fonts from outside a PDF its text needs, read from the file's bytes before PDFium opens it.
// PDFium keeps the first font it picks for a document, so they have to be there before it reads a
// page (see "Text whose font isn't in the file" in docs/internals/pdf-and-ocr.md). This follows the
// cross-reference table from the pages to their fonts, and never reads a page's content.

import { letterOf } from './glyphNames.ts'
import { security, type Security } from './crypt.ts'
import { get, readDict, refOf, scanDict, startsWith } from './relink.ts'
import { sameBytes } from './photo.ts'
import { WESTERN, type FontWant } from './protocol.ts'

export type Value = number | boolean | null | string | Str | Ref | Value[] | Dict
/** Names are kept as strings with their slash, other words without one; strings as this. */
interface Str {
  s: string
}
interface Ref {
  r: number
}
export type Dict = Map<string, Value>

/** A font's name to compare with another reader's: without a subset's tag, and only its ASCII, since readers take other bytes differently. */
export const fontKey = (name: string) => name.replace(/^[A-Z]{6}\+/, '').replace(/[^\x21-\x7e]/g, '')

export const isDict = (v: Value | undefined): v is Dict => v instanceof Map
export const isRef = (v: Value | undefined): v is Ref => typeof v === 'object' && v !== null && 'r' in v
export const isStr = (v: Value | undefined): v is Str => typeof v === 'object' && v !== null && 's' in v

const WHITE = new Uint8Array(256)
for (const c of [0, 9, 10, 12, 13, 32]) WHITE[c] = 1
const DELIM = new Uint8Array(256)
for (const c of '()<>[]{}/%') DELIM[c.charCodeAt(0)] = 1
const isDigit = (c: number) => c >= 0x30 && c <= 0x39
const ESCAPES: Record<number, string> = { 110: '\n', 114: '\r', 116: '\t', 98: '\b', 102: '\f' }

function latin1(b: Uint8Array, from: number, to: number): string {
  let s = ''
  if (to - from < 64) {
    for (let i = from; i < to; i++) s += String.fromCharCode(b[i])
    return s
  }
  for (let i = from; i < to; i += 8192) s += String.fromCharCode.apply(null, b.subarray(i, Math.min(to, i + 8192)) as unknown as number[])
  return s
}

function find(b: Uint8Array, needle: string, from = 0, to = b.length): number {
  const first = needle.charCodeAt(0)
  for (let i = b.indexOf(first, from); i >= 0 && i + needle.length <= to; i = b.indexOf(first, i + 1)) {
    if (startsWith(b, i, needle)) return i
  }
  return -1
}

/** The dictionary entries read: what leads from the pages to their fonts, and what says how a stream or the file is stored. */
const KEEP = new Set(
  'Widths FirstChar Type Subtype BaseFont Encoding BaseEncoding Differences DescendantFonts FontDescriptor FontFile FontFile2 FontFile3 CIDSystemInfo Ordering ToUnicode Resources Font XObject Kids Pages Root AcroForm DR Length Filter DecodeParms Predictor Columns Colors BitsPerComponent N First W Index Size Prev XRefStm Encrypt Annots AP Fields V'.split(' '),
)
/** Dictionaries whose every entry is read: their keys are the file's own names. */
const ALL = new Set(['Font', 'XObject', 'N', 'Properties', 'Pattern', 'ExtGState'])

/** Reads PDF objects out of `b` from `at`. Bad input ends a value early rather than throwing. */
class Reader {
  readonly b: Uint8Array
  at: number
  private readonly keep: Set<string>
  constructor(b: Uint8Array, at: number, keep = KEEP) {
    this.b = b
    this.at = at
    this.keep = keep
  }

  skip() {
    const { b } = this
    while (this.at < b.length) {
      const c = b[this.at]
      if (WHITE[c]) this.at++
      else if (c === 0x25) while (this.at < b.length && b[this.at] !== 10 && b[this.at] !== 13) this.at++
      else break
    }
  }

  private word(): string {
    const { b } = this
    const from = this.at
    while (this.at < b.length && !WHITE[b[this.at]] && !DELIM[b[this.at]]) this.at++
    return latin1(b, from, this.at)
  }

  /** A whole number, or -1. */
  int(): number {
    this.skip()
    const { b } = this
    let n = 0
    const from = this.at
    while (this.at < b.length && isDigit(b[this.at]) && this.at - from < 15) n = n * 10 + b[this.at++] - 0x30
    return this.at === from ? -1 : n
  }

  /** Moves past a value without making it. */
  pass() {
    this.skip()
    const { b } = this
    let depth = 0
    do {
      if (this.at >= b.length) return
      const c = b[this.at]
      if (c === 0x28) {
        this.literal()
        continue
      }
      if (c === 0x3c && b[this.at + 1] !== 0x3c) {
        const end = b.indexOf(0x3e, this.at)
        this.at = end < 0 ? b.length : end + 1
        continue
      }
      if (c === 0x3c || c === 0x3e) {
        depth += c === 0x3c ? 1 : -1
        this.at += 2
      } else if (c === 0x5b || c === 0x5d) {
        depth += c === 0x5b ? 1 : -1
        this.at++
      } else if (c === 0x25) this.skip()
      else if (c === 0x2f) {
        this.at++
        this.word()
      } else if (WHITE[c]) this.at++
      else if (DELIM[c]) this.at++
      else this.word()
      if (depth === 0) {
        // A reference: "N G R".
        const back = this.at
        this.skip()
        if (isDigit(b[this.at])) {
          this.int()
          this.skip()
          if (b[this.at] === 0x52) {
            this.at++
            return
          }
        }
        this.at = back
      }
    } while (depth > 0)
  }

  /**
   * The value from here. Of a dictionary, only the entries `KEEP` names are read, and every entry of
   * one under a key in `ALL`: the rest are passed over.
   */
  value(depth = 0, all = false): Value | undefined {
    this.skip()
    const { b } = this
    if (this.at >= b.length || depth > 32) return undefined
    const c = b[this.at]
    if (c === 0x2f) {
      this.at++
      const name = this.word()
      return `/${name.includes('#') ? name.replace(/#([0-9a-f]{2})/gi, (_, h: string) => String.fromCharCode(parseInt(h, 16))) : name}`
    }
    if (c === 0x3c && b[this.at + 1] === 0x3c) {
      this.at += 2
      const dict: Dict = new Map()
      for (;;) {
        this.skip()
        if (this.at >= b.length) return dict
        if (b[this.at] === 0x3e && b[this.at + 1] === 0x3e) {
          this.at += 2
          return dict
        }
        const key = this.value(depth + 1)
        if (typeof key !== 'string' || !key.startsWith('/')) return dict
        const name = key.slice(1)
        if (!all && !this.keep.has(name)) {
          this.pass()
          continue
        }
        const v = this.value(depth + 1, ALL.has(name))
        if (v === undefined) return dict
        dict.set(name, v)
      }
    }
    if (c === 0x5b) {
      this.at++
      const list: Value[] = []
      for (;;) {
        this.skip()
        if (this.at >= b.length) return list
        if (b[this.at] === 0x5d) {
          this.at++
          return list
        }
        const v = this.value(depth + 1, false)
        if (v === undefined) return list
        list.push(v)
      }
    }
    if (c === 0x28) return { s: this.literal() }
    if (c === 0x3c) {
      const end = b.indexOf(0x3e, this.at)
      const hex = latin1(b, this.at + 1, end < 0 ? b.length : end).replace(/[^0-9a-f]/gi, '')
      this.at = end < 0 ? b.length : end + 1
      let s = ''
      for (let i = 0; i < hex.length; i += 2) s += String.fromCharCode(parseInt(hex.slice(i, i + 2).padEnd(2, '0'), 16))
      return { s }
    }
    if (isDigit(c)) {
      const n = this.int()
      if (b[this.at] === 0x2e) {
        this.at++
        this.int()
        return n
      }
      // An object number followed by "G R" is a reference.
      const back = this.at
      if (this.int() >= 0) {
        this.skip()
        if (b[this.at] === 0x52 && (this.at + 1 >= b.length || WHITE[b[this.at + 1]] || DELIM[b[this.at + 1]])) {
          this.at++
          return { r: n }
        }
      }
      this.at = back
      return n
    }
    if (DELIM[c]) {
      this.at++
      return null
    }
    const w = this.word()
    if (!w) {
      this.at++
      return null
    }
    if (w === 'true' || w === 'false') return w === 'true'
    if (w === 'null') return null
    const n = Number(w)
    return Number.isNaN(n) ? w : n
  }

  private literal(): string {
    const { b } = this
    let depth = 0
    let s = ''
    for (this.at++; this.at < b.length; this.at++) {
      const c = b[this.at]
      if (c === 0x5c) {
        const n = b[++this.at]
        if (n >= 0x30 && n <= 0x37) {
          let oct = 0
          for (let digits = 0; digits < 3 && b[this.at] >= 0x30 && b[this.at] <= 0x37; digits++) oct = oct * 8 + b[this.at++] - 0x30
          this.at--
          s += String.fromCharCode(oct & 255)
        } else if (n !== 10 && n !== 13) s += ESCAPES[n] ?? String.fromCharCode(n)
        continue
      }
      if (c === 0x28) depth++
      else if (c === 0x29 && depth-- === 0) {
        this.at++
        break
      }
      s += String.fromCharCode(c)
    }
    return s
  }
}

/** The value that starts at `at`, of whose dictionaries `keys` are read too, or everything with `all`. */
export const valueAt = (b: Uint8Array, at: number, keys: string[], all = false): Value | undefined => new Reader(b, at, new Set([...KEEP, ...keys])).value(0, all)
/** A value written as `text`, with the dictionary entries `keys` names. */
export const valueOf = (text: string, keys: string[]): Value | undefined => new Reader(Uint8Array.from(text, (c) => c.charCodeAt(0)), 0, new Set([...KEEP, ...keys])).value()

/** The most bytes a stream is decompressed to, and all of them together, so a hostile file can't take the memory. */
const MAX_STREAM = 4 << 20
const MAX_INFLATED = 32 << 20
/** At most this many objects are read, pages looked at, and letters of each font. */
const MAX_OBJECTS = 100_000
/** And this many places of objects are kept. */
const MAX_ENTRIES = 1_000_000
const MAX_PAGES = 20_000
/** Annotations whose own drawings are looked at. A big form has thousands, all drawn in the form's fonts. */
const MAX_ANNOTS = 1000
const MAX_LETTERS = 400
/** How deep forms drawn in forms are looked into. */
const MAX_DEPTH = 4

export type Inflate = (data: Uint8Array, limit: number) => Promise<Uint8Array | null>
/** Where an object is: at an offset of the file, or the `index`th of an object stream. */
type Entry = { at: number } | { stream: number; index: number } | null

export class Pdf {
  /** The file, from its header. */
  b: Uint8Array
  /** How many bytes the file has before that: places are counted from the header. */
  before = 0
  private readonly keep: Set<string>
  private readonly inflate: Inflate
  private readonly password: string
  readonly entries = new Map<number, Entry>()
  trailer: Dict = new Map()
  private encrypted = false
  private inflated = 0
  private reads = 0
  // Everything is read in turn, so what's still being read when it's asked for again needs itself.
  // It's undefined or null here until it's read, which ends such a loop.
  private readonly cache = new Map<number, Value | undefined>()
  private readonly streams = new Map<number, { data: Uint8Array; offsets: number[] } | null>()
  /** Found by looking through the whole file, when its cross-reference table is wrong. */
  private scanned = false

  /** Whether something the fonts are read from couldn't be: a stream packed or encrypted in a way this doesn't know. */
  unread = false
  /** Where the newest trailer's dictionary starts, as text for streamCipher. */
  private trailerAt = -1

  /** `keys` are dictionary entries to read besides what leads to the fonts. */
  constructor(b: Uint8Array, inflate: Inflate, password: string, keys?: string[]) {
    this.b = b
    this.inflate = inflate
    this.password = password
    this.keep = keys ? new Set([...KEEP, ...keys]) : KEEP
  }

  /** Reads from `file` from now on: the same bytes, when the memory they're in moved. */
  use(file: Uint8Array) {
    this.b = file.subarray(this.before)
  }

  /** Starts over what a reader may read in all, for whoever looks at one page of a long file after another. */
  another() {
    if (this.reads < MAX_OBJECTS / 2 && this.inflated < MAX_INFLATED / 2) return
    this.reads = 0
    this.inflated = 0
    this.cache.clear()
    this.streams.clear()
  }

  /** Reads the cross-reference sections, newest first. False when there's none to read. */
  async load(): Promise<boolean> {
    const { b } = this
    const tail = latin1(b, Math.max(0, b.length - 2048), b.length)
    const at = tail.lastIndexOf('startxref')
    let next: number | undefined = at < 0 ? undefined : new Reader(b, b.length - tail.length + at + 9).int()
    const visited = new Set<number>()
    while (next !== undefined && next > 0 && next < b.length && !visited.has(next) && visited.size < 256) {
      visited.add(next)
      const r = new Reader(b, next)
      r.skip()
      let trailer: Value | undefined
      if (startsWith(b, r.at, 'xref')) {
        r.at += 4
        this.table(r)
        r.skip()
        if (!startsWith(b, r.at, 'trailer')) return false
        r.at += 7
        r.skip()
        if (this.trailerAt < 0) this.trailerAt = r.at
        trailer = r.value()
        if (!isDict(trailer)) return false
        const hybrid = trailer.get('XRefStm')
        if (typeof hybrid === 'number') await this.xrefStream(hybrid)
      } else {
        trailer = await this.xrefStream(r.at)
        if (!trailer) return false
        if (this.trailerAt < 0) this.trailerAt = find(b, '<<', r.at)
      }
      for (const [k, v] of trailer) if (!this.trailer.has(k)) this.trailer.set(k, v)
      const prev = trailer.get('Prev')
      next = typeof prev === 'number' ? prev : undefined
    }
    this.encrypted = this.trailer.has('Encrypt')
    return this.trailer.has('Root')
  }

  /** Keeps the first place given for an object: the newest section is read first. */
  private place(num: number, entry: Entry) {
    if (!this.entries.has(num) && this.entries.size < MAX_ENTRIES) this.entries.set(num, entry)
  }

  /** For a file whose cross-reference table can't be read: its last trailer, and every object found by looking for it. */
  repair(): boolean {
    let at = -1
    for (let i = find(this.b, 'trailer'); i >= 0; i = find(this.b, 'trailer', i + 7)) at = i
    this.trailerAt = at < 0 ? -1 : find(this.b, '<<', at)
    const trailer = at < 0 ? undefined : new Reader(this.b, at + 7).value()
    if (!isDict(trailer) || !trailer.has('Root')) return false
    this.trailer = trailer
    this.scan()
    this.encrypted = trailer.has('Encrypt')
    return true
  }

  /** How the file is encrypted (crypt.ts): undefined when it isn't, null when this doesn't know. Finding its key takes a while, so only when it's needed. */
  async security(): Promise<Security | null | undefined> {
    if (!this.encrypted) return undefined
    const { b } = this
    const encrypt = this.trailer.get('Encrypt')
    const trailer = scanDict(b, this.trailerAt, b.length)
    // It's never in an object stream, since those are encrypted by it.
    const entry = isRef(encrypt) ? await this.entry(encrypt.r) : undefined
    const dict = entry && 'at' in entry ? readDict(b, entry.at, b.length) : trailer && !refOf(get(trailer, 'Encrypt')) ? get(trailer, 'Encrypt') : null
    return trailer && dict ? security(trailer, dict, this.password).catch(() => null) : null
  }

  /** What a string of object `num` says. Those in an object stream are only encrypted with it. */
  async string(v: Value | undefined, num: number): Promise<string> {
    if (!isStr(v)) return ''
    const entry = this.encrypted ? await this.entry(num) : undefined
    if (!entry || !('at' in entry)) return v.s
    const plain = (await this.security())?.decryptString(num, 0, Uint8Array.from(v.s, (c) => c.charCodeAt(0)))
    return plain ? latin1(plain, 0, plain.length) : ''
  }

  private table(r: Reader) {
    const { b } = this
    for (;;) {
      const first = r.int()
      const count = r.int()
      if (first < 0 || count < 0) return
      for (let i = 0; i < count; i++) {
        const offset = r.int()
        r.int()
        r.skip()
        const kind = b[r.at++]
        if (offset < 0 || (kind !== 0x6e && kind !== 0x66)) return
        this.place(first + i, kind === 0x6e ? { at: offset } : null)
      }
    }
  }

  /** Reads a cross-reference stream at `at` and returns its dictionary. */
  private async xrefStream(at: number): Promise<Dict | undefined> {
    const found = await this.streamAt(at, false)
    if (!found || found.dict.get('Type') !== '/XRef') return undefined
    const { dict, data } = found
    const w = dict.get('W')
    if (!Array.isArray(w) || w.length !== 3 || !w.every((n) => typeof n === 'number' && n >= 0 && n <= 8)) return undefined
    const [w0, w1, w2] = w as number[]
    const size = dict.get('Size')
    const index = dict.get('Index')
    const ranges = (Array.isArray(index) ? index : [0, size]).filter((n): n is number => typeof n === 'number')
    const row = w0 + w1 + w2
    if (!row) return undefined
    let pos = 0
    const field = (width: number, fallback: number) => {
      if (!width) return fallback
      let n = 0
      for (let i = 0; i < width; i++) n = n * 256 + data[pos++]
      return n
    }
    for (let k = 0; k + 1 < ranges.length; k += 2) {
      for (let i = 0; i < ranges[k + 1] && pos + row <= data.length; i++) {
        const kind = field(w0, 1)
        const a = field(w1, 0)
        const c = field(w2, 0)
        this.place(ranges[k] + i, kind === 1 ? { at: a } : kind === 2 ? { stream: a, index: c } : null)
      }
    }
    return dict
  }

  /** The dictionary of the stream object at `at`, and where its data is. */
  private async rawStream(at: number): Promise<{ num: number; gen: number; dict: Dict; start: number; end: number } | null> {
    const { b } = this
    const r = new Reader(b, at, this.keep)
    const [num, gen] = [r.int(), r.int()]
    if (num < 0 || gen < 0) return null
    r.skip()
    if (!startsWith(b, r.at, 'obj')) return null
    r.at += 3
    const dict = r.value()
    if (!isDict(dict)) return null
    r.skip()
    if (!startsWith(b, r.at, 'stream')) return null
    let start = r.at + 6
    if (b[start] === 13) start++
    if (b[start] === 10) start++
    const length = await this.get(dict.get('Length'))
    const end = typeof length === 'number' && length >= 0 && start + length <= b.length ? start + length : find(b, 'endstream', start)
    return end < 0 ? null : { num, gen, dict, start, end }
  }

  /** The dictionary and decoded data of the stream object at `at`, unless that's more than `limit`. */
  private async streamAt(at: number, encrypted = this.encrypted, limit?: number): Promise<{ dict: Dict; data: Uint8Array } | null> {
    const found = await this.rawStream(at)
    if (!found) return null
    const { num, gen, dict, start, end } = found
    // What the caller wants is in here, so not reading it counts.
    const unread = () => ((this.unread = true), null)
    let packed = this.b.subarray(start, end)
    if (encrypted) {
      const plain = (await this.security())?.decryptStream(num, gen, packed)
      if (!plain) return unread()
      packed = plain
    }
    const filter = dict.get('Filter')
    const filters = Array.isArray(filter) ? filter : filter === undefined ? [] : [filter]
    if (!filters.length) return { dict, data: packed }
    if (filters.length > 1 || (filters[0] !== '/FlateDecode' && filters[0] !== '/Fl') || (!limit && this.inflated >= MAX_INFLATED)) return unread()
    const out = await this.inflate(packed, limit ?? Math.min(MAX_STREAM, MAX_INFLATED - this.inflated)).catch(() => null)
    if (!out) return unread()
    if (!limit) this.inflated += out.length
    let parms = await this.get(dict.get('DecodeParms'))
    if (Array.isArray(parms)) parms = await this.get(parms[0])
    if (!isDict(parms)) return { dict, data: out }
    const predictor = parms.get('Predictor')
    if (predictor === undefined || predictor === 1) return { dict, data: out }
    const number = (key: string, other: number) => {
      const v = (parms as Dict).get(key)
      return typeof v === 'number' && v > 0 ? v : other
    }
    const pixel = number('Colors', 1) * number('BitsPerComponent', 8)
    if (typeof predictor !== 'number' || (predictor < 10 && number('BitsPerComponent', 8) !== 8)) return unread()
    return { dict, data: unpredict(out, Math.ceil((pixel * number('Columns', 1)) / 8), Math.max(1, pixel >> 3), predictor >= 10) }
  }

  /** A stream's data, from a reference to it, unless it's more than `limit`. */
  async stream(v: Value | undefined, limit?: number): Promise<Uint8Array | null> {
    if (!isRef(v)) return null
    const entry = await this.entry(v.r)
    return entry && 'at' in entry ? ((await this.streamAt(entry.at, this.encrypted, limit))?.data ?? null) : null
  }

  /** Where the file has the data of stream `num`, if it's `data`, or -1. Encrypted data is different each time it's written, so what it holds is compared. */
  async sameStream(num: number, gen: number, data: Uint8Array): Promise<number> {
    const entry = this.entries.get(num)
    if (!entry || !('at' in entry) || !this.isObject(entry.at, num)) return -1
    const found = await this.rawStream(entry.at)
    if (!found || found.end - found.start !== data.length || found.gen !== gen) return -1
    const there = this.b.subarray(found.start, found.end)
    if (sameBytes(there, data)) return found.start
    const security = await this.security()
    const [a, b] = security ? [security.decryptStream(num, gen, there), security.decryptStream(num, gen, data)] : []
    return a && b && sameBytes(a, b) ? found.start : -1
  }

  private async entry(num: number): Promise<Entry | undefined> {
    const entry = this.entries.get(num)
    if (entry && 'at' in entry && !this.isObject(entry.at, num) && !this.scanned) {
      this.scan()
      return this.entries.get(num)
    }
    return entry
  }

  private isObject(at: number, num: number): boolean {
    const r = new Reader(this.b, at)
    if (r.int() !== num || r.int() < 0) return false
    r.skip()
    return startsWith(this.b, r.at, 'obj')
  }

  /** Finds each "N G obj" in the file, the last of a number winning, as a reader does with a damaged file. */
  private scan() {
    this.scanned = true
    const { b } = this
    for (let i = find(b, 'obj'); i >= 0; i = find(b, 'obj', i + 3)) {
      if (i < 4 || !WHITE[b[i - 1]] || (i + 3 < b.length && !WHITE[b[i + 3]] && !DELIM[b[i + 3]])) continue
      let j = i - 1
      while (j > 0 && WHITE[b[j]]) j--
      while (j > 0 && isDigit(b[j])) j--
      while (j > 0 && WHITE[b[j]]) j--
      while (j > 0 && isDigit(b[j])) j--
      const r = new Reader(b, j)
      const num = r.int()
      if (num >= 0 && r.int() >= 0) {
        const old = this.entries.get(num)
        if (old ? 'at' in old : this.entries.size < MAX_ENTRIES) this.entries.set(num, { at: j + (WHITE[b[j]] ? 1 : 0) })
      }
    }
  }

  /** What a value is, following references. `all`: every entry of the dictionary it leads to, as Reader.value. */
  async get(v: Value | undefined, all = false): Promise<Value | undefined> {
    for (let hops = 0; isRef(v) && hops < 8; hops++) {
      const key = v.r * 2 + (all ? 1 : 0)
      if (!this.cache.has(key)) {
        this.cache.set(key, undefined)
        this.cache.set(key, await this.read(v.r, all))
      }
      v = this.cache.get(key)
    }
    return v
  }

  private async read(num: number, all: boolean): Promise<Value | undefined> {
    if (++this.reads > MAX_OBJECTS) return undefined
    const entry = await this.entry(num)
    if (!entry) return undefined
    if ('at' in entry) {
      const r = new Reader(this.b, entry.at, this.keep)
      r.int()
      r.int()
      r.skip()
      r.at += 3
      return r.value(0, all)
    }
    const packed = await this.objectStream(entry.stream)
    const at = packed?.offsets[entry.index]
    return packed && at !== undefined ? new Reader(packed.data, at, this.keep).value(0, all) : undefined
  }

  private async objectStream(num: number) {
    if (!this.streams.has(num)) {
      this.streams.set(num, null)
      this.streams.set(num, await this.readObjectStream(num))
    }
    return this.streams.get(num)
  }

  private async readObjectStream(num: number) {
    const entry = await this.entry(num)
    const found = entry && 'at' in entry ? await this.streamAt(entry.at) : null
    const n = found?.dict.get('N')
    const first = found?.dict.get('First')
    if (!found || typeof n !== 'number' || typeof first !== 'number') return null
    const head = new Reader(found.data, 0)
    const offsets: number[] = []
    for (let i = 0; i < n && i < MAX_OBJECTS; i++) {
      head.int()
      const offset = head.int()
      if (offset < 0) break
      offsets.push(first + offset)
    }
    return { data: found.data, offsets }
  }
}

/**
 * Undoes a PNG predictor, as cross-reference streams use, or the TIFF one: `width` bytes a row, each
 * less the one `pixel` before it. A PNG row starts with a byte that says how it was made. The last
 * row can be short.
 */
function unpredict(data: Uint8Array, width: number, pixel: number, png: boolean): Uint8Array {
  const step = width + (png ? 1 : 0)
  const rows = Math.ceil(data.length / step)
  const out = new Uint8Array(png ? data.length - rows : data.length)
  for (let y = 0; y < rows; y++) {
    const kind = png ? data[y * step] : 1
    const from = y * step + (png ? 1 : 0)
    const row = y * width
    const n = Math.min(width, data.length - from)
    for (let x = 0; x < n; x++) {
      const v = data[from + x]
      const left = x >= pixel ? out[row + x - pixel] : 0
      const up = y ? out[row - width + x] : 0
      const corner = x >= pixel && y ? out[row - width + x - pixel] : 0
      let p = v
      if (kind === 1) p = v + left
      else if (kind === 2) p = v + up
      else if (kind === 3) p = v + ((left + up) >> 1)
      else if (kind === 4) {
        const e = left + up - corner
        const [a, b, c] = [Math.abs(e - left), Math.abs(e - up), Math.abs(e - corner)]
        p = v + (a <= b && a <= c ? left : b <= c ? up : corner)
      }
      out[row + x] = p & 255
    }
  }
  return out
}

/** A ligature said to be its last letter: what it is, and how wide it is in the font's size. */
export interface CutLigature {
  text: string
  width: number
}

export interface FontScan {
  /** The fonts from outside the file that PDFium draws its text with, a glyph for each letter. */
  wants: FontWant[]
  /** Whether a font that isn't in the file has letters in other scripts, such as Arabic (otherScripts.ts). */
  others: boolean
  /** Names (fontKey) of fonts that aren't in the file and don't say what their codes stand for, so nobody can tell what they show. */
  unknown: Set<string>
  /** The letters of ligatures PDFium can't name (`f_f_i`), by their code, for each font (`fontKey`) that has some. */
  ligatures: Map<string, Map<number, string>>
  /** Ligatures whose ToUnicode says only their last letter, as Ghostscript writes some: by that letter, in each font (`fontKey`). */
  cutLigatures: Map<string, Map<string, CutLigature[]>>
  /** Whether some of the file couldn't be read, so there may be more. */
  unread: boolean
  /** How to encrypt what's added to the file: undefined when it isn't encrypted, null when this doesn't know. */
  security(): Promise<Security | null | undefined>
}

/** What a file is taken for when it can't be read at all. */
export const unreadable = (b: Uint8Array): FontScan => ({ wants: [], others: false, unknown: new Set(), ligatures: new Map(), cutLigatures: new Map(), unread: true, security: async () => (find(b, '/Encrypt') >= 0 ? null : undefined) })

/**
 * Reads the fonts a PDF's pages and form use, and returns what those that aren't in the file need, for
 * letters PDFium's own fonts don't have. `inflate` decompresses a FlateDecode stream. `onWant` hears
 * of each font a page needs as soon as it's found.
 */
export async function scanFonts(b: Uint8Array, inflate: Inflate, password = '', onWant?: (want: FontWant) => void): Promise<FontScan> {
  const pdf = new Pdf(b, inflate, password)
  if (!(await pdf.load()) && !pdf.repair()) return unreadable(b)
  pdf.unread = false
  const root = await pdf.get(pdf.trailer.get('Root'))
  if (!isDict(root)) return unreadable(b)
  let others = false
  let unknown = new Set<string>()
  const ligatures: FontScan['ligatures'] = new Map()
  const cutLigatures: FontScan['cutLigatures'] = new Map()
  const wants = new Map<string, FontWant>()
  let onPages = true
  const want = (charset: number, face?: string) => {
    const key = `${charset} ${face ?? ''}`
    if (wants.has(key)) return
    const found = face ? { charset, face } : { charset }
    wants.set(key, found)
    if (onPages) onWant?.(found)
  }

  const seen = new Set<number>()
  /** True the first time a reference is seen; a direct value is never seen before. */
  const first = (v: Value | undefined) => !isRef(v) || (!seen.has(v.r) && !!seen.add(v.r))

  /** What a font's /Differences names at each code: its letters, or '' for a name that says none, and how many parts it has. */
  const namesIn = (differences: Value[]) => {
    const names: [code: number, text: string, parts: number][] = []
    let code = 0
    for (const v of differences) {
      if (typeof v === 'number') code = v
      else if (typeof v === 'string') {
        const parts = v.slice(1).split('.')[0].split('_').map(letterOf)
        if (v !== '/.notdef') names.push([code, parts.every(Boolean) ? parts.join('').normalize('NFKC') : '', parts.length])
        code++
      }
    }
    return names
  }
  /** Notes the ligatures in a font's /Differences, and the other names PDFium may not know. */
  const joined = (key: string, differences: Value[], mapped: boolean) => {
    const letters = ligatures.get(key) ?? new Map<number, string>()
    for (const [code, text, parts] of namesIn(differences)) {
      // Subsets of one font share its name. Where they don't agree, nobody can tell which a letter is in.
      // (One with a ToUnicode can still leave its ligatures out of it, but knows its other names.)
      if (text ? parts > 1 : !mapped) letters.set(code, (letters.get(code) ?? text) === text ? text : '')
    }
    if (letters.size) ligatures.set(key, letters)
  }

  /** Notes those of a font's ligatures that its ToUnicode gives one letter. */
  const cut = async (key: string, dict: Dict, differences: Value[]) => {
    // (This font's own: another subset can have something else at the same code.)
    const named = new Map(namesIn(differences).flatMap(([code, text, parts]) => (text && parts > 1 ? [[code, text] as const] : [])))
    const widths = named.size && (await pdf.get(dict.get('Widths')))
    const first = await pdf.get(dict.get('FirstChar'))
    const cmap = Array.isArray(widths) && typeof first === 'number' ? await pdf.stream(dict.get('ToUnicode')) : undefined
    if (!cmap || !Array.isArray(widths) || typeof first !== 'number') return
    const letters = new Map<number, string>()
    const text = latin1(cmap, 0, Math.min(cmap.length, 64 * 1024))
    for (const block of text.matchAll(/beginbf(char|range)([^]*?)endbf\1/g)) {
      const entry = block[1] === 'char' ? /<(\w+)>()\s*<(\w+)>/g : /<(\w+)>\s*<(\w+)>\s*<(\w+)>/g
      for (const [, from, to, hex] of block[2].matchAll(entry)) {
        const [a, b, letter] = [parseInt(from, 16), parseInt(to || from, 16), parseInt(hex, 16)]
        if (hex.length === 4) for (let code = a; code <= b && code < 256; code++) letters.set(code, String.fromCharCode(letter + code - a))
      }
    }
    const width = (code: number) => {
      const w = widths[code - (first as number)]
      return typeof w === 'number' ? w / 1000 : 0
    }
    const found = cutLigatures.get(key) ?? new Map<string, CutLigature[]>()
    for (const [code, text] of named) {
      const last = letters.get(code)
      if (text.length < 2 || last !== text.slice(-1)) continue
      const usual = [...letters].find(([other, letter]) => letter === last && !named.get(other))
      const letter = usual ? width(usual[0]) : 0
      if (width(code) > letter + 0.08) found.set(last, [...(found.get(last) ?? []), { text, width: width(code) }])
    }
    if (found.size) cutLigatures.set(key, found)
  }

  const font = async (dict: Dict, num: number) => {
    const subtype = dict.get('Subtype')
    const base = await pdf.get(dict.get('BaseFont'))
    const name = typeof base === 'string' ? base.slice(1).replace(/^[A-Z]{6}\+/, '') : ''
    if (subtype === '/Type0') {
      const kids = await pdf.get(dict.get('DescendantFonts'))
      const kid = Array.isArray(kids) ? kids[0] : undefined
      const cid = await pdf.get(kid)
      if (!isDict(cid) || (await embedded(pdf, cid))) return
      const encoding = await pdf.get(dict.get('Encoding'))
      const about = cid.get('CIDSystemInfo')
      const info = await pdf.get(about)
      const ordering = isDict(info) ? await pdf.string(await pdf.get(info.get('Ordering')), isRef(about) ? about.r : isRef(kid) ? kid.r : num) : ''
      const charset = cmapCharset(typeof encoding === 'string' ? encoding : '') ?? orderingCharset(ordering)
      if (charset !== undefined) return want(charset)
      // An identity encoding: what its text is, its ToUnicode says.
      const cmap = await pdf.stream(dict.get('ToUnicode'))
      if (!cmap) {
        // PDFium calls it by the name of the font under it, which can differ: Foo-Identity-H and Foo.
        const under = await pdf.get(cid.get('BaseFont'))
        unknown.add(fontKey(typeof under === 'string' ? under.slice(1) : name))
        unknown.add(fontKey(name))
      }
      const letters = cmap ? unicodeOf(cmap) : ''
      if (hasOtherScripts(letters)) others = true
      else if (EAST_ASIAN.test(letters)) want(eastAsianScript(letters, name), name)
      else if (WESTERN_EXTRA.test(letters)) want(WESTERN, name)
      return
    }
    if (subtype !== '/Type1' && subtype !== '/TrueType' && subtype !== '/MMType1') return
    const inFile = await embedded(pdf, dict)
    if (/^(Symbol|ZapfDingbats|Wingdings|Webdings)/i.test(name)) return
    const encoding = await pdf.get(dict.get('Encoding'))
    const differences = isDict(encoding) ? await pdf.get(encoding.get('Differences')) : undefined
    if (!Array.isArray(differences)) return
    if (typeof base === 'string') {
      joined(fontKey(base.slice(1)), differences, dict.has('ToUnicode'))
      if (dict.has('ToUnicode')) await cut(fontKey(base.slice(1)), dict, differences)
    }
    if (inFile) return
    // A font that isn't in the file draws what its encoding names, and PDFium's fonts have the Western European letters.
    const glyphs = differences.filter((n) => typeof n === 'string').map((n) => n.slice(1))
    if (hasOtherScripts(glyphs.map(letterOf).join(''))) others = true
    else if (glyphs.some(needsFont)) want(WESTERN, name)
  }

  const resources = async (v: Value | undefined, depth: number) => {
    if (!first(v)) return
    const res = await pdf.get(v)
    if (!isDict(res)) return
    const fonts = await pdf.get(res.get('Font'), true)
    if (isDict(fonts)) {
      for (const f of fonts.values()) {
        if (!first(f)) continue
        const dict = await pdf.get(f)
        if (isDict(dict)) await font(dict, isRef(f) ? f.r : 0)
      }
    }
    // Forms drawn on the page have resources of their own.
    const objects = depth < MAX_DEPTH ? await pdf.get(res.get('XObject'), true) : undefined
    if (!isDict(objects)) return
    for (const x of objects.values()) {
      if (!isRef(x) || !first(x)) continue
      const dict = await pdf.get(x)
      if (isDict(dict) && dict.get('Subtype') === '/Form') await resources(dict.get('Resources'), depth + 1)
    }
  }

  /** The normal drawing of an annotation: a form, or one for each state of a button. */
  const drawing = async (v: Value) => {
    const annot = await pdf.get(v)
    const ap = isDict(annot) ? await pdf.get(annot.get('AP')) : undefined
    const normal = isDict(ap) ? ap.get('N') : undefined
    if (!first(normal)) return
    const form = await pdf.get(normal)
    if (isDict(form)) for (const f of form.has('Resources') || form.has('Length') ? [form] : form.values()) {
      const one = await pdf.get(f)
      if (isDict(one)) await resources(one.get('Resources'), 1)
    }
  }

  /** Whether an answer in the form has letters PDFium's fonts don't: they decide whether its shared fonts are used. */
  const answersNeedFonts = async (form: Dict) => {
    const todo: Value[] = [form.get('Fields') ?? null]
    const read = new Set<number>()
    for (let n = 0; todo.length && n < MAX_OBJECTS; n++) {
      const v = todo.pop()!
      if (isRef(v) && read.has(v.r)) continue
      if (isRef(v)) read.add(v.r)
      const field = await pdf.get(v)
      if (Array.isArray(field)) todo.push(...field)
      if (!isDict(field)) continue
      todo.push(field.get('Kids') ?? null)
      const answer = await pdf.string(await pdf.get(field.get('V')), isRef(v) ? v.r : 0)
      // UTF-16, with a letter outside Latin-1. An answer in other bytes has only those.
      if (answer.startsWith('\xfe\xff') && /^(?:..)*[^\0]./s.test(answer.slice(2))) return true
    }
    return false
  }

  // Each page, with the resources it inherits.
  const stack: [Value | undefined, Value | undefined][] = [[root.get('Pages'), undefined]]
  let read = false
  let left = MAX_ANNOTS
  for (let pages = 0; stack.length && pages < MAX_PAGES; pages++) {
    const [ref, inherited] = stack.pop()!
    if (!first(ref)) continue
    const node = await pdf.get(ref)
    if (!isDict(node)) continue
    const res = node.get('Resources') ?? inherited
    const kids = await pdf.get(node.get('Kids'))
    if (Array.isArray(kids)) for (let i = kids.length - 1; i >= 0; i--) stack.push([kids[i], res])
    else {
      read = true
      await resources(res, 0)
      // Notes and form fields have drawings of their own.
      const annots = await pdf.get(node.get('Annots'))
      if (Array.isArray(annots)) for (const annot of annots.slice(0, Math.max(0, left))) await drawing(annot)
      left -= Array.isArray(annots) ? annots.length : 0
    }
  }
  // The fonts a form's answers are drawn in. Many list East Asian ones that nothing uses.
  onPages = false
  const form = await pdf.get(root.get('AcroForm'))
  if (isDict(form)) {
    const before = { wants: new Map(wants), others, unknown: new Set(unknown) }
    await resources(form.get('DR'), 0)
    if ((wants.size > before.wants.size || others !== before.others || unknown.size > before.unknown.size) && !(await answersNeedFonts(form))) {
      wants.clear()
      for (const [key, w] of before.wants) wants.set(key, w)
      ;({ others, unknown } = before)
    }
  }
  for (const [key, letters] of ligatures) if (![...letters.values()].some(Boolean)) ligatures.delete(key)
  // Without a page, what PDFium makes of the file is something else.
  return { wants: [...wants.values()], others, unknown, ligatures, cutLigatures, unread: pdf.unread || !read, security: () => pdf.security() }
}

async function embedded(pdf: Pdf, font: Dict): Promise<boolean> {
  const descriptor = await pdf.get(font.get('FontDescriptor'))
  return isDict(descriptor) && ['FontFile', 'FontFile2', 'FontFile3'].some((k) => descriptor.has(k))
}

/** PDFium's number for the script (FontCharset) of a predefined CMap, from its name. */
function cmapCharset(name: string): number | undefined {
  if (/^\/(Uni)?(GB|GBK|GBpc|GBT)/.test(name)) return 134
  if (/^\/(Uni)?(CNS|B5|ETen|ETHK|HKscs|HKdla|HKdlb|HKgccs|HKm)/.test(name)) return 136
  if (/^\/(Uni)?(KSC|KS)/.test(name)) return 129
  if (/^\/(Uni)?(JIS|90m|90p|83pv|Add-|EUC-|Ext-|Hankaku|Hiragana|Katakana|Roman|WP-Symbol|NWP-|RKSJ)|^\/[HV]$/.test(name)) return 128
  return undefined
}

function orderingCharset(ordering: string): number | undefined {
  return ({ Japan1: 128, Japan2: 128, GB1: 134, CNS1: 136, Korea1: 129 } as Record<string, number>)[ordering]
}

/** Some of the letters a ToUnicode CMap maps to. */
function unicodeOf(cmap: Uint8Array): string {
  const text = latin1(cmap, 0, Math.min(cmap.length, 256 * 1024))
  let out = ''
  const add = (hex: string) => {
    for (let i = 0; i + 4 <= hex.length && out.length < MAX_LETTERS; i += 4) {
      const unit = parseInt(hex.slice(i, i + 4), 16)
      if (unit >= 0xd800 && unit < 0xdc00 && i + 8 <= hex.length) {
        out += String.fromCharCode(unit, parseInt(hex.slice(i + 4, i + 8), 16))
        i += 4
      } else if (unit > 0xff) out += String.fromCharCode(unit)
    }
  }
  for (const block of text.matchAll(/beginbf(char|range)([^]*?)endbf\1/g)) {
    // Each entry ends in the letters it maps to: <hex>, or [<hex> ...] for a range, after one code, or two for a range.
    const entry = block[1] === 'char' ? /<[0-9a-f\s]*>\s*(<[0-9a-f\s]*>)/gi : /<[0-9a-f\s]*>\s*<[0-9a-f\s]*>\s*(<[0-9a-f\s]*>|\[[^\]]*\])/gi
    for (const m of block[2].matchAll(entry)) {
      for (const hex of m[1].matchAll(/<([0-9a-f\s]*)>/gi)) add(hex[1].replace(/\s/g, ''))
      if (out.length >= MAX_LETTERS) return out
    }
  }
  return out
}

const EAST_ASIAN = /[\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Han}]/u
/** Letters of other scripts than those two, such as Arabic, Thai or Hindi. */
const OTHER_SCRIPTS = /(?![\p{Script=Latin}\p{Script=Greek}\p{Script=Cyrillic}\p{Script=Hebrew}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Han}\p{Script=Common}\p{Script=Inherited}])[\p{L}\p{M}\p{N}]/u
/** Whether a text has any. They all come after Cyrillic, and the pattern takes a while to compile, so most files never do. */
export const hasOtherScripts = (text: string) => /[^\0-\u052f]/.test(text) && OTHER_SCRIPTS.test(text)
/** Latin beyond Western Europe, Greek, Cyrillic and Hebrew: what the bundled font adds to PDFium's. */
const WESTERN_EXTRA = /[\u0100-\u024f\u0370-\u03ff\u0400-\u052f\u0590-\u05ff]/u

/** The script of East Asian text: by its letters, or for Chinese characters alone, by its font's name or the person's language. */
export function eastAsianScript(letters: string, font: string): number {
  if (/[\p{Script=Hiragana}\p{Script=Katakana}]/u.test(letters)) return 128
  if (/\p{Script=Hangul}/u.test(letters)) return 129
  if (/gothic|mincho|meiryo|heisei|ryumin|koz(min|go)|hiragino|ipa|japan/i.test(font)) return 128
  if (/batang|gulim|dotum|malgun|myeongjo|korea/i.test(font)) return 129
  if (/mingliu|jhenghei|dfkai|big5|msung|mhei|heiti ?tc|songti ?tc/i.test(font)) return 136
  if (/simsun|simhei|yahei|dengxian|fangsong|kaiti|stsong|stheiti|gb2312|heiti ?sc|songti ?sc/i.test(font)) return 134
  const language = (typeof navigator === 'undefined' ? '' : navigator.language).toLowerCase()
  if (language.startsWith('ja')) return 128
  if (language.startsWith('ko')) return 129
  return /^zh-(tw|hk|mo|hant)/.test(language) ? 136 : 134
}

const GREEK = 'Alpha Beta Gamma Delta Epsilon Zeta Eta Theta Iota Kappa Lambda Mu Nu Xi Omicron Pi Rho Sigma Tau Upsilon Phi Chi Psi Omega'.split(' ')
// Not mu: it's also the micro sign, which PDFium's fonts have.
const GREEK_NAMES = new Set([...GREEK, ...GREEK.map((n) => n.toLowerCase()).filter((n) => n !== 'mu'), 'sigma1', 'theta1', 'phi1', 'omega1', 'Upsilon1'])
/** Accented letters of Western Europe, which PDFium's fonts have. */
const WESTERN_NAMES = new Set(
  'Aacute Acircumflex Adieresis Agrave Aring Atilde Ccedilla Eacute Ecircumflex Edieresis Egrave Iacute Icircumflex Idieresis Igrave Ntilde Oacute Ocircumflex Odieresis Ograve Otilde Scaron Uacute Ucircumflex Udieresis Ugrave Yacute Ydieresis Zcaron'
    .split(' ')
    .flatMap((n) => [n, n.toLowerCase()]),
)
/** Latin letters beyond those, such as Č and Ő. Ł and ı are in PDFium's fonts. */
const LATIN_EXTRA =
  /^[A-Za-z](acute|caron|breve|macron|ogonek|dotaccent|commaaccent|cedilla|hungarumlaut|ring|croat|circumflex|tilde|dieresis|grave|dot|stroke)$|^(Eng|eng|kgreenlandic|napostrophe|IJ|ij|Ldot|ldot|longs|Hbar|hbar|Tbar|tbar|Dcroat|dcroat)$/

/** Whether a glyph name, as in an encoding's /Differences, is a letter PDFium's own fonts don't have. */
function needsFont(glyph: string): boolean {
  if (WESTERN_NAMES.has(glyph)) return false
  if (GREEK_NAMES.has(glyph) || /tonos$/.test(glyph) || LATIN_EXTRA.test(glyph)) return true
  // afii10017 to afii10110 are Cyrillic, afii57664 to afii57690 Hebrew.
  const afii = /^afii(\d+)$/.exec(glyph)
  if (afii) return (+afii[1] >= 10017 && +afii[1] <= 10110) || (+afii[1] >= 57664 && +afii[1] <= 57690)
  const uni = /^uni([0-9A-F]{4})$|^u([0-9A-F]{4,6})$/.exec(glyph)
  return !!uni && WESTERN_EXTRA.test(String.fromCodePoint(parseInt(uni[1] ?? uni[2], 16)))
}
