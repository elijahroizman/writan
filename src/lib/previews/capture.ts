// Keeps Home's previews current while documents are open. A tab's editor offers a `preview()`
// (state/workspace.ts `EditorHandle`) drawn from what it already shows; this asks for one when
// the browser is idle:
//   - a moment after the document first shows, only if the stored preview isn't of this file as
//     it is on disk (a reopened, unchanged file keeps its picture and costs nothing),
//   - a few seconds after edits stop,
//   - after a save, unless the picture already shows what was saved (then only its stamp moves),
//   - when the tab closes with edits the picture doesn't show yet.
// Loaded lazily, the first time an editor that can draw a preview registers.

import { diskDigest, getEditor, onEdited, previewHooks, useWorkspace } from '../../state/workspace'
import { previewStamp, putPreview, restampPreview } from './store'

const FIRST_DELAY = 1500
const EDIT_DELAY = 3000
const SAVE_DELAY = 400
/** Give up on a first preview the editor can't draw yet (still laying out) after this many tries. */
const TRIES = 4

interface Watched {
  /** Edits seen, and how many of them the stored picture shows (-1: unknown yet). */
  edits: number
  shown: number
  timer: number
  idle: number
  tries: number
  running: Promise<void> | null
  checked: boolean
}

const watched = new Map<string, Watched>()

const idle = (fn: () => void) =>
  typeof window.requestIdleCallback === 'function' ? window.requestIdleCallback(fn, { timeout: 2000 }) : window.setTimeout(fn, 0)
const cancelIdle = (id: number) => (typeof window.cancelIdleCallback === 'function' ? window.cancelIdleCallback(id) : window.clearTimeout(id))

function schedule(tabId: string, delay: number, reason: Reason) {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  w.timer = window.setTimeout(() => {
    w.idle = idle(() => void capture(tabId, reason))
  }, delay)
}

type Reason = 'open' | 'edit' | 'save' | 'close'

function pathOf(tabId: string): string | null {
  const ws = useWorkspace.getState()
  const path = ws.tabs.find((t) => t.id === tabId)?.path
  if (!path || !ws.recents.some((r) => r.path === path)) return null
  return path
}

async function encode(canvas: HTMLCanvasElement): Promise<Blob | null> {
  const as = (type: string) => new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, 0.8))
  // WebKit can't write WebP and hands back a PNG instead; JPEG is a fraction of that.
  const webp = await as('image/webp')
  return webp?.type === 'image/webp' ? webp : as('image/jpeg')
}

function capture(tabId: string, reason: Reason): Promise<void> {
  const w = watched.get(tabId)
  if (!w) return Promise.resolve()
  const job = (w.running ?? Promise.resolve()).then(() => draw(tabId, w, reason)).catch((err) => console.warn('Preview:', err))
  w.running = job
  return job
}

async function draw(tabId: string, w: Watched, reason: Reason) {
  if (!useWorkspace.getState().tabs.some((t) => t.id === tabId)) return stop(tabId)
  const path = pathOf(tabId)
  const editor = getEditor(tabId)
  if (!path || !editor?.preview) return
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  // A picture of unsaved changes is stamped as not being the file, so the next opening redraws it.
  const stamp = tab?.dirty ? '' : ((await diskDigest(tabId)) ?? '')
  const edits = w.edits
  if (!w.checked && edits === 0) {
    // First look: an unchanged file keeps the picture it has.
    w.checked = true
    if (stamp && (await previewStamp(path)) === stamp) {
      w.shown = 0
      return
    }
  }
  if (w.shown === edits && reason !== 'open') {
    // Nothing new to show; a save only makes the stored picture the file's.
    if (stamp) await restampPreview(path, stamp)
    return
  }
  const started = performance.now()
  const canvas = await editor.preview()
  if (!canvas) {
    if (reason === 'open' && ++w.tries < TRIES) schedule(tabId, FIRST_DELAY, 'open')
    return
  }
  const drawn = performance.now()
  const blob = await encode(canvas)
  const { width, height } = canvas
  canvas.width = canvas.height = 0
  performance.measure('preview-draw', { start: started, end: drawn, detail: path })
  performance.measure('preview-encode', { start: drawn, end: performance.now(), detail: path })
  if (!blob) return
  // The tab may have moved to another file, or the file left Recent, while it drew.
  if (pathOf(tabId) !== path && reason !== 'close') return
  const keep = useWorkspace.getState().recents.map((r) => r.path)
  await putPreview({ path, stamp, type: blob.type, bytes: await blob.arrayBuffer(), width, height, at: Date.now() }, keep)
  w.shown = edits
}

/** Start keeping `tabId`'s preview current. Called each time its editor registers. */
export function watch(tabId: string) {
  if (watched.has(tabId)) return
  watched.set(tabId, { edits: 0, shown: -1, timer: 0, idle: 0, tries: 0, running: null, checked: false })
  schedule(tabId, FIRST_DELAY, 'open')
}

function stop(tabId: string) {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  watched.delete(tabId)
}

onEdited((tabId) => {
  const w = watched.get(tabId)
  if (!w) return
  w.edits++
  schedule(tabId, EDIT_DELAY, 'edit')
})

previewHooks.saved = (tabId) => schedule(tabId, SAVE_DELAY, 'save')

previewHooks.closing = async (tabId, keep) => {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  // Draw now, while the editor is still there, only if edits since the last picture would be lost.
  if (keep && w.edits > 0 && w.shown !== w.edits) await capture(tabId, 'close')
  else await w.running
  stop(tabId)
}
