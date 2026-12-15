/**
 * Documents up to this many characters render on the main thread, on first mount and on edits:
 * markdown-it and highlight.js take a few milliseconds for them, less than starting the worker
 * (its own copy of both libraries) and copying the text and result across. MarkdownEditor sends a
 * shorter note's edits to the worker too once a render of it is slow (a large code block).
 */
export const SYNC_RENDER_LIMIT = 20_000

let starting: Worker | null = null

function createWorker() {
  return new Worker(new URL('./render.worker.ts', import.meta.url), { type: 'module' })
}

/** Start loading the worker while the first large note's editor module is still loading.
 * No document is sent here. Closing the tab before handoff also stops the worker. */
export function warmMarkdownWorker(byteLength: number) {
  // Bytes aren't characters: leave room for multibyte encodings and a BOM.
  if (byteLength <= 4 * SYNC_RENDER_LIMIT + 4 || starting || typeof Worker === 'undefined') return
  try {
    const worker = createWorker()
    starting = worker
    const cancel = () => {
      if (starting !== worker) return
      starting = null
      worker.terminate()
    }
    worker.onerror = cancel
    return cancel
  } catch {
    // The editor handles an unavailable worker and falls back to synchronous rendering.
  }
}

/** The renderer takes over error handling, idle timeout and termination. */
export function takeMarkdownWorker() {
  const worker = starting ?? createWorker()
  starting = null
  return worker
}
