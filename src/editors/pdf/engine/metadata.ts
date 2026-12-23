// PDFium writes every XMP metadata stream (the document's, a page's, a picture's) as the bytes it
// read, but leaves out its /Filter, and in an encrypted file it doesn't encrypt it. Compressed
// metadata can't be read then, and readers of an encrypted file "decrypt" plain metadata into
// garbage: an e-invoice or PDF/A file loses the labels that say what it is, and a password-
// protected file shows its metadata to anyone. repairMetadata says again that the bytes are
// compressed, and encrypts them as the rest of the file is.

import { security } from './crypt.ts'
import { get, parse, readDict, refOf } from './relink.ts'

type Parsed = ReturnType<typeof parse>

type Bytes = Uint8Array<ArrayBuffer>

const FILTER = '/Filter/FlateDecode'
/** Metadata that decompresses to more than this stays as PDFium wrote it. */
const MAX_BYTES = 16 << 20
const NAME = Uint8Array.from('/Metadata', (c) => c.charCodeAt(0))

/** Whether the bytes are whole zlib data. The checksum at its end leaves no doubt. */
async function isCompressed(data: Bytes): Promise<boolean> {
  // zlib's header, which plain XMP can't start with.
  if ((data[0] & 0x0f) !== 8 || ((data[0] << 8) | data[1]) % 31) return false
  try {
    let size = 0
    const reader = new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate')).getReader()
    for (let part = await reader.read(); !part.done; part = await reader.read()) {
      size += part.value.length
      if (size > MAX_BYTES) {
        await reader.cancel()
        return false
      }
    }
    return true
  } catch {
    return false
  }
}

/** Whether the bytes are XML as it's written, so not encrypted: UTF-8 or UTF-16 text that starts with "<". */
function isXml(data: Bytes): boolean {
  const utf16 = (data[0] === 0xfe && data[1] === 0xff) || (data[0] === 0xff && data[1] === 0xfe)
  try {
    const text = new TextDecoder(utf16 ? (data[0] === 0xfe ? 'utf-16be' : 'utf-16le') : 'utf-8', { fatal: true }).decode(data)
    return text.trimStart().startsWith('<')
  } catch {
    return false
  }
}

/** Where `name` is in `bytes`, from `from`, or -1. */
function find(bytes: Uint8Array, name: Uint8Array, from: number): number {
  for (let at = bytes.indexOf(name[1], from + 1); at > 0; at = bytes.indexOf(name[1], at + 1)) {
    if (bytes[at - 1] !== name[0]) continue
    let i = 2
    while (i < name.length && bytes[at - 1 + i] === name[i]) i++
    if (i === name.length) return at - 1
  }
  return -1
}

interface Edit {
  at: number
  remove: number
  insert: Uint8Array
}

/**
 * The file with `edits` made (none of them shrinks it, and none starts inside an object's first
 * line), its table updated. The buffer grows in place where the browser can.
 */
function apply(buffer: ArrayBuffer, p: ReturnType<typeof parse>, edits: Edit[]): ArrayBuffer {
  edits.sort((a, b) => a.at - b.at)
  // RC4 keeps the length, so often nothing moves.
  if (edits.every((e) => e.insert.length === e.remove)) {
    const b = new Uint8Array(buffer)
    for (const e of edits) b.set(e.insert, e.at)
    return buffer
  }
  // How much the file grew before each edit's end: an offset past it moves that far.
  const grown = edits.map((e) => e.insert.length - e.remove)
  for (let i = 1; i < grown.length; i++) grown[i] += grown[i - 1]
  const moved = (n: number) => {
    let lo = 0
    let hi = edits.length
    while (lo < hi) {
      const mid = (lo + hi) >> 1
      if (edits[mid].at < n) lo = mid + 1
      else hi = mid
    }
    return n + (lo ? grown[lo - 1] : 0)
  }
  const rows = p.table.slice(0, p.trailerAt).replace(/\d{10}(?= \d{5} n)/g, (n) => String(moved(Number(n))).padStart(10, '0'))
  const rest = p.table.slice(p.trailerAt).replace(/\d+(?=\s+%%EOF\s*$)/, String(moved(p.xrefAt)))
  const text = rows + rest
  const tail = new Uint8Array(text.length)
  for (let i = 0; i < text.length; i++) tail[i] = text.charCodeAt(i)
  const growable = buffer as ArrayBuffer & { transfer?: (length: number) => ArrayBuffer }
  const end = moved(p.xrefAt)
  const out = new Uint8Array(growable.transfer?.(end + tail.length) ?? new ArrayBuffer(end + tail.length))
  if (!growable.transfer) out.set(new Uint8Array(buffer, 0, p.xrefAt))
  // From the last edit back, so nothing is written over before it has moved.
  let shift = end - p.xrefAt
  for (let i = edits.length - 1; i >= 0; i--) {
    const e = edits[i]
    out.copyWithin(e.at + e.remove + shift, e.at + e.remove, i === edits.length - 1 ? p.xrefAt : edits[i + 1].at)
    shift -= e.insert.length - e.remove
    out.set(e.insert, e.at + shift)
  }
  out.set(tail, end)
  return out.buffer
}

/**
 * In a file PDFium saved, give each metadata stream its /Filter back when its bytes are
 * compressed, and in an encrypted file opened with `password`, encrypt it (except the document's
 * own, when the file says that stays readable). Returns the buffer itself when there's nothing to
 * repair or the file can't be read.
 */
export async function repairMetadata(buffer: ArrayBuffer, password = '', read?: { parsed?: Parsed }): Promise<ArrayBuffer> {
  const b = new Uint8Array(buffer)
  let p: Parsed
  try {
    p = parse(b)
  } catch {
    return buffer
  }
  // Packing reads the same file next, when nothing here changed it.
  if (read) read.parsed = p
  // The objects the name appears in, found by its bytes: reading every object would take long.
  const starts = p.objects.map((o) => o.start)
  const holders = new Set<(typeof p.objects)[number]>()
  for (let at = find(b, NAME, 0); at >= 0 && at < p.xrefAt; at = find(b, NAME, at + NAME.length)) {
    let lo = 0
    let hi = starts.length - 1
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1
      if (starts[mid] <= at) lo = mid
      else hi = mid - 1
    }
    if (starts[lo] <= at) holders.add(p.objects[lo])
  }
  const root = p.catalog ? refOf(get(p.catalog, 'Metadata')) : 0
  const encrypt = p.encrypted ? p.resolve(get(p.trailer, 'Encrypt')) : undefined
  if (p.encrypted && !encrypt) return buffer
  let cipher: Promise<Awaited<ReturnType<typeof security>>> | undefined

  const edits: Edit[] = []
  for (const o of holders) {
    const d = readDict(b, o.start, o.end)
    if (!d?.stream || get(d, 'Type')?.mask.trim() !== '/Metadata' || get(d, 'Filter') || get(d, 'DecodeParms')) continue
    // PDFium writes the length in the dictionary, and the data after "stream" and a line break.
    const length = Number(get(d, 'Length')?.mask)
    const [head] = /^\s*stream\r?\n/.exec(String.fromCharCode(...b.subarray(d.end, d.end + 32))) ?? []
    if (!head || !Number.isInteger(length) || d.end + head.length + length > o.end) continue
    const at = d.end + head.length
    const data = b.slice(at, at + length)
    const compressed = await isCompressed(data)
    let encrypted: Bytes | undefined
    if (encrypt) {
      cipher ??= security(p.trailer, encrypt, password).catch(() => null)
      const how = await cipher
      if (!how) return buffer
      // A stream the file already holds encrypted isn't encrypted again: PDFium wrote it plain
      // when it's compressed or reads as XML.
      if ((o.num !== root || how.metadata) && (compressed || isXml(data))) encrypted = how.encryptStream(o.num, o.gen, data)
    }
    if (!compressed && !encrypted) continue
    const filter = compressed ? FILTER : ''
    if (!encrypted) {
      edits.push({ at: d.end - 2, remove: 0, insert: Uint8Array.from(filter, (c) => c.charCodeAt(0)) })
      continue
    }
    // The dictionary again, with the new length; the data follows it.
    const text = d.text.slice(0, -2).replace(/\/Length\s*\d+/, `/Length ${encrypted.length}`) + filter + '>>'
    edits.push({ at: d.start, remove: d.end - d.start, insert: Uint8Array.from(text, (c) => c.charCodeAt(0)) })
    edits.push({ at, remove: length, insert: encrypted })
  }
  if (!edits.length) return buffer
  if (read) read.parsed = undefined
  return apply(buffer, p, edits)
}
