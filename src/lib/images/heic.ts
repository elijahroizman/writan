// HEIC photos the web view can't read itself. In the app on macOS and Windows the system decodes
// them (ImageIO, or WIC with the HEIF and HEVC Video Extensions; src-tauri/src/heic). Elsewhere,
// and on a Windows without those extensions, libheif decodes them in a worker: a 12-megapixel
// photo takes a couple of seconds, which would freeze the window on the main thread. The worker
// stays a little while for the next photo (pictures are often opened together), then goes, and
// takes libheif's memory with it.

import { invoke } from '@tauri-apps/api/core'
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

/** What src-tauri/src/heic says when the system has no HEIC decoder. */
const UNAVAILABLE = 'No system HEIC decoder.'

/** Whether to ask the system: the app on macOS or Windows, until it says it can't. */
let system =
  typeof window !== 'undefined' &&
  '__TAURI_INTERNALS__' in window &&
  typeof navigator !== 'undefined' &&
  /Mac|Win/.test(navigator.platform || navigator.userAgent)

/** The photo decoded by the system, or null when it can't. Its width and height follow its pixels. */
async function systemHeic(bytes: Uint8Array): Promise<ImageData | null> {
  if (!system) return null
  try {
    const answer = await invoke<ArrayBuffer>('decode_heic', bytes)
    const size = new DataView(answer, answer.byteLength - 8)
    const width = size.getUint32(0, true)
    const height = size.getUint32(4, true)
    return new ImageData(new Uint8ClampedArray(answer, 0, width * height * 4), width, height)
  } catch (err) {
    if (String(err).includes(UNAVAILABLE)) system = false
    return null
  }
}

export async function decodeHeic(bytes: Uint8Array): Promise<ImageData> {
  const decoded = await systemHeic(bytes)
  if (decoded) return decoded
  const copy = toTransferCopy(bytes)
  const { data, width, height } = await rpc.call({ bytes: copy }, [copy.buffer])
  return new ImageData(data!, width!, height!)
}
