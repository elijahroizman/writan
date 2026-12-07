// TIFF pictures (scanners and fax software save them) decode natively only in Safari's engine.
// Elsewhere UTIF.js reads them (see tiffPixels.ts). A small TIFF decodes on the main thread: the
// media worker's start-up and the copies to and from it cost more than the decode. A big one
// decodes in the media worker so a multi-megapixel scan doesn't block the main thread.

import { toTransferCopy } from '../workerRpc'
import { callMediaWorker, yieldToMain } from './mediaClient'
import { decodeTiffPixels, loadUtif, tiffDamaged, tiffSize, tiffStripsBounded } from './tiffPixels'

/**
 * TIFFs up to this many pixels, and this many bytes, decode on the main thread. Measured in
 * Chromium on a 4-core i5-7500: UTIF.js decodes a 640x480 LZW photo (737 KB) in 23 to 28 ms and a
 * 600x400 logo in 13 to 15 ms, while the media worker's first call (start it, import UTIF.js)
 * costs 40 to 100 ms more than a warm one. An 800x600 LZW photo (1.1 MB) took 43 to 45 ms and a
 * 1240x1754 fax page 46 to 49 ms, so both go to the worker.
 */
export const MAIN_THREAD_TIFF_PIXELS = 500_000
export const MAIN_THREAD_TIFF_BYTES = 1024 * 1024

/**
 * Compressions whose UTIF.js decoder takes time in proportion to the data and can't run past its
 * end: none (1), LZW (5, bounded in tiffPixels.ts), Deflate (8, 32946) and PackBits (32773). CCITT
 * fax goes to the worker: a dithered 800x600 page took 453 ms in its decoder.
 */
const INLINE_COMPRESSIONS = new Set([1, 5, 8, 32946, 32773])

/** Whether a TIFF is small enough to decode on the main thread. */
export function tiffDecodesInline(bytes: Uint8Array): boolean {
  if (bytes.length > MAIN_THREAD_TIFF_BYTES) return false
  // A TIFF whose first directory has no size could hold a page of any size after it: a fax page
  // of a few KB can be 8 MP. It goes to the worker.
  const size = tiffSize(bytes)
  // Only stripped TIFFs whose decoder stops at the end of the data (see INLINE_COMPRESSIONS) decode
  // here. Anything else goes to the worker, whose timeout ends a decode a damaged file keeps going.
  return !!size && !size.tiled && INLINE_COMPRESSIONS.has(size.compression) && size.width * size.height <= MAIN_THREAD_TIFF_PIXELS && tiffStripsBounded(bytes)
}

/**
 * The first page of a TIFF. With `maxSize`, a TIFF decoded in the media worker comes back no
 * bigger than that along its longer side, so a thumbnail doesn't carry the full-size pixels back.
 */
export async function decodeTiff(bytes: Uint8Array, options: { maxSize?: number; signal?: AbortSignal } = {}): Promise<ImageData> {
  if (tiffDamaged(bytes)) throw new Error('This picture is damaged, or in a form Writan can’t read.')
  if (tiffDecodesInline(bytes) || typeof Worker === 'undefined') {
    // Loaded first, then a yield: TIFFs that waited for UTIF.js to load each decode in a task of their own.
    await loadUtif()
    await yieldToMain()
    options.signal?.throwIfAborted()
    // A copy, so UTIF.js never touches the caller's bytes. It's small: this TIFF is.
    const { data, width, height } = await decodeTiffPixels(bytes.slice().buffer)
    return new ImageData(data, width, height)
  }
  const copy = toTransferCopy(bytes)
  const res = await callMediaWorker({ kind: 'tiff', bytes: copy, maxSize: options.maxSize }, [copy.buffer], options.signal)
  if (res.kind !== 'tiff') throw new Error('Unexpected response from TIFF decoder.')
  return new ImageData(res.data, res.width, res.height)
}
