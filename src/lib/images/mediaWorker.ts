/// <reference lib="webworker" />
// Off-main-thread media decoding and raster conversion: large TIFFs and EMF/WMF metafiles
// (crates/office-images-wasm, loaded on demand), and native raster-to-PNG/JPEG conversion.
// Small TIFFs and metafiles run inline (see tiff.ts and metafile.ts).

import { deflatedPixels, recolorCanvas } from './recolor'
import { convertMetafileWasm, decodeTiffToPngWasm, decodeTiffWasm } from './wasmLoader'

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

export type MediaWorkerReq =
  | { id: number; kind: 'tiff'; bytes: Uint8Array; maxSize?: number }
  | { id: number; kind: 'tiffPng'; bytes: Uint8Array }
  | { id: number; kind: 'metafile'; bytes: Uint8Array }
  | { id: number; kind: 'convertRaster'; bytes: Uint8Array; mime: string; photo: boolean }
  | { id: number; kind: 'shrink'; blob: Blob; width: number; height: number }
  /** `how` is recolor.ts's, `photo` says it can be a JPEG, and `pdf` that it can be its `deflatedPixels`. */
  | { id: number; kind: 'recolor'; bytes: Uint8Array; mime: string; how: string; photo: boolean; pdf: boolean; width: number; height: number }

export type MediaWorkerRes =
  | { id: number; kind: 'tiff'; data: Uint8ClampedArray<ArrayBuffer>; width: number; height: number }
  | { id: number; kind: 'tiffPng'; bytes: Uint8Array<ArrayBuffer>; width: number; height: number }
  | { id: number; kind: 'metafile'; svg: Uint8Array<ArrayBuffer> | null; width: number; height: number }
  | { id: number; kind: 'convertRaster'; bytes: Uint8Array<ArrayBuffer>; mime: 'image/png' | 'image/jpeg'; width: number; height: number }
  | { id: number; kind: 'shrink'; blob: Blob }
  | { id: number; kind: 'recolor'; bytes: Uint8Array; mime: string }
  /** createImageBitmap refused the bytes: the main thread's would too. */
  | { id: number; kind: 'undecodable' }
  | { id: number; kind: 'error'; error: string }

self.onmessage = async (event: MessageEvent<MediaWorkerReq>) => {
  const msg = event.data
  try {
    switch (msg.kind) {
      case 'tiff': {
        const decoded = await decodeTiffWasm(msg.bytes, msg.maxSize)
        const res: MediaWorkerRes = { id: msg.id, kind: 'tiff', ...decoded }
        self.postMessage(res, [decoded.data.buffer])
        return
      }
      case 'tiffPng': {
        const encoded = await decodeTiffToPngWasm(msg.bytes)
        const res: MediaWorkerRes = { id: msg.id, kind: 'tiffPng', ...encoded }
        self.postMessage(res, [encoded.bytes.buffer])
        return
      }
      case 'metafile': {
        const drawn = await convertMetafileWasm(msg.bytes)
        const res: MediaWorkerRes = drawn ? { id: msg.id, kind: 'metafile', ...drawn } : { id: msg.id, kind: 'metafile', svg: null, width: 0, height: 0 }
        self.postMessage(res, drawn ? [drawn.svg.buffer] : [])
        return
      }
      case 'shrink': {
        const { width, height } = msg
        const bitmap = await createImageBitmap(msg.blob, { resizeWidth: width, resizeHeight: height, resizeQuality: 'medium' })
        const canvas = new OffscreenCanvas(width, height)
        try {
          const ctx = canvas.getContext('2d')
          if (!ctx) throw new Error('2D context unavailable in worker.')
          ctx.drawImage(bitmap, 0, 0, width, height)
          const type = isOpaqueCanvas(ctx, width, height) ? 'image/jpeg' : 'image/png'
          const res: MediaWorkerRes = { id: msg.id, kind: 'shrink', blob: await canvas.convertToBlob({ type, quality: 0.9 }) }
          self.postMessage(res)
          return
        } finally {
          bitmap.close()
          canvas.width = canvas.height = 0
        }
      }
      case 'recolor': {
        const { width, height } = msg
        const bitmap = await createImageBitmap(new Blob([msg.bytes as Uint8Array<ArrayBuffer>], { type: msg.mime }), { resizeWidth: width, resizeHeight: height, resizeQuality: 'high' })
        const canvas = new OffscreenCanvas(width, height)
        try {
          const ctx = canvas.getContext('2d', { willReadFrequently: true })
          if (!ctx) throw new Error('2D context unavailable in worker.')
          ctx.drawImage(bitmap, 0, 0)
          bitmap.close()
          recolorCanvas(ctx, width, height, msg.how)
          const strip = msg.pdf && !msg.photo ? await deflatedPixels(ctx, width, height) : undefined
          const mime = strip ? 'image/x-writan-deflate' : msg.photo && isOpaqueCanvas(ctx, width, height) ? 'image/jpeg' : 'image/png'
          const bytes = strip ?? new Uint8Array(await (await canvas.convertToBlob({ type: mime, quality: 0.92 })).arrayBuffer())
          const res: MediaWorkerRes = { id: msg.id, kind: 'recolor', bytes, mime }
          self.postMessage(res, [bytes.buffer as ArrayBuffer])
          return
        } finally {
          bitmap.close()
          canvas.width = canvas.height = 0
        }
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
