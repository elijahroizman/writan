/// <reference lib="webworker" />
// Opens and writes password-protected Office files away from the page: a password is hashed 100,000
// times on purpose, which takes a tenth of a second. The WebAssembly module is loaded only here.

import init, { openProtected, protectDocument, randomNeeded } from './wasm/office_crypt_wasm'
import wasmUrl from './wasm/office_crypt_wasm_bg.wasm?url'

export type CryptWorkerRequest = { id: number; kind: 'open' | 'protect'; bytes: Uint8Array; password: string }
/** `bytes` is null when the password was wrong. */
export type CryptWorkerResponse = { id: number; bytes: Uint8Array | null } | { id: number; error: string }

let ready: Promise<unknown> | null = null

self.onmessage = async ({ data: { id, kind, bytes, password } }: MessageEvent<CryptWorkerRequest>) => {
  try {
    await (ready ??= init({ module_or_path: wasmUrl }))
    const out = kind === 'open' ? (openProtected(bytes, password) ?? null) : protectDocument(bytes, password, crypto.getRandomValues(new Uint8Array(randomNeeded())))
    self.postMessage({ id, bytes: out } satisfies CryptWorkerResponse, out ? [out.buffer] : [])
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) } satisfies CryptWorkerResponse)
  }
}
