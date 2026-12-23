// PDFium writes every object on its own with a classic cross-reference table. A file that kept its
// small objects (form fields, fonts' dictionaries, the page tree) compressed together in object
// streams comes out up to twice as big: a tax form's thousands of fields take more room than its
// pages. packObjects puts them back into object streams, in a file PDFium saved from one that
// had them, so a save keeps it about as small as it was.

import { security, type Security } from './crypt.ts'
import { entries, get, mapStrings, parse, refOf, scanDict } from './relink.ts'

/** Objects per object stream, and its size: big enough to compress well and to take few streams to
 *  write, small enough to read one quickly. */
const PER_STREAM = 4000
const MAX_STREAM = 512 * 1024

const ascii = (s: string) => {
  const out = new Uint8Array(s.length)
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i)
  return out
}
const startsWith = (b: Uint8Array, at: number, s: string) => {
  for (let i = 0; i < s.length; i++) if (b[at + i] !== s.charCodeAt(i)) return false
  return true
}
const isSpace = (c: number) => c === 0x20 || c === 0x0a || c === 0x0d || c === 0x09 || c === 0x0c || c === 0x00

/**
 * Whether a file finds its objects through cross-reference streams, which come with object streams.
 * Only its end is read, and what the last table is: a cross-reference stream, or a classic table
 * that names one as well (a hybrid file). An offset that's off, as when something came before the
 * header, is tried from the header too; a table that's found neither way counts as classic.
 */
export function usesObjectStreams(b: Uint8Array): boolean {
  let tail = ''
  for (let i = Math.max(0, b.length - 1024); i < b.length; i++) tail += String.fromCharCode(b[i])
  const at = Number(/startxref\s+(\d+)\s+%%EOF\s*$/.exec(tail)?.[1] ?? /startxref\s+(\d+)/.exec(tail)?.[1])
  if (!(at >= 0)) return false
  let head = ''
  for (let i = 0; i < Math.min(b.length, 1024); i++) head += String.fromCharCode(b[i])
  const shift = Math.max(0, head.indexOf('%PDF-'))
  for (const from of new Set([at, at + shift])) {
    if (from >= b.length) continue
    let text = ''
    for (let k = from; k < Math.min(b.length, from + 1024); k++) text += String.fromCharCode(b[k])
    // A cross-reference stream: its whole dictionary, which Acrobat writes with a long /Index before /Type.
    const head = /^\s*\d+\s+\d+\s+obj\s*/.exec(text)
    if (head) {
      const d = scanDict(b, from + head[0].length, Math.min(b.length, from + head[0].length + (1 << 20)))
      if (d && get(d, 'Type')?.mask.trim() === '/XRef') return true
      continue
    }
    if (!/^\s*xref/.test(text)) continue
    let trailer = text
    for (let k = from + 1024; k < Math.min(b.length, from + (1 << 20)); k++) trailer += String.fromCharCode(b[k])
    const t = trailer.indexOf('trailer')
    return t >= 0 && /\/XRefStm/.test(trailer.slice(t, t + 4096))
  }
  return false
}

/** zlib data of `data`, written to the compressor in one piece and read back as it comes. */
async function deflate(data: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> {
  const stream = new CompressionStream('deflate')
  const writer = stream.writable.getWriter()
  void writer.write(data).then(() => writer.close()).catch(() => {})
  const reader = stream.readable.getReader()
  const parts: Uint8Array[] = []
  let length = 0
  for (let part = await reader.read(); !part.done; part = await reader.read()) {
    parts.push(part.value)
    length += part.value.length
  }
  if (parts.length === 1) return parts[0] as Uint8Array<ArrayBuffer>
  const out = new Uint8Array(length)
  let at = 0
  for (const part of parts) {
    out.set(part, at)
    at += part.length
  }
  return out
}

/** How many decimal digits `n` has. */
const digits = (n: number) => (n < 10 ? 1 : Math.floor(Math.log10(n)) + 1)

/** `n` in decimal at `at`; returns where it ends. */
function writeNumber(b: Uint8Array, at: number, n: number): number {
  const end = at + digits(n)
  for (let i = end - 1; i >= at; i--) {
    b[i] = 0x30 + (n % 10)
    n = Math.floor(n / 10)
  }
  return end
}

/** How many bytes it takes to write `n`, at least one. */
const width = (n: number) => {
  let w = 1
  while (n >= 2 ** (8 * w)) w++
  return w
}

/**
 * Put the objects of a file PDFium saved that can be compressed together (not streams, not
 * encrypted) into object streams, with a cross-reference stream in place of its table. The buffer
 * is reused. A file with a signature, an encrypted one, and one this wouldn't make smaller come
 * back as they are.
 */
export async function packObjects(buffer: ArrayBuffer, password = '', parsed?: ReturnType<typeof parse>): Promise<ArrayBuffer> {
  const b = new Uint8Array(buffer)
  let p: ReturnType<typeof parse>
  try {
    // `parsed`: the same file, already read by the step before.
    p = parsed ?? parse(b)
  } catch {
    return buffer
  }
  // A signature covers bytes.
  if (signed(b)) return buffer
  // Strings in an object stream aren't encrypted one by one: the stream is, as a whole. So in an
  // encrypted file, each packed object's strings are decrypted, and each object stream encrypted.
  let sec: Security | null = null
  const encryptNum = refOf(get(p.trailer, 'Encrypt'))
  if (p.encrypted) {
    const dict = p.resolve(get(p.trailer, 'Encrypt'))
    sec = dict ? await security(p.trailer, dict, password).catch(() => null) : null
    if (!sec) return buffer
  }
  const kept: (typeof p.objects)[number][] = []
  const packed: { num: number; body: Uint8Array }[] = []
  for (const o of p.objects) {
    // "N G obj", read by its bytes.
    let from = o.start
    let num = 0
    while (from < o.end && b[from] >= 0x30 && b[from] <= 0x39) num = num * 10 + b[from++] - 0x30
    while (from < o.end && isSpace(b[from])) from++
    while (from < o.end && b[from] >= 0x30 && b[from] <= 0x39) from++
    while (from < o.end && isSpace(b[from])) from++
    if (num !== o.num || !startsWith(b, from, 'obj')) return buffer
    from += 3
    let end = o.end
    while (end > from && !startsWith(b, end - 6, 'endobj')) end--
    if (end <= from) return buffer
    let to = end - 6
    while (from < to && isSpace(b[from])) from++
    while (to > from && isSpace(b[to - 1])) to--
    // The encryption dictionary and a signature's (whose /Contents isn't encrypted) stay as they are.
    if (o.gen !== 0 || startsWith(b, to - 9, 'endstream') || (sec && (o.num === encryptNum || find(b, '/ByteRange', from, to)))) {
      kept.push(o)
      continue
    }
    let body: Uint8Array | null = b.subarray(from, to)
    if (sec) body = mapStrings(body, (data) => sec.decryptString(o.num, o.gen, data))
    if (!body) return buffer
    packed.push({ num: o.num, body })
  }
  if (packed.length < 2) return buffer

  // The object streams, each one's data copied out before anything in the buffer moves.
  let size = 0
  for (const o of p.objects) size = Math.max(size, o.num + 1)
  const groups: { nums: number[]; data: Promise<Uint8Array<ArrayBuffer>>; first: number }[] = []
  for (let k = 0; k < packed.length; ) {
    const group = []
    let bytes = 0
    while (k < packed.length && group.length < PER_STREAM && (bytes < MAX_STREAM || !group.length)) {
      bytes += packed[k].body.length + 1
      group.push(packed[k++])
    }
    // The pairs of object number and place, written as digits straight into the bytes.
    let offset = 0
    let headLength = 0
    const places = group.map((o) => {
      const at = offset
      offset += o.body.length + 1
      headLength += digits(o.num) + digits(at) + 2
      return at
    })
    const data = new Uint8Array(headLength + offset)
    let at = 0
    group.forEach((o, i) => {
      at = writeNumber(data, at, o.num)
      data[at++] = 0x20
      at = writeNumber(data, at, places[i])
      data[at++] = i === group.length - 1 ? 0x0a : 0x20
    })
    const head = { length: headLength }
    for (const o of group) {
      data.set(o.body, at)
      data[at + o.body.length] = 0x0a
      at += o.body.length + 1
    }
    groups.push({ nums: group.map((o) => o.num), data: deflate(data), first: head.length })
  }
  const streams = (await Promise.all(groups.map((g) => g.data))).map((data, i) => (sec ? sec.encryptStream(size + i, 0, data) : data))

  // Where everything will be: the header, the objects that stay, then the new streams.
  const header = p.objects[0].start
  const where = new Map<number, number>()
  let length = header
  for (const o of kept) {
    where.set(o.num, length)
    length += o.end - o.start
  }
  const parts = groups.map((g, i) => {
    const num = size + i
    where.set(num, length)
    const head = ascii(`${num} 0 obj\r\n<</Type/ObjStm/N ${g.nums.length}/First ${g.first}/Filter/FlateDecode/Length ${streams[i].length}>>stream\r\n`)
    const tail = ascii('\r\nendstream\r\nendobj\r\n')
    length += head.length + streams[i].length + tail.length
    return [head, streams[i], tail]
  })
  const xrefNum = size + groups.length
  const xrefAt = length
  // Each object's row: type, then offset (or object stream), then generation (or place in it).
  const inStream = new Map<number, [number, number]>()
  groups.forEach((g, i) => g.nums.forEach((num, k) => inStream.set(num, [size + i, k])))
  const w = width(Math.max(xrefAt, xrefNum))
  const rows = new Uint8Array((xrefNum + 1) * (1 + w + 2))
  const gens = new Map(kept.map((o) => [o.num, o.gen]))
  for (let num = 0; num <= xrefNum; num++) {
    const row = num * (1 + w + 2)
    const packedAt = inStream.get(num)
    const at = num === xrefNum ? xrefAt : where.get(num)
    const [type, field, last] = packedAt ? [2, packedAt[0], packedAt[1]] : at !== undefined ? [1, at, gens.get(num) ?? 0] : [0, 0, num ? 0 : 0xffff]
    rows[row] = type
    for (let k = 0; k < w; k++) rows[row + 1 + k] = Math.floor(field / 2 ** (8 * (w - 1 - k))) & 0xff
    rows[row + 1 + w] = last >> 8
    rows[row + 2 + w] = last & 0xff
  }
  const table = await deflate(rows)
  // The trailer's entries go in the stream's dictionary.
  let trailer = ''
  for (const [key, [, at, end]] of entries(p.trailer)) {
    if (key === 'Size' || key === 'Prev' || key === 'XRefStm' || key === 'Type') continue
    trailer += `/${key} ${p.trailer.text.slice(at, end)}`
  }
  const xrefHead = ascii(`${xrefNum} 0 obj\r\n<</Type/XRef/Size ${xrefNum + 1}/W[1 ${w} 2]${trailer}/Filter/FlateDecode/Length ${table.length}>>stream\r\n`)
  const xrefTail = ascii(`\r\nendstream\r\nendobj\r\nstartxref\r\n${xrefAt}\r\n%%EOF\r\n`)
  const total = xrefAt + xrefHead.length + table.length + xrefTail.length
  if (total >= b.length || !get(p.trailer, 'Root')) return buffer

  // The objects that stay move down in order, so nothing is written over before it has moved.
  for (const o of kept) b.copyWithin(where.get(o.num)!, o.start, o.end)
  let at = where.get(size)!
  for (const part of [...parts.flat(), xrefHead, table, xrefTail]) {
    b.set(part, at)
    at += part.length
  }
  const shrinkable = buffer as ArrayBuffer & { transfer?: (length: number) => ArrayBuffer }
  return shrinkable.transfer?.(total) ?? buffer.slice(0, total)
}

/** Whether `word` is in `b` between `from` and `to`. */
function find(b: Uint8Array, word: string, from: number, to: number): boolean {
  for (let at = b.indexOf(word.charCodeAt(0), from); at >= 0 && at + word.length <= to; at = b.indexOf(word.charCodeAt(0), at + 1)) if (startsWith(b, at, word)) return true
  return false
}

/**
 * Whether a signature's /ByteRange still fits around its /Contents, so it may be valid (as compact
 * checks). Found by its bytes; the name's second letter is looked for, as the first is always "/".
 */
function signed(b: Uint8Array): boolean {
  const word = '/ByteRange'
  for (let at = b.indexOf(0x42, 1); at > 0; at = b.indexOf(0x42, at + 1)) {
    if (!startsWith(b, at - 1, word)) continue
    const m = /^\s*\[\s*0\s+(\d+)\s+(\d+)\s+(\d+)\s*\]/.exec(String.fromCharCode(...b.subarray(at + word.length - 1, at + word.length + 79)))
    if (!m) continue
    const [before, after, length] = m.slice(1).map(Number)
    if (b[before] === 0x3c && b[after - 1] === 0x3e && after + length <= b.length) return true
  }
  return false
}
