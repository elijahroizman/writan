/// <reference lib="webworker" />
// Decodes HEIC photos for heic.ts, off the main thread.

import { heicPixels } from './heicPixels'

self.onmessage = async (e: MessageEvent<{ id: number; bytes: Uint8Array }>) => {
  const { id, bytes } = e.data
  try {
    const { data, width, height } = await heicPixels(bytes)
    self.postMessage({ id, data, width, height }, [data.buffer])
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) })
  }
}
