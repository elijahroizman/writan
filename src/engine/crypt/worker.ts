/// <reference lib="webworker" />
// Opens and writes password-protected Office files away from the page: a password is hashed 100,000
// times on purpose, which takes a tenth of a second. The WebAssembly module is loaded only here.

import init, { openProtected, protectDocument, randomNeeded, restrictionHash } from './wasm/office_crypt_wasm'
import wasmUrl from './wasm/office_crypt_wasm_bg.wasm?url'

/** For `hash`, `bytes` is the salt. */
export type CryptWorkerRequest = { id: number; bytes: Uint8Array; password: string } & ({ kind: 'open' | 'protect' } | { kind: 'hash'; algorithm: string; times: number; plain: boolean })
/** `bytes` is null when the password was wrong, or hashed in a way that isn't known here. */
export type CryptWorkerResponse = { id: number; bytes: Uint8Array | null } | { id: number; error: string }

let ready: Promise<unknown> | null = null

self.onmessage = async ({ data }: MessageEvent<CryptWorkerRequest>) => {
  const { id, bytes, password } = data
  try {
    await (ready ??= init({ module_or_path: wasmUrl }))
    const out =
      data.kind === 'hash' ? (restrictionHash(password, data.algorithm, bytes, data.times, data.plain) ?? null)
      : data.kind === 'open' ? (openProtected(bytes, password) ?? null)
      : protectDocument(bytes, password, crypto.getRandomValues(new Uint8Array(randomNeeded())))
    self.postMessage({ id, bytes: out } satisfies CryptWorkerResponse, out ? [out.buffer] : [])
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) } satisfies CryptWorkerResponse)
  }
}
