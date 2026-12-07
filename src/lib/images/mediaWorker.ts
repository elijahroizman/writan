/// <reference lib="webworker" />
// Off-main-thread media decoding and raster conversion: TIFF (UTIF.js, loaded on demand),
// EMF/WMF metafiles (emf-converter, loaded on demand), and native raster-to-PNG/JPEG conversion.
// Small TIFFs and metafiles skip it (see tiff.ts and metafile.ts).

import { convertMetafile } from './metafileSvg'
import { decodeTiffPixels } from './tiffPixels'

const IS_LITTLE_ENDIAN = new Uint8Array(new Uint32Array([0x01020304]).buffer)[0] === 0x04
const ALPHA_MASK = IS_LITTLE_ENDIAN ? 0xff000000 : 0x000000ff

function isOpaquePixels(data: Uint8ClampedArray): boolean {
  const u32 = new Uint32Array(data.buffer, data.byteOffset, data.byteLength >>> 2)
  for (let i = 0; i < u32.length; i++) {
    if (((u32[i] & ALPHA_MASK) >>> 0) !== ALPHA_MASK) return false
  }
  return true
}

/** Bytes of pixels the opacity check reads at once: 4 MB is about 170 rows of a 24 MP photo. */
const OPACITY_BAND_BYTES = 4 * 1024 * 1024

/**
 * Whether every pixel on the canvas is opaque. It reads a band of rows at a time, so it never holds
 * a second full-size copy of the picture (96 MB for a 24 MP photo), and stops at the first band
 * with a see-through pixel.
 */
function isOpaqueCanvas(ctx: OffscreenCanvasRenderingContext2D, width: number, height: number): boolean {
  const rows = Math.max(1, Math.floor(OPACITY_BAND_BYTES / (width * 4)))
  for (let y = 0; y < height; y += rows) {
    if (!isOpaquePixels(ctx.getImageData(0, y, width, Math.min(rows, height - y)).data)) return false
  }
  return true
}

/** The bytes' own buffer when they fill it (as a transferred copy does), so nothing is copied again. */
function ownBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength && bytes.buffer instanceof ArrayBuffer ? bytes.buffer : bytes.slice().buffer
}

/** Pixels no bigger than `maxSize` along the longer side, or null when this worker can't shrink them. */
async function shrink(data: Uint8ClampedArray<ArrayBuffer>, width: number, height: number, maxSize: number): Promise<ImageData | null> {
  if (typeof createImageBitmap !== 'function' || typeof OffscreenCanvas === 'undefined') return null
  const scale = maxSize / Math.max(width, height)
  const w = Math.max(1, Math.round(width * scale))
  const h = Math.max(1, Math.round(height * scale))
  try {
    const bitmap = await createImageBitmap(new ImageData(data, width, height), { resizeWidth: w, resizeHeight: h, resizeQuality: 'high' })
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
    try {
      const ctx = canvas.getContext('2d')!
      ctx.drawImage(bitmap, 0, 0)
      return ctx.getImageData(0, 0, bitmap.width, bitmap.height)
    } finally {
      bitmap.close()
      canvas.width = canvas.height = 0
    }
  } catch {
    return null
  }
}

export type MediaWorkerReq =
  | { id: number; kind: 'tiff'; bytes: Uint8Array; maxSize?: number }
  | { id: number; kind: 'metafile'; bytes: Uint8Array }
  | { id: number; kind: 'convertRaster'; bytes: Uint8Array; mime: string; photo: boolean }

export type MediaWorkerRes =
  | { id: number; kind: 'tiff'; data: Uint8ClampedArray<ArrayBuffer>; width: number; height: number }
  | { id: number; kind: 'metafile'; svg: Uint8Array<ArrayBuffer> | null; width: number; height: number }
  | { id: number; kind: 'convertRaster'; bytes: Uint8Array<ArrayBuffer>; mime: 'image/png' | 'image/jpeg'; width: number; height: number }
  /** createImageBitmap refused the bytes: the main thread's would too. */
  | { id: number; kind: 'undecodable' }
  | { id: number; kind: 'error'; error: string }

self.onmessage = async (event: MessageEvent<MediaWorkerReq>) => {
  const msg = event.data
  try {
    switch (msg.kind) {
      case 'tiff': {
        const decoded = await decodeTiffPixels(ownBuffer(msg.bytes))
        const small = msg.maxSize && Math.max(decoded.width, decoded.height) > msg.maxSize ? await shrink(decoded.data, decoded.width, decoded.height, msg.maxSize) : null
        const { data, width, height } = small ?? decoded
        const owned = data.byteOffset === 0 && data.byteLength === data.buffer.byteLength ? data : new Uint8ClampedArray(data)
        const res: MediaWorkerRes = { id: msg.id, kind: 'tiff', data: owned, width, height }
        self.postMessage(res, [owned.buffer])
        return
      }
      case 'metafile': {
        // The bytes were transferred here, so emf-converter can read them as they are.
        const drawn = await convertMetafile(msg.bytes)
        const res: MediaWorkerRes = drawn ? { id: msg.id, kind: 'metafile', ...drawn } : { id: msg.id, kind: 'metafile', svg: null, width: 0, height: 0 }
        self.postMessage(res, drawn ? [drawn.svg.buffer] : [])
        return
      }
      case 'convertRaster': {
        if (typeof createImageBitmap !== 'function' || typeof OffscreenCanvas === 'undefined') {
          throw new Error('OffscreenCanvas is unavailable in this worker.')
        }
        let bitmap: ImageBitmap
        try {
          bitmap = await createImageBitmap(new Blob([msg.bytes as Uint8Array<ArrayBuffer>], { type: msg.mime }))
        } catch {
          const res: MediaWorkerRes = { id: msg.id, kind: 'undecodable' }
          self.postMessage(res)
          return
        }
        const width = bitmap.width
        const height = bitmap.height
        const canvas = new OffscreenCanvas(width, height)
        try {
          const ctx = canvas.getContext('2d')
          if (!ctx) throw new Error('2D context unavailable in worker.')
          ctx.drawImage(bitmap, 0, 0)
          // The canvas has the pixels now: let the decoded picture go before encoding.
          bitmap.close()
          const outMime: 'image/png' | 'image/jpeg' = msg.photo && isOpaqueCanvas(ctx, width, height) ? 'image/jpeg' : 'image/png'
          const blob = await canvas.convertToBlob({ type: outMime, quality: outMime === 'image/jpeg' ? 0.92 : undefined })
          const outBytes = new Uint8Array(await blob.arrayBuffer())
          const res: MediaWorkerRes = { id: msg.id, kind: 'convertRaster', bytes: outBytes, mime: outMime, width, height }
          self.postMessage(res, [outBytes.buffer])
          return
        } finally {
          bitmap.close()
          canvas.width = canvas.height = 0
        }
      }
    }
  } catch (err) {
    const res: MediaWorkerRes = { id: msg.id, kind: 'error', error: err instanceof Error ? err.message : String(err) }
    self.postMessage(res)
  }
}
