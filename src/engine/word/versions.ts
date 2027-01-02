// Whether a saved version of a Word document has some text in it, in a worker (versionWorker.ts).

import { createWorkerRpc } from '../../lib/workerRpc'
import { inCurrentFormat } from '../import/client'
import type { VersionWorkerRequest, VersionWorkerResponse } from './versionWorker'

const rpc = createWorkerRpc<VersionWorkerRequest, VersionWorkerResponse>({
  create: () => new Worker(new URL('./versionWorker.ts', import.meta.url), { type: 'module', name: 'writan-versions' }),
  idleMs: 1000,
  errorMessage: 'This version couldn’t be searched.',
  getError: (res) => ('error' in res ? res.error : undefined),
})

/** Whether find would come upon `query` somewhere in `bytes`. Stopping it with `signal` ends the worker. */
export async function versionHas(bytes: Uint8Array, query: string, signal: AbortSignal): Promise<boolean> {
  const res = await rpc.call({ bytes: await inCurrentFormat(bytes, 'word'), query }, [], signal)
  return 'has' in res && res.has
}
