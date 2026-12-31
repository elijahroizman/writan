// A small viewer for pictures (PNG, JPEG, HEIC, WebP, AVIF, GIF, BMP, TIFF, icons, SVG and Windows
// metafiles), with a few touch-ups: highlight, draw, lines and arrows, box, text, blur and black
// out, an eraser for those, crop and rotate, and copy to the clipboard. ⌘F finds words in the picture: its text is read the first time Find
// opens, and the matches are drawn over it. Edits are a list replayed over the decoded picture, so
// undo is exact and saving re-encodes once from the original pixels. An unedited file is saved
// back byte for byte. Only PNG and JPEG can be written, so an edited picture of another kind is
// saved as one of those beside its file (lib/oldFormats.ts).

import { canAutoFocusEditor } from '../../lib/editorFocus'
import { decodePicture, isOpaque } from '../../lib/images/decode'
import { formatFromHint, PICTURE_MIME, sniffPicture, writtenAs, type PictureFormat } from '../../lib/images/formats'
import { getPackMeta } from '../../lib/ocr/catalog'
import { useOcrPacks } from '../../lib/ocr/packs'
import { isMac } from '../../lib/platform'
import { keyLabel } from '../../lib/keys'
import { showFloatingMenu } from '../../lib/floatingMenu'
import { schedulePrintCleanup } from '../../lib/print'
import type { IconName } from './icons'
import { icon } from './icons'
import { boundsOf, gripsOf, inside, mapRect, marksAt, moved, normalize, placed, resized, type Edit, type Mark, type Point, type Rect, type Shown } from './marks'

export interface ImageSearchResult {
  count: number
  /** Index of the selected match; -1 for none. */
  current: number
  /** Still reading the text in the picture: the count isn't known yet. */
  pending?: boolean
}

export interface ImageViewerOptions {
  bytes: Uint8Array | null
  title: () => string
  path: string | null
  /** The file its save dialogs start beside, which changes when the picture is saved elsewhere. */
  near: () => string | null
  active: boolean
  onChange(): void
  onOpenCopy(document: { bytes: Uint8Array; name: string }): void
  onSearchChanged(result: ImageSearchResult): void
  /** The picture is up. */
  onShown(): void
}

export interface ImageViewer {
  /** The picture as its file, or as the type `to`, the path it's saved to, names. With what's being typed. */
  getBytes(to?: string): Promise<Uint8Array>
  /** Whether a text box is open, or a mark is being dragged. */
  typing(): boolean
  /** Puts the text being typed, or the mark being dragged, on the picture. */
  finish(): void
  preview(): Promise<HTMLCanvasElement | null>
  /** What the picture converts to: JPG, or PNG when it has see-through parts. Null when it's that already, or not shown yet. */
  pictureTarget(): 'jpg' | 'png' | null
  /** The picture, with its edits, as `format`. */
  encodePicture(format: 'jpg' | 'png'): Promise<Uint8Array>
  zoom(direction: 'in' | 'out' | 'reset'): void
  setActive(active: boolean): void
  focus(): void
  print(): Promise<void>
  recognizeText(): void
  search(query: string, step: 1 | -1 | 0): ImageSearchResult
  destroy(): void
}

type Tool = 'pan' | 'highlight' | 'pen' | 'line' | 'arrow' | 'box' | 'text' | 'hide' | 'erase' | 'crop'
type TextMark = Extract<Mark, { type: 'text' }>
/** The tools that draw in a colour. */
type Marker = Exclude<Tool, 'pan' | 'hide' | 'erase' | 'crop'>

interface RecognizedText {
  text: string
  /** The size of the picture that was read; `find`'s boxes are in its pixels. */
  width: number
  height: number
  /** Where `query` is in the picture: for each match, one box per line it spans. */
  find(query: string): Rect[][]
  saveSearchablePdf(signal?: AbortSignal): Promise<boolean>
}

const COLORS = [
  { value: '#ffd60a', name: 'Yellow' },
  { value: '#ff3b30', name: 'Red' },
  { value: '#0a84ff', name: 'Blue' },
  { value: '#30d158', name: 'Green' },
  { value: '#1c1c1e', name: 'Black' },
]
/** Marks are this many screen pixels wide at the zoom they're drawn at. */
const WIDTHS: Record<Exclude<Marker, 'text'>, number> = { highlight: 18, pen: 3, line: 3, arrow: 3, box: 3 }
/** Text is this many screen pixels high at the zoom it's typed at, in a font every computer has. */
const TEXT_SIZE = 20
const TEXT_FONT = 'Helvetica, Arial, sans-serif'
const TEXT_LINE = 1.25
/** The eraser takes marks this many screen pixels away. */
const ERASER_REACH = 6
/** A mark is picked, or taken by a grip, this many screen pixels away. */
const GRIP_REACH = 8
const HIGHLIGHT_ALPHA = 0.38
const MIN_ZOOM = 0.02
const MAX_ZOOM = 16
const JPEG_QUALITY = 0.92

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

/** Pictures the text reader takes as they are; others go to it as the PNG they're shown as. */
const READABLE = new Set<PictureFormat>(['png', 'jpeg', 'webp', 'gif', 'bmp'])
/** A drawing smaller than this is drawn this big along its longer side, so it's sharp to look at closely. */
const VECTOR_SIZE = 2048

function selectedOcrLanguages() {
  return useOcrPacks.getState().selectedLangs.map((code) => getPackMeta(code)?.name ?? code)
}

async function recognizePicture(
  image: { bytes: Uint8Array; mime: string },
  title: () => string,
  near: string | null,
  { signal, onProgress }: { signal?: AbortSignal; onProgress?(message: string): void },
): Promise<RecognizedText> {
  const [{ recognizeImage, saveOcrCopy }, { ocrResultsToPlainText }, { pageText, searchPageText }] = await Promise.all([
    import('../../lib/convert'),
    import('../../lib/ocr/toDocx'),
    import('../pdf/ocr'),
  ])
  const result = await recognizeImage(image.bytes, image.mime, signal, onProgress)
  signal?.throwIfAborted()
  const pages = [result.page]
  const { widthPx: width, heightPx: height } = result.page
  // Found the way a scanned PDF page is: the same folding of case, quotes and dashes.
  const words = pageText(result.page, { width, height })
  return {
    text: ocrResultsToPlainText(pages),
    width,
    height,
    find: (query) => searchPageText(words, query).map((m) => m.boxes),
    saveSearchablePdf: async (buildSignal) => {
      const pdf = await result.buildSearchablePdf(buildSignal)
      buildSignal?.throwIfAborted()
      return saveOcrCopy(`${title()} (OCR).pdf`, pdf, near, buildSignal)
    },
  }
}

function encode(c: HTMLCanvasElement, format: 'png' | 'jpeg'): Promise<Uint8Array> {
  return new Promise((resolve, reject) => {
    let owned: HTMLCanvasElement | null = null
    if (format === 'jpeg') {
      // JPEG has no transparency: put a transparent PNG on white rather than black.
      const flat = canvas(c.width, c.height)
      const ctx = context2d(flat)
      ctx.fillStyle = '#ffffff'
      ctx.fillRect(0, 0, flat.width, flat.height)
      ctx.drawImage(c, 0, 0)
      c = flat
      owned = flat
    }
    c.toBlob(
      (blob) => {
        if (owned) owned.width = owned.height = 0
        if (blob) blob.arrayBuffer().then((b) => resolve(new Uint8Array(b)), reject)
        else reject(new Error('Couldn’t encode the picture.'))
      },
      PICTURE_MIME[format],
      JPEG_QUALITY,
    )
  })
}

/** The lines of text in `box`, broken where it wraps them. */
function readLines(box: HTMLElement): string[] {
  const lines = ['']
  const range = document.createRange()
  const lineHeight = parseFloat(getComputedStyle(box).lineHeight)
  let top: number | null = null
  const nodes = document.createTreeWalker(box, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT)
  const newLine = () => {
    lines.push('')
    top = null
  }
  for (let node = nodes.nextNode(); node; node = nodes.nextNode()) {
    if (node.nodeName === 'BR') newLine()
    if (!(node instanceof Text)) continue
    let at = 0
    for (const char of node.data) {
      range.setStart(node, at)
      range.setEnd(node, (at += char.length))
      if (char === '\n') {
        newLine()
        continue
      }
      // The last one: a character that starts a line can also have an empty one where the line before ends.
      const rect = [...range.getClientRects()].pop()
      if (rect) {
        // Half a line: letters from another font can sit a little higher or lower.
        if (top !== null && rect.top - top > lineHeight / 2) lines.push('')
        top = rect.top
      }
      lines[lines.length - 1] += char
    }
  }
  while (lines.length > 1 && !lines[lines.length - 1].trim()) lines.pop()
  return lines
}

/** Covers `rect` so that what's under it, in `from`, can't be read. */
function hide(ctx: CanvasRenderingContext2D, from: HTMLCanvasElement, how: 'blur' | 'black', rect: Rect) {
  const x = Math.max(0, Math.floor(rect.x))
  const y = Math.max(0, Math.floor(rect.y))
  const w = Math.min(from.width, Math.ceil(rect.x + rect.w)) - x
  const h = Math.min(from.height, Math.ceil(rect.y + rect.h)) - y
  if (w < 1 || h < 1) return
  if (how === 'black') {
    ctx.fillStyle = '#000000'
    ctx.fillRect(x, y, w, h)
    return
  }
  // Only a few colors are kept, too far apart to make out letters, and spread smoothly.
  const cell = Math.max(16, Math.min(w, h) / 3)
  // Halved over and over, which mixes every pixel in. Done at once, some web views skip most of them and keep bits of letters.
  const [across, down] = [Math.ceil(w / cell), Math.ceil(h / cell)]
  let halvings = Math.floor(Math.log2(cell))
  let few = canvas(across << halvings, down << halvings)
  context2d(few).drawImage(from, x, y, w, h, 0, 0, few.width, few.height)
  while (halvings--) {
    const half = canvas(across << halvings, down << halvings)
    context2d(half).drawImage(few, 0, 0, half.width, half.height)
    few.width = few.height = 0
    few = half
  }
  ctx.save()
  // Smoothing fades the edges out in some web views, so there's nothing left to show through.
  ctx.clearRect(x, y, w, h)
  ctx.imageSmoothingEnabled = false
  ctx.drawImage(few, x, y, w, h)
  ctx.imageSmoothingEnabled = true
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(few, x, y, w, h)
  ctx.restore()
}

/** Draws a mark. One that hides hides what's in `from`. */
function drawEdit(ctx: CanvasRenderingContext2D, edit: Mark, from = ctx.canvas) {
  if (edit.type === 'hide') return hide(ctx, from, edit.how, edit.rect)
  ctx.save()
  ctx.strokeStyle = edit.color
  ctx.fillStyle = edit.color
  if (edit.type !== 'text') ctx.lineWidth = edit.width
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
  } else if (edit.type === 'text') {
    ctx.font = `600 ${edit.size}px ${TEXT_FONT}`
    // Where the text box had each line: its letters are in the middle of the line's height.
    const { fontBoundingBoxAscent: up, fontBoundingBoxDescent: down } = ctx.measureText('x')
    const line = edit.size * TEXT_LINE
    edit.lines.forEach((text, i) => ctx.fillText(text, edit.rect.x, edit.rect.y + i * line + (line + up - down) / 2))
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
function apply(c: HTMLCanvasElement, edit: Shown): HTMLCanvasElement {
  if (edit.type === 'crop') {
    const out = canvas(edit.rect.w, edit.rect.h)
    context2d(out).drawImage(c, -edit.rect.x, -edit.rect.y)
    return out
  }
  if (edit.type !== 'rotate') {
    drawEdit(context2d(c), edit)
    return c
  }
  const out = canvas(c.height, c.width)
  const ctx = context2d(out)
  ctx.translate(out.width / 2, out.height / 2)
  ctx.rotate((edit.turns * Math.PI) / 2)
  ctx.drawImage(c, -c.width / 2, -c.height / 2)
  // Marks made after it are drawn on this canvas too.
  ctx.resetTransform()
  return out
}

/** `to`, moved onto the nearest 45° line through `from` (Shift while drawing a line). */
function snap(from: Point, to: Point): Point {
  const step = Math.PI / 4
  const angle = Math.round(Math.atan2(to.y - from.y, to.x - from.x) / step) * step
  const length = Math.hypot(to.x - from.x, to.y - from.y)
  return { x: from.x + Math.cos(angle) * length, y: from.y + Math.sin(angle) * length }
}

const isMarker = (t: Tool): t is Marker => t !== 'pan' && t !== 'hide' && t !== 'erase' && t !== 'crop'

function clampRect(r: Rect, width: number, height: number): Rect {
  const x = Math.max(0, Math.min(width, Math.round(r.x)))
  const y = Math.max(0, Math.min(height, Math.round(r.y)))
  return { x, y, w: Math.max(0, Math.min(width, Math.round(r.x + r.w)) - x), h: Math.max(0, Math.min(height, Math.round(r.y + r.h)) - y) }
}

export function mountViewer(element: HTMLElement, options: ImageViewerOptions): ImageViewer {
  const original = options.bytes ?? new Uint8Array()
  // The bytes say what they are; the file's name, when they don't (an SVG after a long comment).
  const name = options.path ?? options.title()
  const sniffed = sniffPicture(original)
  const format = sniffed ?? formatFromHint(name)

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
  const colors: Record<Marker, string> = { highlight: COLORS[0].value, pen: COLORS[1].value, line: COLORS[1].value, arrow: COLORS[1].value, box: COLORS[1].value, text: COLORS[1].value }
  /** Null: fit the window. */
  let zoom: number | null = null
  let scale = 1
  let selection: Rect | null = null
  /**
   * The text box being typed in, kept as the mark it becomes. `top` is where it was put: it moves up
   * when it grows past the bottom. `was` is the mark it changes, and `to` takes that one's places to the picture's.
   */
  let draft: { box: HTMLDivElement; edit: TextMark; top: number; was: TextMark | null; to: DOMMatrix } | null = null
  /** The mark with grips on it. It may be gone since: ask `held`. */
  let picked: Mark | null = null
  let hideHow: 'blur' | 'black' = 'blur'
  let active = options.active
  let destroyed = false
  let note: { text: string; timer: number } | null = null

  // ── Layout and zoom

  function fitScale() {
    if (!work || stage.clientWidth === 0 || stage.clientHeight === 0) return 1
    // Inside the stage's padding (the toolbar's room), with a little air.
    const style = getComputedStyle(stage)
    const width = stage.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) - 8
    const height = stage.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom) - 8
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
    // Resizing clears the overlay. Leave its pixels unallocated while just browsing pictures.
    if (matches.length || selection || drag || picked) drawOverlay()
    layoutText()
    updateStatus()
  }

  /** Zoom to `next`, keeping the spot under (clientX, clientY), or the middle, still. */
  function setZoom(next: number | null, at?: { clientX: number; clientY: number }) {
    if (!work) return
    const box = stage.getBoundingClientRect()
    const anchor = at ?? { clientX: box.left + box.width / 2, clientY: box.top + box.height / 2 }
    const before = page.getBoundingClientRect()
    const spot = { x: (anchor.clientX - before.left) / scale, y: (anchor.clientY - before.top) / scale }
    zoom = next === null ? null : Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, next))
    layout()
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
    const mark = topMark(toImage(e))
    if (mark?.type === 'text') editText(mark)
    if (mark) return
    setZoom(zoom === null && scale < 1 ? 1 : null, e)
  })
  const resize = new ResizeObserver(() => zoom === null && stage.clientWidth > 0 && stage.clientHeight > 0 && layout())
  resize.observe(stage)

  function showWork(next: HTMLCanvasElement) {
    if (work !== next) {
      const old = work
      next.className = 'img-picture'
      page.replaceChildren(next, overlay)
      work = next
      // Its pixels go now rather than whenever it's collected: every move of a mark makes a new one.
      if (old && old !== source) old.width = old.height = 0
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
    showEdit(edit)
  }

  /** Shows the edit just added to the list. */
  function showEdit(edit: Edit) {
    if (edit.type === 'change') rebuild()
    else showWork(apply(drawable(work!), edit))
    changed()
  }

  /**
   * The edits that show, with the marks as they are now. One being moved or typed in is drawn over
   * the picture instead, unless this is for `saving` it.
   */
  function live(saving = false): Shown[] {
    const now = new Map<Shown, Mark | null>()
    for (const e of edits) if (e.type === 'change') for (const [was, is] of e.marks) now.set(was, is)
    if (drag?.kind === 'erase') for (const mark of drag.marks) now.set(mark, null)
    if (drag?.kind === 'move' && drag.now) now.set(drag.mark, saving ? drag.now : null)
    if (draft?.was) now.set(draft.was, saving && hasText() ? draft.edit : null)
    const shown = edits.flatMap((e) => {
      let is = e.type === 'change' ? null : e
      while (is && now.has(is)) is = now.get(is)!
      return is ?? []
    })
    if (saving && draft && !draft.was && hasText()) shown.push(draft.edit)
    return shown
  }

  /** The mark with grips on it, if it's still there. */
  const held = () => (picked && source ? placed(live(), source.width, source.height).find(({ mark }) => mark === picked) : undefined)
  const topMark = (at: Point): Mark | undefined => source ? marksAt(live(), source.width, source.height, at, GRIP_REACH / scale)[0] : undefined

  /** Puts `now` in a mark's place, or takes it out. */
  function change(was: Mark, now: Mark | null) {
    picked = tool === 'pan' ? now : null
    commit({ type: 'change', marks: [[was, now]] })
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

  /** Everything again from the decoded picture (after undo, or as marks are erased). */
  function rebuild() {
    if (source) showWork(replay(source, live()))
  }

  function replay(from: HTMLCanvasElement, shown: Shown[]) {
    let c = shown.length ? copyOf(from) : from
    for (const edit of shown) {
      const next = apply(c, edit)
      if (next !== c) c.width = c.height = 0
      c = next
    }
    return c
  }

  /** Reads the picture as it would be saved: with the text being typed and the mark being dragged, which `work` doesn't have. */
  async function asSaved<T>(read: (c: HTMLCanvasElement) => T | Promise<T>): Promise<T> {
    if (!draft && drag?.kind !== 'move') return read(work!)
    const c = replay(source!, live(true))
    try {
      return await read(c)
    } finally {
      if (c !== source) c.width = c.height = 0
    }
  }

  function undo() {
    finish()
    const edit = edits.pop()
    if (!edit) return
    undone.push(edit)
    rebuild()
    changed()
  }

  function redo() {
    finish()
    const edit = undone.pop()
    if (!edit || !work) return
    edits.push(edit)
    showEdit(edit)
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
    options.onChange()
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

  // ── Text

  const hasText = () => !!draft?.edit.lines.some((line) => line.trim())

  /** Opens a text box with the middle of its first line at `at`. */
  function addText(at: Point) {
    if (!work) return
    const size = TEXT_SIZE / scale
    // Room for a few words, near the right edge too.
    const x = Math.max(0, Math.min(at.x, work.width - size * 6))
    const y = Math.max(0, at.y - (size * TEXT_LINE) / 2)
    openText({ type: 'text', color: colors.text, size, text: '', lines: [''], rect: { x, y, w: 0, h: 0 } }, null, new DOMMatrix())
  }

  /** Opens a text mark again, where it is. */
  function editText(mark: TextMark) {
    const at = placed(live(), source!.width, source!.height).find((p) => p.mark === mark)
    if (at) openText({ ...mark, rect: { ...mark.rect } }, mark, at.to)
  }

  function openText(edit: TextMark, was: TextMark | null, to: DOMMatrix) {
    const box = el('div', 'img-text')
    box.contentEditable = 'plaintext-only'
    box.setAttribute('role', 'textbox')
    box.setAttribute('aria-multiline', 'true')
    box.setAttribute('aria-label', 'Text')
    box.style.fontFamily = TEXT_FONT
    box.style.lineHeight = String(TEXT_LINE)
    box.textContent = edit.text
    picked = null
    draft = { box, edit, top: edit.rect.y, was, to }
    if (was) rebuild()
    box.addEventListener('input', () => {
      const had = hasText()
      layoutText()
      // Unsaved from the first letter, so closing asks about it and crash recovery has it, or that it was deleted.
      if (had || hasText()) options.onChange()
    })
    box.addEventListener('keydown', (e) => {
      if (e.key !== 'Escape' && !(e.key === 'Enter' && (e.metaKey || e.ctrlKey))) return
      e.preventDefault()
      e.stopPropagation()
      finishText()
    })
    // It keeps the focus while another app is in front, and stays open.
    box.addEventListener('blur', () => document.activeElement !== box && finishText())
    page.appendChild(box)
    layoutText()
    box.focus({ preventScroll: true })
    const caret = window.getSelection()
    caret?.selectAllChildren(box)
    caret?.collapseToEnd()
    drawOverlay()
    refreshToolbar()
  }

  /** Puts the text box where it goes at this zoom, and keeps the mark as it shows. */
  function layoutText() {
    if (!draft || !work || !draft.box.isConnected) return
    const { box, edit, top, was, to } = draft
    const { rect } = edit
    // The picture, as the text has it: the text may have been turned with it.
    const room = mapRect(to.inverse(), { x: 0, y: 0, w: work.width, h: work.height })
    box.style.color = edit.color
    box.style.fontSize = `${edit.size * scale}px`
    // One opened again is as wide as it was, wherever it's been moved. (A pixel more, for rounding.)
    box.style.maxWidth = `${Math.max(room.x + room.w - rect.x, was?.rect.w ?? 0) * scale + 1}px`
    // Measured level.
    box.style.transform = ''
    const size = box.getBoundingClientRect()
    rect.w = size.width / scale
    rect.h = size.height / scale
    rect.y = Math.max(room.y, Math.min(top, room.y + room.h - rect.h))
    edit.lines = readLines(box)
    edit.text = box.innerText.replace(/\n+$/, '')
    const at = to.transformPoint({ x: rect.x, y: rect.y })
    box.style.left = `${at.x * scale}px`
    box.style.top = `${at.y * scale}px`
    if (to.a !== 1) box.style.transform = `matrix(${to.a}, ${to.b}, ${to.c}, ${to.d}, 0, 0)`
  }

  /** Ends typing or dragging a mark, before something reads or changes the picture. Until then `work` is without it. */
  function finish() {
    if (drag?.kind === 'move') endDrag()
    return finishText()
  }

  /** Closes the text box and puts its text on the picture. Returns whether it had any. */
  function finishText(): boolean {
    if (!draft) return false
    const { box, edit, was } = draft
    const typed = hasText()
    const focused = document.activeElement === box
    draft = null
    box.remove()
    if (focused) root.focus({ preventScroll: true })
    if (was && was.text === edit.text && was.color === edit.color) rebuild()
    else if (was) change(was, typed ? edit : null)
    else if (typed) commit(edit)
    refreshToolbar()
    return typed || !!was
  }

  // ── Pointer: pan, draw, select

  /** Where a pointer event lands on the picture, in its pixels. */
  function toImage(e: { clientX: number; clientY: number }): Point {
    const r = page.getBoundingClientRect()
    return { x: (e.clientX - r.left) / scale, y: (e.clientY - r.top) / scale }
  }

  /** A line or arrow drawn now, as wide on screen as the other marks. */
  const lineEdit = (t: 'line' | 'arrow', from: Point, to: Point): Extract<Edit, { type: 'line' }> => ({ type: 'line', arrow: t === 'arrow', color: colors[t], width: WIDTHS[t] / scale, from, to })

  let drag:
    | { kind: 'pan'; x: number; y: number; left: number; top: number }
    | { kind: 'stroke'; edit: Extract<Edit, { type: 'stroke' }> }
    | { kind: 'rect'; from: Point; to: Point }
    | { kind: 'erase'; at: Point; marks: Mark[] }
    /** By a grip, or -1 to move it. `from` is where it was taken, in the mark's own places. */
    | { kind: 'move'; mark: Mark; to: DOMMatrix; grip: number; from: Point; now: Mark | null }
    | null = null

  /** Takes out the marks between where the eraser was and `to`. */
  function erase(from: Point, to: Point) {
    if (drag?.kind !== 'erase' || !source) return
    const reach = ERASER_REACH / scale
    // A quick drag's events are far apart: look every few pixels between them.
    const steps = Math.ceil(Math.hypot(to.x - from.x, to.y - from.y) / reach) || 1
    let hit = false
    for (let i = 0; i <= steps; i++) {
      const found = marksAt(live(), source.width, source.height, { x: from.x + ((to.x - from.x) * i) / steps, y: from.y + ((to.y - from.y) * i) / steps }, reach)
      drag.marks.push(...found)
      hit ||= found.length > 0
    }
    drag.at = to
    if (hit) rebuild()
  }

  /** The mark a press at `at` takes hold of. */
  function grab(at: Point): Extract<typeof drag, { kind: 'move' }> | null {
    if (!source) return null
    const reach = GRIP_REACH / scale
    const one = held()
    const top = topMark(at)
    if (one) {
      const from = one.to.inverse().transformPoint(at)
      const grip = gripsOf(one.mark).findIndex((g) => Math.hypot(g.x - from.x, g.y - from.y) <= reach)
      // Anywhere in the picked one, unless another is right there.
      if (grip >= 0 || top === one.mark || (!top && one.mark.type !== 'line' && inside(boundsOf(one.mark), from, 0))) return { kind: 'move', ...one, grip, from, now: null }
    }
    const next = top && placed(live(), source.width, source.height).find(({ mark }) => mark === top)
    return next ? { kind: 'move', ...next, grip: -1, from: next.to.inverse().transformPoint(at), now: null } : null
  }

  // The click that opens a text box doesn't take the focus from it.
  stage.addEventListener('mousedown', (e) => tool === 'text' && !draft?.box.contains(e.target as Node) && e.preventDefault())

  stage.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || !work || draft?.box.contains(e.target as Node)) return
    // A click beside the text being typed only finishes it.
    const finished = finish()
    root.focus({ preventScroll: true })
    if (tool === 'text') {
      if (finished) return
      const mark = topMark(toImage(e))
      return mark?.type === 'text' ? editText(mark) : addText(toImage(e))
    }
    stage.setPointerCapture(e.pointerId)
    const mark = tool === 'pan' ? grab(toImage(e)) : null
    if (tool === 'pan') {
      picked = mark?.mark ?? null
      refreshToolbar()
    }
    if (mark) drag = mark
    else if (tool === 'pan') {
      drag = { kind: 'pan', x: e.clientX, y: e.clientY, left: stage.scrollLeft, top: stage.scrollTop }
      stage.classList.add('panning')
    } else if (tool === 'highlight' || tool === 'pen') {
      drag = { kind: 'stroke', edit: { type: 'stroke', tool, color: colors[tool], width: WIDTHS[tool] / scale, points: [toImage(e)] } }
    } else if (tool === 'erase') {
      const at = toImage(e)
      if (!placed(live(), 0, 0).length) flash('Only marks made since you opened the picture can be erased.')
      drag = { kind: 'erase', at, marks: [] }
      erase(at, at)
    } else {
      const at = toImage(e)
      drag = { kind: 'rect', from: at, to: at }
      if (tool === 'crop') selection = null
    }
    drawOverlay()
  })

  stage.addEventListener('pointermove', (e) => {
    if (!drag) {
      if (tool === 'pan') stage.classList.toggle('on-mark', !draft && !!grab(toImage(e)))
      return
    }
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
    } else if (drag.kind === 'erase') {
      erase(drag.at, at)
    } else if (drag.kind === 'move') {
      const { mark, grip, from } = drag
      const to = drag.to.inverse().transformPoint(at)
      // A click that slips a little moves nothing.
      const first = !drag.now
      if (first && Math.hypot(to.x - from.x, to.y - from.y) * scale <= 3) return
      if (grip < 0) drag.now = moved(mark, to.x - from.x, to.y - from.y)
      else drag.now = resized(mark, grip, e.shiftKey && mark.type === 'line' ? snap(grip ? mark.from : mark.to, to) : to, GRIP_REACH / scale)
      if (first) rebuild()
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
    else if (done.kind === 'move') {
      if (done.now) change(done.mark, done.now)
    } else if (done.kind === 'erase') {
      if (done.marks.length) commit({ type: 'change', marks: done.marks.map((mark) => [mark, null]) })
    } else if (tool === 'line' || tool === 'arrow') {
      const line = lineEdit(tool, done.from, done.to)
      if (Math.hypot(line.to.x - line.from.x, line.to.y - line.from.y) * scale > 3) commit(line)
    } else if (tool === 'box') {
      const rect = normalize(done.from, done.to)
      if (rect.w * scale > 3 && rect.h * scale > 3) commit({ type: 'box', color: colors.box, width: WIDTHS.box / scale, rect })
    } else if (tool === 'hide') {
      const rect = normalize(done.from, done.to)
      if (rect.w * scale > 3 && rect.h * scale > 3) commit({ type: 'hide', how: hideHow, rect })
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
    if (drag?.kind === 'rect' && tool === 'hide') drawEdit(ctx, { type: 'hide', how: hideHow, rect: normalize(drag.from, drag.to) }, work)
    const taken = drag?.kind === 'move' && drag.now ? { mark: drag.now, to: drag.to } : null
    if (taken?.mark.type === 'hide') drawEdit(ctx, { ...taken.mark, rect: mapRect(taken.to, taken.mark.rect) }, work)
    else if (taken) {
      ctx.save()
      ctx.transform(taken.to.a, taken.to.b, taken.to.c, taken.to.d, taken.to.e, taken.to.f)
      drawEdit(ctx, taken.mark)
      ctx.restore()
    }
    const one = taken ?? held()
    if (one) {
      ctx.save()
      ctx.strokeStyle = getComputedStyle(root).getPropertyValue('--accent')
      ctx.fillStyle = '#ffffff'
      ctx.lineWidth = 1.5 / scale
      // A box is its own frame.
      if (one.mark.type !== 'line' && one.mark.type !== 'box') {
        const { x, y, w, h } = mapRect(one.to, boundsOf(one.mark))
        ctx.strokeRect(x, y, w, h)
      }
      for (const grip of gripsOf(one.mark)) {
        const { x, y } = one.to.transformPoint(grip)
        ctx.beginPath()
        ctx.arc(x, y, 4.5 / scale, 0, Math.PI * 2)
        ctx.fill()
        ctx.stroke()
      }
      ctx.restore()
    }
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
    finish()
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

  stage.addEventListener('contextmenu', (e) => {
    // The text box keeps the web view's own menu, for its spelling and Paste.
    if (!work || draft?.box.contains(e.target as Node)) return
    e.preventDefault()
    showFloatingMenu({ x: e.clientX, y: e.clientY, items: [{ label: 'Copy', shortcut: keyLabel('Mod+C'), onSelect: () => void copy() }] })
  })

  /** The conversion for each version of the picture (`revision`): reading every pixel takes a moment. */
  let converts: { revision: number; to: 'jpg' | 'png' | null } | null = null

  /** JPG, or PNG when the picture has see-through parts, as JPG has none. Null when it's that already. */
  function pictureTarget(): 'jpg' | 'png' | null {
    if (!work) return null
    if (converts?.revision !== revision) {
      const to = sniffed === 'jpeg' || isOpaque(work) ? 'jpg' : 'png'
      converts = { revision, to: to === (sniffed === 'jpeg' ? 'jpg' : sniffed) ? null : to }
    }
    return converts.to
  }

  /** Opens the picture as a JPG or PNG in a new tab. */
  async function convertCopy() {
    const to = pictureTarget()
    if (!work || !to) return
    options.onOpenCopy({ bytes: await encode(work, to === 'jpg' ? 'jpeg' : 'png'), name: `${options.title()}.${to}` })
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
  let ocrResult: RecognizedText | undefined
  /** The languages `ocrResult` was read in. */
  let ocrLangs = ''
  const ocrAction = (label: string, action: () => void) => {
    const btn = el('button', 'btn', label)
    btn.type = 'button'
    btn.addEventListener('click', action)
    return btn
  }
  const copyText = ocrAction('Copy Text', () => void deliver(() => navigator.clipboard.writeText(ocrResult!.text)))
  const savePdf = ocrAction('Save as Searchable PDF', () => void runOcr(true, true))
  const cancelOcr = ocrAction('Cancel', () => ocrJob?.abort())
  const closeOcr = ocrAction('Close', () => {
    ocrJob?.abort()
    ocrPanel.hidden = true
    root.focus({ preventScroll: true })
  })
  ocrActions.append(copyText, savePdf, cancelOcr, closeOcr)
  ocrPanel.append(ocrHeading, ocrLanguages, ocrStatus, ocrText, ocrActions)
  root.append(ocrPanel)

  function showOcrStatus(message: string) {
    ocrStatus.textContent = message
  }

  function refreshOcrActions() {
    ocrText.hidden = !ocrResult
    copyText.hidden = savePdf.hidden = !ocrResult
    copyText.disabled = savePdf.disabled = !!ocrJob
    cancelOcr.hidden = !ocrJob
  }

  async function deliver(action: () => Promise<boolean | void>) {
    try {
      if ((await action()) !== false) showOcrStatus('Done.')
    } catch (err) {
      showOcrStatus(err instanceof Error ? err.message : String(err))
    }
  }

  async function runOcr(searchable = false, reuse = false) {
    if (ocrJob || destroyed) return
    finish()
    const job = new AbortController()
    ocrJob = job
    ocrPanel.hidden = false
    const languages = selectedOcrLanguages()
    ocrLanguages.textContent = languages.join(', ')
    showOcrStatus('Preparing picture…')
    const langs = languages.join()
    if (!reuse && ocrLangs !== langs) ocrResult = undefined
    refreshOcrActions()
    try {
      await ready
      job.signal.throwIfAborted()
      if (!work) throw new Error('Open a picture to recognize text.')
      if (!ocrResult) {
        const started = revision
        const useOriginal = format && READABLE.has(format) && !live().length
        const bytes = useOriginal ? original : await encode(work, 'png')
        const result = await recognizePicture(
          { bytes, mime: useOriginal ? PICTURE_MIME[format] : PICTURE_MIME.png },
          options.title,
          options.near(),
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

  type FindText = { geometry: string; langs: string; result: RecognizedText }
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

  function findResult(): ImageSearchResult {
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
      options.onSearchChanged(findResult())
    }
  }

  /** Reads the picture's text for Find, once, in the background. */
  function readForFind() {
    window.clearTimeout(rereadTimer)
    rereadTimer = 0
    if (destroyed || findJob) return
    const langs = selectedOcrLanguages().join()
    if (findText && findText.geometry === geometry() && findText.langs === langs) return
    const job = Object.assign(new AbortController(), { geometry: geometry() })
    findJob = job
    updateStatus()
    void (async () => {
      try {
        await ready
        job.signal.throwIfAborted()
        if (!work || !source) throw new Error('Open a picture to find text in it.')
        const result = await recognizePicture(await plainPicture(), options.title, options.near(), { signal: job.signal })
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
        if (findJob === undefined && !destroyed && findQuery.trim()) options.onSearchChanged(findResult())
      }
    })()
  }

  function search(query: string, step: 1 | -1 | 0): ImageSearchResult {
    if (step === 0) {
      findQuery = query
      currentMatch = 0
      // Opening Find starts reading, so the words are there by the time they're typed.
      readForFind()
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

  const tools: { id: Tool; icon: IconName; label: string }[] = [
    { id: 'pan', icon: 'hand', label: 'Move marks or the picture, double-click to zoom' },
    { id: 'highlight', icon: 'highlighter', label: 'Highlight (hold Shift for a straight line)' },
    { id: 'pen', icon: 'pen', label: 'Draw (hold Shift for a straight line)' },
    { id: 'line', icon: 'line', label: 'Line (hold Shift to keep it level or at 45°)' },
    { id: 'arrow', icon: 'arrow', label: 'Arrow (hold Shift to keep it level or at 45°)' },
    { id: 'box', icon: 'box', label: 'Box' },
    { id: 'text', icon: 'text', label: 'Text' },
    { id: 'hide', icon: 'hide', label: 'Blur or black out' },
    { id: 'erase', icon: 'eraser', label: 'Eraser' },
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

  const hideBar = el('div', 'segmented')
  hideBar.setAttribute('role', 'group')
  for (const [how, label] of [['blur', 'Blur'], ['black', 'Black out']] as const) {
    const b = el('button', undefined, label)
    b.type = 'button'
    b.dataset.how = how
    b.addEventListener('click', () => {
      hideHow = how
      const one = held()?.mark
      if (one?.type === 'hide' && one.how !== how) change(one, { ...one, how })
      refreshToolbar()
    })
    hideBar.appendChild(b)
  }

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
  // Labelled as the menu opens.
  const convertItem = menuItem('', () => void convertCopy())
  menuItem('Show Recognized Text', () => void runOcr())
  menuItem('Save as Searchable PDF', () => void runOcr(true))
  menuItem('Print…', () => void print())

  for (const t of tools) toolbar.appendChild(button(`tool-${t.id}`, t.icon, t.label, () => setTool(t.id)))
  toolbar.append(divider(), button('rotate-left', 'rotateLeft', 'Turn left', () => rotate(-1)), button('rotate-right', 'rotateRight', 'Turn right', () => rotate(1)))
  toolbar.append(
    divider(),
    button('undo', 'undo', `Undo (${keyLabel('Mod+Z')})`, undo),
    button('redo', 'redo', `Redo (${keyLabel(isMac ? 'Mod+Shift+Z' : 'Mod+Y')})`, redo),
  )
  toolbar.append(swatches, hideBar, cropBar, divider())
  // Not every web view moves the focus to a clicked button. A color is for the text being typed.
  toolbar.addEventListener('pointerdown', (e) => void (swatches.contains(e.target as Node) || finish()))
  swatches.addEventListener('mousedown', (e) => e.preventDefault())
  toolbar.append(button('copy', 'copy', `Copy (${keyLabel('Mod+C')})`, () => void copy()), button('more', 'more', 'More', toggleMenu))
  root.appendChild(menu)
  function toggleMenu() {
    menu.hidden = !menu.hidden
    if (!menu.hidden) {
      const to = pictureTarget()
      convertItem.hidden = !to
      if (to) convertItem.textContent = `Convert to ${to.toUpperCase()}`
    }
    // Under the button, lined up with its right edge.
    const at = buttons.get('more')!.getBoundingClientRect()
    menu.style.left = `${at.right - root.getBoundingClientRect().left}px`
  }
  // Clicking anywhere else closes the menu.
  const closeMenu = (e: PointerEvent) => {
    if (!menu.hidden && !menu.contains(e.target as Node) && !buttons.get('more')?.contains(e.target as Node)) menu.hidden = true
  }
  document.addEventListener('pointerdown', closeMenu, true)

  for (const c of COLORS) {
    const swatch = el('button', 'img-swatch')
    swatch.type = 'button'
    swatch.title = c.name
    swatch.setAttribute('aria-label', c.name)
    swatch.style.setProperty('--swatch', c.value)
    swatch.dataset.color = c.value
    swatch.addEventListener('click', () => {
      if (isMarker(tool)) colors[tool] = c.value
      const one = held()?.mark
      if (draft) {
        draft.edit.color = c.value
        layoutText()
      } else if (one && 'color' in one && one.color !== c.value) change(one, { ...one, color: c.value })
      refreshToolbar()
    })
    swatches.appendChild(swatch)
  }

  function setTool(next: Tool) {
    tool = next
    if (next !== 'crop') selection = null
    if (next !== 'pan') picked = null
    stage.className = `img-stage tool-${next}`
    drawOverlay()
    refreshToolbar()
  }

  function refreshToolbar() {
    for (const t of tools) buttons.get(`tool-${t.id}`)?.classList.toggle('active', tool === t.id)
    const undoButton = buttons.get('undo')
    const redoButton = buttons.get('redo')
    if (undoButton) undoButton.disabled = !edits.length
    if (redoButton) redoButton.disabled = !undone.length
    const one = draft?.edit ?? held()?.mark
    const color = one ? 'color' in one && one.color : isMarker(tool) && colors[tool]
    swatches.hidden = !color
    for (const s of swatches.children as HTMLCollectionOf<HTMLElement>) s.classList.toggle('on', color === s.dataset.color)
    const how = one?.type === 'hide' ? one.how : hideHow
    hideBar.hidden = one?.type !== 'hide' && tool !== 'hide'
    for (const b of hideBar.children as HTMLCollectionOf<HTMLElement>) {
      b.classList.toggle('on', b.dataset.how === how)
      b.setAttribute('aria-pressed', String(b.dataset.how === how))
    }
    cropBar.hidden = !(tool === 'crop' && selection)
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
    } else if (mod && key === 'z') {
      e.preventDefault()
      if (e.shiftKey) redo()
      else undo()
    } else if (mod && key === 'y' && !isMac) {
      e.preventDefault()
      redo()
    } else if (e.key === 'Escape') {
      if (!menu.hidden) menu.hidden = true
      else if (selection) cancelSelection()
      else if (picked) {
        picked = null
        drawOverlay()
        refreshToolbar()
      } else if (tool !== 'pan') setTool('pan')
    } else if ((e.key === 'Delete' || e.key === 'Backspace') && held()) {
      e.preventDefault()
      change(picked!, null)
    } else if (e.key === 'Enter' && selection && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault()
      applyCrop()
    }
  }
  window.addEventListener('keydown', onKey)

  async function print() {
    finish()
    if (!work) return
    const img = el('img', 'img-print')
    img.src = work.toDataURL('image/png')
    await img.decode().catch(() => {})
    const printRoot = document.getElementById('print-root')!
    const printPage = document.createElement('div')
    printPage.className = 'print-page'
    printPage.appendChild(img)
    printRoot.replaceChildren(printPage)
    schedulePrintCleanup()
    window.print()
  }

  // ── Open

  const ready = (async () => {
    try {
      if (!original.length) throw new Error('This picture is empty.')
      source = await decodePicture(original, name, { vectorSize: VECTOR_SIZE })
      if (destroyed) return
      showWork(source)
      refreshToolbar()
      if (active && canAutoFocusEditor()) root.focus({ preventScroll: true })
      options.onShown()
    } catch (err) {
      stage.replaceChildren(el('div', 'img-error', err instanceof Error ? err.message : String(err)))
      toolbar.hidden = true
    }
  })()

  return {
    pictureTarget,
    async preview() {
      if (!work) return null
      const { imagePreview } = await import('../../lib/previews/draw')
      return work && !destroyed ? asSaved(imagePreview) : null
    },
    async encodePicture(to) {
      finish()
      await ready
      if (!work) throw new Error('This picture couldn’t be read.')
      return encode(work, to === 'jpg' ? 'jpeg' : 'png')
    },
    async getBytes(to) {
      const named = to ? formatFromHint(to) : null
      const wanted = named === 'png' || named === 'jpeg' ? named : writtenAs(format)
      // Unchanged (or every change undone): the file as it was, not re-encoded.
      if (!live(true).length && (!to || named === sniffed || named !== wanted)) return original
      await ready
      if (!work || !source) return original
      // The text box stays open: crash recovery takes these bytes while it's typed in.
      return asSaved((c) => encode(c, wanted))
    },
    typing: () => !!draft || drag?.kind === 'move',
    finish: () => void finish(),
    zoom(direction) {
      if (direction === 'reset') setZoom(null)
      else step(direction === 'in' ? 1 : -1)
    },
    setActive(on) {
      active = on
      if (on) return
      menu.hidden = true
      finish()
    },
    focus() {
      root.focus({ preventScroll: true })
    },
    print,
    recognizeText: () => void runOcr(),
    search,
    destroy() {
      destroyed = true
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
