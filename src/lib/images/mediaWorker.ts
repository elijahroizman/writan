/// <reference lib="webworker" />
// Off-main-thread media decoding and raster conversion: TIFF (UTIF.js, loaded on demand),
// EMF/WMF metafiles (emf-converter, loaded on demand), and native raster-to-PNG/JPEG conversion.

const IS_LITTLE_ENDIAN = new Uint8Array(new Uint32Array([0x01020304]).buffer)[0] === 0x04
const ALPHA_MASK = IS_LITTLE_ENDIAN ? 0xff000000 : 0x000000ff

function isOpaquePixels(data: Uint8ClampedArray): boolean {
  const u32 = new Uint32Array(data.buffer, data.byteOffset, data.byteLength >>> 2)
  for (let i = 0; i < u32.length; i++) {
    if (((u32[i] & ALPHA_MASK) >>> 0) !== ALPHA_MASK) return false
  }
  return true
}

function metafileSize(bytes: Uint8Array): { width: number; height: number } | null {
  if (bytes.length < 22) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (view.getUint32(0, true) === 1 && bytes.length >= 40) {
    const width = ((view.getInt32(32, true) - view.getInt32(24, true)) / 2540) * 96
    const height = ((view.getInt32(36, true) - view.getInt32(28, true)) / 2540) * 96
    return width > 0 && height > 0 ? { width, height } : null
  }
  if (view.getUint32(0, true) === 0x9ac6cdd7) {
    const inch = view.getUint16(14, true) || 1440
    const width = (Math.abs(view.getInt16(10, true) - view.getInt16(6, true)) / inch) * 96
    const height = (Math.abs(view.getInt16(12, true) - view.getInt16(8, true)) / inch) * 96
    return width > 0 && height > 0 ? { width, height } : null
  }
  return null
}

const MAX_NATURAL = 1600
const textEncoder = new TextEncoder()

export type MediaWorkerReq =
  | { id: number; kind: 'tiff'; bytes: Uint8Array }
  | { id: number; kind: 'metafile'; bytes: Uint8Array }
  | { id: number; kind: 'convertRaster'; bytes: Uint8Array; mime: string; photo: boolean }

export type MediaWorkerRes =
  | { id: number; kind: 'tiff'; data: Uint8ClampedArray<ArrayBuffer>; width: number; height: number }
  | { id: number; kind: 'metafile'; svg: Uint8Array<ArrayBuffer> | null; width: number; height: number }
  | { id: number; kind: 'convertRaster'; bytes: Uint8Array<ArrayBuffer>; mime: 'image/png' | 'image/jpeg'; width: number; height: number }
  | { id: number; kind: 'error'; error: string }

self.onmessage = async (event: MessageEvent<MediaWorkerReq>) => {
  const msg = event.data
  try {
    switch (msg.kind) {
      case 'tiff': {
        const { default: UTIF } = await import('utif')
        const buffer = msg.bytes.slice().buffer
        const pages = UTIF.decode(buffer)
        for (const page of pages) {
          UTIF.decodeImage(buffer, page, pages)
          if (!page.width || !page.height) continue
          const rgba = UTIF.toRGBA8(page)
          const data = new Uint8ClampedArray(rgba.buffer as ArrayBuffer, rgba.byteOffset, page.width * page.height * 4)
          const owned = data.byteOffset === 0 && data.byteLength === data.buffer.byteLength ? data : new Uint8ClampedArray(data)
          const res: MediaWorkerRes = { id: msg.id, kind: 'tiff', data: owned, width: page.width, height: page.height }
          self.postMessage(res, [owned.buffer])
          return
        }
        throw new Error('This TIFF file has no picture in it.')
      }
      case 'metafile': {
        const { convertMetafileToSvg } = await import('emf-converter')
        const markup = await convertMetafileToSvg(msg.bytes.slice())
        const root = markup && /^<svg\b[^>]*>/.exec(markup)?.[0]
        if (!markup || !root) {
          const res: MediaWorkerRes = { id: msg.id, kind: 'metafile', svg: null, width: 0, height: 0 }
          self.postMessage(res)
          return
        }
        let size = metafileSize(msg.bytes)
        if (!size) {
          const w = Number(/\swidth="([\d.]+)"/.exec(root)?.[1]) || 400
          const h = Number(/\sheight="([\d.]+)"/.exec(root)?.[1]) || 300
          const scale = Math.min(1, MAX_NATURAL / Math.max(w, h))
          size = { width: w * scale, height: h * scale }
        }
        const width = Math.max(1, Math.round(size.width))
        const height = Math.max(1, Math.round(size.height))
        const sized = root.replace(/\s(width|height)="[^"]*"/g, '').replace(/^<svg\b/, `<svg width="${width}" height="${height}" preserveAspectRatio="none"`)
        const encoded = textEncoder.encode(sized + markup.slice(root.length))
        const owned = encoded.byteOffset === 0 && encoded.byteLength === encoded.buffer.byteLength ? (encoded as Uint8Array<ArrayBuffer>) : new Uint8Array(encoded)
        const res: MediaWorkerRes = { id: msg.id, kind: 'metafile', svg: owned, width, height }
        self.postMessage(res, [owned.buffer])
        return
      }
      case 'convertRaster': {
        if (typeof createImageBitmap !== 'function' || typeof OffscreenCanvas === 'undefined') {
          throw new Error('OffscreenCanvas is unavailable in this worker.')
        }
        const bitmap = await createImageBitmap(new Blob([msg.bytes as Uint8Array<ArrayBuffer>], { type: msg.mime }))
        const width = bitmap.width
        const height = bitmap.height
        const canvas = new OffscreenCanvas(width, height)
        try {
          const ctx = canvas.getContext('2d')
          if (!ctx) throw new Error('2D context unavailable in worker.')
          ctx.drawImage(bitmap, 0, 0)
          let outMime: 'image/png' | 'image/jpeg' = 'image/png'
          if (msg.photo) {
            const rgba = ctx.getImageData(0, 0, width, height)
            if (isOpaquePixels(rgba.data)) outMime = 'image/jpeg'
          }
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
