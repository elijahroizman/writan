// PDFium drops the /Filter of a compressed XMP metadata stream when it saves, but leaves its bytes
// compressed, so no reader understands them: an e-invoice or PDF/A file loses the labels that say
// what it is. restoreFilter says again that they're compressed.

import { get, parse, readDict, refOf } from './relink.ts'

const FILTER = '/Filter/FlateDecode'
/** Metadata that decompresses to more than this stays as PDFium wrote it. */
const MAX_BYTES = 16 << 20

/** Whether the bytes are whole zlib data. The checksum at its end leaves no doubt. */
async function isCompressed(data: Uint8Array<ArrayBuffer>): Promise<boolean> {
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

/**
 * In a file PDFium saved without encryption, give the document's metadata its /Filter back when
 * its bytes are compressed. Returns the buffer itself when there's nothing to repair or the file
 * can't be read.
 */
export async function restoreFilter(buffer: ArrayBuffer): Promise<ArrayBuffer> {
  const b = new Uint8Array(buffer)
  let p: ReturnType<typeof parse>
  try {
    p = parse(b)
  } catch {
    return buffer
  }
  const o = !p.encrypted && p.catalog ? p.byNum.get(refOf(get(p.catalog, 'Metadata'))) : undefined
  const d = o && readDict(b, o.start, o.end)
  if (!o || !d?.stream || get(d, 'Type')?.mask !== '/Metadata' || get(d, 'Filter')) return buffer
  // PDFium writes the length in the dictionary, and the data after "stream" and a line break.
  const length = Number(get(d, 'Length')?.mask)
  const [head] = /^\s*stream\r?\n/.exec(String.fromCharCode(...b.subarray(d.end, d.end + 32))) ?? []
  if (!head || !Number.isInteger(length) || d.end + head.length + length > o.end) return buffer
  if (!(await isCompressed(b.slice(d.end + head.length, d.end + head.length + length)))) return buffer

  // Everything after the dictionary moves along, and the table with it.
  const at = d.end - 2
  const moved = (n: number) => (n > at ? n + FILTER.length : n)
  const rows = p.table.slice(0, p.trailerAt).replace(/\d{10}(?= \d{5} n)/g, (n) => String(moved(Number(n))).padStart(10, '0'))
  const rest = p.table.slice(p.trailerAt).replace(/\d+(?=\s+%%EOF\s*$)/, String(moved(p.xrefAt)))
  const tail = Uint8Array.from(rows + rest, (c) => c.charCodeAt(0))
  const grown = buffer as ArrayBuffer & { transfer?: (length: number) => ArrayBuffer }
  const size = moved(p.xrefAt) + tail.length
  const out = new Uint8Array(grown.transfer?.(size) ?? new ArrayBuffer(size))
  if (!grown.transfer) out.set(b.subarray(0, p.xrefAt))
  out.copyWithin(at + FILTER.length, at, p.xrefAt)
  out.set(Uint8Array.from(FILTER, (c) => c.charCodeAt(0)), at)
  out.set(tail, moved(p.xrefAt))
  return out.buffer
}
