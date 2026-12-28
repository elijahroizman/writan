// Password-protected Office files, read and written in a worker (worker.ts). What the app does with
// them is in lib/protection.ts. It imports nothing of the app's: what it shares with the app's startup code
// would load in more pieces, later.

import { createWorkerRpc } from '../../lib/workerRpc'
import type { CryptWorkerRequest, CryptWorkerResponse } from './worker'

const rpc = createWorkerRpc<CryptWorkerRequest, CryptWorkerResponse>({
  create: () => new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'writan-crypt' }),
  // Its memory has the document and the password in it.
  idleMs: 1000,
  errorMessage: 'Writan couldn’t work with this file’s password.',
  getError: (res) => ('error' in res ? res.error : undefined),
})

/** The document in a protected file, or null when the password is wrong. */
export async function openProtected(file: Uint8Array, password: string): Promise<Uint8Array | null> {
  const res = await rpc.call({ kind: 'open', bytes: file, password })
  return 'bytes' in res ? res.bytes : null
}

/** A document as a file that opens only with `password`. */
export async function protectDocument(document: Uint8Array, password: string): Promise<Uint8Array> {
  const res = await rpc.call({ kind: 'protect', bytes: document, password })
  if (!('bytes' in res) || !res.bytes) throw new Error('The file couldn’t be protected with its password.')
  return res.bytes
}

/** The hash of the password that takes a restriction off a Word document (crates/office-crypt-wasm/src/restriction.rs), or null when it's hashed in a way that isn't known here. */
export async function restrictionHash(password: string, salt: Uint8Array, algorithm: string, times: number, plain = false): Promise<Uint8Array | null> {
  // (A copy, as the worker takes what it's sent.)
  const res = await rpc.call({ kind: 'hash', bytes: salt.slice(), password, algorithm, times, plain })
  return 'bytes' in res ? res.bytes : null
}
