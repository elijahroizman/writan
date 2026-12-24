import { gradientInk } from '../../engine/gradient'
import { mediaOf, pictureOf } from '../../engine/media'
import { drawShadows, shadowReach, type TextShadow } from '../../engine/textShadows'
import type { PaintItem, PaintStyle, StyleSheet } from '../../engine/paint'
import type { ChartView, Geometry, PrintRange, SheetsEngine } from '../../engine/sheets/engine'
import type { SlidesEngine } from '../../engine/slides/engine'
import type { SlidesPdfSnapshot } from '../../engine/slides/pdf'
import type { WordEngine } from '../../engine/word/engine'
import type { WordPdfSnapshot } from '../../engine/word/pdf'
import { decodePicture, drawPicture, encodeCanvas, isOpaqueRgba, recolorPicture } from '../images/decode'
import { isVector, PICTURE_MIME, pictureFormat, rasterDimensions } from '../images/formats'
import { callMediaWorker, yieldToMain } from '../images/mediaClient'
import { toTransferCopy } from '../workerRpc'
import { packBlobs } from './blobs'
import { pdfEngineClient } from './client'
import { EffectPictures } from './effects'
import { loadFontsForDocument, loadFontsForOcrLayers } from './fonts'

const PX_TO_PT = 72 / 96
/**
 * Pictures prepared at once. Converting one holds its decoded pixels (about 96 MB for a 24 MP
 * photo) until it's encoded again, so each one more at once adds that much to peak memory.
 */
const MEDIA_CONCURRENCY = 2
/** Text drawn at once by the browser: each is one line's small canvas. */
const TEXT_CONCURRENCY = Math.min(6, Math.max(2, typeof navigator !== 'undefined' ? navigator.hardwareConcurrency || 4 : 4))

async function mapWithConcurrency<T, R>(
  items: readonly T[],
  limit: number,
  fn: (item: T, index: number) => Promise<R>,
  signal?: AbortSignal,
): Promise<R[]> {
  const results = new Array<R>(items.length)
  let next = 0
  let failed = false
  let firstError: unknown
  const count = Math.min(limit, items.length)
  await Promise.allSettled(
    Array.from({ length: count }, async () => {
      while (!failed && next < items.length) {
        if (signal?.aborted) {
          if (!failed) {
            failed = true
            firstError = signal.reason ?? new DOMException('Aborted', 'AbortError')
          }
          return
        }
        const idx = next++
        try {
          results[idx] = await fn(items[idx], idx)
        } catch (err) {
          if (!failed) {
            failed = true
            firstError = err
          }
          return
        }
      }
    }),
  )
  if (failed) throw firstError
  signal?.throwIfAborted?.()
  return results
}

export interface OcrLayerInput {
  pageIndex: number
  pageWidthPt: number
  pageHeightPt: number
  words: Array<{
    text: string
    xPt: number
    yPt: number
    wPt: number
    hPt: number
    baselineYPt?: number
    baselineX0Pt?: number
    baselineY0Pt?: number
    baselineX1Pt?: number
    baselineY1Pt?: number
    orientedHPt?: number
    rtl: boolean
  }>
}

interface PaintStyleInput {
  font: string
  color: string
  decoration?: string
  smallCaps: boolean
  shift?: number
  letterSpacing?: number
  scale?: number
  outline?: number
  shadows?: TextShadow[]
  ascent?: number
  descent?: number
}

interface SvgOverlayInput {
  xPx: number
  yPx: number
  wPx: number
  hPx: number
  svg: string
}

type PdfPaintItem =
  | Exclude<PaintItem, { t: 'text' | 'group' }>
  | (Extract<PaintItem, { t: 'text' }> & { invisible?: boolean })
  | (Omit<Extract<PaintItem, { t: 'group' }>, 'items'> & { items: PdfPaintItem[] })

interface PdfPageInput {
  widthPt: number
  heightPt: number
  scaleX: number
  scaleY: number
  offsetXPt: number
  offsetYPt: number
  clipRectPx?: [number, number, number, number]
  items: PdfPaintItem[]
  svgs: SvgOverlayInput[]
  /** What's drawn over the SVGs. */
  front?: PdfPaintItem[]
}

const utf8Decoder = new TextDecoder('utf-8', { fatal: false })
const utf8Encoder = new TextEncoder()

function isJpeg(bytes: Uint8Array): boolean {
  return bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff
}

function isPng(bytes: Uint8Array): boolean {
  return (
    bytes.length >= 8 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47 &&
    bytes[4] === 0x0d &&
    bytes[5] === 0x0a &&
    bytes[6] === 0x1a &&
    bytes[7] === 0x0a
  )
}

function isSvg(bytes: Uint8Array, mime: string): boolean {
  if (mime.toLowerCase().includes('svg')) return true
  const head = utf8Decoder.decode(bytes.subarray(0, 256)).trimStart().replace(/^\uFEFF/, '')
  return head.startsWith('<svg') || (head.startsWith('<?xml') && head.includes('<svg'))
}

function guessImageMime(bytes: Uint8Array, hint: string): string {
  const format = pictureFormat(bytes, hint)
  return format ? PICTURE_MIME[format] : hint || 'image/png'
}

/** Pictures bigger than this that the worker's createImageBitmap refused are tried again on the main thread. */
const RETRY_NATIVE_PIXELS = 16_000_000

/** Formats the web view's own decoder is tried on first; the rest go straight to decodePicture. */
const NATIVE_FIRST = new Set(['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'image/bmp', 'image/x-icon', 'image/avif'])

/**
 * The picture's pixels. `nativeFailed` says the web view's own decoder already refused these bytes
 * (in the media worker), so it isn't asked again.
 */
export async function decodeImageToRgba(bytes: Uint8Array, hint: string, nativeFailed = false): Promise<{ data: Uint8ClampedArray; width: number; height: number }> {
  const mime = guessImageMime(bytes, hint)
  if (!nativeFailed && typeof createImageBitmap === 'function' && typeof OffscreenCanvas !== 'undefined' && NATIVE_FIRST.has(mime)) {
    try {
      const bitmap = await createImageBitmap(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: mime }))
      try {
        const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
        const ctx = canvas.getContext('2d')!
        ctx.drawImage(bitmap, 0, 0)
        return ctx.getImageData(0, 0, bitmap.width, bitmap.height)
      } finally {
        bitmap.close()
      }
    } catch {
      // decodePicture below tries the <img> path and Writan's own decoders.
    }
  }
  // TIFF, HEIC and metafiles the web view can't read, SVG, and anything createImageBitmap refused.
  const canvas = await decodePicture(bytes, hint)
  try {
    return canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height)
  } finally {
    canvas.width = canvas.height = 0
  }
}

async function encodeRgba(rgba: { data: Uint8ClampedArray; width: number; height: number }, type: 'image/png' | 'image/jpeg'): Promise<Uint8Array> {
  const quality = type === 'image/jpeg' ? 0.92 : undefined
  const pixels =
    rgba.data instanceof Uint8ClampedArray && rgba.data.buffer instanceof ArrayBuffer
      ? (rgba.data as Uint8ClampedArray<ArrayBuffer>)
      : new Uint8ClampedArray(rgba.data)
  if (typeof OffscreenCanvas !== 'undefined') {
    const canvas = new OffscreenCanvas(rgba.width, rgba.height)
    try {
      const ctx = canvas.getContext('2d')!
      ctx.putImageData(new ImageData(pixels, rgba.width, rgba.height), 0, 0)
      const blob = await canvas.convertToBlob({ type, quality })
      return new Uint8Array(await blob.arrayBuffer())
    } finally {
      canvas.width = canvas.height = 0
    }
  }
  const canvas = document.createElement('canvas')
  try {
    canvas.width = rgba.width
    canvas.height = rgba.height
    const ctx = canvas.getContext('2d')!
    ctx.putImageData(new ImageData(pixels, rgba.width, rgba.height), 0, 0)
    const blob = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('Failed to encode image.'))), type, quality),
    )
    return new Uint8Array(await blob.arrayBuffer())
  } finally {
    canvas.width = canvas.height = 0
  }
}

/**
 * A picture PDF can't hold as it is (WebP, GIF, HEIC, TIFF, AVIF, BMP) as PNG or JPEG. Opaque
 * photos (HEIC, WebP, AVIF) become JPEG, as the canvas export made them: PNG would make a phone
 * photo's PDF many times bigger.
 */
async function convertRasterForPdf(
  bytes: Uint8Array,
  hint: string,
  signal?: AbortSignal,
): Promise<{ bytes: Uint8Array; mime: 'image/png' | 'image/jpeg' | 'image/x-writan-deflate'; width: number; height: number }> {
  const guessedMime = guessImageMime(bytes, hint)
  if (guessedMime === 'image/tiff') {
    const { deflatedTiffStrip, tiffToPng } = await import('../images/tiff')
    signal?.throwIfAborted()
    const strip = deflatedTiffStrip(bytes)
    if (strip) {
      // WDF1, little-endian width and height, channels and the original zlib stream.
      const packed = new Uint8Array(13 + strip.data.length)
      packed.set(utf8Encoder.encode('WDF1'))
      const header = new DataView(packed.buffer)
      header.setUint32(4, strip.width, true)
      header.setUint32(8, strip.height, true)
      packed[12] = strip.channels
      packed.set(strip.data, 13)
      return { bytes: packed, mime: 'image/x-writan-deflate', width: strip.width, height: strip.height }
    }
    try {
      const png = await tiffToPng(bytes, signal)
      return { bytes: png.bytes, mime: png.type, width: png.width, height: png.height }
    } catch (err) {
      if (signal?.aborted) throw err
      // Safari can read some TIFFs the bundled decoder cannot.
    }
  }
  const photo = guessedMime === 'image/heic' || guessedMime === 'image/webp' || guessedMime === 'image/avif'
  // Whether the web view's createImageBitmap already refused these bytes, in the media worker or
  // here. It's the same decoder either way, so it isn't asked again: the fallback goes straight to
  // the <img> path and Writan's own decoders. A worker that failed for another reason (it didn't
  // start, or has no OffscreenCanvas) leaves the main thread's createImageBitmap to try.
  let nativeFailed = false
  if (typeof Worker !== 'undefined' && NATIVE_FIRST.has(guessedMime)) {
    try {
      const copy = toTransferCopy(bytes)
      const res = await callMediaWorker({ kind: 'convertRaster', bytes: copy, mime: guessedMime, photo }, [copy.buffer], signal)
      if (res.kind === 'convertRaster') {
        return { bytes: res.bytes, mime: res.mime, width: res.width, height: res.height }
      }
      // A refusal of a big picture may be the bitmap not fitting in the worker's memory, not the
      // bytes: the main thread tries it again. A smaller one's refusal is the bytes.
      const dims = rasterDimensions(bytes)
      nativeFailed = res.kind === 'undecodable' && !!dims && dims.width * dims.height <= RETRY_NATIVE_PIXELS
    } catch (err) {
      if (signal?.aborted) throw err
    }
  }
  if (!nativeFailed && !photo && typeof createImageBitmap === 'function' && typeof OffscreenCanvas !== 'undefined' && NATIVE_FIRST.has(guessedMime)) {
    try {
      const bitmap = await createImageBitmap(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: guessedMime }))
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
      try {
        canvas.getContext('2d')!.drawImage(bitmap, 0, 0)
        const blob = await canvas.convertToBlob({ type: 'image/png' })
        return { bytes: new Uint8Array(await blob.arrayBuffer()), mime: 'image/png', width: bitmap.width, height: bitmap.height }
      } finally {
        bitmap.close()
        canvas.width = canvas.height = 0
      }
    } catch {
      // Fall through to the full decode below.
    }
  }
  const rgba = await decodeImageToRgba(bytes, hint, nativeFailed)
  const mime = photo && isOpaqueRgba(rgba.data) ? 'image/jpeg' : 'image/png'
  return { bytes: await encodeRgba(rgba, mime), mime, width: rgba.width, height: rgba.height }
}

function pngDimensions(bytes: Uint8Array): { width: number; height: number } | null {
  if (!isPng(bytes) || bytes.length < 24) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  return { width: view.getUint32(16, false), height: view.getUint32(20, false) }
}

async function rasterizeSvgToPng(bytes: Uint8Array, scale = 4): Promise<Uint8Array> {
  const url = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: 'image/svg+xml' }))
  const canvas = document.createElement('canvas')
  try {
    const img = new Image()
    img.src = url
    await img.decode()
    // No bigger than 4096 pixels a side: a browser won't make a canvas much bigger than that.
    const fit = Math.min(scale, 4096 / Math.max(img.naturalWidth || 128, img.naturalHeight || 128))
    const w = Math.max(1, Math.round((img.naturalWidth || 128) * fit))
    const h = Math.max(1, Math.round((img.naturalHeight || 128) * fit))
    canvas.width = w
    canvas.height = h
    const ctx = canvas.getContext('2d')!
    ctx.drawImage(img, 0, 0, w, h)
    const pngBlob = await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('Failed to encode SVG PNG fallback.'))), 'image/png'),
    )
    return new Uint8Array(await pngBlob.arrayBuffer())
  } finally {
    canvas.width = canvas.height = 0
    URL.revokeObjectURL(url)
  }
}

/** The elements crates/office-pdf/src/svg_path.rs draws; anything else goes through the browser. */
const VECTOR_SVG_ELEMENTS = new Set(['svg', 'g', 'symbol', 'a', 'use', 'defs', 'title', 'desc', 'metadata', 'path', 'rect', 'line', 'circle', 'ellipse', 'text'])

function svgNeedsRasterFallback(bytes: Uint8Array): boolean {
  const text = utf8Decoder.decode(bytes)
  if (/<!DOCTYPE|url\(\s*['"]?\s*#|\sclass\s*=/i.test(text) || RASTER_TEXT_RE.test(svgText(text))) return true
  for (const [, name] of text.matchAll(/<(?:[^:<>\s/!?]+:)?([A-Za-z][\w.-]*)/g)) {
    if (!VECTOR_SVG_ELEMENTS.has(name)) return true
  }
  return false
}

/** The text an SVG shows, roughly: enough to choose fonts and spot characters they lack. */
function svgText(svg: string): string {
  return svg.replace(/<[^>]*>/g, ' ')
}

function jpegExifOrientation(bytes: Uint8Array): number {
  if (!isJpeg(bytes)) return 1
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
    if (
      marker === 0xe1 &&
      len >= 16 &&
      bytes[i + 2] === 0x45 &&
      bytes[i + 3] === 0x78 &&
      bytes[i + 4] === 0x69 &&
      bytes[i + 5] === 0x66 &&
      bytes[i + 6] === 0x00 &&
      bytes[i + 7] === 0x00
    ) {
      const tiffStart = i + 8
      const view = new DataView(bytes.buffer, bytes.byteOffset + tiffStart, i + len - tiffStart)
      if (view.byteLength >= 8) {
        const tag = view.getUint16(0, false)
        const le = tag === 0x4949 ? true : tag === 0x4d4d ? false : null
        if (le !== null && view.getUint16(2, le) === 42) {
          const ifd = view.getUint32(4, le)
          if (ifd + 2 <= view.byteLength) {
            const count = Math.min(128, view.getUint16(ifd, le))
            for (let k = 0; k < count; k++) {
              const entry = ifd + 2 + k * 12
              if (entry + 12 > view.byteLength) break
              if (view.getUint16(entry, le) === 0x0112 && view.getUint16(entry + 2, le) === 3 && view.getUint32(entry + 4, le) === 1) {
                const val = view.getUint16(entry + 8, le)
                if (val >= 1 && val <= 8) return val
              }
            }
          }
        }
      }
    }
    i += len
  }
  return 1
}

function jpegDimensions(bytes: Uint8Array): { width: number; height: number } | null {
  if (!isJpeg(bytes)) return null
  const orientation = jpegExifOrientation(bytes)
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
    if ((marker >= 0xc0 && marker <= 0xc3) || (marker >= 0xc5 && marker <= 0xc7) || (marker >= 0xc9 && marker <= 0xcb) || (marker >= 0xcd && marker <= 0xcf)) {
      if (len >= 7) {
        const height = (bytes[i + 3] << 8) | bytes[i + 4]
        const width = (bytes[i + 5] << 8) | bytes[i + 6]
        return orientation >= 5 && orientation <= 8 ? { width: height, height: width } : { width, height }
      }
    }
    i += len
  }
  return null
}

async function resolveImageDimensions(bytes: Uint8Array, mime: string): Promise<{ width: number; height: number }> {
  const png = pngDimensions(bytes)
  if (png && png.width > 0 && png.height > 0) return png
  const jpg = jpegDimensions(bytes)
  if (jpg && jpg.width > 0 && jpg.height > 0) return jpg
  if (typeof createImageBitmap === 'function') {
    try {
      const bm = await createImageBitmap(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: mime }))
      try {
        return { width: bm.width, height: bm.height }
      } finally {
        bm.close()
      }
    } catch {
      // Fallback below
    }
  }
  const rgba = await decodeImageToRgba(bytes, mime)
  return { width: rgba.width, height: rgba.height }
}

type PaintStyles = Pick<StyleSheet, 'style'>

/** Draws the items' shadows and other effects as pictures (effects.ts), once any has one. */
function effectsFor(styles: PaintStyles, lookup: MediaLookup, extra: Map<string, Uint8Array>) {
  let drawer: EffectPictures | undefined
  return {
    /** The items with pictures in their place, which `draw` then draws. */
    replace(items: PaintItem[]): PaintItem[] {
      if (!drawer) {
        if (!hasEffects(items)) return items
        pdfEngineClient.start()
        drawer = new EffectPictures(styles, lookup, extra, (text) => !RASTER_TEXT_RE.test(text), packMask)
      }
      return drawer.replace(items)
    },
    draw: async (signal?: AbortSignal) => drawer?.draw(signal),
    dispose: () => drawer?.dispose(),
  }
}

const hasEffects = (items: PaintItem[]): boolean =>
  items.some((it) => it.t === 'group' && (!!(it.tint || it.blur || it.soft || it.fade) || hasEffects(it.items)))

type MediaLookup = (id: string) => { bytes: Uint8Array | undefined; type: string } | null

interface CollectContext {
  usedStyleIds: Set<number>
  texts: string[]
  mediaKeys: Set<string>
  hasSvg: boolean
}

function walkItems(items: PaintItem[], ctx: CollectContext) {
  for (const it of items) {
    if (it.t === 'text') {
      ctx.usedStyleIds.add(it.s)
      if (it.text) ctx.texts.push(it.text)
    } else if (it.t === 'group') {
      walkItems(it.items, ctx)
    } else {
      const media = mediaOf(it)
      if (media) ctx.mediaKeys.add(media)
    }
  }
}

function buildStyleTable(styleSheet: PaintStyles, usedStyleIds: Set<number>): { all: PaintStyleInput[]; used: PaintStyleInput[] } {
  let maxId = -1
  for (const id of usedStyleIds) if (id > maxId) maxId = id
  const fallback: PaintStyleInput = { font: '16px "Liberation Sans", sans-serif', color: '#000000', smallCaps: false }
  const all: PaintStyleInput[] = []
  const used: PaintStyleInput[] = []
  for (let i = 0; i <= maxId; i++) {
    const resolved = styleSheet.style(i)
    if (resolved) {
      const entry: PaintStyleInput = {
        font: resolved.style.font,
        color: resolved.style.color,
        decoration: resolved.style.decoration,
        smallCaps: !!resolved.style.smallCaps,
        shift: resolved.style.shift,
        letterSpacing: resolved.style.letterSpacing,
        scale: resolved.style.scale,
        outline: resolved.style.outline,
        shadows: resolved.style.shadows,
        ascent: resolved.ascent,
        descent: resolved.descent,
      }
      all.push(entry)
      if (usedStyleIds.has(i)) used.push(entry)
    } else {
      all.push(fallback)
    }
  }
  return { all, used }
}

/** Puts the recolored pictures among `keys` in `extra`. */
async function recolorPictures(keys: Set<string>, lookup: MediaLookup, extra: Map<string, Uint8Array>, signal?: AbortSignal) {
  const recolored = [...keys].filter((id) => pictureOf(id).recolor)
  await mapWithConcurrency(
    recolored,
    MEDIA_CONCURRENCY,
    async (id) => {
      const { id: from, recolor } = pictureOf(id)
      const found = lookup(from)
      const made = found?.bytes?.length ? await recolorPicture(found.bytes, found.type, recolor!, true, signal).catch(() => null) : null
      if (made) extra.set(id, made.bytes)
    },
    signal,
  )
}

async function resolveMediaPack(
  keys: Set<string>,
  lookup: MediaLookup,
  extraEntries: ReadonlyMap<string, Uint8Array> = new Map(),
  signal?: AbortSignal,
): Promise<{ pack: Uint8Array; hasSvg: boolean }> {
  const keyList = [...keys]
  const prepared = await mapWithConcurrency(
    keyList,
    MEDIA_CONCURRENCY,
    async (id): Promise<{ entry: [string, Uint8Array] | null; hasSvg: boolean }> => {
      const extra = extraEntries.get(id)
      if (extra) return { entry: [id, extra], hasSvg: false }
      // A recolored one that's here couldn't be, so it shows as it is, if it does at all.
      const found = lookup(pictureOf(id).id)
      if (!found?.bytes?.length) return { entry: null, hasSvg: false }
      let raw = { bytes: found.bytes, type: found.type }
      // A Windows metafile goes in as the SVG it's drawn as.
      const format = pictureFormat(raw.bytes, raw.type)
      if (format === 'emf' || format === 'wmf') {
        const { metafileToSvg } = await import('../images/metafile')
        const drawn = await metafileToSvg(raw.bytes, signal).catch(() => null)
        if (!drawn) return { entry: null, hasSvg: false }
        raw = { bytes: drawn.svg, type: PICTURE_MIME.svg }
      }
      if (isSvg(raw.bytes, raw.type)) {
        if (svgNeedsRasterFallback(raw.bytes)) {
          try {
            return { entry: [id, await rasterizeSvgToPng(raw.bytes)], hasSvg: false }
          } catch {
            // Fall back to direct SVG path parser if browser rasterization fails.
          }
        }
        return { entry: [id, raw.bytes], hasSvg: true }
      }
      if (isJpeg(raw.bytes) || isPng(raw.bytes)) {
        return { entry: [id, raw.bytes], hasSvg: false }
      }
      try {
        const converted = await convertRasterForPdf(raw.bytes, raw.type, signal)
        return { entry: [id, converted.bytes], hasSvg: false }
      } catch (err) {
        if (signal?.aborted) throw err
        // Skip unreadable image rather than crashing export.
        return { entry: null, hasSvg: false }
      }
    },
    signal,
  )
  const entries: Array<[string, Uint8Array]> = []
  let hasSvg = false
  for (const item of prepared) {
    if (item.hasSvg) hasSvg = true
    if (item.entry) entries.push(item.entry)
  }
  return { pack: packBlobs(entries), hasSvg }
}

/**
 * Characters outside what the bundled PDF fonts (Liberation, Carlito, Caladea, Noto Sans, Noto Sans
 * Arabic, Noto Sans Math) cover: CJK, Indic, Thai, emoji and the rest. Text with any of them is drawn
 * by the browser with the system's fonts, as the canvas export did, over invisible searchable text.
 */
const RASTER_TEXT_RE =
  /[^\u0000-\u052F\u0591-\u05EE\u05F0-\u06FF\u0750-\u077F\u0870-\u08FF\u1AB0-\u1ACE\u1C80-\u1C88\u1D00-\u208E\u2090-\u209C\u20A0-\u20C0\u20D0-\u20DC\u20E1\u20E5-\u215F\u2183\u2184\u2189\u2190-\u21AE\u21B0-\u21E5\u21F1\u21F2\u21F4-\u22FF\u2302\u2308-\u230B\u2310\u2319\u231C-\u2321\u2336-\u237A\u237C\u2395\u239B-\u23B6\u23D0\u23DC-\u23E1\u2474\u2475\u2500\u2502\u250C\u2510\u2514\u2518\u251C\u2524\u252C\u2534\u253C\u2550-\u256C\u2580\u2584\u2588\u258C\u2590-\u2593\u25A0\u25A1\u25AA-\u25AC\u25AF\u25B2\u25B3\u25B7\u25BA\u25BC\u25BD\u25C1\u25C4\u25CA-\u25CC\u25CF-\u25D9\u25E6\u25FB\u263A-\u263C\u263F-\u2647\u2660\u2663\u2665\u2666\u2669-\u266F\u27C0-\u27FF\u2900-\u2AFF\u2B0E-\u2B11\u2B30-\u2B4C\u2C60-\u2C7F\u2DE0-\u2E5D\uA640-\uA69F\uA700-\uA7FF\uFB00-\uFB12\uFB1D-\uFE0F\uFE20-\uFE2F\uFE70-\uFEFF\uFFFC\uFFFD\u{1D400}-\u{1D7FF}\u{1EE00}-\u{1EEF1}]/u

let textProbeCtx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null = null

type TextOverlayMeta = { key: string; offsetX: number; offsetY: number; width: number; height: number }

// Check the painted pixels too. A color font can supply its own colors even in a mixed run.
function textMask(
  ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D,
  width: number,
  height: number,
): Promise<Uint8Array> | undefined {
  const fill = ctx.fillStyle
  if (typeof fill !== 'string' || !INK_RE.test(fill)) return
  const [r, g, b] = rgbOf(fill)
  const pixels = ctx.getImageData(0, 0, width, height).data
  // Compact in place before handing the coverage to the compressor.
  const alpha = new Uint8Array(pixels.buffer, pixels.byteOffset, width * height)
  for (let i = 0, j = 0; i < pixels.length; i += 4) {
    const a = pixels[i + 3]
    // Allow one rounding step in the canvas's premultiplied color channels.
    if (a && (Math.abs(pixels[i] - r) * a > 255 || Math.abs(pixels[i + 1] - g) * a > 255 || Math.abs(pixels[i + 2] - b) * a > 255)) return
    alpha[j++] = a
  }
  return packMask(alpha, width, height, fill)
}

const INK_RE = /^#[0-9a-f]{6}$/i

function rgbOf(ink: string): [number, number, number] {
  const rgb = parseInt(ink.slice(1), 16)
  return [rgb >> 16, (rgb >> 8) & 255, rgb & 255]
}

// WAM1, little-endian width and height, RGB ink, then zlib-compressed 8-bit coverage.
function packMask(alpha: Uint8Array<ArrayBuffer>, width: number, height: number, ink: string): Promise<Uint8Array> | undefined {
  if (typeof CompressionStream === 'undefined' || !INK_RE.test(ink)) return
  // Keep only compressed coverage while collecting the document's media.
  const stream = new CompressionStream('deflate')
  const writer = stream.writable.getWriter()
  const output = new Response(stream.readable).arrayBuffer()
  return Promise.all([output, writer.write(alpha), writer.close()]).then(([compressed]) => {
    const mask = new Uint8Array(15 + compressed.byteLength)
    mask.set(utf8Encoder.encode('WAM1'))
    const header = new DataView(mask.buffer)
    header.setUint32(4, width, true)
    header.setUint32(8, height, true)
    mask.set(rgbOf(ink), 12)
    mask.set(new Uint8Array(compressed), 15)
    return mask
  })
}

async function renderTextOverlay(
  text: string,
  font: string,
  color: string,
  widthPx: number,
  ascent: number,
  descent: number,
  rtl: boolean,
  letterSpacing: number,
  stretch: number,
  outline: number,
  shadows: TextShadow[],
  shadowsOnly: boolean,
  ink?: TextInk,
): Promise<{ bytes: Uint8Array; offsetX: number; offsetY: number; width: number; height: number }> {
  const scale = 4
  const probe = (textProbeCtx ??= (typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(1, 1) : document.createElement('canvas')).getContext('2d')!)
  probe.font = font
  probe.textBaseline = 'alphabetic'
  const metrics = probe.measureText(text)
  // Spaced letters are placed one by one: not every web view's canvas can space them itself.
  const letters = letterSpacing ? Array.from(text) : []
  const measuredW = metrics.width * stretch + letters.length * letterSpacing
  const boxW = Math.max(1, widthPx > 0 ? widthPx : measuredW)
  let sx = 1
  let drawX = 0
  if (widthPx > 0 && measuredW > 0) {
    if (measuredW > widthPx * 1.005) sx = Math.max(0.5, widthPx / measuredW)
    else if (rtl && widthPx - measuredW > 0.5) drawX = widthPx - measuredW
  }
  const reach = shadowReach(shadows)
  const padLeft = reach + Math.max(0, Math.ceil((metrics.actualBoundingBoxLeft ?? 0) * stretch * sx + outline / 2 + 1))
  const padRight = reach + Math.max(0, Math.ceil(Math.max(drawX + ((metrics.actualBoundingBoxRight ?? metrics.width) * stretch + letters.length * letterSpacing) * sx + outline / 2, boxW) - boxW + 1))
  const topPx = reach + Math.max(ascent, Math.ceil((metrics.actualBoundingBoxAscent ?? ascent) + 1))
  const botPx = reach + Math.max(descent, Math.ceil((metrics.actualBoundingBoxDescent ?? descent) + 1))
  const width = boxW + padLeft + padRight
  const height = topPx + botPx
  const cw = Math.max(1, Math.ceil(width * scale))
  const ch = Math.max(1, Math.ceil(height * scale))
  const canvas = typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(cw, ch) : document.createElement('canvas')
  if (!('convertToBlob' in canvas)) {
    canvas.width = cw
    canvas.height = ch
  }
  let encoded: Promise<Uint8Array>
  try {
    const ctx = canvas.getContext('2d', { willReadFrequently: true })!
    ctx.scale(scale, scale)
    ctx.translate(padLeft + drawX, topPx)
    if (sx * stretch !== 1) ctx.scale(sx * stretch, 1)
    ctx.font = font
    ctx.fillStyle = ctx.strokeStyle = (ink && textInk(ctx, ink, scale)) || color || '#000000'
    ctx.lineWidth = outline
    ctx.textBaseline = 'alphabetic'
    let hollow = false
    const draw = (s: string, x: number) => (hollow ? ctx.strokeText(s, x, 0) : ctx.fillText(s, x, 0))
    const drawAll = () => {
      if (!letters.length) return draw(text, 0)
      // The space between letters isn't stretched with them.
      const space = letterSpacing / stretch
      let before = ''
      for (const [i, letter] of letters.entries()) {
        const at = ctx.measureText(before).width + i * space
        before += letter
        draw(letter, rtl ? measuredW / stretch - at - space - ctx.measureText(letter).width : at)
      }
    }
    drawShadows(ctx, shadows, scale, drawAll)
    hollow = outline > 0
    if (!shadowsOnly) drawAll()
    encoded = textMask(ctx, cw, ch) ?? ('convertToBlob' in canvas
      ? canvas.convertToBlob({ type: 'image/png' }).then(async (blob) => new Uint8Array(await blob.arrayBuffer()))
      : encodeCanvas(canvas, 'image/png'))
  } finally {
    canvas.width = canvas.height = 0
  }
  return { bytes: await encoded, offsetX: -padLeft, offsetY: -topPx, width, height }
}

/**
 * The gradient that fills text, and the box it goes over from where the text starts, on its baseline. For a
 * pattern, the color of its dots, the first square, the color behind them, and their outline.
 */
type TextInk = [css: string, x: number, y: number, w: number, h: number, behind?: string, dots?: string]
type InkedGroup = Extract<PaintItem, { t: 'group' }>

const inkOf = (group: InkedGroup | undefined, item: { x: number }, baseline: number): TextInk | undefined =>
  group?.ink && (group.behind && group.path && group.tile
    ? [group.ink[0], group.ink[1] - item.x, group.ink[1] - baseline, group.tile, group.tile, group.behind, group.path]
    : [group.ink[0], -item.x, -baseline, group.w, group.h])

/** What fills text on a canvas drawn `scale` times as big. */
function textInk(ctx: OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D, [css, x, y, w, h, behind, dots]: TextInk, scale: number) {
  if (!behind || !dots) return gradientInk(ctx, css, x, y, w, h)
  const square = document.createElement('canvas')
  square.width = square.height = Math.round(w * scale)
  const to = square.getContext('2d')!
  to.fillStyle = behind
  to.fillRect(0, 0, square.width, square.height)
  to.scale(square.width / w, square.height / h)
  to.fillStyle = css
  to.fill(new Path2D(dots))
  const pattern = ctx.createPattern(square, 'repeat')
  pattern?.setTransform(new DOMMatrix([w / square.width, 0, 0, h / square.height, x, y]))
  return pattern
}

interface PendingTextOverlay {
  cacheKey: string
  mediaKey: string
  text: string
  font: string
  color: string
  widthPx: number
  ascent: number
  descent: number
  rtl: boolean
  letterSpacing: number
  stretch: number
  outline: number
  shadows: TextShadow[]
  shadowsOnly: boolean
  ink?: TextInk
}

const overlayKey = (item: Extract<PaintItem, { t: 'text' }>, style?: PaintStyle, ink?: TextInk) =>
  [item.text, style?.font, style?.color, item.w, item.rtl ? 1 : 0, style?.letterSpacing, style?.scale, style?.outline, style?.shadows?.join(), ink].join('\0')

function collectPendingTextOverlays(
  items: PaintItem[],
  styleSheet: PaintStyles,
  overlayCache: Map<string, TextOverlayMeta>,
  seen: Set<string>,
  pending: PendingTextOverlay[],
  nextIndex: { value: number },
  inked?: InkedGroup,
) {
  for (const item of items) {
    if (item.t === 'group') {
      collectPendingTextOverlays(item.items, styleSheet, overlayCache, seen, pending, nextIndex, item.ink ? item : inked)
      continue
    }
    if (item.t !== 'text') continue
    const resolved = styleSheet.style(item.s)
    const raster = RASTER_TEXT_RE.test(item.text)
    if (!raster && !resolved?.style.shadows) continue
    const color = resolved?.style.color ?? '#000000'
    if (color === 'transparent') continue
    const font = resolved?.style.font ?? '16px sans-serif'
    const ink = inkOf(inked, item, item.y - (resolved?.style.shift ?? 0))
    const cacheKey = overlayKey(item, resolved?.style, ink)
    if (overlayCache.has(cacheKey) || seen.has(cacheKey)) continue
    seen.add(cacheKey)
    const fontSize = parseFloat(/(\d+(?:\.\d+)?)px/.exec(font)?.[1] ?? '16') || 16
    const ascent = resolved?.ascent ?? fontSize * 0.85
    const descent = resolved?.descent ?? fontSize * 0.25
    pending.push({
      cacheKey,
      mediaKey: `__wpdf_text_${nextIndex.value++}`,
      text: item.text,
      font,
      color,
      widthPx: item.w,
      ascent,
      descent,
      rtl: !!item.rtl,
      letterSpacing: resolved?.style.letterSpacing ?? 0,
      stretch: resolved?.style.scale ?? 1,
      outline: resolved?.style.outline ?? 0,
      shadows: resolved?.style.shadows ?? [],
      shadowsOnly: !raster,
      ink,
    })
  }
}

function applyTextOverlays(
  items: PaintItem[],
  styleSheet: PaintStyles,
  ctx: CollectContext,
  overlayCache: Map<string, TextOverlayMeta>,
  inked?: InkedGroup,
): PdfPaintItem[] {
  const out: PdfPaintItem[] = []
  for (const item of items) {
    if (item.t === 'group') {
      out.push({ ...item, items: applyTextOverlays(item.items, styleSheet, ctx, overlayCache, item.ink ? item : inked) })
      continue
    }
    const resolved = item.t === 'text' ? styleSheet.style(item.s) : undefined
    const raster = item.t === 'text' && RASTER_TEXT_RE.test(item.text)
    if (item.t !== 'text' || (!raster && !resolved?.style.shadows)) {
      out.push(item)
      continue
    }
    const color = resolved?.style.color ?? '#000000'
    if (color === 'transparent') {
      out.push(item)
      continue
    }
    const baseline = item.y - (resolved?.style.shift ?? 0)
    const cacheKey = overlayKey(item, resolved?.style, inkOf(inked, item, baseline))
    const meta = overlayCache.get(cacheKey)!
    ctx.mediaKeys.add(meta.key)
    out.push({
      t: 'image',
      media: meta.key,
      x: item.x + meta.offsetX,
      y: baseline + meta.offsetY,
      w: meta.width,
      h: meta.height,
    })
    out.push(raster ? { ...item, invisible: true } : item)
  }
  return out
}

async function prepareTextOverlays(
  items: PaintItem[],
  styleSheet: PaintStyles,
  ctx: CollectContext,
  extraMedia: Map<string, Uint8Array>,
  overlayCache = new Map<string, TextOverlayMeta>(),
  signal?: AbortSignal,
): Promise<PdfPaintItem[]> {
  const pending: PendingTextOverlay[] = []
  collectPendingTextOverlays(items, styleSheet, overlayCache, new Set(), pending, { value: extraMedia.size })
  if (pending.length) {
    let lastYield = performance.now()
    const rendered = await mapWithConcurrency(
      pending,
      TEXT_CONCURRENCY,
      async (job) => {
        if (performance.now() - lastYield > 10) {
          await yieldToMain()
          lastYield = performance.now()
        }
        return renderTextOverlay(job.text, job.font, job.color, job.widthPx, job.ascent, job.descent, job.rtl, job.letterSpacing, job.stretch, job.outline, job.shadows, job.shadowsOnly, job.ink)
      },
      signal,
    )
    for (let i = 0; i < pending.length; i++) {
      const job = pending[i]
      const overlay = rendered[i]
      extraMedia.set(job.mediaKey, overlay.bytes)
      overlayCache.set(job.cacheKey, {
        key: job.mediaKey,
        offsetX: overlay.offsetX,
        offsetY: overlay.offsetY,
        width: overlay.width,
        height: overlay.height,
      })
    }
  }
  return applyTextOverlays(items, styleSheet, ctx, overlayCache)
}

function itemBounds(item: Exclude<PdfPaintItem, { t: 'text' }>): Box {
  switch (item.t) {
    case 'rect':
    case 'image':
    case 'tile':
      return [item.x, item.y, item.x + item.w, item.y + item.h]
    case 'group': {
      const pad = item.rot ? Math.hypot(item.w, item.h) * 0.5 : 0
      return [item.x - pad, item.y - pad, item.x + item.w + pad, item.y + item.h + pad]
    }
    case 'line':
      return [
        Math.min(item.x1, item.x2) - item.w, Math.min(item.y1, item.y2) - item.w,
        Math.max(item.x1, item.x2) + item.w, Math.max(item.y1, item.y2) + item.w,
      ]
    case 'path': {
      const nums = item.d.match(/-?\d+(?:\.\d+)?/g)
      const hasRel = /[mlhvcsqt]/.test(item.d)
      const radius = !nums?.length
        ? 64
        : hasRel
          ? nums.reduce((acc, n) => acc + Math.abs(Number(n)), 24)
          : Math.max(24, ...nums.map((n) => Math.abs(Number(n))))
      return [item.x - radius, item.y - radius, item.x + radius, item.y + radius]
    }
  }
}

type AffineTransform = [number, number, number, number, number, number]

function thenLocal(parent: AffineTransform, child: AffineTransform): AffineTransform {
  const [a, b, c, d, e, f] = parent
  const [g, h, i, j, k, l] = child
  return [a * g + c * h, b * g + d * h, a * i + c * j, b * i + d * j, a * k + c * l + e, b * k + d * l + f]
}

const IDENTITY: AffineTransform = [1, 0, 0, 1, 0, 0]

function translateTransform(x: number, y: number): AffineTransform {
  return [1, 0, 0, 1, x, y]
}

function groupTransform(item: Extract<PdfPaintItem, { t: 'group' }>): AffineTransform {
  const degrees = ((item.rot ?? 0) * Math.PI) / 180
  const sin = Math.sin(degrees)
  const cos = Math.cos(degrees)
  let transform = thenLocal(translateTransform(item.x + item.w / 2, item.y + item.h / 2), [cos, sin, -sin, cos, 0, 0])
  transform = thenLocal(transform, [item.fh ? -1 : 1, 0, 0, item.fv ? -1 : 1, 0, 0])
  return thenLocal(transform, translateTransform(-item.w / 2, -item.h / 2))
}

type Point = [number, number]
type Box = [number, number, number, number]

function applyTransform(t: AffineTransform, x: number, y: number): Point {
  return [t[0] * x + t[2] * y + t[4], t[1] * x + t[3] * y + t[5]]
}

/** The box `[x0, y0, x1, y1]` in `t`'s local space, as a page-space quadrilateral. */
function transformedRect(t: AffineTransform, [x0, y0, x1, y1]: Box): Point[] {
  return [applyTransform(t, x0, y0), applyTransform(t, x1, y0), applyTransform(t, x1, y1), applyTransform(t, x0, y1)]
}

function doubledArea(polygon: readonly Point[]): number {
  let sum = 0
  for (let i = 0; i < polygon.length; i++) {
    const [x0, y0] = polygon[i]
    const [x1, y1] = polygon[(i + 1) % polygon.length]
    sum += x0 * y1 - x1 * y0
  }
  return sum
}

/** Sutherland–Hodgman: the part of `subject` inside the convex polygon `clip`, either winding. */
function clipPolygon(subject: readonly Point[], clip: readonly Point[]): Point[] {
  const sign = Math.sign(doubledArea(clip))
  if (!sign) return []
  let out = subject.slice()
  for (let i = 0; i < clip.length && out.length; i++) {
    const [ax, ay] = clip[i]
    const [bx, by] = clip[(i + 1) % clip.length]
    const side = ([x, y]: Point) => sign * ((bx - ax) * (y - ay) - (by - ay) * (x - ax))
    const input = out
    out = []
    for (let j = 0; j < input.length; j++) {
      const p = input[j]
      const q = input[(j + 1) % input.length]
      const sp = side(p)
      const sq = side(q)
      if (sp >= 0) out.push(p)
      if ((sp >= 0) !== (sq >= 0)) {
        const t = sp / (sp - sq)
        out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
      }
    }
  }
  return out
}

/** Whether two convex polygons share some area, not just an edge or a corner. */
function overlaps(subject: readonly Point[], region: readonly Point[]): boolean {
  return region.length >= 3 && Math.abs(doubledArea(clipPolygon(subject, region))) > 1e-6
}

const DECORATION_LINES: ReadonlyArray<[string, number]> = [['underline', 0.115], ['line-through', -0.28], ['overline', -0.78]]

/**
 * A box, as `[x0, y0, x1, y1]` in the run's local space, that holds everything a text run can
 * paint, with room to spare. It starts from the font's line box and the decoration lines
 * `draw_decoration` in crates/office-pdf/src/writer.rs strokes, some of which fall outside the line
 * box. Italic overhangs, swashes, stacked accents and tall fallback glyphs can reach past those, so
 * the box grows by at least one font size on every side. Null when the style isn't known.
 */
function textPaintBounds(item: Extract<PdfPaintItem, { t: 'text' }>, styleSheet: StyleSheet): Box | null {
  const resolved = styleSheet.style(item.s)
  if (!resolved) return null
  const match = /(\d+(?:\.\d+)?)(px|pt)\b/.exec(resolved.style.font)
  const size = match ? Number(match[1]) * (match[2] === 'pt' ? 4 / 3 : 1) : 16
  const baseline = item.y - (resolved.style.shift ?? 0)
  const right = item.x + (item.w > 0 ? item.w : Math.max(1, item.text.length) * size)
  let top = baseline - resolved.ascent
  let bottom = baseline + resolved.descent
  const tokens = resolved.style.decoration?.split(/\s+/) ?? []
  const lines = DECORATION_LINES.filter(([kind]) => tokens.includes(kind)).map(([, at]) => baseline + size * at)
  if (lines.length) {
    const thickness = Math.max(size / 16, 0.4)
    const extra = tokens.includes('double') ? 1.8 * thickness : 0
    // A wavy line bends one thickness off its baseline, and every stroke is half its width wider.
    const reach = 1.5 * thickness + 1
    top = Math.min(top, Math.min(...lines) - reach)
    bottom = Math.max(bottom, Math.max(...lines) + extra + reach)
  }
  const margin = Math.max(size, resolved.ascent + resolved.descent, 4)
  return [Math.min(item.x, right) - margin, top - margin, Math.max(item.x, right) + margin, bottom + margin]
}

/**
 * The group's items with text left out where it can't paint in `region`, the page slice narrowed
 * by the clip of every group above, in page space. A line set well above or below its cell's clip,
 * as in a bottom-aligned merged cell taller than its rows, paints nowhere, so PDFium shouldn't find
 * it on that page. The test is loose on purpose (`textPaintBounds`): a run is left out only when
 * nothing it could paint can reach the region, so a line near a break may stay on both pages.
 */
function filterTextToRegion(items: readonly PdfPaintItem[], region: readonly Point[], transform: AffineTransform, styleSheet: StyleSheet): PdfPaintItem[] {
  const out: PdfPaintItem[] = []
  for (const item of items) {
    if (item.t === 'text') {
      const bounds = textPaintBounds(item, styleSheet)
      if (!bounds || overlaps(transformedRect(transform, bounds), region)) out.push(item)
      continue
    }
    if (item.t === 'group') {
      const inner = thenLocal(transform, groupTransform(item))
      const clipped = item.clip ? clipPolygon(region, transformedRect(inner, [0, 0, item.w, item.h])) : region
      out.push({ ...item, items: filterTextToRegion(item.items, clipped, inner, styleSheet) })
      continue
    }
    out.push(item)
  }
  return out
}

const overlapsBox = (a: Box, b: Box) => a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]

/**
 * A sheet's items that show on the page with `box` of the sheet. Text in a cell that crosses the
 * page's edge is left out where it cannot paint, counting the clip of each group it sits in.
 */
function itemsOnPage(items: readonly PdfPaintItem[], box: Box, styleSheet: StyleSheet): PdfPaintItem[] {
  const [x0, y0, x1, y1] = box
  const region: Point[] = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
  const out: PdfPaintItem[] = []
  for (const item of items) {
    if (item.t === 'text') {
      out.push(...filterTextToRegion([item], region, IDENTITY, styleSheet))
      continue
    }
    const bounds = itemBounds(item)
    if (!overlapsBox(bounds, box)) continue
    const inside = bounds[0] >= x0 && bounds[1] >= y0 && bounds[2] <= x1 && bounds[3] <= y1
    if (item.t !== 'group' || inside) {
      out.push(item)
      continue
    }
    const [group] = filterTextToRegion([item], region, IDENTITY, styleSheet)
    if (group.t === 'group' && group.items.length) out.push(group)
  }
  return out
}

/** Whether a page has more than gridlines and white cells. Lines on its edge belong to the next page. */
function hasInk(items: readonly PdfPaintItem[], [x0, y0, x1, y1]: Box): boolean {
  const inner: Box = [x0 + 2, y0 + 2, x1 - 2, y1 - 2]
  return items.some((item) => {
    if (item.t === 'text') return true
    if (item.t === 'line' && item.color === GRIDLINE) return false
    if (item.t === 'rect' && (!item.fill || item.fill === '#ffffff')) return false
    return overlapsBox(itemBounds(item), inner)
  })
}

export async function exportWordToPdf(source: Uint8Array | WordPdfSnapshot, title?: string, signal?: AbortSignal): Promise<Uint8Array> {
  let word: WordPdfSnapshot | WordEngine
  if ('pages' in source) {
    word = source
  } else {
    const { WordEngine } = await import('../../engine/word/engine')
    word = await WordEngine.open(source.length ? source : null)
  }
  const lookup: MediaLookup = (id) => {
    if ('pages' in word) return word.media.get(id) ?? null
    const b = word.doc.media(id)
    return b ? { bytes: b, type: word.doc.mediaType(id) ?? '' } : null
  }
  const extraMedia = new Map<string, Uint8Array>()
  const effects = effectsFor(word.styles, lookup, extraMedia)
  try {
    const count = 'pages' in word ? word.pages.length : word.sizes.length
    const styleSheet = word.styles
    const ctx: CollectContext = { usedStyleIds: new Set(), texts: [], mediaKeys: new Set(), hasSvg: false }
    const overlayCache = new Map<string, TextOverlayMeta>()
    const pages: PdfPageInput[] = []
    // Opening the file already took a while, so breathe before the first page too.
    let lastYield = 'pages' in word ? performance.now() : -Infinity
    for (let i = 0; i < count; i++) {
      if (performance.now() - lastYield > 10) {
        await yieldToMain()
        lastYield = performance.now()
      }
      signal?.throwIfAborted?.()
      const live = word
      let p = 'pages' in live ? live.pages[i] : await live.withFonts(() => live.paintStandalone(i))
      // Better no PDF than one with an empty box for a picture.
      if ('drewWhole' in live && !(await live.drewWhole())) p = await live.withFonts(() => live.paintStandalone(i))
      const drawn = effects.replace(p.items)
      walkItems(drawn, ctx)
      const items = await prepareTextOverlays(drawn, styleSheet, ctx, extraMedia, overlayCache, signal)
      pages.push({
        widthPt: p.width * PX_TO_PT,
        heightPt: p.height * PX_TO_PT,
        scaleX: PX_TO_PT,
        scaleY: PX_TO_PT,
        offsetXPt: 0,
        offsetYPt: 0,
        items,
        svgs: [],
      })
    }
    if (!pages.length) throw new Error('This document has no pages to export.')
    const { all: styles, used } = buildStyleTable(styleSheet, ctx.usedStyleIds)
    const [{ pack: mediaPack, hasSvg }, fontPack] = await Promise.all([
      Promise.all([effects.draw(signal), recolorPictures(ctx.mediaKeys, lookup, extraMedia, signal)]).then(() => resolveMediaPack(ctx.mediaKeys, lookup, extraMedia, signal)),
      loadFontsForDocument(used, ctx.texts, ctx.hasSvg),
    ])
    const finalFontPack = hasSvg && !ctx.hasSvg ? await loadFontsForDocument(used, ctx.texts, true) : fontPack
    const docJson = JSON.stringify({
      pages,
      styles,
      metadata: { title: title || undefined, creator: 'Writan' },
    })
    return await pdfEngineClient.renderDocument(docJson, mediaPack, finalFontPack, signal)
  } finally {
    effects.dispose()
    if ('dispose' in word) word.dispose()
  }
}

export async function exportSlidesToPdf(source: Uint8Array | SlidesPdfSnapshot, title?: string, signal?: AbortSignal): Promise<Uint8Array> {
  signal?.throwIfAborted()
  let engine: SlidesPdfSnapshot | SlidesEngine
  if ('pages' in source) {
    engine = source
  } else {
    const { SlidesEngine } = await import('../../engine/slides/engine')
    engine = await SlidesEngine.open(source.length ? source : null)
  }
  const lookup: MediaLookup = (id) => {
    if ('pages' in engine) return engine.media.get(id) ?? null
    const b = engine.doc.media(id)
    return b ? { bytes: b, type: engine.doc.mediaType(id) ?? '' } : null
  }
  const extraMedia = new Map<string, Uint8Array>()
  const effects = effectsFor(engine.styles, lookup, extraMedia)
  try {
    const ctx: CollectContext = { usedStyleIds: new Set(), texts: [], mediaKeys: new Set(), hasSvg: false }
    const overlayCache = new Map<string, TextOverlayMeta>()
    const wPt = engine.width * PX_TO_PT
    const hPt = engine.height * PX_TO_PT
    const pages: PdfPageInput[] = []
    const count = 'pages' in engine ? engine.pages.length : engine.slides.length
    let lastYield = performance.now()
    for (let i = 0; i < count; i++) {
      if ('slides' in engine && engine.slides[i].hidden) continue
      if (performance.now() - lastYield > 10) {
        await yieldToMain()
        lastYield = performance.now()
      }
      signal?.throwIfAborted()
      const live = engine
      const rawItems = effects.replace('pages' in live ? live.pages[i] : await live.withFonts(() => live.paintItems(i)))
      const firstText = ctx.texts.length
      walkItems(rawItems, ctx)
      // Keep the original display list and nested groups unless this slide needs text masks.
      let items: PdfPaintItem[] = rawItems
      for (let j = firstText; j < ctx.texts.length; j++) {
        if (!RASTER_TEXT_RE.test(ctx.texts[j])) continue
        items = await prepareTextOverlays(rawItems, engine.styles, ctx, extraMedia, overlayCache, signal)
        break
      }
      pages.push({
        widthPt: wPt,
        heightPt: hPt,
        scaleX: PX_TO_PT,
        scaleY: PX_TO_PT,
        offsetXPt: 0,
        offsetYPt: 0,
        items,
        svgs: [],
      })
    }
    if (!pages.length) throw new Error('This presentation has no visible slides.')
    const { all: styles, used } = buildStyleTable(engine.styles, ctx.usedStyleIds)
    const [{ pack: mediaPack, hasSvg }, fontPack] = await Promise.all([
      Promise.all([effects.draw(signal), recolorPictures(ctx.mediaKeys, lookup, extraMedia, signal)]).then(() => resolveMediaPack(ctx.mediaKeys, lookup, extraMedia, signal)),
      loadFontsForDocument(used, ctx.texts, ctx.hasSvg),
    ])
    const finalFontPack = hasSvg && !ctx.hasSvg ? await loadFontsForDocument(used, ctx.texts, true) : fontPack
    const docJson = JSON.stringify({
      pages,
      styles,
      metadata: { title: title || undefined, creator: 'Writan' },
    })
    return pdfEngineClient.renderDocument(docJson, mediaPack, finalFontPack, signal)
  } finally {
    effects.dispose()
    if ('dispose' in engine) engine.dispose()
  }
}

/** Sheet PDF pages are landscape letter with a small margin, whatever the export path. */
const SHEET_PAGE_W = 792
const SHEET_PAGE_H = 612
const SHEET_PAGE_MARGIN = 28
const SHEET_CONTENT_W = SHEET_PAGE_W - SHEET_PAGE_MARGIN * 2
const SHEET_CONTENT_H = SHEET_PAGE_H - SHEET_PAGE_MARGIN * 2
/** The smallest most of a sheet's text gets, in points, to fit its columns across a page. */
const MIN_SHEET_TEXT = 4.5
/** Past this many pages, a sheet with cells far to the right shrinks to one page across after all. */
const MAX_SPLIT_PAGES = 10_000
/** Cells drawn at once, so a big sheet leaves the window time to answer. */
const PAINT_CELLS = 20_000
/** The color the engine draws gridlines in (`paint_block` in crates/office-sheets/src/view/mod.rs). */
const GRIDLINE = '#e1e1e1'

/** The rows or columns `first..end` on one page, and the pixels of the sheet it shows of them. */
interface Band {
  first: number
  end: number
  from: number
  to: number
}

/** Cuts rows or columns into pages `max` pixels long, between two of them unless one is longer than a page. */
function pageBands(pos: (i: number) => number, first: number, end: number, max: number): Band[] {
  const bands: Band[] = []
  const limit = pos(end)
  let from = pos(first)
  while (from < limit - 0.5) {
    while (first + 1 < end && pos(first + 1) <= from) first++
    let last = first
    while (last < end && pos(last + 1) - from <= max) last++
    const to = pos(last) > from ? pos(last) : Math.min(limit, from + max)
    bands.push({ first, end: Math.max(last, first + 1), from, to })
    from = to
  }
  return bands
}

/**
 * How a range of a sheet is laid out on pages: its scale, and its columns and rows on each page. All
 * of it fits across one page if it can, or else the cells do, and text running past them goes on over
 * the next page.
 */
function pageLayout(g: Geometry, [r0, c0, r1, c1, filled, text]: PrintRange): { scale: number; across: Band[]; down: Band[] } {
  const across = (scale: number, end = c1) => pageBands((c) => g.x(c), c0, end, SHEET_CONTENT_W / scale)
  const down = (scale: number) => pageBands((r) => g.y(r), r0, r1, SHEET_CONTENT_H / scale)
  // A hair under, so rounding can't push the last column off the page.
  const fit = (end: number) => Math.min(PX_TO_PT, (SHEET_CONTENT_W / Math.max(1, g.x(end) - g.x(c0))) * (1 - 1e-9))
  const smallest = PX_TO_PT * Math.min(1, MIN_SHEET_TEXT / text)
  const whole = fit(c1)
  if (whole < smallest) {
    let scale = fit(filled)
    if (scale < smallest) {
      // As large as fits on no more pages than the smallest does.
      scale = smallest
      const fewest = across(scale, filled).length
      for (let larger = scale; larger <= PX_TO_PT && across(larger, filled).length <= fewest; larger += PX_TO_PT / 20) scale = larger
    }
    const layout = { scale, across: across(scale), down: down(scale) }
    if (layout.across.length * layout.down.length <= MAX_SPLIT_PAGES) return layout
  }
  return { scale: whole, across: across(whole), down: down(whole) }
}

/** Columns of a page as they're drawn, which in a right-to-left sheet is from the right. */
function drawnBand(g: Geometry, col: Band): Band {
  const from = g.left(col.from, col.to - col.from)
  return { ...col, from, to: from + col.to - col.from }
}

function sheetPage(g: Geometry | null, scale: number, col: Band, row: Band, items: PdfPaintItem[], svgs: SvgOverlayInput[], front: PdfPaintItem[] = []): PdfPageInput {
  return {
    widthPt: SHEET_PAGE_W,
    heightPt: SHEET_PAGE_H,
    scaleX: scale,
    scaleY: scale,
    offsetXPt: g?.rtl ? SHEET_PAGE_W - SHEET_PAGE_MARGIN - col.to * scale : SHEET_PAGE_MARGIN - col.from * scale,
    offsetYPt: SHEET_PAGE_MARGIN - row.from * scale,
    clipRectPx: [col.from, row.from, col.to - col.from, row.to - row.from],
    items,
    svgs,
    front,
  }
}

/**
 * PDF export straight from the open workbook's live model: each page's cells are packed in Rust
 * (see `printPage`) and drawn by the PDF worker, with no XLSX save/reopen and no whole-sheet
 * display list or JSON. `undefined` wherever the workbook needs the full export path.
 */
export async function exportLiveSheetPdf(engine: SheetsEngine, name: string, signal?: AbortSignal): Promise<Uint8Array | undefined> {
  const revision = engine.revision
  const check = () => {
    signal?.throwIfAborted()
    if (engine.disposed || engine.revision !== revision) throw new Error('The workbook changed during PDF export. Try again.')
  }
  check()
  const { fontsSettled, printHost } = await import('../../engine/host')
  check()
  if (!engine.doc.canPrintPages()) return
  const pages: PdfPageInput[] = []
  const data: Uint8Array[] = []
  const ids = new Set<number>()
  let size = 0
  let lastYield = performance.now()
  for (const [i, sheet] of engine.sheets.entries()) {
    if (sheet.hidden) continue
    check()
    const g = engine.geometryOf(i)
    const [rows, cols] = g.info.content
    if (rows * cols > 1_000_000 || rows > 100_000 || !Number.isFinite(g.y(rows)) || g.y(rows) > 10_000_000) return
    const ranges = engine.printRanges(i, printHost)
    // A font that arrives lays the workbook out again, so the pages so far are out of date.
    if (await fontsSettled()) return exportLiveSheetPdf(engine, name, signal)
    for (const range of ranges) {
      const { scale, across, down } = pageLayout(g, range)
      if (across.length * down.length + pages.length > 4096) return
      for (const col of across) {
        for (const row of down) {
          check()
          // A row or column longer than a page still needs the full path to clip across pages.
          if (g.y(row.first) !== row.from || g.y(row.end) !== row.to || g.x(col.first) !== col.from || g.x(col.end) !== col.to) return
          const result = engine.doc.printPage(i, row.first, row.end, col.first, col.end, printHost) as [Uint8Array, Uint32Array] | undefined
          if (await fontsSettled()) return exportLiveSheetPdf(engine, name, signal)
          if (!result) return
          const [bytes, used] = result
          // No cell shows anything on this page.
          if (used.length) {
            size += bytes.length
            if (size > 64 * 1024 * 1024) return
            for (const id of used) ids.add(id)
            data.push(bytes)
            pages.push(sheetPage(g, scale, drawnBand(g, col), row, [], []))
          }
          if (performance.now() - lastYield > 10) {
            await new Promise<void>((r) => setTimeout(r, 0))
            lastYield = performance.now()
            check()
          }
        }
      }
    }
  }
  if (!pages.length) return
  check()
  const fresh = engine.doc.takeNewStyles()
  if (fresh) engine.styles.add(JSON.parse(fresh))
  const { all: styles, used } = buildStyleTable(engine.styles, ids)
  const fontPack = await loadFontsForDocument(used, [])
  signal?.throwIfAborted()
  return pdfEngineClient.renderSheetPages(
    JSON.stringify({ pages, styles, metadata: { title: name.replace(/\.[^.]+$/, '') || undefined, creator: 'Writan' } }),
    data,
    fontPack,
    signal,
  )
}

export async function exportSheetsToPdf(bytes: Uint8Array, name: string, signal?: AbortSignal): Promise<Uint8Array> {
  const { SheetsEngine } = await import('../../engine/sheets/engine')
  const { fontsSettled, printHost } = await import('../../engine/host')
  const engine = await SheetsEngine.open(bytes.length ? bytes : null, name)
  let shapeEffects: ReturnType<typeof effectsFor> | undefined
  try {
    const visible = engine.sheets.map((s, i) => ({ s, i })).filter(({ s }) => !s.hidden)
    if (!visible.length) throw new Error('This workbook has no visible sheets.')

    const ctx: CollectContext = { usedStyleIds: new Set(), texts: [], mediaKeys: new Set(), hasSvg: false }
    const extraMedia = new Map<string, Uint8Array>()
    const overlayCache = new Map<string, TextOverlayMeta>()
    const lookup: MediaLookup = (id) => {
      const b = engine.doc.media(id)
      return b ? { bytes: b, type: engine.doc.mediaType(id) ?? '' } : null
    }
    const effects = (shapeEffects = effectsFor(engine.styles, lookup, extraMedia))
    // Each page as JSON, made as soon as it's drawn: a big workbook's pages together would stop the window.
    const pages: string[] = []
    let lastYield = performance.now()
    let chartTools: {
      createElement: typeof import('react').createElement
      renderToStaticMarkup: typeof import('react-dom/server').renderToStaticMarkup
      ChartSvg: typeof import('../../engine/sheets/Chart').ChartSvg
    } | null = null

    for (const { i: sheetIdx } of visible) {
      signal?.throwIfAborted?.()
      const ranges = engine.printRanges(sheetIdx, printHost)
      // As in exportLiveSheetPdf.
      if (await fontsSettled()) return exportSheetsToPdf(bytes, name, signal)
      if (!ranges.length) continue
      const g = engine.geometryOf(sheetIdx)
      const pictures = await engine.paintPictures(sheetIdx)
      if (await fontsSettled()) return exportSheetsToPdf(bytes, name, signal)
      const charts = engine.chartsOf(sheetIdx).map((c): ChartView => ({ ...c, x: g.left(c.x, c.w) }))
      // The sheet's own pictures and shapes, and charts drawn as pictures: they go over the cells.
      const ready = (front: boolean) => {
        const items = effects.replace(pictures.filter((p) => p.view.front === front).map((p) => p.item))
        walkItems(items, ctx)
        return prepareTextOverlays(items, engine.styles, ctx, extraMedia, overlayCache, signal)
      }
      const over = await ready(false)
      const front = await ready(true)

      const renderedCharts: Array<{ chart: ChartView; svg: string }> = []
      if (charts.length) {
        if (!chartTools) {
          const [react, reactDomServer, chartMod] = await Promise.all([
            import('react'),
            import('react-dom/server'),
            import('../../engine/sheets/Chart'),
          ])
          chartTools = {
            createElement: react.createElement,
            renderToStaticMarkup: reactDomServer.renderToStaticMarkup,
            ChartSvg: chartMod.ChartSvg,
          }
        }
        ctx.hasSvg = true
        for (const c of charts) {
          const markup = chartTools.renderToStaticMarkup(chartTools.createElement(chartTools.ChartSvg, { chart: c, width: c.w, height: c.h }))
          const start = markup.indexOf('<svg')
          const end = markup.lastIndexOf('</svg>')
          if (start >= 0 && end > start) {
            const svg = markup.slice(start, end + 6).replace('<svg', '<svg xmlns="http://www.w3.org/2000/svg"')
            const labels = svgText(svg)
            if (RASTER_TEXT_RE.test(labels)) {
              // Labels the bundled fonts can't draw: let the browser draw the chart as a picture.
              try {
                const key = `__wpdf_chart_${extraMedia.size}`
                extraMedia.set(key, await rasterizeSvgToPng(utf8Encoder.encode(svg)))
                ctx.mediaKeys.add(key)
                over.push({ t: 'image', media: key, x: c.x, y: c.y, w: c.w, h: c.h })
                continue
              } catch {
                // Draw it as vectors below.
              }
            }
            renderedCharts.push({ chart: c, svg })
            ctx.texts.push(labels)
          }
        }
      }

      for (const range of ranges) {
        const { scale, across, down } = pageLayout(g, range)
        // Text can run onto a page from any cell of its rows.
        const cols = Math.max(g.info.content[1], range[3])
        const columns: string[][] = across.map(() => [])
        for (let i = 0, next: number; i < down.length; i = next) {
          next = i + 1
          while (next < down.length && (down[next].end - down[i].first) * cols <= PAINT_CELLS) next++
          signal?.throwIfAborted?.()
          const raw = JSON.parse(engine.doc.paint(sheetIdx, down[i].first, down[next - 1].end, 0, cols)) as { items: PaintItem[]; styles: PaintStyle[] }
          if (await fontsSettled()) return exportSheetsToPdf(bytes, name, signal)
          engine.styles.add(raw.styles)
          walkItems(raw.items, ctx)
          const items = [...await prepareTextOverlays(raw.items, engine.styles, ctx, extraMedia, overlayCache, signal), ...over]
          for (const row of down.slice(i, next)) {
            for (const [k, band] of across.entries()) {
              const col = drawnBand(g, band)
              const box: Box = [col.from, row.from, col.to, row.to]
              const shown = itemsOnPage(items, box, engine.styles)
              const svgs = renderedCharts
                .filter(({ chart: c }) => overlapsBox([c.x, c.y, c.x + c.w, c.y + c.h], box))
                .map(({ chart: c, svg }): SvgOverlayInput => ({ xPx: c.x, yPx: c.y, wPx: c.w, hPx: c.h, svg }))
              const last = itemsOnPage(front, box, engine.styles)
              if (svgs.length || hasInk(shown, box) || hasInk(last, box)) columns[k].push(JSON.stringify(sheetPage(g, scale, col, row, shown, svgs, last)))
            }
          }
          if (performance.now() - lastYield > 10) {
            await yieldToMain()
            lastYield = performance.now()
          }
        }
        for (const column of columns) pages.push(...column)
      }
    }
    if (!pages.length) {
      const blank = { first: 0, end: 1, from: 0, to: 1 }
      pages.push(JSON.stringify(sheetPage(null, PX_TO_PT, blank, blank, [], [])))
    }

    const { all: styles, used } = buildStyleTable(engine.styles, ctx.usedStyleIds)
    const [{ pack: mediaPack, hasSvg }, fontPack] = await Promise.all([
      Promise.all([effects.draw(signal), recolorPictures(ctx.mediaKeys, lookup, extraMedia, signal)]).then(() => resolveMediaPack(ctx.mediaKeys, lookup, extraMedia, signal)),
      loadFontsForDocument(used, ctx.texts, ctx.hasSvg),
    ])
    const finalFontPack = hasSvg && !ctx.hasSvg ? await loadFontsForDocument(used, ctx.texts, true) : fontPack
    const metadata = { title: name.replace(/\.[^.]+$/, '') || undefined, creator: 'Writan' }
    const docJson = `{"pages":[${pages.join(',')}],"styles":${JSON.stringify(styles)},"metadata":${JSON.stringify(metadata)}}`
    return await pdfEngineClient.renderDocument(docJson, mediaPack, finalFontPack, signal)
  } finally {
    shapeEffects?.dispose()
    engine.dispose()
  }
}

export interface ImagePdfPageSpec {
  bytes: Uint8Array
  nameOrMime: string
  ocrLayer?: OcrLayerInput
}

export async function exportImageToPdf(bytes: Uint8Array, nameOrMime: string, ocrLayer?: OcrLayerInput, signal?: AbortSignal): Promise<Uint8Array> {
  return exportImagesToPdf([{ bytes, nameOrMime, ocrLayer }], signal)
}

export async function exportImagesToPdf(images: ImagePdfPageSpec[], signal?: AbortSignal): Promise<Uint8Array> {
  if (!images.length) throw new Error('At least one image is required for PDF export.')

  const prepared = await mapWithConcurrency(
    images,
    MEDIA_CONCURRENCY,
    async (item, i) => {
      const mediaKey = `img-${i}`
      let outBytes = item.bytes
      let outMime = guessImageMime(item.bytes, item.nameOrMime)
      let width: number
      let height: number

      if (isJpeg(item.bytes) || isPng(item.bytes)) {
        const dims = await resolveImageDimensions(item.bytes, outMime)
        width = dims.width
        height = dims.height
      } else if (isVector(pictureFormat(item.bytes, item.nameOrMime))) {
        // A drawing (SVG, EMF, WMF): a page its own size, with the drawing sharp enough to print.
        const { canvas, scale } = await drawPicture(item.bytes, item.nameOrMime, { vectorSize: 3000 })
        try {
          outBytes = await encodeCanvas(canvas, 'image/png')
          outMime = 'image/png'
          width = canvas.width / scale
          height = canvas.height / scale
        } finally {
          canvas.width = canvas.height = 0
        }
      } else {
        const converted = await convertRasterForPdf(item.bytes, item.nameOrMime, signal)
        outBytes = converted.bytes
        outMime = converted.mime
        width = converted.width
        height = converted.height
      }

      const widthPt = item.ocrLayer?.pageWidthPt ?? Math.max(72, width * PX_TO_PT)
      const heightPt = item.ocrLayer?.pageHeightPt ?? Math.max(72, height * PX_TO_PT)
      const layer = item.ocrLayer ? { ...item.ocrLayer, pageIndex: i, pageWidthPt: widthPt, pageHeightPt: heightPt } : undefined
      return {
        entry: [mediaKey, outBytes] as [string, Uint8Array],
        page: { mediaKey, mime: outMime, widthPt, heightPt, ocrLayer: layer },
        layer,
      }
    },
    signal,
  )

  const pagesJson = prepared.map((p) => p.page)
  const mediaEntries = prepared.map((p) => p.entry)
  const ocrLayers = prepared.flatMap((p) => (p.layer ? [p.layer] : []))

  const fontPack = ocrLayers.length ? await loadFontsForOcrLayers(ocrLayers) : packBlobs([])
  return await pdfEngineClient.imagesToPdf(JSON.stringify(pagesJson), packBlobs(mediaEntries), fontPack, signal)
}
