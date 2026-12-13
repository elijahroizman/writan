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

/**
 * Reads the first IFD's width and height without decoding pixels. Returns null for BigTIFF,
 * damaged headers, or a directory with no dimensions (which goes to the worker).
 */
function tiffDimensions(bytes: Uint8Array): { width: number; height: number } | null {
  if (bytes.length < 8 || bytes[0] !== bytes[1]) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const le = bytes[0] === 0x49 ? true : bytes[0] === 0x4d ? false : null
  if (le === null || view.getUint16(2, le) !== 42) return null
  const ifd = view.getUint32(4, le)
  if (ifd + 2 > bytes.length) return null
  const count = view.getUint16(ifd, le)
  if (ifd + 2 + count * 12 > bytes.length) return null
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
