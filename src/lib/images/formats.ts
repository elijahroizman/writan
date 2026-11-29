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

/** Drawn from instructions rather than pixels, so they can be drawn at any size. */
export const isVector = (f: PictureFormat | null) => f === 'svg' || f === 'emf' || f === 'wmf'

/** Formats a document's picture may have to be turned into another before the web view shows it. */
export const needsWebPicture = (f: PictureFormat | null) => f === 'emf' || f === 'wmf' || f === 'tiff' || f === 'heic'
