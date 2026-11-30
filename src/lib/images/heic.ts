// HEIC photos the web view can't read itself, decoded with libheif in a worker: a 12-megapixel
// photo takes a couple of seconds, which would freeze the window on the main thread. The worker
// stays a little while for the next photo (pictures are often opened together), then goes, and
// takes libheif's memory with it.

import type { Pixels } from './heicPixels'

/** How long the worker waits for another photo before it's stopped. */
const IDLE_MS = 15_000
/** A photo not decoded in this long never will be: the worker is stopped and the next starts afresh. */
const GIVE_UP_MS = 60_000

let worker: Worker | null = null
let idle: ReturnType<typeof setTimeout> | undefined
let nextId = 0
const waiting = new Map<number, { resolve: (p: Pixels) => void; reject: (e: Error) => void; timer: ReturnType<typeof setTimeout> }>()

function stop() {
  worker?.terminate()
  worker = null
  for (const w of waiting.values()) {
    clearTimeout(w.timer)
    w.reject(new Error('Couldn’t decode this HEIC photo.'))
  }
  waiting.clear()
}

function startWorker(): Worker {
  const w = new Worker(new URL('./heicWorker.ts', import.meta.url), { type: 'module', name: 'heic' })
  w.onmessage = (e: MessageEvent<{ id: number; error?: string } & Partial<Pixels>>) => {
    const job = waiting.get(e.data.id)
    waiting.delete(e.data.id)
    if (!job) return
    clearTimeout(job.timer)
    if (e.data.error !== undefined) job.reject(new Error(e.data.error))
    else job.resolve({ data: e.data.data!, width: e.data.width!, height: e.data.height! })
    if (!waiting.size) idle = setTimeout(stop, IDLE_MS)
  }
  // The worker didn't load, crashed, or sent what can't be read.
  w.onerror = () => stop()
  w.onmessageerror = () => stop()
  return w
}

function inWorker(bytes: Uint8Array): Promise<Pixels> {
  clearTimeout(idle)
  worker ??= startWorker()
  const id = ++nextId
  const copy = bytes.slice()
  return new Promise<Pixels>((resolve, reject) => {
    waiting.set(id, { resolve, reject, timer: setTimeout(stop, GIVE_UP_MS) })
    worker!.postMessage({ id, bytes: copy }, [copy.buffer])
  })
}

export async function decodeHeic(bytes: Uint8Array): Promise<ImageData> {
  const { data, width, height } = await inWorker(bytes)
  return new ImageData(data, width, height)
}
