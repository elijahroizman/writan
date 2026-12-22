// PDFium writes XMP metadata streams its own way: it drops the /Filter of a compressed one but
// leaves its bytes compressed, and it writes the ones in an encrypted file without encryption.
// Either way no reader understands them, and the second leaves them readable without the password.
//
// - In a file without encryption, restoreFilter gives the document's metadata its /Filter back
//   after a save, when its bytes prove to be compressed.
// - Encryption takes PDFium, which knows metadata by its /Type. So hideMetadata gives it another
//   one before PDFium opens an encrypted file, PDFium writes it like any other stream, and
//   showMetadata gives the type back after a save.
//
// Objects are only ever found through the file's cross-reference table. What can't be read that
// way (a damaged file, say) is left as PDFium has it.

import { entries, get, readDict, refOf, scanDict, type Dict, type Text } from './relink.ts'

const TYPE = '/Metadata'
/** Stands in for TYPE. As long, so nothing in the file moves. */
const HIDDEN = '/WritanMD'
const FILTER = '/Filter/FlateDecode'

const ascii = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0))
const latin1 = (b: Uint8Array) => {
  let s = ''
  for (let i = 0; i < b.length; i += 8192) s += String.fromCharCode(...b.subarray(i, i + 8192))
  return s
}
const isSpace = (c: number) => c === 0 || c === 9 || c === 10 || c === 12 || c === 13 || c === 32
const skipSpace = (b: Uint8Array, i: number) => {
  while (isSpace(b[i])) i++
  return i
}
const startsWith = (b: Uint8Array, at: number, s: string) => {
  for (let i = 0; i < s.length; i++) if (b[at + i] !== s.charCodeAt(i)) return false
  return true
}
const numberOf = (d: Text, key: string) => {
  const v = get(d, key)?.mask.trim() ?? ''
  return /^\d+$/.test(v) ? Number(v) : undefined
}

async function inflate(data: Uint8Array<ArrayBuffer>): Promise<Uint8Array | null> {
  try {
    return new Uint8Array(await new Response(new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate'))).arrayBuffer())
  } catch {
    return null
  }
}

/** A stream object's bytes as they're in the file, when its own /Length fits them. */
function streamData(b: Uint8Array, d: Dict): Uint8Array<ArrayBuffer> | null {
  const length = numberOf(d, 'Length')
  if (!d.stream || length === undefined) return null
  let at = skipSpace(b, d.end) + 'stream'.length
  if (b[at] === 13) at++
  if (b[at] === 10) at++
  return startsWith(b, skipSpace(b, at + length), 'endstream') ? b.slice(at, at + length) : null
}

/** The file's cross-reference table: where each object is (-1 when it's inside another, or gone), and the newest trailer. */
interface Table {
  trailer: Text
  at: Map<number, number>
}

type Row = [num: number, at: number]

/** The table or stream at `at`: its trailer, and its rows once they're asked for. Null when it isn't one. */
function section(b: Uint8Array, at: number): { trailer: Text; rows(): Promise<Row[] | null> } | null {
  let i = skipSpace(b, at)
  if (!startsWith(b, i, 'xref')) {
    const d = objectAt(b, at)
    return d?.stream && get(d, 'Type')?.mask === '/XRef' ? { trailer: d, rows: () => streamRows(b, d) } : null
  }
  i += 4
  const int = () => {
    i = skipSpace(b, i)
    let n = -1
    for (; b[i] >= 0x30 && b[i] <= 0x39; i++) n = Math.max(n, 0) * 10 + b[i] - 0x30
    return n
  }
  const rows: Row[] = []
  for (let first = int(); first >= 0; first = int()) {
    const count = int()
    for (let k = 0; k < count; k++) {
      const offset = int()
      const gen = int()
      i = skipSpace(b, i)
      const type = b[i++]
      if (offset < 0 || gen < 0 || (type !== 0x6e && type !== 0x66)) return null
      rows.push([first + k, type === 0x6e ? offset : -1])
    }
  }
  if (!startsWith(b, i, 'trailer')) return null
  i = skipSpace(b, i + 7)
  const trailer = startsWith(b, i, '<<') ? scanDict(b, i, b.length) : null
  return trailer && { trailer, rows: async () => rows }
}

/** The rows of a cross-reference stream. */
async function streamRows(b: Uint8Array, d: Dict): Promise<Row[] | null> {
  const ints = (key: string) => (/^\[[\d\s]*\]$/.test(get(d, key)?.mask ?? '') ? get(d, key)!.mask.match(/\d+/g)?.map(Number) : undefined)
  const w = ints('W')
  const size = numberOf(d, 'Size')
  const data = streamData(b, d)
  if (w?.length !== 3 || size === undefined || !data) return null
  const filter = get(d, 'Filter')?.mask.replace(/[[\]\s]/g, '')
  let table = filter === undefined ? data : filter === '/FlateDecode' ? await inflate(data) : null
  if (!table) return null
  const parms = get(d, 'DecodeParms')
  const width = w[0] + w[1] + w[2]
  if (parms && filter) {
    const inner = parms.mask.replace(/^\[\s*|\s*\]$/g, '')
    const p = { text: inner, mask: inner }
    if (!inner.startsWith('<<')) return null
    const predictor = numberOf(p, 'Predictor') ?? 1
    if (predictor >= 10) table = (numberOf(p, 'Columns') ?? 1) === width ? unpredict(table, width) : null
    else if (predictor !== 1) return null
  }
  const index = ints('Index') ?? [0, size]
  if (!table || index.length % 2) return null
  const rows: Row[] = []
  let at = 0
  const field = (bytes: number, missing: number) => {
    let n = bytes ? 0 : missing
    for (let k = 0; k < bytes; k++) n = n * 256 + table[at++]
    return n
  }
  for (let k = 0; k < index.length; k += 2) {
    if (at + index[k + 1] * width > table.length) return null
    for (let n = 0; n < index[k + 1]; n++) {
      const type = field(w[0], 1)
      const offset = field(w[1], 0)
      field(w[2], 0)
      rows.push([index[k] + n, type === 1 ? offset : -1])
    }
  }
  return rows
}

/** Undo PNG's row predictors, for one byte a pixel, as cross-reference streams use them. */
function unpredict(data: Uint8Array, width: number): Uint8Array | null {
  const count = data.length / (width + 1)
  if (!Number.isInteger(count)) return null
  const out = new Uint8Array(count * width)
  for (let r = 0; r < count; r++) {
    const type = data[r * (width + 1)]
    if (type > 4) return null
    for (let x = 0; x < width; x++) {
      const at = r * width + x
      const left = x ? out[at - 1] : 0
      const up = r ? out[at - width] : 0
      const corner = x && r ? out[at - width - 1] : 0
      const guess = left + up - corner
      const [dl, du, dc] = [Math.abs(guess - left), Math.abs(guess - up), Math.abs(guess - corner)]
      const paeth = dl <= du && dl <= dc ? left : du <= dc ? up : corner
      out[at] = data[r * (width + 1) + 1 + x] + [0, left, up, (left + up) >> 1, paeth][type]
    }
  }
  return out
}

/** Where the newest cross-reference section is, or -1. */
function newest(b: Uint8Array): number {
  const at = /startxref\s+(\d+)\s+%%EOF\s*$/.exec(latin1(b.subarray(Math.max(0, b.length - 1024))))?.[1]
  return at === undefined ? -1 : Number(at)
}

/** The whole table, newest rows first, or null when any of it can't be read. */
async function readTable(b: Uint8Array): Promise<Table | null> {
  const at = new Map<number, number>()
  let trailer: Text | undefined
  const seen = new Set<number>()
  const next = [newest(b)]
  while (next.length) {
    const from = next.shift()!
    if (seen.has(from)) continue
    seen.add(from)
    const s = from >= 0 && from < b.length ? section(b, from) : null
    const rows = await s?.rows()
    if (!s || !rows) return null
    trailer ??= s.trailer
    for (const [num, offset] of rows) if (!at.has(num)) at.set(num, offset)
    // A table's own stream comes before the older sections.
    for (const key of ['XRefStm', 'Prev']) {
      if (!get(s.trailer, key)) continue
      const n = numberOf(s.trailer, key)
      if (n === undefined) return null
      next.push(n)
    }
  }
  return trailer ? { trailer, at } : null
}

/** The dictionary of the object that starts at `at` (object `num`, when it's given), or null. */
function objectAt(b: Uint8Array, at: number, num?: number): Dict | null {
  const head = /^\s*(\d+)\s+\d+\s+obj(?![a-z])/.exec(latin1(b.subarray(at, at + 40)))
  return head && (num === undefined || Number(head[1]) === num) ? readDict(b, at, b.length) : null
}

const object = (b: Uint8Array, t: Table, num: number) => ((t.at.get(num) ?? -1) > 0 ? objectAt(b, t.at.get(num)!, num) : null)

/** Whether the file says it's encrypted, from its newest trailer alone. */
function isEncrypted(b: Uint8Array): boolean {
  const at = newest(b)
  const s = at >= 0 && at < b.length ? section(b, at) : null
  return !!s && !!get(s.trailer, 'Encrypt')
}

/** Whether an encrypted file's metadata is encrypted too, or null when that can't be told. */
function metadataEncrypted(b: Uint8Array, t: Table): boolean | null {
  const v = get(t.trailer, 'Encrypt')
  const e = v?.mask.startsWith('<<') ? v : refOf(v) ? object(b, t, refOf(v)) : null
  const version = e && numberOf(e, 'V')
  if (!e || !version || get(e, 'Filter')?.mask !== '/Standard') return null
  if (version < 4) return true
  const exempt = get(e, 'EncryptMetadata')?.mask.trim()
  if (exempt === 'false') return false
  if (exempt !== undefined && exempt !== 'true') return null
  // The streams' own filter has to be one that encrypts.
  const filters = get(e, 'CF')
  const name = get(e, 'StmF')?.mask
  const used = filters?.mask.startsWith('<<') && name ? get(filters, name.slice(1)) : undefined
  return used?.mask.startsWith('<<') && /^\/(V2|AESV2|AESV3)$/.test(get(used, 'CFM')?.mask ?? '') ? true : null
}

/** Set the /Type of each metadata stream in the file that has `from`, and return whether there was any. */
function retype(b: Uint8Array, t: Table, from: string, to: string): boolean {
  const starts = [...t.at].filter(([, at]) => at > 0).sort((x, y) => x[1] - y[1])
  let found = false
  // Look for the name first, then make sure it's the type of an object in the table.
  for (let i = b.indexOf(from.charCodeAt(1)); i > 0; i = b.indexOf(from.charCodeAt(1), i + 1)) {
    if (!startsWith(b, i - 1, from)) continue
    let lo = 0
    for (let hi = starts.length; lo < hi; ) {
      const mid = (lo + hi) >> 1
      if (starts[mid][1] < i) lo = mid + 1
      else hi = mid
    }
    const [num, at] = starts[lo - 1] ?? []
    const d = at === undefined ? null : objectAt(b, at, num)
    const type = d && entries(d).get('Type')
    if (!d?.stream || !type || d.start + type[1] !== i - 1 || get(d, 'Type')!.mask !== from) continue
    if (get(d, 'Subtype')?.mask !== '/XML' || /\/Crypt(?![A-Za-z])/.test(get(d, 'Filter')?.mask ?? '')) continue
    b.set(ascii(to), i - 1)
    found = true
  }
  return found
}

/** Hide an encrypted file's metadata from PDFium, in place, before it opens the file. Returns whether there was any. */
export async function hideMetadata(b: Uint8Array): Promise<boolean> {
  if (!isEncrypted(b)) return false
  const t = await readTable(b)
  return !!t && metadataEncrypted(b, t) === true && retype(b, t, TYPE, HIDDEN)
}

/** Undo hideMetadata in a file PDFium saved, in place. */
export async function showMetadata(b: Uint8Array): Promise<void> {
  const t = await readTable(b)
  if (t) retype(b, t, HIDDEN, TYPE)
}

/** In a file PDFium saved without encryption, say that the document's metadata is compressed, when it is. */
export async function restoreFilter(buffer: ArrayBuffer): Promise<ArrayBuffer> {
  const b = new Uint8Array(buffer)
  const t = isEncrypted(b) ? null : await readTable(b)
  if (!t) return buffer
  const catalog = object(b, t, refOf(get(t.trailer, 'Root')))
  const d = catalog && object(b, t, refOf(get(catalog, 'Metadata')))
  if (!d || get(d, 'Type')?.mask !== TYPE || get(d, 'Subtype')?.mask !== '/XML' || get(d, 'Filter')) return buffer
  const data = streamData(b, d)
  // The checksum at the end of compressed data says it's really that, and whole.
  if (!data || !(await inflate(data))) return buffer

  // Everything after the dictionary moves along, and the table with it.
  const at = d.end - 2
  const xref = newest(b)
  const moved = (n: number) => (n > at ? n + FILTER.length : n)
  const text = latin1(b.subarray(xref))
  const rows = text.indexOf('trailer')
  const tail = ascii(
    text.slice(0, rows).replace(/\b(\d{10})(?= \d{5} n)/g, (n) => String(moved(Number(n))).padStart(10, '0')) +
      text.slice(rows).replace(/startxref(\s+)\d+(\s+%%EOF\s*)$/, (_, a: string, z: string) => `startxref${a}${moved(xref)}${z}`),
  )
  const length = moved(xref) + tail.length
  const grown = buffer as ArrayBuffer & { transfer?: (length: number) => ArrayBuffer }
  const out = new Uint8Array(grown.transfer?.(length) ?? new ArrayBuffer(length))
  if (!grown.transfer) out.set(b.subarray(0, xref))
  out.copyWithin(at + FILTER.length, at, xref)
  out.set(ascii(FILTER), at)
  out.set(tail, moved(xref))
  return out.buffer
}
