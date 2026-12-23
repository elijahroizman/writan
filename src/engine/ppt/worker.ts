/// <reference lib="webworker" />
// Converts old PowerPoint files away from the page. A WebAssembly memory never gets smaller, so the
// converter's (60 MB for a 10 MB deck) goes with this worker.

import { legacyPptToPptx } from './load'

export type PptWorkerRequest = { id: number; bytes: Uint8Array }
export type PptWorkerResponse = { id: number; bytes: Uint8Array } | { id: number; error: string }

self.onmessage = async ({ data: { id, bytes } }: MessageEvent<PptWorkerRequest>) => {
  try {
    const out = await legacyPptToPptx(bytes)
    self.postMessage({ id, bytes: out } satisfies PptWorkerResponse, [out.buffer])
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) } satisfies PptWorkerResponse)
  }
}
