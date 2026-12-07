// Reading a TIFF's pixels with UTIF.js (MIT): uncompressed, LZW, Deflate, PackBits, JPEG and the
// CCITT fax codings scans use. Used on the main thread for small TIFFs and in the media worker for
// big ones (see tiff.ts). UTIF.js is a chunk of its own, loaded the first time a TIFF needs it.

/// <reference path="./utif.d.ts" />

/** The first page of a TIFF, as RGBA pixels. `buffer` must hold only the TIFF. */
export async function decodeTiffPixels(buffer: ArrayBuffer): Promise<{ data: Uint8ClampedArray<ArrayBuffer>; width: number; height: number }> {
  const { default: UTIF } = await import('utif')
  const pages = UTIF.decode(buffer)
  for (const page of pages) {
    UTIF.decodeImage(buffer, page, pages)
    // A page without a size is a thumbnail's or EXIF data's directory, not a picture.
    if (!page.width || !page.height) continue
    const rgba = UTIF.toRGBA8(page)
    return { data: new Uint8ClampedArray(rgba.buffer as ArrayBuffer, rgba.byteOffset, page.width * page.height * 4), width: page.width, height: page.height }
  }
  throw new Error('This TIFF file has no picture in it.')
}

/** More directories than this is a damaged file, not a document with that many pages. */
const MAX_DIRECTORIES = 65_536

/**
 * Whether the chain of directories ends: each next offset inside the file, none seen twice. UTIF.js
 * follows the chain without checking, so on a damaged TIFF whose chain loops it fills memory until
 * the tab crashes, in a worker as on the main thread.
 */
export function tiffChainEnds(bytes: Uint8Array): boolean {
  if (bytes.length < 8) return false
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const le = bytes[0] === 0x49 ? true : bytes[0] === 0x4d ? false : null
  if (le === null) return false
  const seen = new Set<number>()
  let ifd = view.getUint32(4, le)
  while (ifd !== 0) {
    if (seen.has(ifd) || seen.size >= MAX_DIRECTORIES || ifd + 2 > bytes.length) return false
    seen.add(ifd)
    const next = ifd + 2 + view.getUint16(ifd, le) * 12
    if (next + 4 > bytes.length) return false
    ifd = view.getUint32(next, le)
  }
  return true
}

/**
 * The width and height its first directory gives, without decoding anything. Null when the header
 * doesn't say, or the first directory is a thumbnail's without a size.
 */
export function tiffSize(bytes: Uint8Array): { width: number; height: number } | null {
  if (bytes.length < 8) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const le = bytes[0] === 0x49 ? true : bytes[0] === 0x4d ? false : null
  if (le === null || view.getUint16(2, le) !== 42) return null
  const ifd = view.getUint32(4, le)
  if (ifd + 2 > bytes.length) return null
  const count = view.getUint16(ifd, le)
  let width = 0
  let height = 0
  for (let i = 0; i < count; i++) {
    const entry = ifd + 2 + i * 12
    if (entry + 12 > bytes.length) break
    const tag = view.getUint16(entry, le)
    if (tag !== 256 && tag !== 257) continue
    // SHORT (3) or LONG (4), held in the entry itself.
    const type = view.getUint16(entry + 2, le)
    const value = type === 3 ? view.getUint16(entry + 8, le) : type === 4 ? view.getUint32(entry + 8, le) : 0
    if (tag === 256) width = value
    else height = value
  }
  return width > 0 && height > 0 ? { width, height } : null
}
