// Playing a Windows metafile (EMF or WMF) into SVG with emf-converter (Apache-2.0). Used on the
// main thread for small metafiles and in the media worker for big ones (see metafile.ts).
// emf-converter is a chunk of its own, loaded the first time a metafile needs it.

/** The size the metafile says it should be shown at, in CSS pixels, when its header says. */
export function metafileSize(bytes: Uint8Array): { width: number; height: number } | null {
  if (bytes.length < 22) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  // EMF: the picture frame, in hundredths of a millimetre.
  if (view.getUint32(0, true) === 1 && bytes.length >= 40) {
    const width = ((view.getInt32(32, true) - view.getInt32(24, true)) / 2540) * 96
    const height = ((view.getInt32(36, true) - view.getInt32(28, true)) / 2540) * 96
    return width > 0 && height > 0 ? { width, height } : null
  }
  // WMF with a placeable header: its box, in units per inch.
  if (view.getUint32(0, true) === 0x9ac6cdd7) {
    const inch = view.getUint16(14, true) || 1440
    const width = (Math.abs(view.getInt16(10, true) - view.getInt16(6, true)) / inch) * 96
    const height = (Math.abs(view.getInt16(12, true) - view.getInt16(8, true)) / inch) * 96
    return width > 0 && height > 0 ? { width, height } : null
  }
  return null
}

/** EMF records that hold a bitmap: blits, stretches, DIB sets and pattern brushes. */
const EMF_PICTURE_RECORDS = new Set([76, 77, 78, 79, 80, 81, 93, 94, 114, 116])
/** WMF functions that hold a bitmap. */
const WMF_PICTURE_FUNCTIONS = new Set([0x0922, 0x0940, 0x0b23, 0x0b41, 0x0d33, 0x0f43, 0x0142, 0x01f9])
const EMF_PLUS = 0x2b464d45
const EMR_COMMENT = 70
const EMR_EOF = 14
/** An EMF+ Object record (0x4008) whose object type, in its flags, is an image (5). */
const EMF_PLUS_OBJECT = 0x4008
const EMF_PLUS_IMAGE = 5

/**
 * Whether a metafile may hold a bitmap (or is too damaged to tell). A bitmap can be run-length
 * encoded, so a small file can still make tens of MB of pixels: such files play in the media worker.
 */
export function metafileHasPictures(bytes: Uint8Array): boolean {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const len = bytes.length
  if (len >= 8 && view.getUint32(0, true) === 1) {
    for (let off = 0; off + 8 <= len; ) {
      const type = view.getUint32(off, true)
      const size = view.getUint32(off + 4, true)
      if (size < 8 || size % 4 || off + size > len) return true
      if (EMF_PICTURE_RECORDS.has(type)) return true
      if (type === EMR_EOF) return false
      if (type === EMR_COMMENT && size >= 16 && view.getUint32(off + 12, true) === EMF_PLUS) {
        const end = Math.min(off + size, off + 12 + view.getUint32(off + 8, true))
        for (let rec = off + 16; rec + 12 <= end; ) {
          const recType = view.getUint16(rec, true)
          const flags = view.getUint16(rec + 2, true)
          const recSize = view.getUint32(rec + 4, true)
          if (recSize < 12) return true
          if (recType === EMF_PLUS_OBJECT && ((flags >> 8) & 0x7f) === EMF_PLUS_IMAGE) return true
          rec += recSize
        }
      }
      off += size
    }
    return true
  }
  // WMF: an optional 22-byte placeable header, then its own header, then records sized in words.
  let off = len >= 22 && view.getUint32(0, true) === 0x9ac6cdd7 ? 22 : 0
  if (off + 18 > len) return true
  off += view.getUint16(off + 2, true) * 2
  while (off + 6 <= len) {
    const size = view.getUint32(off, true) * 2
    const fn = view.getUint16(off + 4, true)
    if (fn === 0) return false
    if (size < 6 || off + size > len) return true
    if (WMF_PICTURE_FUNCTIONS.has(fn)) return true
    off += size
  }
  return true
}

/** Anything bigger is drawn smaller: a WMF without a placeable header has no size of its own. */
const MAX_NATURAL = 1600

/**
 * The metafile as SVG markup, and the size to show it at. Null when it isn't a metafile
 * emf-converter can read. emf-converter only reads `bytes`. Given a signal, emf-converter stops
 * when it aborts, and yields to the event loop about every 16 ms while it plays the records.
 */
export async function convertMetafile(bytes: Uint8Array, signal?: AbortSignal): Promise<{ svg: Uint8Array<ArrayBuffer>; width: number; height: number } | null> {
  const { convertMetafileToSvg } = await import('emf-converter')
  const markup = await convertMetafileToSvg(bytes, { signal })
  const root = markup && /^<svg\b[^>]*>/.exec(markup)?.[0]
  if (!markup || !root) return null
  let size = metafileSize(bytes)
  if (!size) {
    const w = Number(/\swidth="([\d.]+)"/.exec(root)?.[1]) || 400
    const h = Number(/\sheight="([\d.]+)"/.exec(root)?.[1]) || 300
    const scale = Math.min(1, MAX_NATURAL / Math.max(w, h))
    size = { width: w * scale, height: h * scale }
  }
  const width = Math.max(1, Math.round(size.width))
  const height = Math.max(1, Math.round(size.height))
  // The drawing's own size, so it opens at the size it's meant to be shown at; the viewBox scales it.
  const sized = root.replace(/\s(width|height)="[^"]*"/g, '').replace(/^<svg\b/, `<svg width="${width}" height="${height}" preserveAspectRatio="none"`)
  const encoded = new TextEncoder().encode(sized + markup.slice(root.length)) as Uint8Array<ArrayBuffer>
  // Its own buffer, so the media worker can hand it over without a copy.
  const svg = encoded.byteOffset === 0 && encoded.byteLength === encoded.buffer.byteLength ? encoded : encoded.slice()
  return { svg, width, height }
}
