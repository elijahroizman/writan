// TIFF pictures (scanners and fax software save them) decode natively only in Safari's engine.
// Elsewhere UTIF.js (MIT) reads them inside the media worker so multi-megapixel scans never
// block the main thread. It's a chunk of its own, loaded the first time a TIFF needs it.

/// <reference path="./utif.d.ts" />
import { toTransferCopy } from '../workerRpc'
import { callMediaWorker } from './mediaClient'

/** The first page of a TIFF, decoded off the main thread in the media worker. */
export async function decodeTiff(bytes: Uint8Array, signal?: AbortSignal): Promise<ImageData> {
  const copy = toTransferCopy(bytes)
  const res = await callMediaWorker({ kind: 'tiff', bytes: copy }, [copy.buffer], signal)
  if (res.kind !== 'tiff') throw new Error('Unexpected response from TIFF decoder.')
  return new ImageData(res.data, res.width, res.height)
}
