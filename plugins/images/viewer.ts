// A small viewer for pictures (PNG, JPEG, HEIC, WebP, AVIF, GIF, BMP, TIFF, icons, SVG and Windows
// metafiles), with a few touch-ups: highlight, draw, lines and arrows, box, crop and rotate, and
// copy to the clipboard. ⌘F finds words in the picture: its text is read the first time Find
// opens, and the matches are drawn over it. Edits are a list replayed over the decoded picture, so
// undo is exact and saving re-encodes once from the original pixels. An unedited file is saved
// back byte for byte. Only PNG and JPEG can be written, so the others open for viewing, with a
// button that makes a JPEG or PNG copy to mark up.

import { decodePicture, isOpaque } from '../../src/lib/images/decode'
import { formatFromHint, PICTURE_MIME, sniffPicture, type PictureFormat } from '../../src/lib/images/formats'
import type { ImageOcrResult, PluginEditor, PluginEditorContext, SearchResult } from '../../src/plugins/api'
import type { IconName } from './icons'
import { icon } from './icons'
import css from './images.css?inline'

type Tool = 'pan' | 'highlight' | 'pen' | 'line' | 'arrow' | 'box' | 'crop'
/** The tools that draw in a colour. */
type Marker = 'highlight' | 'pen' | 'line' | 'arrow' | 'box'
type Point = { x: number; y: number }
type Rect = { x: number; y: number; w: number; h: number }
type Edit =
  | { type: 'stroke'; tool: 'highlight' | 'pen'; color: string; width: number; points: Point[] }
  | { type: 'line'; arrow: boolean; color: string; width: number; from: Point; to: Point }
  | { type: 'box'; color: string; width: number; rect: Rect }
  | { type: 'crop'; rect: Rect }
  | { type: 'rotate'; turns: 1 | -1 }

const COLORS = [
  { value: '#ffd60a', name: 'Yellow' },
  { value: '#ff3b30', name: 'Red' },
  { value: '#0a84ff', name: 'Blue' },
  { value: '#30d158', name: 'Green' },
  { value: '#1c1c1e', name: 'Black' },
]
/** Marks are this many screen pixels wide at the zoom they're drawn at. */
const WIDTHS: Record<Marker, number> = { highlight: 18, pen: 3, line: 3, arrow: 3, box: 3 }
const HIGHLIGHT_ALPHA = 0.38
const MIN_ZOOM = 0.02
const MAX_ZOOM = 16
const JPEG_QUALITY = 0.92
const isMac = /Mac|iPhone|iPad/.test(navigator.platform)
/** A second tap this soon after the first is a double tap; a single tap waits this long to be sure. */
const TAP_MS = 300
/** A tap moves less than this many points. */
const TAP_SLOP = 10

let styled = false

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string) {
  const node = document.createElement(tag)
  if (className) node.className = className
  if (text) node.textContent = text
  return node
}

function canvas(width: number, height: number) {
  const c = document.createElement('canvas')
  c.width = Math.max(1, Math.round(width))
  c.height = Math.max(1, Math.round(height))
  return c
}

const context2d = (c: HTMLCanvasElement) => c.getContext('2d')!

/** Photos, whose copy to mark up is a JPEG; any other picture's is a PNG, which keeps its transparency. */
const PHOTOS = new Set<PictureFormat>(['heic', 'webp', 'avif'])
/** Pictures the text reader takes as they are; others go to it as the PNG they're shown as. */
const READABLE = new Set<PictureFormat>(['png', 'jpeg', 'webp', 'gif', 'bmp'])
/** A drawing smaller than this is drawn this big along its longer side, so it's sharp to look at closely. */
const VECTOR_SIZE = 2048

function encode(c: HTMLCanvasElement, format: 'png' | 'jpeg'): Promise<Uint8Array> {
  return new Promise((resolve, reject) => {
    if (format === 'jpeg') {
      // JPEG has no transparency: put a transparent PNG on white rather than black.
      const flat = canvas(c.width, c.height)
      const ctx = context2d(flat)
      ctx.fillStyle = '#ffffff'
      ctx.fillRect(0, 0, flat.width, flat.height)
      ctx.drawImage(c, 0, 0)
      c = flat
    }
    c.toBlob(
      (blob) => (blob ? blob.arrayBuffer().then((b) => resolve(new Uint8Array(b)), reject) : reject(new Error('Couldn’t encode the picture.'))),
      PICTURE_MIME[format],
      JPEG_QUALITY,
    )
  })
}

type Mark = Extract<Edit, { type: 'stroke' | 'line' | 'box' }>

function drawEdit(ctx: CanvasRenderingContext2D, edit: Mark) {
  ctx.save()
  ctx.strokeStyle = edit.color
  ctx.fillStyle = edit.color
  ctx.lineWidth = edit.width
  ctx.lineCap = 'round'
  ctx.lineJoin = 'round'
  if (edit.type === 'line') {
    const { from, to, width } = edit
    const angle = Math.atan2(to.y - from.y, to.x - from.x)
    const length = Math.hypot(to.x - from.x, to.y - from.y)
    // The head grows with the line's width but never outgrows a short arrow.
    const head = edit.arrow ? Math.min(width * 4.5, length * 0.6) : 0
    // The shaft stops inside the head, so its round end doesn't poke through the point.
    const end = { x: to.x - Math.cos(angle) * head * 0.7, y: to.y - Math.sin(angle) * head * 0.7 }
    ctx.beginPath()
    ctx.moveTo(from.x, from.y)
    ctx.lineTo(end.x, end.y)
    ctx.stroke()
    if (edit.arrow && head > 0) {
      const spread = Math.PI / 7
      ctx.beginPath()
      ctx.moveTo(to.x, to.y)
      ctx.lineTo(to.x - Math.cos(angle - spread) * head, to.y - Math.sin(angle - spread) * head)
      ctx.lineTo(to.x - Math.cos(angle + spread) * head, to.y - Math.sin(angle + spread) * head)
      ctx.closePath()
      ctx.lineWidth = width / 2
      ctx.fill()
      ctx.stroke()
    }
  } else if (edit.type === 'box') {
    const { x, y, w, h } = edit.rect
    ctx.strokeRect(x, y, w, h)
  } else {
    // One path drawn once, so a highlighter stroke crossing itself doesn't get darker.
    if (edit.tool === 'highlight') ctx.globalAlpha = HIGHLIGHT_ALPHA
    const pts = edit.points
    ctx.beginPath()
    ctx.moveTo(pts[0].x, pts[0].y)
    if (pts.length === 1) ctx.lineTo(pts[0].x + 0.01, pts[0].y)
    // Through the midpoints, so the line is smooth rather than a polygon.
    for (let i = 1; i < pts.length - 1; i++) ctx.quadraticCurveTo(pts[i].x, pts[i].y, (pts[i].x + pts[i + 1].x) / 2, (pts[i].y + pts[i + 1].y) / 2)
    if (pts.length > 1) ctx.lineTo(pts[pts.length - 1].x, pts[pts.length - 1].y)
    ctx.stroke()
  }
  ctx.restore()
}

/** `c` with one edit made: marks draw onto it, crops and turns make a new canvas. */
function apply(c: HTMLCanvasElement, edit: Edit): HTMLCanvasElement {
  if (edit.type === 'stroke' || edit.type === 'line' || edit.type === 'box') {
    drawEdit(context2d(c), edit)
    return c
  }
  if (edit.type === 'crop') {
    const out = canvas(edit.rect.w, edit.rect.h)
    context2d(out).drawImage(c, -edit.rect.x, -edit.rect.y)
    return out
  }
  const out = canvas(c.height, c.width)
  const ctx = context2d(out)
  ctx.translate(out.width / 2, out.height / 2)
  ctx.rotate((edit.turns * Math.PI) / 2)
  ctx.drawImage(c, -c.width / 2, -c.height / 2)
  return out
}

/** `to`, moved onto the nearest 45° line through `from` (Shift while drawing a line). */
function snap(from: Point, to: Point): Point {
  const step = Math.PI / 4
  const angle = Math.round(Math.atan2(to.y - from.y, to.x - from.x) / step) * step
  const length = Math.hypot(to.x - from.x, to.y - from.y)
  return { x: from.x + Math.cos(angle) * length, y: from.y + Math.sin(angle) * length }
}

const isMarker = (t: Tool): t is Marker => t !== 'pan' && t !== 'crop'

function normalize(a: Point, b: Point): Rect {
  return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) }
}

function clampRect(r: Rect, width: number, height: number): Rect {
  const x = Math.max(0, Math.min(width, Math.round(r.x)))
  const y = Math.max(0, Math.min(height, Math.round(r.y)))
  return { x, y, w: Math.max(0, Math.min(width, Math.round(r.x + r.w)) - x), h: Math.max(0, Math.min(height, Math.round(r.y + r.h)) - y) }
}

export function mountViewer(element: HTMLElement, context: PluginEditorContext): PluginEditor {
  if (!styled) {
    styled = true
    const style = document.createElement('style')
    style.dataset.workspacePlugin = 'images'
    style.textContent = css
    document.head.appendChild(style)
  }

  const original = context.bytes ?? new Uint8Array()
  // The bytes say what they are; the file's name, when they don't (an SVG after a long comment).
  const name = context.path ?? context.title
  const sniffed = sniffPicture(original)
  const format = sniffed ?? formatFromHint(name)
  const editable = sniffed === 'png' || sniffed === 'jpeg'
  /** A photo's copy is a JPEG, unless it has see-through parts (checked once it's shown). */
  let copyAs: 'png' | 'jpeg' = format && PHOTOS.has(format) ? 'jpeg' : 'png'
  let checkedOpacity = copyAs === 'png'

  // On a phone the picture is shown on its own, as in Photos: a tap puts Writan's bars away, and
  // the markup tools come out only after Markup is tapped, in a bar where the pill was, with undo,
  // redo and Done. Writan's pill offers Markup, Actual Size and More (setViewer below).
  const onPhone = !!document.documentElement.dataset.mobile

  const root = el('div', 'img-viewer')
  root.tabIndex = -1
  const stage = el('div', 'img-stage tool-pan')
  const page = el('div', 'img-page')
  const overlay = el('canvas', 'img-overlay')
  const status = el('div', 'img-status')
  const toolbar = el('div', 'img-toolbar')
  toolbar.setAttribute('role', 'toolbar')
  stage.appendChild(page)
  root.append(stage, toolbar, status)
  element.appendChild(root)

  let source: HTMLCanvasElement | null = null
  /** The picture with every edit made, on screen. */
  let work: HTMLCanvasElement | null = null
  const edits: Edit[] = []
  const undone: Edit[] = []
  /** Counts edits, undos and redos. Most edits draw on the same canvas, so `work` alone can't tell. */
  let revision = 0
  let tool: Tool = 'pan'
  const colors: Record<Marker, string> = { highlight: COLORS[0].value, pen: COLORS[1].value, line: COLORS[1].value, arrow: COLORS[1].value, box: COLORS[1].value }
  /** Null: fit the window. */
  let zoom: number | null = null
  let scale = 1
  let selection: Rect | null = null
  let active = true
  let destroyed = false
  let note: { text: string; timer: number } | null = null
  /** A phone: the markup tools are out. */
  let markup = false
  /** A phone: a tap put Writan's bars away. */
  let chromeHidden = false

  /** What Writan was last told, so it's told only of changes. */
  let reported = ''
  /** Tells Writan what the phone's pill and top row should offer. */
  function report() {
    if (!onPhone) return
    root.toggleAttribute('data-markup', markup)
    root.toggleAttribute('data-bare', chromeHidden)
    const state = { markup, canMarkup: editable, fitted: zoom === null, chromeHidden, canUndo: edits.length > 0, canRedo: undone.length > 0 }
    const key = JSON.stringify(state)
    if (key === reported) return
    reported = key
    context.viewerChanged?.(state)
  }

  // ── Layout and zoom

  function fitScale() {
    if (!work || stage.clientWidth === 0 || stage.clientHeight === 0) return 1
    // Inside the stage's padding (the toolbar's room), with a little air; a phone's picture goes
    // from edge to edge, as in Photos.
    const style = getComputedStyle(stage)
    const air = onPhone ? 0 : 8
    const width = stage.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) - air
    const height = stage.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom) - air
    return Math.min(1, width / work.width, height / work.height)
  }

  function layout() {
    if (!work || stage.clientWidth === 0 || stage.clientHeight === 0) return
    scale = Math.max(MIN_ZOOM, zoom ?? fitScale())
    const w = work.width * scale
    const h = work.height * scale
    page.style.width = `${w}px`
    page.style.height = `${h}px`
    const dpr = window.devicePixelRatio || 1
    const rawW = Math.max(1, Math.round(w * dpr))
    const rawH = Math.max(1, Math.round(h * dpr))
    const cap = Math.min(1, 4096 / rawW, 4096 / rawH)
    overlay.width = Math.max(1, Math.round(rawW * cap))
    overlay.height = Math.max(1, Math.round(rawH * cap))
    // Pixels stay sharp when zoomed in past 100%.
    work.style.imageRendering = scale > 2 ? 'pixelated' : ''
    drawOverlay()
    updateStatus()
  }

  /** Zoom to `next`, keeping the spot under (clientX, clientY), or the middle, still. */
  function setZoom(next: number | null, at?: { clientX: number; clientY: number }) {
    if (!work) return
    const box = stage.getBoundingClientRect()
    const anchor = at ?? { clientX: box.left + box.width / 2, clientY: box.top + box.height / 2 }
    const before = page.getBoundingClientRect()
    const spot = { x: (anchor.clientX - before.left) / scale, y: (anchor.clientY - before.top) / scale }
    const wasFitted = zoom === null
    zoom = next === null ? null : Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, next))
    layout()
    if (wasFitted !== (zoom === null)) report()
    const after = page.getBoundingClientRect()
    stage.scrollLeft += after.left + spot.x * scale - anchor.clientX
    stage.scrollTop += after.top + spot.y * scale - anchor.clientY
  }

  const step = (dir: 1 | -1) => setZoom(scale * (dir > 0 ? 1.25 : 0.8))

  stage.addEventListener(
    'wheel',
    (e) => {
      // Pinch on a trackpad arrives as a wheel with ctrlKey.
      if (!e.ctrlKey && !e.metaKey) return
      e.preventDefault()
      setZoom(scale * Math.exp(-e.deltaY * 0.01), e)
    },
    { passive: false },
  )
  stage.addEventListener('dblclick', (e) => {
    if (tool !== 'pan') return
    setZoom(zoom === null && scale < 1 ? 1 : null, e)
  })
  const resize = new ResizeObserver(() => zoom === null && stage.clientWidth > 0 && stage.clientHeight > 0 && layout())
  resize.observe(stage)

  function showWork(next: HTMLCanvasElement) {
    if (work !== next) {
      work?.remove()
      next.className = 'img-picture'
      page.replaceChildren(next, overlay)
      work = next
    }
    layout()
  }

  function updateStatus() {
    if (!work) return
    status.textContent = note?.text ?? `${work.width} × ${work.height}${format ? ` · ${format.toUpperCase()}` : ''} · ${Math.round(scale * 100)}%${findJob ? ' · Reading the text…' : ''}`
  }

  function flash(text: string) {
    if (note) window.clearTimeout(note.timer)
    note = { text, timer: window.setTimeout(() => ((note = null), updateStatus()), 2400) }
    updateStatus()
  }

  // ── Edits

  function commit(edit: Edit) {
    if (!work) return
    edits.push(edit)
    undone.length = 0
    showWork(apply(drawable(work), edit))
    changed()
  }

  /** `c`, or a copy when it's the picture as decoded, which is shown until the first edit and mustn't be drawn on. */
  function drawable(c: HTMLCanvasElement) {
    return c === source ? copyOf(c) : c
  }

  function copyOf(c: HTMLCanvasElement) {
    const out = canvas(c.width, c.height)
    context2d(out).drawImage(c, 0, 0)
    return out
  }

  /** Everything again from the decoded picture (after undo). */
  function rebuild() {
    if (!source) return
    let c = edits.length ? copyOf(source) : source
    for (const edit of edits) c = apply(c, edit)
    showWork(c)
  }

  function undo() {
    const edit = edits.pop()
    if (!edit) return
    undone.push(edit)
    rebuild()
    changed()
  }

  function redo() {
    const edit = undone.pop()
    if (!edit || !work) return
    edits.push(edit)
    showWork(apply(drawable(work), edit))
    changed()
  }

  function changed() {
    revision++
    if (ocrResult) {
      ocrResult = undefined
      refreshOcrActions()
      showOcrStatus('The picture changed. Recognize the text again.')
    }
    // Marks leave the words where they were; a crop or a turn moves them, so read again.
    if ((findText && findText.geometry !== geometry()) || (findJob && findJob.geometry !== geometry())) forgetFindText()
    context.onChange()
    refreshToolbar()
  }

  function rotate(turns: 1 | -1) {
    cancelSelection()
    // The view turns with the picture, so a fitted picture fits again.
    commit({ type: 'rotate', turns })
  }

  function applyCrop() {
    if (!selection || !work) return
    const rect = clampRect(selection, work.width, work.height)
    selection = null
    if (rect.w < 2 || rect.h < 2) return drawOverlay()
    commit({ type: 'crop', rect })
    setTool('pan')
  }

  function cancelSelection() {
    selection = null
    drawOverlay()
    refreshToolbar()
  }

  // ── Pointer: pan, draw, select

  /** Where a pointer event lands on the picture, in its pixels. */
  function toImage(e: { clientX: number; clientY: number }): Point {
    const r = page.getBoundingClientRect()
    return { x: (e.clientX - r.left) / scale, y: (e.clientY - r.top) / scale }
  }

  /** A line or arrow drawn now, as wide on screen as the other marks. */
  const lineEdit = (t: 'line' | 'arrow', from: Point, to: Point): Edit & { type: 'line' } => ({ type: 'line', arrow: t === 'arrow', color: colors[t], width: WIDTHS[t] / scale, from, to })

  let drag:
    | { kind: 'pan'; x: number; y: number; left: number; top: number }
    | { kind: 'stroke'; edit: Extract<Edit, { type: 'stroke' }> }
    | { kind: 'rect'; from: Point; to: Point }
    | null = null

  // Fingers on a touch screen: two pinch to zoom (dropping whatever the first one began), and a
  // double tap zooms in or back to fit, as in Photos.
  const fingers = new Map<number, { x: number; y: number }>()
  let pinch: { distance: number; scale: number; mid: { x: number; y: number } } | null = null
  let lastTap = { t: 0, x: 0, y: 0 }
  /** Where and when the gesture's first finger went down, and whether a second joined it. */
  let press: { x: number; y: number; t: number; pinched: boolean } | null = null
  /** A phone's single tap, waiting to be sure it isn't the first of two. */
  let tapTimer = 0
  const spread = () => {
    const [a, b] = [...fingers.values()]
    return { distance: Math.hypot(a.x - b.x, a.y - b.y), clientX: (a.x + b.x) / 2, clientY: (a.y + b.y) / 2 }
  }
  stage.addEventListener(
    'pointerdown',
    (e) => {
      if (e.pointerType !== 'touch') return
      fingers.set(e.pointerId, { x: e.clientX, y: e.clientY })
      if (fingers.size === 1) press = { x: e.clientX, y: e.clientY, t: e.timeStamp, pinched: false }
      if (fingers.size !== 2) return
      drag = null
      stage.classList.remove('panning')
      if (press) press.pinched = true
      const at = spread()
      pinch = { distance: Math.max(1, at.distance), scale, mid: { x: at.clientX, y: at.clientY } }
      drawOverlay()
      e.stopImmediatePropagation()
    },
    true,
  )
  stage.addEventListener(
    'pointermove',
    (e) => {
      if (!fingers.has(e.pointerId)) return
      fingers.set(e.pointerId, { x: e.clientX, y: e.clientY })
      if (!pinch || fingers.size < 2) return
      const now = spread()
      // Two fingers move the picture as well as zoom it: the way around it while marking up.
      stage.scrollLeft -= now.clientX - pinch.mid.x
      stage.scrollTop -= now.clientY - pinch.mid.y
      pinch.mid = { x: now.clientX, y: now.clientY }
      setZoom(pinch.scale * (now.distance / pinch.distance), now)
      e.stopImmediatePropagation()
    },
    true,
  )
  const lift = (e: PointerEvent) => {
    if (!fingers.delete(e.pointerId)) return
    if (pinch) {
      if (fingers.size < 2) pinch = null
      return
    }
    if (e.type !== 'pointerup' || tool !== 'pan' || fingers.size) return
    const tap = press && !press.pinched && e.timeStamp - press.t < 500 && Math.hypot(e.clientX - press.x, e.clientY - press.y) < TAP_SLOP
    press = null
    if (!tap) {
      lastTap = { t: 0, x: 0, y: 0 }
      return
    }
    const quick = e.timeStamp - lastTap.t < TAP_MS && Math.hypot(e.clientX - lastTap.x, e.clientY - lastTap.y) < 30
    lastTap = quick ? { t: 0, x: 0, y: 0 } : { t: e.timeStamp, x: e.clientX, y: e.clientY }
    window.clearTimeout(tapTimer)
    tapTimer = 0
    if (quick) setZoom(zoom === null ? scale * 2.5 : null, e)
    // One tap, looking at the picture: Writan's bars go, or come back.
    else if (onPhone && !markup) tapTimer = window.setTimeout(() => ((tapTimer = 0), setChrome(!chromeHidden)), TAP_MS)
  }
  stage.addEventListener('pointerup', lift, true)
  stage.addEventListener('pointercancel', lift, true)

  stage.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || !work || pinch) return
    root.focus({ preventScroll: true })
    stage.setPointerCapture(e.pointerId)
    if (tool === 'pan') {
      drag = { kind: 'pan', x: e.clientX, y: e.clientY, left: stage.scrollLeft, top: stage.scrollTop }
      stage.classList.add('panning')
    } else if (tool === 'highlight' || tool === 'pen') {
      drag = { kind: 'stroke', edit: { type: 'stroke', tool, color: colors[tool], width: WIDTHS[tool] / scale, points: [toImage(e)] } }
    } else {
      const at = toImage(e)
      drag = { kind: 'rect', from: at, to: at }
      if (tool === 'crop') selection = null
    }
    drawOverlay()
  })

  stage.addEventListener('pointermove', (e) => {
    if (!drag) return
    if (drag.kind === 'pan') {
      stage.scrollLeft = drag.left - (e.clientX - drag.x)
      stage.scrollTop = drag.top - (e.clientY - drag.y)
      return
    }
    const at = toImage(e)
    if (drag.kind === 'stroke') {
      const pts = drag.edit.points
      // Shift draws a straight line from where the stroke began.
      if (e.shiftKey) drag.edit.points = [pts[0], at]
      else pts.push(at)
    } else {
      // Shift keeps a line or arrow level, upright or at 45°.
      drag.to = e.shiftKey && (tool === 'line' || tool === 'arrow') ? snap(drag.from, at) : at
      if (tool === 'crop') selection = normalize(drag.from, drag.to)
    }
    drawOverlay()
  })

  const endDrag = () => {
    const done = drag
    drag = null
    stage.classList.remove('panning')
    if (!done || done.kind === 'pan') return
    if (done.kind === 'stroke') commit(done.edit)
    else if (tool === 'line' || tool === 'arrow') {
      const line = lineEdit(tool, done.from, done.to)
      if (Math.hypot(line.to.x - line.from.x, line.to.y - line.from.y) * scale > 3) commit(line)
    } else if (tool === 'box') {
      const rect = normalize(done.from, done.to)
      if (rect.w * scale > 3 && rect.h * scale > 3) commit({ type: 'box', color: colors.box, width: WIDTHS.box / scale, rect })
    } else if (tool === 'crop' && selection && work) {
      selection = clampRect(selection, work.width, work.height)
      if (selection.w < 2 || selection.h < 2) selection = null
    }
    drawOverlay()
    refreshToolbar()
  }
  stage.addEventListener('pointerup', endDrag)
  stage.addEventListener('pointercancel', endDrag)

  /** The mark being drawn, and the crop selection with the rest of the picture dimmed. */
  function drawOverlay() {
    const ctx = context2d(overlay)
    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.clearRect(0, 0, overlay.width, overlay.height)
    if (!work) return
    const kx = overlay.width / work.width
    const ky = overlay.height / work.height
    ctx.setTransform(kx, 0, 0, ky, 0, 0)
    if (matches.length) {
      // Like Find in a PDF: every match in yellow, the current one in orange.
      ctx.save()
      ctx.globalCompositeOperation = 'multiply'
      const pad = 1.5 / scale
      matches.forEach((boxes, i) => {
        ctx.fillStyle = i === currentMatch ? 'rgba(255, 140, 0, 0.55)' : 'rgba(255, 214, 10, 0.4)'
        for (const b of boxes) ctx.fillRect(b.x - pad, b.y - pad, b.w + pad * 2, b.h + pad * 2)
      })
      ctx.restore()
    }
    if (drag?.kind === 'stroke') drawEdit(ctx, drag.edit)
    if (drag?.kind === 'rect' && (tool === 'line' || tool === 'arrow')) drawEdit(ctx, lineEdit(tool, drag.from, drag.to))
    if (drag?.kind === 'rect' && tool === 'box') drawEdit(ctx, { type: 'box', color: colors.box, width: WIDTHS.box / scale, rect: normalize(drag.from, drag.to) })
    if (selection) {
      const { x, y, w, h } = selection
      ctx.fillStyle = 'rgba(0, 0, 0, 0.45)'
      ctx.beginPath()
      ctx.rect(0, 0, work.width, work.height)
      ctx.rect(x, y, w, h)
      ctx.fill('evenodd')
      ctx.strokeStyle = '#ffffff'
      ctx.lineWidth = 1.5 / scale
      ctx.setLineDash([6 / scale, 4 / scale])
      ctx.strokeRect(x, y, w, h)
    }
  }

  // ── Copy, export, HEIC copies

  async function copy() {
    if (!work) return
    let c = work
    if (selection) {
      c = canvas(selection.w, selection.h)
      context2d(c).drawImage(work, -selection.x, -selection.y)
    }
    try {
      // Safari wants the item now, with the data still coming.
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': encode(c, 'png').then((b) => new Blob([b.slice()], { type: 'image/png' })) })])
      flash(selection ? 'Copied the selection.' : 'Copied the picture.')
    } catch {
      flash('Couldn’t copy the picture.')
    }
  }

  async function saveCopy(as: 'png' | 'jpeg') {
    if (!work || !context.saveFile) return
    await context.saveFile({ bytes: await encode(work, as), name: `${context.title}.${as === 'png' ? 'png' : 'jpg'}` })
  }

  /** A photo with see-through parts is copied as a PNG. Reading every pixel takes a moment. */
  function checkOpacity() {
    if (checkedOpacity || !source) return
    checkedOpacity = true
    if (!isOpaque(source)) {
      copyAs = 'png'
      labelEditButton()
    }
  }

  async function editCopy() {
    if (!work || !context.openDocument) return
    checkOpacity()
    context.openDocument({ bytes: await encode(work, copyAs), name: `${context.title}.${copyAs === 'jpeg' ? 'jpg' : 'png'}` })
  }

  const ocrPanel = el('section', 'img-ocr-panel')
  ocrPanel.hidden = true
  ocrPanel.setAttribute('aria-label', 'Recognized text')
  const ocrHeading = el('h3', undefined, 'Recognized text')
  const ocrLanguages = el('p', 'muted')
  const ocrStatus = el('p', 'muted')
  ocrStatus.setAttribute('role', 'status')
  const ocrText = el('textarea')
  ocrText.readOnly = true
  ocrText.dir = 'auto'
  ocrText.hidden = true
  ocrText.setAttribute('aria-label', 'Recognized text')
  const ocrActions = el('div', 'img-ocr-actions')
  let ocrJob: AbortController | undefined
  let ocrResult: ImageOcrResult | undefined
  /** The languages `ocrResult` was read in. */
  let ocrLangs = ''
  const ocrAction = (label: string, action: () => void) => {
    const btn = el('button', 'btn', label)
    btn.type = 'button'
    btn.addEventListener('click', action)
    return btn
  }
  const copyText = ocrAction('Copy Text', () => void deliver(() => navigator.clipboard.writeText(ocrResult!.text)))
  const copyMarkdown = ocrAction('Copy Markdown', () => void deliver(() => navigator.clipboard.writeText(ocrResult!.markdown)))
  const saveDocx = ocrAction('Save as DOCX', () => void deliver(() => ocrResult!.saveDocx()))
  const savePdf = ocrAction('Save as Searchable PDF', () => void runOcr(true, true))
  const cancelOcr = ocrAction('Cancel', () => ocrJob?.abort())
  const closeOcr = ocrAction('Close', () => {
    ocrJob?.abort()
    ocrPanel.hidden = true
    root.focus({ preventScroll: true })
  })
  ocrActions.append(copyText, copyMarkdown, saveDocx, savePdf, cancelOcr, closeOcr)
  ocrPanel.append(ocrHeading, ocrLanguages, ocrStatus, ocrText, ocrActions)
  root.append(ocrPanel)

  function showOcrStatus(message: string) {
    ocrStatus.textContent = message
  }

  function refreshOcrActions() {
    ocrText.hidden = !ocrResult
    copyText.hidden = copyMarkdown.hidden = saveDocx.hidden = savePdf.hidden = !ocrResult
    copyText.disabled = copyMarkdown.disabled = saveDocx.disabled = savePdf.disabled = !!ocrJob
    cancelOcr.hidden = !ocrJob
  }

  async function deliver(action: () => Promise<boolean | void>) {
    try {
      if (await action() !== false) showOcrStatus('Done.')
    } catch (err) {
      showOcrStatus(err instanceof Error ? err.message : String(err))
    }
  }

  async function runOcr(searchable = false, reuse = false) {
    const service = context.imageOcr
    if (!service || ocrJob || destroyed) return
    const job = new AbortController()
    ocrJob = job
    ocrPanel.hidden = false
    ocrLanguages.textContent = service.selectedLanguages().join(', ')
    showOcrStatus('Preparing picture…')
    const langs = service.selectedLanguages().join()
    if (!reuse && ocrLangs !== langs) ocrResult = undefined
    refreshOcrActions()
    try {
      await ready
      job.signal.throwIfAborted()
      if (!work) throw new Error('Open a picture to recognize text.')
      if (!ocrResult) {
        const started = revision
        const useOriginal = format && READABLE.has(format) && !edits.length
        const bytes = useOriginal ? original : await encode(work, 'png')
        const result = await service.recognize(
          { bytes, mime: useOriginal ? PICTURE_MIME[format] : PICTURE_MIME.png },
          { signal: job.signal, onProgress: showOcrStatus },
        )
        if (revision !== started) throw new Error('The picture changed. Recognize the text again.')
        ocrResult = result
        ocrLangs = langs
      }
      ocrText.value = ocrResult.text
      if (searchable) {
        showOcrStatus('Building searchable PDF…')
        const saved = await ocrResult.saveSearchablePdf(job.signal)
        showOcrStatus(saved ? 'Searchable PDF saved.' : 'Save cancelled.')
      } else {
        showOcrStatus(ocrResult.text ? 'Recognition complete.' : 'No text was found.')
      }
    } catch (err) {
      showOcrStatus(job.signal.aborted ? 'Recognition cancelled.' : err instanceof Error ? err.message : String(err))
    } finally {
      ocrJob = undefined
      refreshOcrActions()
    }
  }

  // ── Find (⌘F): Writan's find bar asks, the matches are drawn over the picture

  type FindText = { geometry: string; langs: string; result: ImageOcrResult }
  /** The text found in, read from the picture with its crops and turns but not its marks. */
  let findText: FindText | undefined
  let findJob: (AbortController & { geometry: string }) | undefined
  let findQuery = ''
  /** For each match, one box per line, in the picture's pixels. */
  let matches: Rect[][] = []
  let currentMatch = -1
  let rereadTimer = 0

  /** The crops and turns made, which move the words. */
  const geometry = () => edits.filter((e) => e.type === 'crop' || e.type === 'rotate').map((e) => JSON.stringify(e)).join()

  /** The picture with its crops and turns but none of its marks, so a highlighter over a word doesn't hide it. */
  async function plainPicture(): Promise<{ bytes: Uint8Array; mime: string }> {
    const moved = edits.filter((e) => e.type === 'crop' || e.type === 'rotate')
    if (!moved.length && format && READABLE.has(format)) return { bytes: original, mime: PICTURE_MIME[format] }
    let c = canvas(source!.width, source!.height)
    context2d(c).drawImage(source!, 0, 0)
    for (const edit of moved) c = apply(c, edit)
    const bytes = await encode(c, 'png')
    c.width = c.height = 0
    return { bytes, mime: PICTURE_MIME.png }
  }

  function findResult(): SearchResult {
    // Waiting to read again after a turn counts as reading.
    return { count: matches.length, current: currentMatch, pending: (!!findJob || !!rereadTimer) && !!findQuery.trim() }
  }

  /** Matches for the query in what's been read; the current one stays where it was if it still exists. */
  function rematch() {
    const result = findText?.geometry === geometry() ? findText.result : undefined
    const hits = result && work && findQuery.trim() ? result.find(findQuery) : []
    const sx = result && work ? work.width / Math.max(1, result.width) : 1
    const sy = result && work ? work.height / Math.max(1, result.height) : 1
    matches = hits.map((boxes) => boxes.map((b) => ({ x: b.x * sx, y: b.y * sy, w: b.w * sx, h: b.h * sy })))
    currentMatch = matches.length ? Math.min(Math.max(0, currentMatch), matches.length - 1) : -1
  }

  /** Scrolls the current match into view, if it's out of it. */
  function revealMatch() {
    const boxes = matches[currentMatch]
    if (!boxes) return
    const x = Math.min(...boxes.map((b) => b.x))
    const y = Math.min(...boxes.map((b) => b.y))
    const right = Math.max(...boxes.map((b) => b.x + b.w))
    const bottom = Math.max(...boxes.map((b) => b.y + b.h))
    const at = page.getBoundingClientRect()
    const view = stage.getBoundingClientRect()
    const style = getComputedStyle(stage)
    // The toolbar floats over the top of the stage, inside its padding.
    const top = view.top + parseFloat(style.paddingTop)
    const left = view.left
    const box = { left: at.left + x * scale, top: at.top + y * scale, right: at.left + right * scale, bottom: at.top + bottom * scale }
    if (box.left < left || box.right > view.right) stage.scrollLeft += (box.left + box.right) / 2 - (left + view.right) / 2
    if (box.top < top || box.bottom > view.bottom) stage.scrollTop += (box.top + box.bottom) / 2 - (top + view.bottom) / 2
  }

  function useFindText(text: FindText) {
    findText = text
    rematch()
    revealMatch()
    drawOverlay()
  }

  /** The text that was read no longer matches the picture: drop it, and read again if Find is in use. */
  function forgetFindText() {
    findJob?.abort()
    findJob = undefined
    findText = undefined
    matches = []
    currentMatch = -1
    drawOverlay()
    updateStatus()
    window.clearTimeout(rereadTimer)
    rereadTimer = 0
    if (findQuery.trim()) {
      // Turning a few times in a row reads once, at the end.
      rereadTimer = window.setTimeout(readForFind, 600)
      context.searchChanged?.(findResult())
    }
  }

  /** Reads the picture's text for Find, once, in the background. */
  function readForFind() {
    window.clearTimeout(rereadTimer)
    rereadTimer = 0
    const service = context.imageOcr
    if (!service || destroyed || findJob) return
    const langs = service.selectedLanguages().join()
    if (findText && findText.geometry === geometry() && findText.langs === langs) return
    const job = Object.assign(new AbortController(), { geometry: geometry() })
    findJob = job
    updateStatus()
    void (async () => {
      try {
        await ready
        job.signal.throwIfAborted()
        if (!work || !source) throw new Error('Open a picture to find text in it.')
        const result = await service.recognize(await plainPicture(), { signal: job.signal })
        if (findJob !== job) return
        findJob = undefined
        useFindText({ geometry: job.geometry, langs, result })
        if (!result.text.trim()) flash('No text was found in this picture.')
      } catch (err) {
        if (findJob !== job) return
        findJob = undefined
        flash(err instanceof Error ? err.message : String(err))
      } finally {
        updateStatus()
        if (findJob === undefined && !destroyed && findQuery.trim()) context.searchChanged?.(findResult())
      }
    })()
  }

  function search(query: string, step: 1 | -1 | 0): SearchResult {
    if (step === 0) {
      findQuery = query
      currentMatch = 0
      // Opening Find starts reading, so the words are there by the time they're typed.
      if (context.imageOcr) readForFind()
      rematch()
    } else if (matches.length) {
      currentMatch = (currentMatch + step + matches.length) % matches.length
    }
    revealMatch()
    drawOverlay()
    return findResult()
  }

  // ── Toolbar

  const buttons = new Map<string, HTMLButtonElement>()
  function button(id: string, iconName: IconName, label: string, onClick: () => void) {
    const b = el('button', 'icon-btn')
    b.type = 'button'
    b.title = label
    b.setAttribute('aria-label', label)
    b.appendChild(icon(iconName))
    b.addEventListener('click', onClick)
    buttons.set(id, b)
    return b
  }
  const divider = () => el('span', 'img-divider')
  const keyLabel = (label: string, keys: string) => context.shortcut ? `${label} (${context.shortcut(keys)})` : label

  const tools: { id: Tool; icon: IconName; label: string }[] = onPhone
    ? // A phone's bar is the six drawing tools and the colour, each a whole 44 points: undo,
      // redo and Done are in Writan's top row (ViewerState.markup). Two fingers move the
      // picture, and the tool that's on, tapped again, goes back to moving it with one.
      [
        { id: 'pen', icon: 'pen', label: 'Pen' },
        { id: 'highlight', icon: 'highlighter', label: 'Highlighter' },
        { id: 'line', icon: 'line', label: 'Line' },
        { id: 'arrow', icon: 'arrow', label: 'Arrow' },
        { id: 'box', icon: 'box', label: 'Box' },
        { id: 'crop', icon: 'crop', label: 'Crop' },
      ]
    : [
        { id: 'pan', icon: 'hand', label: 'Move around (drag), double-click to zoom' },
        { id: 'highlight', icon: 'highlighter', label: 'Highlight (hold Shift for a straight line)' },
        { id: 'pen', icon: 'pen', label: 'Draw (hold Shift for a straight line)' },
        { id: 'line', icon: 'line', label: 'Line (hold Shift to keep it level or at 45°)' },
        { id: 'arrow', icon: 'arrow', label: 'Arrow (hold Shift to keep it level or at 45°)' },
        { id: 'box', icon: 'box', label: 'Box' },
        { id: 'crop', icon: 'crop', label: 'Select, to crop or copy part of the picture' },
      ]
  const swatches = el('span', 'img-swatches')
  const cropBar = el('span', 'img-crop-bar')
  const cropApply = el('button', 'btn primary', 'Crop')
  const cropCancel = el('button', 'btn', 'Cancel')
  cropApply.type = cropCancel.type = 'button'
  cropApply.addEventListener('click', applyCrop)
  cropCancel.addEventListener('click', cancelSelection)
  cropBar.append(cropApply, cropCancel)

  /** A phone's menu item for a copy to mark up, named for what the copy will be. */
  let copyItem: HTMLButtonElement | null = null
  const menu = el('div', 'img-menu')
  menu.hidden = true
  const menuItem = (label: string, onClick: () => void) => {
    const item = el('button', 'img-menu-item', label)
    item.type = 'button'
    item.addEventListener('click', () => {
      menu.hidden = true
      onClick()
    })
    menu.appendChild(item)
    return item
  }
  // On a phone, turning and copying are in the pill's More, with the rest of this menu; the
  // markup bar keeps to marking up. A picture that can't be marked up offers its copy here.
  if (onPhone) {
    if (editable) {
      menuItem('Turn Left', () => rotate(-1))
      menuItem('Turn Right', () => rotate(1))
    } else if (format && context.openDocument) {
      copyItem = menuItem(`Edit a ${copyAs === 'jpeg' ? 'JPEG' : 'PNG'} Copy`, () => void editCopy())
    }
    menuItem('Copy', () => void copy())
  }
  if (context.saveFile) {
    // A phone's menus name their items in Title Case, as iOS's do.
    menuItem(onPhone ? 'Save a Copy as PNG…' : 'Save a copy as PNG…', () => void saveCopy('png'))
    menuItem(onPhone ? 'Save a Copy as JPEG…' : 'Save a copy as JPEG…', () => void saveCopy('jpeg'))
  }
  if (context.imageOcr) {
    menuItem('Show Recognized Text', () => void runOcr())
    menuItem('Save as Searchable PDF', () => void runOcr(true))
  }
  menuItem('Print…', () => void print())

  const editButton = el('button', 'btn img-text-btn')
  /** A phone: the colour the tool that's on draws in, which opens the colours. */
  const colorButton = el('button', 'icon-btn img-color')
  /** A phone: the colours, and Crop and Cancel, float off the bar while they're needed. */
  const pop = el('div', 'img-pop')
  if (onPhone && editable) {
    for (const t of tools) toolbar.appendChild(button(`tool-${t.id}`, t.icon, t.label, () => setTool(tool === t.id ? 'pan' : t.id)))
    colorButton.type = 'button'
    colorButton.setAttribute('aria-label', 'Colour')
    colorButton.appendChild(el('span', 'img-color-dot'))
    const chevron = icon('chevronDown', 13)
    chevron.classList.add('img-color-chevron')
    colorButton.appendChild(chevron)
    colorButton.addEventListener('click', () => {
      showColors = !showColors
      refreshToolbar()
    })
    toolbar.append(divider(), colorButton)
    pop.append(swatches, cropBar)
    root.appendChild(pop)
    toolbar.hidden = true
  } else if (onPhone) {
    toolbar.hidden = true
  } else if (editable) {
    for (const t of tools) toolbar.appendChild(button(`tool-${t.id}`, t.icon, t.label, () => setTool(t.id)))
    toolbar.append(divider(), button('rotate-left', 'rotateLeft', 'Turn left', () => rotate(-1)), button('rotate-right', 'rotateRight', 'Turn right', () => rotate(1)))
    toolbar.append(divider(), button('undo', 'undo', keyLabel('Undo', '\u2318Z'), undo), button('redo', 'redo', keyLabel('Redo', isMac ? '\u21e7\u2318Z' : '\u2318Y'), redo))
    toolbar.append(swatches, cropBar, divider())
  } else if (format && context.openDocument) {
    // (A phone offers the copy in More, above.)
    editButton.type = 'button'
    editButton.addEventListener('click', () => void editCopy())
    labelEditButton()
    toolbar.append(editButton, divider())
  }
  function labelEditButton() {
    const kind = copyAs === 'jpeg' ? 'JPEG' : 'PNG'
    editButton.textContent = `Edit a ${kind} copy`
    editButton.title = `Open a ${kind} copy in a new tab to mark up and save.`
    if (copyItem) copyItem.textContent = `Edit a ${kind} Copy`
  }
  if (!onPhone) {
    toolbar.append(button('copy', 'copy', keyLabel('Copy', '\u2318C'), () => void copy()))
    toolbar.append(button('more', 'more', 'More', toggleMenu))
  }
  root.appendChild(menu)
  function toggleMenu() {
    menu.hidden = !menu.hidden
    // Under the button, lined up with its right edge.
    const at = buttons.get('more')!.getBoundingClientRect()
    menu.style.left = `${at.right - root.getBoundingClientRect().left}px`
  }
  /** Where the screen was last touched, and when a touch last closed the menu. */
  let lastPress = { x: 0, y: 0 }
  let menuClosedAt = -Infinity
  // Clicking anywhere else closes the menu.
  const closeMenu = (e: PointerEvent) => {
    lastPress = { x: e.clientX, y: e.clientY }
    if (!menu.hidden && !menu.contains(e.target as Node) && !buttons.get('more')?.contains(e.target as Node)) {
      menu.hidden = true
      menuClosedAt = e.timeStamp
    }
  }
  document.addEventListener('pointerdown', closeMenu, true)

  /** A phone: the menu, from the pill's More, over (or, near the top, under) where it was tapped. */
  function phoneMenu() {
    // The same tap that closed it: More pressed again.
    if (performance.now() - menuClosedAt < 600) return
    menu.hidden = false
    const box = root.getBoundingClientRect()
    const w = menu.offsetWidth
    const h = menu.offsetHeight
    const margin = 16
    const x = Math.min(Math.max(lastPress.x - box.left - w / 2, margin), box.width - w - margin)
    // Clear of the finger and the pill it pressed.
    const above = lastPress.y - box.top - h - 40
    const y = above >= margin ? above : Math.min(lastPress.y - box.top + 40, box.height - h - margin)
    menu.style.left = `${x}px`
    menu.style.top = `${y}px`
  }

  /** A phone: Writan's bars put away (a tap on the picture) or back. */
  function setChrome(hidden: boolean) {
    if (chromeHidden === hidden) return
    chromeHidden = hidden
    report()
  }

  /** A phone: the markup tools out, with the pen in hand, or put away. */
  function setMarkup(on: boolean) {
    if (!editable || markup === on) return
    markup = on
    toolbar.hidden = !on
    menu.hidden = true
    showColors = false
    chromeHidden = false
    window.clearTimeout(tapTimer)
    tapTimer = 0
    setTool(on ? 'pen' : 'pan')
    if (!on) cancelSelection()
    report()
    // The picture fits the room between the breadcrumb and the bar.
    if (zoom === null) layout()
  }

  for (const c of COLORS) {
    const swatch = el('button', 'img-swatch')
    swatch.type = 'button'
    swatch.title = c.name
    swatch.setAttribute('aria-label', c.name)
    swatch.style.setProperty('--swatch', c.value)
    swatch.dataset.color = c.value
    swatch.addEventListener('click', () => {
      if (isMarker(tool)) colors[tool] = c.value
      showColors = false
      refreshToolbar()
    })
    swatches.appendChild(swatch)
  }

  function setTool(next: Tool) {
    tool = next
    if (next !== 'crop') selection = null
    stage.className = `img-stage tool-${next}`
    drawOverlay()
    refreshToolbar()
  }

  /** A phone: the colours are showing, from the colour button. */
  let showColors = false

  function refreshToolbar() {
    // Undo and Redo are in Writan's top row on a phone, which hears whether they can be used.
    report()
    for (const t of tools) buttons.get(`tool-${t.id}`)?.classList.toggle('active', tool === t.id)
    const undoButton = buttons.get('undo')
    const redoButton = buttons.get('redo')
    if (undoButton) undoButton.disabled = !edits.length
    if (redoButton) redoButton.disabled = !undone.length
    const marking = isMarker(tool)
    swatches.hidden = !marking || (onPhone && !showColors)
    for (const s of swatches.children as HTMLCollectionOf<HTMLElement>) s.classList.toggle('on', marking && colors[tool as Marker] === s.dataset.color)
    cropBar.hidden = !(tool === 'crop' && selection)
    if (onPhone) {
      colorButton.disabled = !marking
      colorButton.style.setProperty('--swatch', marking ? colors[tool as Marker] : 'transparent')
      colorButton.setAttribute('aria-expanded', String(!swatches.hidden))
      pop.hidden = swatches.hidden && cropBar.hidden
    }
  }

  // ── Keyboard, while the tab is showing

  const isEditable = (t: EventTarget | null) => t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))
  const onKey = (e: KeyboardEvent) => {
    if (!active || isEditable(e.target)) return
    const mod = isMac ? e.metaKey : e.ctrlKey
    const key = e.key.toLowerCase()
    if (mod && key === 'c' && !window.getSelection()?.toString()) {
      e.preventDefault()
      void copy()
    } else if (editable && mod && key === 'z') {
      e.preventDefault()
      if (e.shiftKey) redo()
      else undo()
    } else if (editable && mod && key === 'y' && !isMac) {
      e.preventDefault()
      redo()
    } else if (e.key === 'Escape') {
      if (!menu.hidden) menu.hidden = true
      else if (selection) cancelSelection()
      else if (markup) setMarkup(false)
      else if (tool !== 'pan') setTool('pan')
    } else if (e.key === 'Enter' && selection && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault()
      applyCrop()
    }
  }
  window.addEventListener('keydown', onKey)

  async function print() {
    if (!work) return
    const img = el('img', 'img-print')
    img.src = work.toDataURL('image/png')
    await img.decode().catch(() => {})
    await context.print(img)
  }

  // ── Open

  const ready = (async () => {
    try {
      if (!original.length) throw new Error('This picture is empty.')
      source = await decodePicture(original, name, { vectorSize: VECTOR_SIZE })
      if (destroyed) return
      showWork(source)
      refreshToolbar()
      report()
      root.focus({ preventScroll: true })
      // Once the picture is up, so it doesn't wait for this.
      if (!checkedOpacity) (window.requestIdleCallback ?? ((fn: () => void) => window.setTimeout(fn, 200)))(() => destroyed || checkOpacity())
    } catch (err) {
      stage.replaceChildren(el('div', 'img-error', err instanceof Error ? err.message : String(err)))
      toolbar.hidden = true
    }
  })()

  return {
    async getBytes() {
      await ready
      // Unchanged (or every change undone): the file as it was, not re-encoded.
      if (!edits.length || !work || !editable) return original
      return encode(work, sniffed)
    },
    zoom(direction) {
      if (direction === 'reset') setZoom(null)
      else step(direction === 'in' ? 1 : -1)
    },
    setActive(on) {
      active = on
      if (!on) menu.hidden = true
    },
    print,
    recognizeText: context.imageOcr ? () => void runOcr() : undefined,
    undo: editable ? undo : undefined,
    redo: editable ? redo : undefined,
    markup: onPhone && editable ? setMarkup : undefined,
    actualSize: () => setZoom(zoom === null && scale < 1 ? 1 : null),
    more: onPhone ? phoneMenu : undefined,
    search: context.imageOcr ? search : undefined,
    destroy() {
      destroyed = true
      window.clearTimeout(tapTimer)
      ocrJob?.abort()
      findJob?.abort()
      window.clearTimeout(rereadTimer)
      resize.disconnect()
      window.removeEventListener('keydown', onKey)
      document.removeEventListener('pointerdown', closeMenu, true)
      if (note) window.clearTimeout(note.timer)
      // Let go of the pixels now rather than whenever the canvases are collected.
      for (const c of [source, work, overlay]) if (c) c.width = c.height = 0
      root.remove()
    },
  }
}
