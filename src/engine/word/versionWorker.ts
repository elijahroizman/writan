/// <reference lib="webworker" />
// Looks for text in saved versions of a Word document away from the page, which stays free to type
// and scrub in. What reading up to 300 files leaves in the engine's memory goes with this worker.

import init, { versionHas } from '../wasm/office_word_wasm'
import wasmUrl from '../wasm/office_word_wasm_bg.wasm?url'

export type VersionWorkerRequest = { id: number; bytes: Uint8Array; query: string }
export type VersionWorkerResponse = { id: number; has: boolean } | { id: number; error: string }

let ready: Promise<unknown> | null = null

self.onmessage = async ({ data: { id, bytes, query } }: MessageEvent<VersionWorkerRequest>) => {
  try {
    await (ready ??= init({ module_or_path: wasmUrl }))
    self.postMessage({ id, has: versionHas(bytes, query) } satisfies VersionWorkerResponse)
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) } satisfies VersionWorkerResponse)
  }
}
