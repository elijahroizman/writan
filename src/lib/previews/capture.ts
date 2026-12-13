// Keeps Home's previews current while documents are open. A tab's editor offers a `preview()`
// (state/workspace.ts `EditorHandle`) drawn from what it already shows. Capture on idle after
// opening or saving (or when the editor says its picture changed, as a LaTeX compile does), and
// only when the preview differs from the saved file.
// Loaded lazily, the first time an editor that can draw a preview registers.

import { diskDigest, getEditor, previewHooks, useWorkspace } from '../../state/workspace'
import { previewStamp, putPreview } from './store'

const ios = import.meta.env?.VITE_IOS === '1'
const FIRST_DELAY = 1500
const SAVE_DELAY = 400
/** Give up on a first preview the editor can't draw yet (still laying out) after this many tries. */
const TRIES = 4

interface Watched {
  timer: number
  idle: number
  tries: number
}

const watched = new Map<string, Watched>()

const idle = (fn: () => void) =>
  typeof window.requestIdleCallback === 'function' ? window.requestIdleCallback(fn, { timeout: 2000 }) : window.setTimeout(fn, 0)
const cancelIdle = (id: number) => (typeof window.cancelIdleCallback === 'function' ? window.cancelIdleCallback(id) : window.clearTimeout(id))

function schedule(tabId: string, delay: number) {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  w.timer = window.setTimeout(() => {
    w.idle = idle(() => void draw(tabId, w).catch((err) => console.warn('Preview:', err)))
  }, delay)
}

async function encode(canvas: HTMLCanvasElement): Promise<Blob | null> {
  const as = (type: string) => new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, 0.8))
  // WebKit can't write WebP and hands back a PNG instead; JPEG is a fraction of that.
  if (ios) return as('image/jpeg')
  const webp = await as('image/webp')
  return webp?.type === 'image/webp' ? webp : as('image/jpeg')
}

async function draw(tabId: string, w: Watched) {
  const { tabs, recents } = useWorkspace.getState()
  const tab = tabs.find((t) => t.id === tabId)
  if (!tab) return stop(tabId)
  const path = tab.path
  const editor = getEditor(tabId)
  if (!path || tab.dirty || !editor?.preview || (ios ? !path.startsWith('local:/') || editor.getPassword?.() : !recents.some((r) => r.path === path))) return

  const key = editor.previewKey?.()
  // Editing, reloading or saving replaces the tab record. A different editor can also take its
  // place, or show something else (a new compile).
  const current = () => watched.get(tabId) === w && useWorkspace.getState().tabs.includes(tab) && getEditor(tabId) === editor && editor.previewKey?.() === key
  // Swift validates the local version and tells us whether a picture is missing.
  // Do not wake the desktop IndexedDB store or read the file again for this.
  const name = path.slice('local:/'.length)
  let stamp: string
  if (ios) {
    const { request } = await import('../../mobile/device')
    stamp = await request<string>('previewVersion', { name })
    if (!stamp || !current()) return
  } else {
    const disk = await diskDigest(tabId)
    if (!disk) return
    stamp = key ? `${disk} ${key}` : disk
    if ((await previewStamp(path)) === stamp || !current()) return
  }

  const started = performance.now()
  const canvas = await editor.preview()
  if (!canvas) {
    if (current() && ++w.tries < TRIES) schedule(tabId, FIRST_DELAY)
    return
  }
  const drawn = performance.now()
  const { width, height } = canvas
  const blob = await encode(canvas).finally(() => { canvas.width = canvas.height = 0 })
  performance.measure('preview-draw', { start: started, end: drawn, detail: path })
  performance.measure('preview-encode', { start: drawn, end: performance.now(), detail: path })
  if (!blob) return
  if (ios) {
    if (blob.size > 128 * 1024 || !current()) return
    const { encode } = await import('../../mobile/files')
    const { request } = await import('../../mobile/device')
    const data = encode(new Uint8Array(await blob.arrayBuffer()))
    if (current()) await request('preview', { name, stamp, data })
    return
  }
  const bytes = await blob.arrayBuffer()
  const keep = useWorkspace.getState().recents.map((r) => r.path)
  if (current() && keep.includes(path)) await putPreview({ path, stamp, type: blob.type, bytes, width, height, at: Date.now() }, keep)
}

/** Start keeping `tabId`'s preview current. Called each time its editor registers. */
export function watch(tabId: string) {
  if (watched.has(tabId)) return
  watched.set(tabId, { timer: 0, idle: 0, tries: 0 })
  schedule(tabId, FIRST_DELAY)
}

function stop(tabId: string) {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  watched.delete(tabId)
}

previewHooks.saved = previewHooks.redraw = (tabId) => {
  const w = watched.get(tabId)
  if (!w) return
  w.tries = 0
  schedule(tabId, SAVE_DELAY)
}

previewHooks.closing = stop
