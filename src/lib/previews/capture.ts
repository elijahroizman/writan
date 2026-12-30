// Keeps Home's previews current while documents are open. A tab's editor offers a `preview()`
// (state/workspace.ts `EditorHandle`) drawn from what it already shows. Capture on idle after
// opening or saving (or when the editor says its picture changed, as a LaTeX compile does, or pages
// turn dark or light), or as the tab closes if that comes first, and only when the preview differs
// from the saved file.
// Loaded lazily, the first time an editor that can draw a preview registers.

import { subscribePdfPageColors } from '../../engine/pageColors'
import { diskDigest, getEditor, previewHooks, useLeaving, useWorkspace } from '../../state/workspace'
import { isServerPath } from '../remote'
import { previewPage } from './colors'
import { forgetPreviews, hasPreview, putPreview } from './store'

const FIRST_DELAY = 1500
const SAVE_DELAY = 400
/** Give up on a first preview the editor can't draw yet (still laying out) after this many tries. */
const TRIES = 4
/** How long a closed tab's editor stays for a preview that's still due. */
const CLOSE_WAIT = 1000
/** Drawing starts this long after the last tab closed, so closing several isn't held up. */
const CLOSE_DELAY = 300
let lastClosed = 0

interface Watched {
  timer: number
  idle: number
  tries: number
  /** A preview is due: nothing has been drawn since the file opened, was saved or changed its look. */
  due: boolean
  /** The drawing under way, until the editor isn't needed for it any more. */
  drawing?: Promise<void>
  /** Once the tab has closed, when only `closing` draws: the digest of its file. */
  disk?: Promise<string | null>
}

/** A tab that's open, or closed and staying for its preview. */
const tabOf = (tabId: string) => [...useWorkspace.getState().tabs, ...useLeaving.getState().tabs].find((t) => t.id === tabId)

const watched = new Map<string, Watched>()

const idle = (fn: () => void) =>
  typeof window.requestIdleCallback === 'function' ? window.requestIdleCallback(fn, { timeout: 2000 }) : window.setTimeout(fn, 0)
const cancelIdle = (id: number) => (typeof window.cancelIdleCallback === 'function' ? window.cancelIdleCallback(id) : window.clearTimeout(id))

function schedule(tabId: string, delay: number) {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  if (w.disk) return
  w.timer = window.setTimeout(() => {
    w.idle = idle(() => void start(tabId, w))
  }, delay)
}

/** Draws the preview. Settles once it's drawn, or can't be; it's stored after that, without the editor. */
function start(tabId: string, w: Watched): Promise<void> {
  const drawing = draw(tabId, w)
    .then(
      (store) => void store?.().catch((err) => console.warn('Preview:', err)),
      (err) => console.warn('Preview:', err),
    )
    .finally(() => {
      if (w.drawing === drawing) w.drawing = undefined
    })
  return (w.drawing = drawing)
}

/** Whether something behind the picture shows through it. */
function seeThrough(canvas: HTMLCanvasElement) {
  const { data } = canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height)
  for (let i = 3; i < data.length; i += 4) if (data[i] < 255) return true
  return false
}

async function encode(canvas: HTMLCanvasElement): Promise<Blob | null> {
  const as = (type: string) => new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, 0.8))
  // WebKit can't write WebP and hands back a PNG instead; JPEG is a fraction of that,
  // but has nothing see-through.
  const webp = await as('image/webp')
  return webp && (webp.type === 'image/webp' || seeThrough(canvas)) ? webp : as('image/jpeg')
}

/** Draws what's due, and gives how to store it. */
async function draw(tabId: string, w: Watched): Promise<(() => Promise<void>) | undefined> {
  const { recents } = useWorkspace.getState()
  const tab = tabOf(tabId)
  if (!tab) return void stop(tabId)
  const path = tab.path
  const editor = getEditor(tabId)
  // A preview is stored on this computer, and a server's file has to stay there.
  if (!path || isServerPath(path) || tab.dirty || !editor?.preview || !recents.some((r) => r.path === path)) return

  // Nor may one show what's behind a password. The file may have got it since its last preview.
  if (tab.password !== undefined) return void (await forgetPreviews([path]))

  const key = editor.previewKey?.()
  const colors = previewPage(tab.kind)?.key ?? null
  // Editing, reloading or saving replaces the tab record. A different editor can also take its
  // place, or show something else (a new compile, other page colors).
  const current = () =>
    watched.get(tabId) === w && tabOf(tabId) === tab && getEditor(tabId) === editor && editor.previewKey?.() === key && (previewPage(tab.kind)?.key ?? null) === colors
  /** Later, as it couldn't be drawn yet or something changed meanwhile. */
  const again = () => void (watched.get(tabId) === w && ++w.tries < TRIES && schedule(tabId, FIRST_DELAY))
  const disk = await (w.disk ?? diskDigest(tabId))
  const stamp = disk && key ? `${disk} ${key}` : disk
  if (!stamp) return
  const has = await hasPreview(path, stamp, colors)
  if (!current()) return again()
  if (has) return void (w.due = false)

  const started = performance.now()
  const canvas = await editor.preview()
  if (!canvas || !current()) return again()
  w.due = false
  const drawn = performance.now()
  const { width, height } = canvas
  return async () => {
    const blob = await encode(canvas).finally(() => { canvas.width = canvas.height = 0 })
    performance.measure('preview-draw', { start: started, end: drawn, detail: path })
    performance.measure('preview-encode', { start: drawn, end: performance.now(), detail: path })
    if (!blob) return
    const bytes = await blob.arrayBuffer()
    const now = useWorkspace.getState()
    // Changed since, perhaps to have a password. Once it's closed, the picture still shows the file.
    if (w.due || now.tabs.some((t) => t.id === tabId && t !== tab)) {
      w.due = true
      return again()
    }
    const keep = now.recents.map((r) => r.path)
    if (keep.includes(path)) await putPreview(path, { stamp, type: blob.type, bytes, width, height, at: Date.now() }, colors, keep)
  }
}

/** Start keeping `tabId`'s preview current. Called each time its editor registers. */
export function watch(tabId: string) {
  if (watched.has(tabId)) return
  watched.set(tabId, { timer: 0, idle: 0, tries: 0, due: true })
  schedule(tabId, FIRST_DELAY)
}

function stop(tabId: string) {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  watched.delete(tabId)
}

function redraw(tabId: string, delay: number) {
  const w = watched.get(tabId)
  if (!w) return
  w.tries = 0
  w.due = true
  schedule(tabId, delay)
}

previewHooks.saved = previewHooks.redraw = (tabId) => redraw(tabId, SAVE_DELAY)
subscribePdfPageColors(() => watched.forEach((_, tabId) => redraw(tabId, FIRST_DELAY)))

// Nothing is while the editor has nothing to show (LaTeX that hasn't compiled).
previewHooks.due = (tabId) => (watched.get(tabId)?.due ?? true) && getEditor(tabId)?.previewKey?.() !== null
previewHooks.closing = async (tabId, disk) => {
  const w = watched.get(tabId)
  if (w?.due && useLeaving.getState().tabs.some((t) => t.id === tabId)) {
    w.disk = disk
    window.clearTimeout(w.timer)
    cancelIdle(w.idle)
    const after = (ms: number) => new Promise<void>((resolve) => window.setTimeout(resolve, ms))
    lastClosed = performance.now()
    do await after(CLOSE_DELAY)
    while (performance.now() - lastClosed < CLOSE_DELAY)
    if (w.due) await Promise.race([w.drawing ?? start(tabId, w), after(CLOSE_WAIT)])
  }
  stop(tabId)
}

// A file that opens comes first: the closed ones go now, drawn or not.
useWorkspace.subscribe(({ tabs }, { tabs: before }) => {
  if (tabs !== before && useLeaving.getState().tabs.length && tabs.some((t) => !before.some((b) => b.id === t.id))) useLeaving.setState({ tabs: [] })
})
