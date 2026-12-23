// Opening any picture Writan knows, whatever the web view it runs in can show itself. The web
// view comes first: Safari's engine on a Mac reads HEIC and TIFF, and every engine reads PNG,
// JPEG, GIF, WebP, BMP, icons and SVG. A HEIC it can't read goes to the system's decoder on macOS
// and Windows, then to libheif (heic.ts). The rest falls back to our Rust/WASM image decoder
// (crates/office-images-wasm), loaded the first time it's needed: TIFF outside Safari's engine,
// and Windows metafiles (EMF and WMF), which no web view draws.

import { isVector, needsWebPicture, PICTURE_MIME, pictureFormat, rasterDimensions, type PictureFormat } from './formats'
import { callMediaWorker } from './mediaClient'
import { deflatedPixels, MAX_PIXELS, recolorCanvas, recoloredSize } from './recolor'

/** The picture as the web view shows it, drawn once it has decoded. */
async function withImage<T>(bytes: Uint8Array, type: string, use: (img: HTMLImageElement) => T): Promise<T> {
  const url = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], type ? { type } : {}))
  try {
    const img = new Image()
    img.src = url
    await img.decode()
    return use(img)
  } finally {
    URL.revokeObjectURL(url)
  }
}

function canvasOf(width: number, height: number) {
  const c = document.createElement('canvas')
  c.width = Math.max(1, Math.round(width))
  c.height = Math.max(1, Math.round(height))
  return c
}

async function fromImageData(data: ImageData, maxSize?: number): Promise<HTMLCanvasElement> {
  if (maxSize && Math.max(data.width, data.height) > maxSize) {
    const scale = maxSize / Math.max(data.width, data.height)
    const width = Math.max(1, Math.round(data.width * scale))
    const height = Math.max(1, Math.round(data.height * scale))
    if (typeof createImageBitmap === 'function') {
      try {
        const bitmap = await createImageBitmap(data, { resizeWidth: width, resizeHeight: height, resizeQuality: 'high' })
        try {
          const c = canvasOf(bitmap.width, bitmap.height)
          c.getContext('2d')!.drawImage(bitmap, 0, 0)
          return c
        } finally {
          bitmap.close()
        }
      } catch {
        // Fall through to canvas draw below.
      }
    }
    const full = canvasOf(data.width, data.height)
    full.getContext('2d')!.putImageData(data, 0, 0)
    const small = canvasOf(width, height)
    small.getContext('2d')!.drawImage(full, 0, 0, width, height)
    full.width = full.height = 0
    return small
  }
  const c = canvasOf(data.width, data.height)
  c.getContext('2d')!.putImageData(data, 0, 0)
  return c
}

/** An SVG without a size of its own (a viewBox only) is drawn at the viewBox's size. */
function svgSize(img: HTMLImageElement, bytes: Uint8Array): { width: number; height: number } {
  if (img.naturalWidth && img.naturalHeight) return { width: img.naturalWidth, height: img.naturalHeight }
  const box = /viewBox\s*=\s*["']\s*[-\d.]+[\s,]+[-\d.]+[\s,]+([\d.]+)[\s,]+([\d.]+)/i.exec(new TextDecoder().decode(bytes.subarray(0, 4096)))
  return box ? { width: Number(box[1]) || 300, height: Number(box[2]) || 150 } : { width: 300, height: 150 }
}

export interface DecodeOptions {
  /**
   * Drawings (SVG and metafiles) smaller than this many pixels along their longer side are drawn
   * bigger, up to 8 times, so a small icon is sharp when it's looked at closely.
   */
  vectorSize?: number
  /**
   * Optional maximum pixel extent along the longer side for raster previews/thumbnails. Uses
   * downsampled `createImageBitmap` when supported so full natural-resolution canvases are never
   * materialized for thumbnails.
   */
  maxSize?: number
}

const IS_LITTLE_ENDIAN = new Uint8Array(new Uint32Array([0x01020304]).buffer)[0] === 0x04
const ALPHA_MASK = IS_LITTLE_ENDIAN ? 0xff000000 : 0x000000ff

/** Fast 32-bit opacity check over packed RGBA pixel bytes. */
export function isOpaqueRgba(data: Uint8ClampedArray): boolean {
  const u32 = new Uint32Array(data.buffer, data.byteOffset, data.byteLength >>> 2)
  for (let i = 0; i < u32.length; i++) {
    if (((u32[i] & ALPHA_MASK) >>> 0) !== ALPHA_MASK) return false
  }
  return true
}

/**
 * The picture's pixels, on a canvas. `hint`, a file name or media type, is used only when the
 * bytes don't say what they are. Throws when the picture can't be read.
 */
export async function decodePicture(bytes: Uint8Array, hint = '', options: DecodeOptions = {}): Promise<HTMLCanvasElement> {
  return (await drawPicture(bytes, hint, options)).canvas
}

/** As decodePicture, with how many times its own size a drawing was drawn (1 for anything else). */
export async function drawPicture(bytes: Uint8Array, hint = '', options: DecodeOptions = {}): Promise<{ canvas: HTMLCanvasElement; scale: number }> {
  const format = pictureFormat(bytes, hint)
  let source = bytes
  let type = format ? PICTURE_MIME[format] : ''
  if (format === 'emf' || format === 'wmf') {
    const { metafileToSvg } = await import('./metafile')
    const drawn = await metafileToSvg(bytes).catch(() => null)
    if (!drawn) throw new Error('This drawing is damaged, or in a form Writan can’t read.')
    source = drawn.svg
    type = PICTURE_MIME.svg
  }
  if (!isVector(format) && options.maxSize && typeof createImageBitmap === 'function') {
    try {
      const blob = new Blob([source as Uint8Array<ArrayBuffer>], type ? { type } : {})
      const headerDims = rasterDimensions(source, format)
      if (headerDims) {
        const longer = Math.max(headerDims.width, headerDims.height)
        const scale = longer > options.maxSize ? options.maxSize / longer : 1
        const bitmap =
          scale < 1
            ? await createImageBitmap(blob, {
                resizeWidth: Math.max(1, Math.round(headerDims.width * scale)),
                resizeHeight: Math.max(1, Math.round(headerDims.height * scale)),
                resizeQuality: 'high',
              })
            : await createImageBitmap(blob)
        try {
          const canvas = canvasOf(bitmap.width, bitmap.height)
          canvas.getContext('2d')!.drawImage(bitmap, 0, 0)
          return { canvas, scale }
        } finally {
          bitmap.close()
        }
      }
      const probe = await createImageBitmap(blob)
      const longer = Math.max(probe.width, probe.height)
      if (longer > options.maxSize) {
        const scale = options.maxSize / longer
        const resizeWidth = Math.max(1, Math.round(probe.width * scale))
        const resizeHeight = Math.max(1, Math.round(probe.height * scale))
        probe.close()
        const resized = await createImageBitmap(blob, { resizeWidth, resizeHeight, resizeQuality: 'high' })
        try {
          const canvas = canvasOf(resized.width, resized.height)
          canvas.getContext('2d')!.drawImage(resized, 0, 0)
          return { canvas, scale }
        } finally {
          resized.close()
        }
      }
      try {
        const canvas = canvasOf(probe.width, probe.height)
        canvas.getContext('2d')!.drawImage(probe, 0, 0)
        return { canvas, scale: 1 }
      } finally {
        probe.close()
      }
    } catch {
      // Fall through to <img> / custom decoders below.
    }
  }
  try {
    return await withImage(source, type, (img) => {
      const size = isVector(format) ? svgSize(img, source) : { width: img.naturalWidth, height: img.naturalHeight }
      const longer = Math.max(size.width, size.height)
      let scale = isVector(format) && options.vectorSize ? Math.min(8, Math.max(1, options.vectorSize / longer)) : 1
      if (options.maxSize && longer * scale > options.maxSize) scale = options.maxSize / longer
      const canvas = canvasOf(size.width * scale, size.height * scale)
      canvas.getContext('2d')!.drawImage(img, 0, 0, canvas.width, canvas.height)
      return { canvas, scale }
    })
  } catch (err) {
    if (format === 'tiff') return { canvas: await fromImageData(await (await import('./tiff')).decodeTiff(bytes, { maxSize: options.maxSize }), options.maxSize), scale: 1 }
    if (format === 'heic') return { canvas: await fromImageData(await (await import('./heic')).decodeHeic(bytes), options.maxSize), scale: 1 }
    throw new Error(format ? 'This picture is damaged, or in a form Writan can’t read.' : 'Writan couldn’t read this picture.', { cause: err })
  }
}

/** Whether every pixel is opaque, so the picture can be a JPEG without losing anything but detail. */
export function isOpaque(c: HTMLCanvasElement): boolean {
  const data = c.getContext('2d')!.getImageData(0, 0, c.width, c.height).data
  return isOpaqueRgba(data)
}

/** The canvas as PNG or JPEG bytes. A JPEG has no transparency, so it's laid on white. */
export async function encodeCanvas(c: HTMLCanvasElement, type: 'image/png' | 'image/jpeg', quality = 0.92): Promise<Uint8Array> {
  let out = c
  if (type === 'image/jpeg') {
    out = canvasOf(c.width, c.height)
    const ctx = out.getContext('2d')!
    ctx.fillStyle = '#ffffff'
    ctx.fillRect(0, 0, out.width, out.height)
    ctx.drawImage(c, 0, 0)
  }
  const blob = await new Promise<Blob | null>((resolve) => out.toBlob(resolve, type, quality))
  if (out !== c) out.width = out.height = 0
  if (!blob) throw new Error('Couldn’t encode the picture.')
  return new Uint8Array(await blob.arrayBuffer())
}

/** Photos, where JPEG is the sensible way to keep them; anything else becomes PNG. */
const PHOTO_FORMATS = new Set<PictureFormat>(['jpeg', 'heic', 'avif', 'webp'])

/** The picture as PNG, or as JPEG when it's an opaque photo. */
export async function toPngOrJpeg(bytes: Uint8Array, hint = ''): Promise<{ bytes: Uint8Array; type: 'image/png' | 'image/jpeg'; width: number; height: number }> {
  const format = pictureFormat(bytes, hint)
  if (format === 'tiff') {
    const { tiffToPng } = await import('./tiff')
    try {
      return await tiffToPng(bytes)
    } catch {
      // Fall through to native web view decode (e.g. Safari) if Rust couldn't read this TIFF.
    }
  }
  const c = await decodePicture(bytes, hint)
  try {
    const type = format && PHOTO_FORMATS.has(format) && isOpaque(c) ? 'image/jpeg' : 'image/png'
    return { bytes: await encodeCanvas(c, type), type, width: c.width, height: c.height }
  } finally {
    c.width = c.height = 0
  }
}

/**
 * The picture recolored as `how` says (recolor.ts), as a PNG or, for an opaque photo, a JPEG. `pdf` gives an
 * opaque picture that isn't a photo as `deflatedPixels` does.
 */
export async function recolorPicture(bytes: Uint8Array, hint: string, how: string, pdf = false, signal?: AbortSignal): Promise<{ bytes: Uint8Array; type: string }> {
  const format = pictureFormat(bytes, hint)
  // Black and white has edges a JPEG blurs.
  const photo = !!format && PHOTO_FORMATS.has(format) && !how.includes('bi')
  const own = format && !isVector(format) ? rasterDimensions(bytes, format) : null
  const size = own && recoloredSize(own.width, own.height)
  if (format && size && size.width * size.height <= SMALL_PIXELS && typeof OffscreenCanvas !== 'undefined') {
    // Quicker here than a worker is to start, which also takes 10 MB while it's there. An <img> and a
    // canvas of the page's would wait for its frames.
    const small = await recolorSmall(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: PICTURE_MIME[format] }), how, photo, pdf).catch(() => null)
    signal?.throwIfAborted()
    if (small) return small
  } else if (format && size) {
    const copy = bytes.slice()
    const done = await callMediaWorker({ kind: 'recolor', bytes: copy, mime: PICTURE_MIME[format], how, photo, pdf, ...size }, [copy.buffer], signal).catch(() => null)
    signal?.throwIfAborted()
    if (done?.kind === 'recolor') return { bytes: done.bytes, type: done.mime }
  }
  // A drawing, a kind only Writan reads, or no canvas in the worker (an older WebKit).
  const canvas = await decodePicture(bytes, hint, { maxSize: size ? Math.max(size.width, size.height) : Math.sqrt(MAX_PIXELS), vectorSize: 1024 })
  try {
    const ctx = canvas.getContext('2d')!
    recolorCanvas(ctx, canvas.width, canvas.height, how)
    const strip = pdf && !photo ? await deflatedPixels(ctx, canvas.width, canvas.height) : undefined
    if (strip) return { bytes: strip, type: 'image/x-writan-deflate' }
    const type = photo && isOpaque(canvas) ? 'image/jpeg' : 'image/png'
    return { bytes: await encodeCanvas(canvas, type), type }
  } finally {
    canvas.width = canvas.height = 0
  }
}

/** A recolored picture with no more pixels than this is made on the page: a few milliseconds' work. */
const SMALL_PIXELS = 1 << 18

async function recolorSmall(blob: Blob, how: string, photo: boolean, pdf: boolean): Promise<{ bytes: Uint8Array; type: string }> {
  const bitmap = await createImageBitmap(blob)
  const { width, height } = bitmap
  const canvas = new OffscreenCanvas(width, height)
  try {
    const ctx = canvas.getContext('2d', { willReadFrequently: true })!
    ctx.drawImage(bitmap, 0, 0)
    recolorCanvas(ctx, width, height, how)
    const strip = pdf && !photo ? await deflatedPixels(ctx, width, height) : undefined
    if (strip) return { bytes: strip, type: 'image/x-writan-deflate' }
    const type = photo && isOpaqueRgba(ctx.getImageData(0, 0, width, height).data) ? 'image/jpeg' : 'image/png'
    return { bytes: new Uint8Array(await (await canvas.convertToBlob({ type, quality: 0.92 })).arrayBuffer()), type }
  } finally {
    bitmap.close()
    canvas.width = canvas.height = 0
  }
}

/** Whether the web view shows these bytes itself. */
async function webViewShows(bytes: Uint8Array, type: string): Promise<boolean> {
  return withImage(bytes, type, () => true).catch(() => false)
}

/**
 * A picture from a document, in a form the web view shows: a metafile as SVG, a TIFF or HEIC
 * the web view can't read as PNG or JPEG. Null when the picture is fine as it is, or can't be
 * read at all.
 */
export async function webPicture(bytes: Uint8Array, hint = ''): Promise<{ bytes: Uint8Array; type: string; width: number; height: number } | null> {
  const format = pictureFormat(bytes, hint)
  if (!needsWebPicture(format)) return null
  try {
    if (format === 'emf' || format === 'wmf') {
      const { metafileToSvg } = await import('./metafile')
      const drawn = await metafileToSvg(bytes)
      return drawn && { bytes: drawn.svg, type: PICTURE_MIME.svg, width: drawn.width, height: drawn.height }
    }
    if (await webViewShows(bytes, PICTURE_MIME[format!])) return null
    return await toPngOrJpeg(bytes, hint)
  } catch {
    return null
  }
}

/**
 * The picture as an `<img>` the web view can draw, turned into PNG first when it's a kind the web
 * view can't read. For tools that place a picture once: a PDF's stamp, a signature.
 */
export async function openAsImage(bytes: Uint8Array, hint = ''): Promise<{ img: HTMLImageElement; bytes: Uint8Array; type: string }> {
  const format = pictureFormat(bytes, hint)
  let shown: { bytes: Uint8Array; type: string } = { bytes, type: format ? PICTURE_MIME[format] : hint.includes('/') ? hint : '' }
  if (isVector(format) || !(await webViewShows(bytes, shown.type))) {
    const c = await decodePicture(bytes, hint, { vectorSize: 1024 })
    shown = { bytes: await encodeCanvas(c, 'image/png'), type: 'image/png' }
    c.width = c.height = 0
  }
  const url = URL.createObjectURL(new Blob([shown.bytes as Uint8Array<ArrayBuffer>], { type: shown.type }))
  const img = new Image()
  img.src = url
  try {
    await img.decode()
  } finally {
    URL.revokeObjectURL(url)
  }
  return { img, ...shown }
}
