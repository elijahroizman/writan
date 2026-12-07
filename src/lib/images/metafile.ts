// Windows metafiles (EMF and WMF): drawings recorded as Windows drawing calls. Word and PowerPoint
// keep charts pasted from Excel, Visio diagrams and old clip art as these, and no web view draws
// them. emf-converter (Apache-2.0) plays the records into an SVG inside the media worker so heavy
// drawings never block the main thread. It's a chunk of its own, loaded on first use.

import { toTransferCopy } from '../workerRpc'
import { callMediaWorker } from './mediaClient'

/**
 * The metafile as SVG markup, and the size to show it at. Null when it isn't a metafile
 * emf-converter can read.
 */
export async function metafileToSvg(bytes: Uint8Array, signal?: AbortSignal): Promise<{ svg: Uint8Array; width: number; height: number } | null> {
  const copy = toTransferCopy(bytes)
  const res = await callMediaWorker({ kind: 'metafile', bytes: copy }, [copy.buffer], signal)
  if (res.kind !== 'metafile') return null
  return res.svg ? { svg: res.svg, width: res.width, height: res.height } : null
}
