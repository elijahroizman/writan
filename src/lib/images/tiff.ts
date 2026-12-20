// TIFF pictures (scanners and fax software save them) decode natively only in Safari's engine.
// Elsewhere our Rust/WASM decoder reads them (crates/office-images-wasm). Small TIFFs decode on
// the main thread to avoid worker start-up and transfer cost; big ones decode in the media worker
// so a multi-megapixel scan doesn't block input or painting.

import { toTransferCopy } from '../workerRpc'
import { callMediaWorker, yieldToMain } from './mediaClient'
import { decodeTiffToPngWasm, decodeTiffWasm, loadImagesWasm } from './wasmLoader'

/**
 * TIFFs up to this many pixels and bytes decode on the main thread; bigger ones use the worker
 * so multi-megapixel scans and parallel slide/page decodes stay off the main thread.
 */
export const MAIN_THREAD_TIFF_PIXELS = 500_000
export const MAIN_THREAD_TIFF_BYTES = 1024 * 1024

/** Classic TIFF's first image directory. BigTIFF and invalid headers go to the decoder. */
function firstDirectory(bytes: Uint8Array) {
  if (bytes.length < 8 || bytes[0] !== bytes[1]) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const le = bytes[0] === 0x49 ? true : bytes[0] === 0x4d ? false : null
  if (le === null || view.getUint16(2, le) !== 42) return null
  const ifd = view.getUint32(4, le)
  if (ifd + 2 > bytes.length) return null
  const count = view.getUint16(ifd, le)
  if (ifd + 2 + count * 12 > bytes.length) return null
  return { view, le, ifd, count }
}

function tiffDimensions(bytes: Uint8Array): { width: number; height: number } | null {
  const directory = firstDirectory(bytes)
  if (!directory) return null
  const { view, le, ifd, count } = directory
  let width = 0
  let height = 0
  for (let i = 0; i < count; i++) {
    const entry = ifd + 2 + i * 12
    const tag = view.getUint16(entry, le)
    if (tag !== 256 && tag !== 257) continue
    if (view.getUint32(entry + 4, le) !== 1) return null
    const type = view.getUint16(entry + 2, le)
    const val = type === 3 ? view.getUint16(entry + 8, le) : type === 4 ? view.getUint32(entry + 8, le) : 0
    if (tag === 256) width = val
    else height = val
  }
  return width > 0 && height > 0 ? { width, height } : null
}

/**
 * PDF can use an upright, 8-bit grayscale or RGB Deflate strip without a predictor.
 * Read only the layout tags. Anything else goes through the regular TIFF decoder.
 */
export function deflatedTiffStrip(bytes: Uint8Array) {
  const directory = firstDirectory(bytes)
  if (!directory) return
  const { view, le, ifd, count } = directory
  const entries = new Map<number, number>()
  for (let i = 0; i < count; i++) {
    const entry = ifd + 2 + i * 12
    const tag = view.getUint16(entry, le)
    if (tag > 339) continue
    if (entries.has(tag)) return
    entries.set(tag, entry)
  }
  // A scalar SHORT or LONG. An array of strip offsets or byte counts means multiple strips.
  const scalar = (tag: number, fallback = 0) => {
    const entry = entries.get(tag)
    if (entry === undefined) return fallback
    if (view.getUint32(entry + 4, le) !== 1) return 0
    const type = view.getUint16(entry + 2, le)
    return type === 3 ? view.getUint16(entry + 8, le) : type === 4 ? view.getUint32(entry + 8, le) : 0
  }
  if (scalar(259) !== 8) return // Adobe Deflate
  if (entries.has(324) || entries.has(325) || entries.has(338)) return // Tiles or extra samples
  // Default fill order, orientation, planar configuration and predictor.
  if (scalar(266, 1) !== 1 || scalar(274, 1) !== 1 || scalar(284, 1) !== 1 || scalar(317, 1) !== 1) return
  const width = scalar(256)
  const height = scalar(257)
  const channels = scalar(277, 1)
  const offset = scalar(273)
  const length = scalar(279)
  if (!width || !height || !offset || !length || offset + length > bytes.length || scalar(278, height) < height) return
  if (channels !== 1 && channels !== 3) return
  if (scalar(262) !== (channels === 1 ? 1 : 2)) return // BlackIsZero or RGB
  // BitsPerSample and SampleFormat are SHORT arrays, one entry per channel.
  const allSamples = (tag: number, value: number) => {
    const entry = entries.get(tag)
    if (entry === undefined || view.getUint16(entry + 2, le) !== 3 || view.getUint32(entry + 4, le) !== channels) return false
    const start = channels === 1 ? entry + 8 : view.getUint32(entry + 8, le)
    if (start + channels * 2 > bytes.length) return false
    for (let c = 0; c < channels; c++) {
      if (view.getUint16(start + c * 2, le) !== value) return false
    }
    return true
  }
  if (!allSamples(258, 8) || (entries.has(339) && !allSamples(339, 1))) return
  return { width, height, channels, data: bytes.subarray(offset, offset + length) }
}

/** Whether a TIFF is small enough to decode on the main thread. */
export function tiffDecodesInline(bytes: Uint8Array): boolean {
  if (bytes.length > MAIN_THREAD_TIFF_BYTES) return false
  const dims = tiffDimensions(bytes)
  return !!dims && dims.width * dims.height <= MAIN_THREAD_TIFF_PIXELS
}

/**
 * The first page of a TIFF. With `maxSize`, larger images are downsampled inside Rust/WASM before
 * pixels cross back to JavaScript.
 */
export async function decodeTiff(bytes: Uint8Array, options: { maxSize?: number; signal?: AbortSignal } = {}): Promise<ImageData> {
  if (tiffDecodesInline(bytes) || typeof Worker === 'undefined') {
    await loadImagesWasm()
    await yieldToMain()
    options.signal?.throwIfAborted()
    const { data, width, height } = await decodeTiffWasm(bytes, options.maxSize)
    return new ImageData(data, width, height)
  }
  const copy = toTransferCopy(bytes)
  const res = await callMediaWorker({ kind: 'tiff', bytes: copy, maxSize: options.maxSize }, [copy.buffer], options.signal)
  if (res.kind !== 'tiff') throw new Error('Unexpected response from TIFF decoder.')
  return new ImageData(res.data, res.width, res.height)
}

/**
 * Decodes the first page of a TIFF directly into PNG bytes inside Rust/WASM (inline for small
 * TIFFs, in the media worker for larger ones), avoiding canvas allocation and main-thread PNG
 * encoding.
 */
export async function tiffToPng(bytes: Uint8Array, signal?: AbortSignal): Promise<{ bytes: Uint8Array; type: 'image/png'; width: number; height: number }> {
  if (tiffDecodesInline(bytes) || typeof Worker === 'undefined') {
    await loadImagesWasm()
    await yieldToMain()
    signal?.throwIfAborted()
    const { bytes: png, width, height } = await decodeTiffToPngWasm(bytes)
    return { bytes: png, type: 'image/png', width, height }
  }
  const copy = toTransferCopy(bytes)
  const res = await callMediaWorker({ kind: 'tiffPng', bytes: copy }, [copy.buffer], signal)
  if (res.kind !== 'tiffPng') throw new Error('Unexpected response from TIFF decoder.')
  return { bytes: res.bytes, type: 'image/png', width: res.width, height: res.height }
}
