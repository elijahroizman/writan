// Pages that are only a JPEG photo (a scan, or pictures exported as a PDF) are drawn with the web
// view's own JPEG decoder rather than PDFium's. PDFium compiled to WebAssembly takes about a
// quarter of a second to decode a 12-megapixel photo before it draws anything; the web view's
// decoder is native code (the system's own on a Mac) and takes well under half that. The worker
// decides which pages qualify; this file reads the JPEG's header and draws it.

/** An affine transform, [a, b, c, d, e, f] as in a PDF or a canvas. */
export type Matrix = [number, number, number, number, number, number]

/** `outer` after `inner`: maps what `inner` maps from to where `outer` maps to. */
export const compose = ([a, b, c, d, e, f]: Matrix, [p, q, r, s, t, u]: Matrix): Matrix => [
  a * p + c * q,
  b * p + d * q,
  a * r + c * s,
  b * r + d * s,
  a * t + c * u + e,
  b * t + d * u + f,
]

export interface Photo {
  /** The JPEG as the file holds it. */
  jpeg: Uint8Array<ArrayBuffer>
  width: number
  height: number
  /** From the picture's unit square (x across, y down from its first row) to display points. */
  toDisplay: Matrix
}

export interface JpegFacts {
  width: number
  height: number
  /** Colour components: 1 for grey, 3 for colour, 4 for CMYK. */
  components: number
  /** The EXIF orientation, 1 when there's none. A PDF draws the pixels as they're stored. */
  orientation: number
}

/** What a JPEG's header says about it, or null when it isn't a JPEG this can read. */
export function jpegFacts(bytes: Uint8Array): JpegFacts | null {
  if (bytes.length < 4 || bytes[0] !== 0xff || bytes[1] !== 0xd8) return null
  const u16 = (at: number) => (bytes[at] << 8) | bytes[at + 1]
  let orientation = 1
  let i = 2
  while (i + 4 <= bytes.length) {
    if (bytes[i] !== 0xff) return null
    while (bytes[i] === 0xff && i < bytes.length) i++
    const marker = bytes[i++]
    // Markers that stand alone, without a length.
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) continue
    if (marker === 0xd9 || marker === 0xda) return null
    const length = u16(i)
    if (length < 2 || i + length > bytes.length) return null
    const start = i + 2
    if (marker === 0xe1 && length >= 8 && String.fromCharCode(...bytes.subarray(start, start + 6)) === 'Exif\0\0') {
      orientation = exifOrientation(bytes.subarray(start + 6, i + length)) ?? orientation
    }
    // Start of frame (every kind but DHT, JPG and DAC, which share the range).
    if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
      if (length < 8) return null
      return { height: u16(start + 1), width: u16(start + 3), components: bytes[start + 5], orientation }
    }
    i += length
  }
  return null
}

/**
 * Keys of an image's dictionary that change how a PDF draws it, which the web view's decoder
 * knows nothing of: masks, decode arrays and parameters, optional content, alternates.
 */
const DRAWN_DIFFERENTLY = /\/(SMask|Mask|ImageMask|Decode|DecodeParms|OC|Alternates)(?![A-Za-z0-9])/

/** A stream in a PDF file whose dictionary names DCTDecode. */
export interface JpegStream {
  /** Where its data starts in the file. */
  start: number
  /** Whether its dictionary has nothing in it that changes how it's drawn. */
  plain: boolean
}

/**
 * Every JPEG stream in the PDF `file`, read in one pass: PDFium won't hand over an image's
 * dictionary, so it's read from the file.
 */
export function jpegStreams(file: Uint8Array): JpegStream[] {
  const streams: JpegStream[] = []
  const latin1 = new TextDecoder('latin1')
  // Each `stream` keyword (not `endstream`) and its end of line.
  for (let i = file.indexOf(0x73); i !== -1; i = file.indexOf(0x73, i + 1)) {
    if (file[i + 1] !== 0x74 || file[i + 2] !== 0x72 || file[i + 3] !== 0x65 || file[i + 4] !== 0x61 || file[i + 5] !== 0x6d || file[i - 1] === 0x64) continue
    let start = i + 6
    if (file[start] === 0x0d) start++
    if (file[start] !== 0x0a) continue
    // The dictionary, back to `N G obj`. A picture's is short.
    const text = latin1.decode(file.subarray(Math.max(0, i - 4096), i))
    const last = [...text.matchAll(/\d+\s+\d+\s+obj\b/g)].at(-1)
    if (!last) continue
    const dictionary = text.slice(last.index + last[0].length)
    if (dictionary.includes('/DCTDecode')) streams.push({ start: start + 1, plain: !DRAWN_DIFFERENTLY.test(dictionary) })
  }
  return streams
}

/**
 * Whether the stream holding exactly `jpeg` has a plain dictionary. False when no stream in the
 * file holds it (an encrypted file, a picture added since the file was opened) or more than one
 * does.
 */
export function plainImageStream(file: Uint8Array, streams: JpegStream[], jpeg: Uint8Array): boolean {
  let plain: boolean | null = null
  for (const stream of streams) {
    if (!sameAt(file, stream.start, jpeg)) continue
    if (plain !== null) return false
    plain = stream.plain
  }
  return plain === true
}

function sameAt(haystack: Uint8Array, at: number, bytes: Uint8Array) {
  if (at < 0 || at + bytes.length > haystack.length) return false
  for (let i = 0; i < bytes.length; i++) if (haystack[at + i] !== bytes[i]) return false
  return true
}

/** Tag 0x0112 of the first image directory, read from an Exif block's TIFF data. */
function exifOrientation(tiff: Uint8Array): number | null {
  if (tiff.length < 8) return null
  const little = tiff[0] === 0x49 && tiff[1] === 0x49
  if (!little && !(tiff[0] === 0x4d && tiff[1] === 0x4d)) return null
  const view = new DataView(tiff.buffer, tiff.byteOffset, tiff.byteLength)
  const ifd = view.getUint32(4, little)
  if (ifd + 2 > tiff.length) return null
  const count = view.getUint16(ifd, little)
  for (let n = 0; n < count; n++) {
    const entry = ifd + 2 + n * 12
    if (entry + 12 > tiff.length) return null
    if (view.getUint16(entry, little) === 0x0112) return view.getUint16(entry + 8, little)
  }
  return null
}

/** Decoded photos, newest last. Each is the photo's full size (about 48 MB at 12 megapixels). */
const decoded: { jpeg: Uint8Array; bitmap: Promise<ImageBitmap>; timer: ReturnType<typeof setTimeout> | undefined }[] = []
/** Enough for a page and its neighbour's thumbnail, or a page's tiles while zoomed in. */
const KEEP_DECODED = 2
/** A decoded photo nothing has drawn from in this long is let go. */
const FORGET_AFTER_MS = 3000

function sameBytes(a: Uint8Array, b: Uint8Array) {
  if (a === b) return true
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
  return true
}

function release(entry: (typeof decoded)[number]) {
  clearTimeout(entry.timer)
  void entry.bitmap.then((b) => b.close(), () => {})
}

/** The photo decoded, from the last few when it's one of them. */
function decode(jpeg: Uint8Array<ArrayBuffer>): Promise<ImageBitmap> {
  let index = decoded.findIndex((d) => sameBytes(d.jpeg, jpeg))
  if (index === -1) {
    // The colours as stored, as PDFium draws them: a profile in the JPEG isn't the PDF's.
    const bitmap = createImageBitmap(new Blob([jpeg], { type: 'image/jpeg' }), { colorSpaceConversion: 'none' })
    decoded.push({ jpeg, bitmap, timer: undefined })
    while (decoded.length > KEEP_DECODED) release(decoded.shift()!)
    index = decoded.length - 1
  } else {
    decoded.push(...decoded.splice(index, 1))
    index = decoded.length - 1
  }
  const entry = decoded[index]
  clearTimeout(entry.timer)
  entry.timer = setTimeout(() => {
    const at = decoded.indexOf(entry)
    if (at !== -1) release(decoded.splice(at, 1)[0])
  }, FORGET_AFTER_MS)
  // A photo that won't decode isn't kept.
  entry.bitmap.catch(() => {
    const at = decoded.indexOf(entry)
    if (at !== -1) decoded.splice(at, 1)
    clearTimeout(entry.timer)
  })
  return entry.bitmap
}

/** Let go of every decoded photo (another document opened). */
export function forgetPhotos() {
  for (const entry of decoded.splice(0)) release(entry)
}

/** Whether this worker can draw photos itself. */
export const canDrawPhotos = typeof OffscreenCanvas === 'function' && typeof createImageBitmap === 'function'

/**
 * Draw the page as `width` × `height` pixels, `toDevice` taking display points to them, on
 * white. Throws when the web view can't decode the photo, or decodes it to another size.
 */
export async function drawPhoto(photo: Photo, width: number, height: number, toDevice: Matrix): Promise<OffscreenCanvas> {
  const bitmap = await decode(photo.jpeg)
  if (bitmap.width !== photo.width || bitmap.height !== photo.height) throw new Error('The photo decoded to another size')
  const canvas = new OffscreenCanvas(width, height)
  const g = canvas.getContext('2d')
  if (!g) throw new Error('No 2D canvas in this worker')
  g.fillStyle = '#ffffff'
  g.fillRect(0, 0, width, height)
  const [a, b, c, d, e, f] = compose(toDevice, photo.toDisplay)
  g.setTransform(a / bitmap.width, b / bitmap.width, c / bitmap.height, d / bitmap.height, e, f)
  g.imageSmoothingEnabled = true
  g.imageSmoothingQuality = 'high'
  g.drawImage(bitmap, 0, 0)
  return canvas
}
