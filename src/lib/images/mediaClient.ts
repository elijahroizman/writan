// Lazy, idle-terminating pool of media workers shared across TIFF decoding, EMF/WMF conversion,
// and off-main-thread raster conversion for PDF export.

import { createWorkerRpc, type DistributiveOmit, type WorkerRpcClient } from '../workerRpc'
import type { MediaWorkerReq, MediaWorkerRes } from './mediaWorker'

type Slot = {
  rpc: WorkerRpcClient<MediaWorkerReq, MediaWorkerRes>
  inFlight: number
}

const MAX_WORKERS = Math.min(4, Math.max(2, Math.floor((typeof navigator !== 'undefined' ? navigator.hardwareConcurrency || 4 : 4) / 2)))
const slots: Slot[] = []

function pickSlot(): Slot {
  for (const s of slots) {
    if (s.inFlight === 0) return s
  }
  if (slots.length < MAX_WORKERS) {
    const created: Slot = {
      rpc: createWorkerRpc<MediaWorkerReq, MediaWorkerRes>({
        create: () => new Worker(new URL('./mediaWorker.ts', import.meta.url), { type: 'module', name: 'writan-media' }),
        // Each keeps what its biggest picture took, up to 50 MB for a large metafile.
        idleMs: 5_000,
        timeoutMs: 60_000,
        errorMessage: 'The media worker stopped unexpectedly.',
        getError: (res) => (res.kind === 'error' ? res.error : undefined),
      }),
      inFlight: 0,
    }
    slots.push(created)
    return created
  }
  let best = slots[0]
  for (let i = 1; i < slots.length; i++) {
    if (slots[i].inFlight < best.inFlight) best = slots[i]
  }
  return best
}

/**
 * Lets the browser handle input and draw a frame before a main-thread decode. Several pictures
 * decoding at once (a slide of small TIFFs) then run as separate short tasks, not one long one.
 */
export function yieldToMain(): Promise<void> {
  const scheduler = (globalThis as { scheduler?: { yield?: () => Promise<void> } }).scheduler
  return scheduler?.yield ? scheduler.yield() : new Promise((resolve) => setTimeout(resolve, 0))
}

export async function callMediaWorker(
  request: DistributiveOmit<MediaWorkerReq, 'id'>,
  transfers?: Transferable[],
  signal?: AbortSignal,
): Promise<MediaWorkerRes> {
  const slot = pickSlot()
  slot.inFlight++
  try {
    return await slot.rpc.call(request, transfers, signal)
  } finally {
    slot.inFlight--
  }
}
