// HEIC photos the web view can't read itself, decoded with libheif in a worker: a 12-megapixel
// photo takes a couple of seconds, which would freeze the window on the main thread. The worker
// stays a little while for the next photo (pictures are often opened together), then goes, and
// takes libheif's memory with it.

import { createWorkerRpc, toTransferCopy } from '../workerRpc'
import type { Pixels } from './heicPixels'

type HeicReq = { id: number; bytes: Uint8Array }
type HeicRes = { id: number; error?: string } & Partial<Pixels>

const rpc = createWorkerRpc<HeicReq, HeicRes>({
  create: () => new Worker(new URL('./heicWorker.ts', import.meta.url), { type: 'module', name: 'heic' }),
  idleMs: 15_000,
  timeoutMs: 60_000,
  errorMessage: 'Couldn’t decode this HEIC photo.',
  getError: (res) => res.error,
})

export async function decodeHeic(bytes: Uint8Array): Promise<ImageData> {
  const copy = toTransferCopy(bytes)
  const { data, width, height } = await rpc.call({ bytes: copy }, [copy.buffer])
  return new ImageData(data!, width!, height!)
}
