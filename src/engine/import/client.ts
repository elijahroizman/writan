// Opening a file in an older format, or another app's: its conversion, in a worker (worker.ts).

import { createWorkerRpc } from '../../lib/workerRpc'
import type { EngineKind } from '../kind'
import { oldFormatOf } from './format'
import type { ImportWorkerRequest, ImportWorkerResponse } from './worker'

const rpc = createWorkerRpc<ImportWorkerRequest, ImportWorkerResponse>({
  create: () => new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'writan-import' }),
  idleMs: 1000,
  errorMessage: 'This file couldn’t be converted.',
  getError: (res) => ('error' in res ? res.error : undefined),
})

/** The document in the format its engine reads: converted, or the same bytes when it's in that already. */
export async function inCurrentFormat(bytes: Uint8Array, kind: EngineKind): Promise<Uint8Array> {
  const format = oldFormatOf(bytes, kind)
  if (!format) return bytes
  const res = await rpc.call({ bytes, format })
  return 'bytes' in res ? res.bytes : new Uint8Array()
}
