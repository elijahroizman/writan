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
