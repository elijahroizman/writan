// Windows metafiles (EMF and WMF): drawings recorded as Windows drawing calls. Word and PowerPoint
// keep charts pasted from Excel, Visio diagrams and old clip art as these, and no web view draws
// them. emf-converter plays the records into an SVG (see metafileSvg.ts), which keeps them sharp
// at any zoom. A small metafile plays on the main thread: the media worker's start-up and the
// copies to and from it cost more than the conversion. A big one plays in the media worker.

import { toTransferCopy } from '../workerRpc'
import { callMediaWorker, yieldToMain } from './mediaClient'
import { convertMetafile, metafileHasPictures } from './metafileSvg'

/**
 * Metafiles up to this many bytes play on the main thread. Measured in Chromium on a 4-core
 * i5-7500: emf-converter plays about 2.4 KB of records a millisecond (216 KB in 90 to 96 ms), so
 * this stays near 50 ms, while the media worker's first call (start it, import emf-converter)
 * took 270 to 325 ms for a 5 KB metafile that a warm one played in 6 to 8 ms.
 */
export const MAIN_THREAD_METAFILE_BYTES = 128 * 1024

/**
 * The metafile as SVG markup, and the size to show it at. Null when it isn't a metafile
 * emf-converter can read.
 */
export async function metafileToSvg(bytes: Uint8Array, signal?: AbortSignal): Promise<{ svg: Uint8Array; width: number; height: number } | null> {
  // One with a bitmap in it plays in the worker too: a run-length-encoded bitmap can make tens of MB
  // of pixels from a few KB.
  if ((bytes.length <= MAIN_THREAD_METAFILE_BYTES && !metafileHasPictures(bytes)) || typeof Worker === 'undefined') {
    // With a signal (an export), emf-converter stops when it aborts. Without one it plays straight
    // through: yielding every 16 ms made a 130 KB metafile take 149 ms instead of about 55.
    await yieldToMain()
    return convertMetafile(bytes, signal)
  }
  const copy = toTransferCopy(bytes)
  const res = await callMediaWorker({ kind: 'metafile', bytes: copy }, [copy.buffer], signal)
  if (res.kind !== 'metafile') return null
  return res.svg ? { svg: res.svg, width: res.width, height: res.height } : null
}
