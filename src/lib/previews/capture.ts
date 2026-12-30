// Keeps Home's previews current while documents are open. A tab's editor offers a `preview()`
// (state/workspace.ts `EditorHandle`) drawn from what it already shows. Capture on idle after
// opening or saving (or when the editor says its picture changed, as a LaTeX compile does, or pages
// turn dark or light), and only when the preview differs from the saved file.
//
// A preview is drawn while the document is open and never after, as closing a tab waits for nothing
// and leaves nothing behind. So it's drawn as soon as that doesn't hold up opening the document.
// Loaded lazily, the first time an editor that can draw a preview registers.

import { subscribePdfPageColors } from '../../engine/pageColors'
import { diskDigest, getEditor, previewHooks, useWorkspace } from '../../state/workspace'
import { whenReady } from '../analytics/documents'
import { isServerPath } from '../remote'
import { previewPage } from './colors'
import { forgetPreviews, hasPreview, putPreview } from './store'

/** After the document shows, or its picture changed without a save. */
const FIRST_DELAY = 300
/** After a save. */
const SAVE_DELAY = 100
/** After pages turned dark or light: first the open ones do. */
const COLORS_DELAY = 1500
/** Give up on a preview the editor can't draw yet (still loading or laying out) after this many tries. */
const RETRY_DELAY = 500
const TRIES = 10

interface Watched {
  timer: number
  idle: number
  tries: number
  /** A preview is due: nothing has been drawn since the file opened, was saved or changed its look. */
  due: boolean
}

const watched = new Map<string, Watched>()

const idle = (fn: () => void) =>
  typeof window.requestIdleCallback === 'function' ? window.requestIdleCallback(fn, { timeout: 500 }) : window.setTimeout(fn, 0)
const cancelIdle = (id: number) => (typeof window.cancelIdleCallback === 'function' ? window.cancelIdleCallback(id) : window.clearTimeout(id))

function schedule(tabId: string, delay: number) {
  const w = watched.get(tabId)
  if (!w) return
  window.clearTimeout(w.timer)
  cancelIdle(w.idle)
  w.timer = window.setTimeout(() => {
    w.idle = idle(() => void draw(tabId, w).catch((err) => watched.get(tabId) === w && console.warn('Preview:', err)))
  }, delay)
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

async function draw(tabId: string, w: Watched) {
  const { tabs, recents } = useWorkspace.getState()
  const tab = tabs.find((t) => t.id === tabId)
  if (!tab) return stop(tabId)
  const path = tab.path
  const editor = getEditor(tabId)
  // A preview is stored on this computer, and a server's file has to stay there.
  if (!path || isServerPath(path) || tab.dirty || !editor?.preview || !recents.some((r) => r.path === path)) return

  // Nor may one show what's behind a password. The file may have got it since its last preview.
  if (tab.password !== undefined) return forgetPreviews([path])

  const key = editor.previewKey?.()
  const colors = previewPage(tab.kind)?.key ?? null
  // Editing, reloading or saving replaces the tab record. A different editor can also take its
  // place, or show something else (a new compile, other page colors).
  const current = () =>
    watched.get(tabId) === w && useWorkspace.getState().tabs.includes(tab) && getEditor(tabId) === editor && editor.previewKey?.() === key && (previewPage(tab.kind)?.key ?? null) === colors
  /** Later, as it couldn't be drawn yet or something changed meanwhile. */
  const again = () => void (watched.get(tabId) === w && ++w.tries < TRIES && schedule(tabId, RETRY_DELAY))
  const disk = await diskDigest(tabId)
  const stamp = disk && key ? `${disk} ${key}` : disk
  if (!stamp) return
  const has = await hasPreview(path, stamp, colors)
  if (!current()) return again()
  if (has) {
    w.due = false
    return
  }

  const started = performance.now()
  const canvas = await editor.preview()
  if (!canvas) return again()
  if (!current()) {
    canvas.width = canvas.height = 0
    return again()
  }
  w.due = false
  const drawn = performance.now()
  const { width, height } = canvas
  // The editor isn't needed any more: the tab can close.
  const blob = await encode(canvas).finally(() => { canvas.width = canvas.height = 0 })
  performance.measure('preview-draw', { start: started, end: drawn, detail: path })
  performance.measure('preview-encode', { start: drawn, end: performance.now(), detail: path })
  if (!blob) return
  const bytes = await blob.arrayBuffer()
  const now = useWorkspace.getState()
  // Changed since, perhaps to have a password. If it closed unchanged, the picture still shows the file.
  if (w.due || now.tabs.some((t) => t.id === tabId && t !== tab)) {
    w.due = true
    return again()
  }
  const keep = now.recents.map((r) => r.path)
  if (keep.includes(path)) await putPreview(path, { stamp, type: blob.type, bytes, width, height, at: Date.now() }, colors, keep)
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

previewHooks.saved = (tabId) => redraw(tabId, SAVE_DELAY)
previewHooks.redraw = (tabId) => redraw(tabId, FIRST_DELAY)
// Word and PDF tabs register before they have their document.
whenReady(previewHooks.redraw)
subscribePdfPageColors(() => watched.forEach((_, tabId) => redraw(tabId, COLORS_DELAY)))
// One that couldn't be drawn in the background (a PDF asleep) is once it's looked at.
useWorkspace.subscribe(({ activeId }, before) => {
  if (activeId !== before.activeId && watched.get(activeId)?.due) redraw(activeId, FIRST_DELAY)
})

previewHooks.closing = stop
