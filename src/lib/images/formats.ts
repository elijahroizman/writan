// What kind of picture some bytes are, from their first bytes, which can't be wrong the way a
// file's extension or a document's content type can. Small and synchronous, so the document
// engines, the Images viewer and the PDF export can all ask it before they decide what to load.

export type PictureFormat = 'png' | 'jpeg' | 'gif' | 'webp' | 'bmp' | 'ico' | 'tiff' | 'avif' | 'heic' | 'svg' | 'emf' | 'wmf'

/** The media type for each format, as a browser or an Office file names it. */
export const PICTURE_MIME: Record<PictureFormat, string> = {
  png: 'image/png',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  bmp: 'image/bmp',
  ico: 'image/x-icon',
  tiff: 'image/tiff',
  avif: 'image/avif',
  heic: 'image/heic',
  svg: 'image/svg+xml',
  emf: 'image/x-emf',
  wmf: 'image/x-wmf',
}

/** File extensions for each format, the usual one first. */
export const PICTURE_EXTENSIONS: Record<PictureFormat, string[]> = {
  png: ['png'],
  jpeg: ['jpg', 'jpeg', 'jpe'],
  gif: ['gif'],
  webp: ['webp'],
  bmp: ['bmp', 'dib'],
  ico: ['ico', 'cur'],
  tiff: ['tif', 'tiff'],
  avif: ['avif'],
  heic: ['heic', 'heif'],
  svg: ['svg'],
  emf: ['emf'],
  wmf: ['wmf'],
}

const ascii = (b: Uint8Array, from: number, to: number) => String.fromCharCode(...b.subarray(from, to))

/** The brands an ISO media file (HEIC, AVIF) says it follows, from its `ftyp` box. */
function brands(b: Uint8Array): string[] {
  if (b.length < 16 || ascii(b, 4, 8) !== 'ftyp') return []
  const box = ((b[0] << 24) | (b[1] << 16) | (b[2] << 8) | b[3]) >>> 0
  const size = Math.min(b.length, box || b.length, 256)
  const out = [ascii(b, 8, 12)]
  for (let i = 16; i + 4 <= size; i += 4) out.push(ascii(b, i, i + 4))
  return out
}

/** What the bytes are, or null for anything that isn't a picture Writan knows. */
export function sniffPicture(b: Uint8Array): PictureFormat | null {
  if (b.length < 4) return null
  const is = (sig: number[], at = 0) => sig.every((v, i) => b[at + i] === v)
  if (is([0x89, 0x50, 0x4e, 0x47])) return 'png'
  if (is([0xff, 0xd8, 0xff])) return 'jpeg'
  if (is([0x47, 0x49, 0x46, 0x38])) return 'gif'
  if (is([0x52, 0x49, 0x46, 0x46]) && is([0x57, 0x45, 0x42, 0x50], 8)) return 'webp'
  if (is([0x49, 0x49, 0x2a, 0x00]) || is([0x4d, 0x4d, 0x00, 0x2a])) return 'tiff'
  // An EMF starts with its header record (type 1), which has " EMF" 40 bytes in.
  if (is([0x01, 0x00, 0x00, 0x00]) && is([0x20, 0x45, 0x4d, 0x46], 40)) return 'emf'
  // A WMF has a placeable header (the "Aldus" key), or starts straight with its own: type 1 or 2, 9 words long.
  if (is([0xd7, 0xcd, 0xc6, 0x9a]) || ((is([0x01, 0x00, 0x09, 0x00]) || is([0x02, 0x00, 0x09, 0x00])) && (is([0x00, 0x01], 4) || is([0x00, 0x03], 4)))) return 'wmf'
  // An icon (or cursor) directory with at least one picture in it.
  if ((is([0x00, 0x00, 0x01, 0x00]) || is([0x00, 0x00, 0x02, 0x00])) && b.length > 6 && (b[4] | (b[5] << 8)) > 0) return 'ico'
  if (is([0x42, 0x4d]) && b.length > 26) return 'bmp'
  const brand = brands(b)
  if (brand.some((x) => x === 'avif' || x === 'avis')) return 'avif'
  if (brand.some((x) => /^(hei[cmsx]|hev[cmsx]|mif1|msf1)$/.test(x))) return 'heic'
  const text = new TextDecoder().decode(b.subarray(0, 1024)).replace(/^﻿/, '').trimStart()
  if (/^(<\?xml[^>]*>\s*)?(<!--[\s\S]*?-->\s*)*(<!DOCTYPE svg[^>]*>\s*)?<svg[\s>]/i.test(text)) return 'svg'
  return null
}

/** The format a file name's extension or a media type names, for bytes that don't say. */
export function formatFromHint(hint: string): PictureFormat | null {
  const lower = hint.toLowerCase().trim()
  if (!lower) return null
  // A media type, or a file's name or path.
  const ext = /^(image|application)\/[\w.+-]+$/.test(lower) ? null : lower.split(/[\\/]/).pop()!.split('.').pop()!
  for (const [format, exts] of Object.entries(PICTURE_EXTENSIONS) as [PictureFormat, string[]][]) {
    if (ext ? exts.includes(ext) : PICTURE_MIME[format] === lower) return format
  }
  if (ext) return null
  if (lower === 'image/jpg' || lower === 'image/pjpeg') return 'jpeg'
  if (lower === 'image/heif' || lower === 'image/heic-sequence' || lower === 'image/heif-sequence') return 'heic'
  if (lower === 'image/emf' || lower === 'application/x-msmetafile') return 'emf'
  if (lower === 'image/wmf' || lower === 'application/x-wmf') return 'wmf'
  if (lower === 'image/vnd.microsoft.icon') return 'ico'
  if (lower === 'image/x-ms-bmp') return 'bmp'
  return null
}

/** What a picture is: its bytes first, then `hint`, a file name or a media type. */
export function pictureFormat(bytes: Uint8Array, hint = ''): PictureFormat | null {
  return sniffPicture(bytes) ?? formatFromHint(hint)
}

/** What an edited picture is written as: itself, or a photo's HEIC as JPEG and the rest as PNG, which loses nothing. */
export const writtenAs = (f: PictureFormat | null): 'png' | 'jpeg' => (f === 'jpeg' || f === 'heic' ? 'jpeg' : 'png')

/** Drawn from instructions rather than pixels, so they can be drawn at any size. */
export const isVector = (f: PictureFormat | null) => f === 'svg' || f === 'emf' || f === 'wmf'

/** Formats a document's picture may have to be turned into another before the web view shows it. */
export const needsWebPicture = (f: PictureFormat | null) => f === 'emf' || f === 'wmf' || f === 'tiff' || f === 'heic'

/** Reads pixel dimensions from PNG, JPEG (respecting EXIF orientation), GIF, BMP, or WebP headers without decoding pixels. */
export function rasterDimensions(bytes: Uint8Array, format: PictureFormat | null = sniffPicture(bytes)): { width: number; height: number } | null {
  if (!format) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (format === 'png' && bytes.length >= 24) {
    const width = view.getUint32(16, false)
    const height = view.getUint32(20, false)
    return width > 0 && height > 0 ? { width, height } : null
  }
  if (format === 'gif' && bytes.length >= 10) {
    const width = view.getUint16(6, true)
    const height = view.getUint16(8, true)
    return width > 0 && height > 0 ? { width, height } : null
  }
  if (format === 'bmp' && bytes.length >= 26) {
    const width = Math.abs(view.getInt32(18, true))
    const height = Math.abs(view.getInt32(22, true))
    return width > 0 && height > 0 ? { width, height } : null
  }
  if (format === 'webp' && bytes.length >= 30) {
    const chunk = ascii(bytes, 12, 16)
    if (chunk === 'VP8X') {
      const width = 1 + (bytes[24] | (bytes[25] << 8) | (bytes[26] << 16))
      const height = 1 + (bytes[27] | (bytes[28] << 8) | (bytes[29] << 16))
      return { width, height }
    }
    if (chunk === 'VP8 ' && bytes[23] === 0x9d && bytes[24] === 0x01 && bytes[25] === 0x2a) {
      const width = view.getUint16(26, true) & 0x3fff
      const height = view.getUint16(28, true) & 0x3fff
      return width > 0 && height > 0 ? { width, height } : null
    }
    if (chunk === 'VP8L' && bytes[20] === 0x2f) {
      const bits = view.getUint32(21, true)
      return { width: (bits & 0x3fff) + 1, height: ((bits >> 14) & 0x3fff) + 1 }
    }
  }
  if (format === 'jpeg' && bytes.length >= 4) {
    let orientation = 1
    let i = 2
    while (i + 4 <= bytes.length) {
      if (bytes[i] !== 0xff) {
        i++
        continue
      }
      while (i < bytes.length && bytes[i] === 0xff) i++
      if (i >= bytes.length) break
      const marker = bytes[i++]
      if (marker === 0xd9 || marker === 0xda) break
      if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) continue
      if (i + 2 > bytes.length) break
      const len = (bytes[i] << 8) | bytes[i + 1]
      if (len < 2 || i + len > bytes.length) break
      if (marker === 0xe1 && len >= 16 && ascii(bytes, i + 2, i + 8) === 'Exif\0\0') {
        const tiffStart = i + 8
        const tiffLen = len - 8
        if (tiffLen >= 8) {
          const tag = view.getUint16(tiffStart, false)
          const le = tag === 0x4949 ? true : tag === 0x4d4d ? false : null
          if (le !== null && view.getUint16(tiffStart + 2, le) === 42) {
            const ifd = view.getUint32(tiffStart + 4, le)
            if (ifd + 2 <= tiffLen) {
              const count = Math.min(128, view.getUint16(tiffStart + ifd, le))
              for (let k = 0; k < count; k++) {
                const entry = tiffStart + ifd + 2 + k * 12
                if (entry + 12 > tiffStart + tiffLen) break
                if (view.getUint16(entry, le) === 0x0112 && view.getUint16(entry + 2, le) === 3 && view.getUint32(entry + 4, le) === 1) {
                  const val = view.getUint16(entry + 8, le)
                  if (val >= 1 && val <= 8) orientation = val
                  break
                }
              }
            }
          }
        }
      } else if (
        len >= 7 &&
        ((marker >= 0xc0 && marker <= 0xc3) || (marker >= 0xc5 && marker <= 0xc7) || (marker >= 0xc9 && marker <= 0xcb) || (marker >= 0xcd && marker <= 0xcf))
      ) {
        const height = (bytes[i + 3] << 8) | bytes[i + 4]
        const width = (bytes[i + 5] << 8) | bytes[i + 6]
        if (width > 0 && height > 0) {
          return orientation >= 5 && orientation <= 8 ? { width: height, height: width } : { width, height }
        }
      }
      i += len
    }
  }
  return null
}
