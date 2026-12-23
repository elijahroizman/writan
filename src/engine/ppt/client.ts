// Opening an old PowerPoint file: its conversion to .pptx, in a worker (worker.ts).

import { createWorkerRpc } from '../../lib/workerRpc'
import type { PptWorkerRequest, PptWorkerResponse } from './worker'

const rpc = createWorkerRpc<PptWorkerRequest, PptWorkerResponse>({
  create: () => new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'writan-ppt' }),
  idleMs: 1000,
  errorMessage: 'This old PowerPoint file couldn’t be converted.',
  getError: (res) => ('error' in res ? res.error : undefined),
})

/** Converts a legacy binary PowerPoint file to `.pptx` bytes. */
export async function convertPpt(bytes: Uint8Array): Promise<Uint8Array> {
  const res = await rpc.call({ bytes })
  return 'bytes' in res ? res.bytes : new Uint8Array()
}
