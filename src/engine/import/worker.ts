/// <reference lib="webworker" />
// Converts older formats away from the page. A WebAssembly memory never gets smaller, so the
// converter's (60 MB for a 10 MB deck) goes with this worker.

import type { OldFormat } from './format'
import { toCurrentFormat } from './load'

export type ImportWorkerRequest = { id: number; bytes: Uint8Array; format: OldFormat }
export type ImportWorkerResponse = { id: number; bytes: Uint8Array } | { id: number; error: string }

self.onmessage = async ({ data: { id, bytes, format } }: MessageEvent<ImportWorkerRequest>) => {
  try {
    const out = await toCurrentFormat(bytes, format)
    self.postMessage({ id, bytes: out } satisfies ImportWorkerResponse, [out.buffer])
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) } satisfies ImportWorkerResponse)
  }
}
