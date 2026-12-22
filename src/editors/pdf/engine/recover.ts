// A PDF cut off before its end has lost its cross-reference table and trailer, which say where its
// objects are and which one is the catalog. PDFium finds the objects again by reading the file
// through, but without a trailer it doesn't know where the document starts, and gives up. Other
// readers look for the catalog themselves; withTrailer does that for PDFium.

import { get, readDict } from './relink.ts'

const CATALOG = /\/Type\s*\/Catalog(?![^\s/<>[\](){}%])/g
const OBJ = /(\d+)\s+(\d+)\s+obj\b/g
/** How far before "/Type /Catalog" its object's first line may be. */
const REACH = 64 * 1024

/**
 * The file with a trailer that names its catalog added at its end, or null when it has no catalog
 * outside a compressed object stream, or looks encrypted: without its trailer's /ID and /Encrypt,
 * nothing in it could be read.
 */
export function withTrailer(bytes: Uint8Array): Uint8Array<ArrayBuffer> | null {
  let text = ''
  for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192))
  if (/\/Filter\s*\/Standard(?![^\s/<>[\](){}%])/.test(text)) return null
  // The last catalog: an update added at the end of a file replaces the earlier one.
  const found = [...text.matchAll(CATALOG)]
  for (let k = found.length - 1; k >= 0; k--) {
    const at = found[k].index
    const from = Math.max(0, at - REACH)
    const heads = [...text.slice(from, at).matchAll(OBJ)]
    const head = heads.at(-1)
    if (!head) continue
    const start = from + head.index
    const d = readDict(bytes, start, Math.min(bytes.length, at + REACH))
    // The name must be the object's own /Type, not something in a dictionary inside it.
    if (!d || d.stream || get(d, 'Type')?.mask.trim() !== '/Catalog' || d.start > at || d.end <= at) continue
    const trailer = `\ntrailer\n<</Root ${head[1]} ${head[2]} R>>\n%%EOF\n`
    const out = new Uint8Array(bytes.length + trailer.length)
    out.set(bytes)
    for (let i = 0; i < trailer.length; i++) out[bytes.length + i] = trailer.charCodeAt(i)
    return out
  }
  return null
}
