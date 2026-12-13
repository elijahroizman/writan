// Windows metafiles (EMF and WMF): drawings recorded as Windows drawing calls. Word and PowerPoint
// keep charts pasted from Excel, Visio diagrams and old clip art as these, and no web view draws
// them. Our Rust/WASM converter (crates/office-images-wasm) plays the records into SVG. Small
// metafiles convert on the main thread to avoid worker start-up cost; large ones run in the media
// worker so heavy drawings never block input or painting.

import { toTransferCopy } from '../workerRpc'
import { callMediaWorker, yieldToMain } from './mediaClient'
import { convertMetafileWasm, loadImagesWasm } from './wasmLoader'

/** Metafiles up to this size convert on the main thread; larger ones run in the media worker. */
export const MAIN_THREAD_METAFILE_BYTES = 128 * 1024

/**
 * The metafile as SVG markup, and the size to show it at. Null when the bytes aren't a readable
 * Windows metafile.
 */
export async function metafileToSvg(bytes: Uint8Array, signal?: AbortSignal): Promise<{ svg: Uint8Array; width: number; height: number } | null> {
  if (bytes.length <= MAIN_THREAD_METAFILE_BYTES || typeof Worker === 'undefined') {
    await loadImagesWasm()
    await yieldToMain()
    signal?.throwIfAborted()
    return await convertMetafileWasm(bytes)
  }
  const copy = toTransferCopy(bytes)
  const res = await callMediaWorker({ kind: 'metafile', bytes: copy }, [copy.buffer], signal)
  if (res.kind !== 'metafile') return null
  return res.svg ? { svg: res.svg, width: res.width, height: res.height } : null
}
