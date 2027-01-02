// The Word page view: pages stacked in a scrolling column, drawn from the engine's display lists
// only while they're near the screen, with the caret and selection over them and a hidden text
// field taking the keyboard (and the input method's composition, which shows at the caret). A screen
// reader reads the field: it has the text around the caret (reading.ts).

import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { MenuEntry } from '../../components/ui'
import { IconButton, inGroups, PopoverMenu } from '../../components/ui'
import { shrinkPicture } from '../../lib/pictures'
import { missingPicture, pasteFailed } from '../../lib/pastePicture'
import { usePictureDrops } from '../../lib/pictureDrops'
import { CANT_LOAD, isMac, openExternal, showError, showMessage } from '../../lib/platform'
import { pastesPlain, putRich, RICH_CLIPBOARD, type RichPara } from '../../lib/richText'
import { keyLabel } from '../../lib/keys'
import { spellingMenu } from '../../lib/spelling'
import { copyFrom, pasteHere } from '../../lib/systemMenu'
import { dimming, useFocus } from '../../state/focus'
import { PeerCaret, PeerSelection, together } from '../../collab/cursors'
import { tabEngines, usePlaces } from '../../collab/state'
import { ChevronDown } from 'lucide-react'
import { describeChange, lastChange } from '../../lib/partHistory'
import { showPartHistory } from '../../state/partHistory'
import { useSettings } from '../../state/settings'
import { useWorkspace } from '../../state/workspace'
import type { DrawingBox, WordEngine } from './engine'
import { spellingAt, watchSpelling } from './spelling'
import { pageWindow } from './pageWindow'
import { useDarkPage } from '../pageColors'
import { useCaretBlink } from '../caretBlink'
import { usePageShadow } from './pageShadow'
import { ReadingField, type Reading } from './reading'
import { paintSelection, usePainting } from '../painter'
import { cursorFor, handlePlace, HANDLES, resized, turnedTo, type FrameBox, type HandleName } from '../frame'

/** Space above the first page and between pages, before zoom. */
const TOP = 24
const GAP = 16
const SIDE = 24
/** Pages this far beyond the screen stay drawn; further ones are dropped. */
const KEEP = 3

export const WORD_CLIPBOARD = 'application/x-workspace-word'

/** First page index whose bottom reaches past `y` (O(log P)). */
function firstPageAtOrAfter(tops: readonly number[], sizes: readonly [number, number][], zoom: number, y: number): number {
  let lo = 0
  let hi = sizes.length
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (tops[mid] + sizes[mid][1] * zoom <= y) lo = mid + 1
    else hi = mid
  }
  return lo
}

/** The 0-based page with the largest visible vertical slice in `[top, bottom]`. */
export function visiblePageIndex(tops: readonly number[], sizes: readonly [number, number][], zoom: number, top: number, bottom: number): number {
  if (!sizes.length) return 0
  const start = firstPageAtOrAfter(tops, sizes, zoom, top)
  let best = -1
  let bestVisible = 0
  for (let i = start; i < sizes.length; i++) {
    const pt = tops[i]
    if (pt >= bottom) break
    const pb = pt + sizes[i][1] * zoom
    const visible = Math.min(bottom, pb) - Math.max(top, pt)
    if (visible > bestVisible + 1 || (best < 0 && visible > 0)) {
      best = i
      bestVisible = visible
    }
  }
  if (best >= 0) return best
  const mid = (top + bottom) / 2
  const k = firstPageAtOrAfter(tops, sizes, zoom, mid)
  if (k === 0) return 0
  if (k >= sizes.length) return sizes.length - 1
  const prevDist = Math.max(0, mid - (tops[k - 1] + sizes[k - 1][1] * zoom))
  const curDist = Math.max(0, tops[k] - mid)
  return prevDist <= curDist ? k - 1 : k
}

/** Keep unchanged runs on either side of an edit so the browser needn't lay them out and paint them again. */
function drawPage(el: HTMLDivElement, html: string) {
  if (!el.firstChild) {
    el.innerHTML = html
    return
  }
  const template = document.createElement('template')
  template.innerHTML = html
  const next = template.content
  let first: ChildNode | null = el.firstChild
  while (first && next.firstChild?.isEqualNode(first)) {
    first = first.nextSibling
    next.firstChild.remove()
  }
  let end: ChildNode | null = null
  let last = el.lastChild
  while (first !== end && last && next.lastChild?.isEqualNode(last)) {
    end = last
    last = last.previousSibling
    next.lastChild.remove()
  }
  while (first && first !== end) {
    const old = first
    first = old.nextSibling
    old.remove()
  }
  el.insertBefore(next, end)
}

interface Props {
  engine: WordEngine
  zoom: number
  /** The scrolling element (the viewport). */
  scroller: () => HTMLElement | null
  /** What a right-click on the selected picture offers. */
  pictureItems?: () => MenuEntry[]
  /** What one on the selection or the caret's text offers, besides the clipboard. */
  textItems?: () => MenuEntry[]
}

export function Pages({ engine, zoom, scroller, pictureItems, textItems }: Props) {
  const mountRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLDivElement>(null)
  const readingRef = useRef<ReadingField>(null)
  const caretRef = useRef<HTMLDivElement>(null)
  const painted = useRef(new Map<number, string>())
  const pageContentEls = useRef(new Map<number, HTMLDivElement>())
  const [, setTick] = useState(0)
  const [overlayWin, setOverlayWin] = useState<[number, number]>([0, 16])
  const overlayWinRef = useRef<[number, number]>([0, 16])
  const composing = useRef(false)
  const scrollAfter = useRef<boolean | 'near' | 'top'>(false)
  /** The viewport's scroll position and height, read on scroll and resize (never right after a
   * DOM change, which would make the browser lay out every page at once). */
  const view = useRef({ top: 0, height: 0 })
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null)
  const focusDim = useFocus(dimming)
  // Dark pages in dark mode: the pages are drawn again in their colors when they change.
  const dark = useDarkPage()
  const shadow = usePageShadow(!!dark)

  // Misspelled words get a wavy underline; right-clicking one offers corrections.
  useEffect(() => watchSpelling(engine), [engine])
  // Where everyone else is, while the document is shared.
  const places = usePlaces(engine)

  const sizes = engine.sizes
  const { tops, height, width } = useMemo(() => {
    const t: number[] = new Array(sizes.length)
    let y = TOP
    let maxW = 0
    for (let i = 0; i < sizes.length; i++) {
      const [w, h] = sizes[i]
      t[i] = y
      y += h * zoom + GAP
      if (w > maxW) maxW = w
    }
    return { tops: t, height: y + 48, width: maxW * zoom + SIDE * 2 }
  }, [sizes, zoom])
  // Pages are centered in the mount's actual width, which can exceed its minimum width.
  // CSS keeps overlays aligned during window and panel resizing without a layout read.
  const pageX = (i: number, x: number) => `calc(50% + ${(x - sizes[i][0] / 2) * zoom}px)`

  // Draw the pages near the screen; drop far ones.
  const draw = () => {
    const mount = mountRef.current
    if (!mount) return
    const { top: scrollTop, height: viewHeight } = view.current
    const top = scrollTop
    const bottom = top + (viewHeight || 1200)
    if (viewHeight > 0 && sizes.length > 0) {
      engine.setVisiblePage(visiblePageIndex(tops, sizes, zoom, top, bottom) + 1)
    }
    const pad = (viewHeight || 1200) * 0.5
    const startIdx = firstPageAtOrAfter(tops, sizes, zoom, top - pad)
    let first = -1
    let last = -1
    for (let i = startIdx; i < sizes.length; i++) {
      const pt = tops[i]
      if (pt > bottom + pad) break
      if (first < 0) first = i
      last = i
    }
    if (first < 0) return
    const colors = dark?.key ?? ''
    const sig = `${engine.revision}:${engine.mediaVersion}:${colors}`
    let paintedNow = false
    for (let i = first; i <= last; i++) {
      const el = pageContentEls.current.get(i)
      const was = painted.current.get(i)
      if (!el || was === sig) continue
      // A page already on screen is only sent again when its drawing or its colors changed.
      const [, wasMedia, wasColors] = was?.split(':') ?? []
      const html = engine.paintHtml(i, was === undefined || !el.firstChild || wasMedia !== String(engine.mediaVersion) || wasColors !== colors)
      if (html !== null) {
        drawPage(el, html)
        paintedNow = true
      }
      painted.current.set(i, sig)
    }
    if (paintedNow) engine.progressivePainted()
    for (const [i] of painted.current) {
      if (i < first - KEEP || i > last + KEEP) {
        const el = pageContentEls.current.get(i)
        if (el) el.innerHTML = ''
        painted.current.delete(i)
      }
    }
    // The window of mounted frames and overlays moves only when the kept pages leave it, so
    // scrolling within it doesn't re-render. Clamped, or near either end it would always "move".
    const next = pageWindow(overlayWinRef.current, first, last, sizes.length, KEEP)
    if (next) {
      overlayWinRef.current = next
      setOverlayWin(next)
    }
  }

  // Follow the engine: repaint what changed, move the caret.
  useEffect(
    () =>
      engine.subscribe(() => {
        setTick((t) => t + 1)
      }),
    [engine],
  )

  useLayoutEffect(() => {
    engine.input = inputRef.current
    engine.pagePoint = pagePoint
    engine.willReveal = (where) => {
      scrollAfter.current = where
    }
    engine.toClient = (page, x, y) => {
      const r = mountRef.current!.getBoundingClientRect()
      // The engine's sizes can be newer than this render's: a progressive open completes inside
      // the command (find, go to) that then asks where its result is.
      const now = engine.sizes
      let top = tops[page]
      if (now !== sizes) {
        top = TOP
        for (let i = 0; i < page && i < now.length; i++) top += now[i][1] * zoom + GAP
      }
      const w = now[page]?.[0] ?? sizes[page]?.[0] ?? 0
      return { x: r.left + (r.width - w * zoom) / 2 + x * zoom, y: r.top + (top ?? 0) + y * zoom }
    }
  }, [engine, sizes, tops, zoom])

  useLayoutEffect(() => {
    // Pages that no longer exist drop out of the bookkeeping.
    for (const [i] of painted.current) if (i >= sizes.length) painted.current.delete(i)
    draw()
    // overlayWin: frames that just came into the window mount empty and are drawn here.
  }, [engine.revision, engine.mediaVersion, sizes, tops, zoom, overlayWin, dark])

  useLayoutEffect(() => {
    placeInput()
    if (scrollAfter.current) {
      const toTop = scrollAfter.current === 'top'
      scrollAfter.current = false
      revealCaret(toTop)
    }
  }, [engine.tick, sizes, tops, zoom])

  useCaretBlink(caretRef, inputRef, engine.tick)

  // What a screen reader reads follows the document while the field has the keyboard.
  const settling = useRef(false)
  const read = () => {
    const input = inputRef.current
    if (!input || composing.current || engine.disposed || document.activeElement !== input) return
    const reading = JSON.parse(engine.doc.reading()) as Reading | null
    if (reading) (readingRef.current ??= new ReadingField(input)).show(reading)
  }
  /** The browser puts the selection somewhere itself after the field gets the keyboard or an input method is done. */
  const readAgain = () => {
    settling.current = true
    read()
    requestAnimationFrame(() => {
      if (!composing.current && document.activeElement === inputRef.current) readingRef.current?.place()
      settling.current = false
    })
  }
  useLayoutEffect(() => () => readingRef.current?.reset(), [engine])
  useLayoutEffect(read, [engine, engine.tick, engine.revision])

  // Listeners are added once and call the latest render's functions through these refs, so
  // a keystroke doesn't tear down and re-add them (and ResizeObserver's first call doesn't
  // trigger another draw).
  const drawRef = useRef(draw)
  drawRef.current = draw
  const scrollerRef = useRef(scroller)
  scrollerRef.current = scroller

  useEffect(() => {
    const sc = scrollerRef.current()
    if (!sc) return
    let frame = 0
    const measure = () => {
      view.current = { top: sc.scrollTop, height: sc.clientHeight }
    }
    measure()
    const onScroll = () => {
      measure()
      if (!frame) {
        frame = requestAnimationFrame(() => {
          frame = 0
          drawRef.current()
        })
      }
    }
    sc.addEventListener('scroll', onScroll, { passive: true })
    const ro = new ResizeObserver(onScroll)
    ro.observe(sc)
    return () => {
      cancelAnimationFrame(frame)
      sc.removeEventListener('scroll', onScroll)
      ro.disconnect()
    }
  }, [])

  // Pages drawn at another zoom are drawn again only if their content changed; the CSS scale
  // takes care of the rest.

  /** Where a client point is on a page: the page under it, or the nearest by height. */
  const pagePoint = (clientX: number, clientY: number) => {
    const mount = mountRef.current!
    const r = mount.getBoundingClientRect()
    const my = clientY - r.top
    let lo = 0
    let hi = sizes.length - 1
    while (lo < hi) {
      const mid = (lo + hi) >> 1
      if (my >= tops[mid] + sizes[mid][1] * zoom + GAP / 2) lo = mid + 1
      else hi = mid
    }
    const page = Math.max(0, lo)
    const left = (r.width - sizes[page][0] * zoom) / 2
    return { page, x: (clientX - r.left - left) / zoom, y: (my - tops[page]) / zoom }
  }

  /** The text field sits at the caret, so an input method's window opens there. */
  const placeInput = () => {
    const box = inputRef.current?.parentElement
    if (!box) return
    const c = engine.overlay.caret
    if (!c || !sizes[c[0]]) return
    const [page, x, cy, h] = c
    box.style.left = pageX(page, x)
    box.style.top = `${(tops[page] ?? 0) + cy * zoom}px`
    box.style.height = `${h * zoom}px`
    box.style.fontSize = `${Math.max(10, h * zoom * 0.75)}px`
  }

  /** Moves the field's text so that what's being composed is at the caret, which is all of it that shows then. */
  const showComposed = (length: number) => {
    const input = inputRef.current!
    const box = input.parentElement!
    const at = readingRef.current?.composed(length)
    if (!at?.height) return
    const [from, was] = [box.getBoundingClientRect(), input.getBoundingClientRect()]
    input.style.left = `${was.left - at.left}px`
    input.style.top = `${was.top - at.top + (from.height - at.height) / 2}px`
    box.style.width = length ? `${at.width}px` : ''
  }

  /** Scrolls the caret into view. */
  const revealCaret = (toTop = false) => {
    const sc = scroller()
    const box = engine.overlay.image ?? engine.overlay.drawing
    const c = engine.overlay.caret ?? (box ? [box[0], box[1], box[2], box[4]] : null)
    if (!sc || !c) return
    const [page, , cy, h] = c
    const top = (tops[page] ?? 0) + cy * zoom
    const bottom = top + h * zoom
    const { top: scrollTop, height } = view.current
    const typewriter = useFocus.getState().typewriter
    // Only scroll when the caret is out of view: setting the scroll position lays the page out.
    if (typewriter) {
      const want = top + h * zoom / 2 - height * 0.45
      if (Math.abs(want - scrollTop) > 2) sc.scrollTop = want
      return
    }
    if (toTop || top < scrollTop + 24) sc.scrollTop = top - 48
    else if (bottom > scrollTop + height - 72) sc.scrollTop = bottom - height + 96
  }

  const run = (cmd: Record<string, unknown> & { cmd: string }, reveal = true) => {
    scrollAfter.current = reveal
    return engine.run(cmd)
  }

  // ── Pointer
  const drag = useRef<{ page: number } | null>(null)
  const resize = useRef<{ corner: string; startX: number; startY: number; w: number; h: number; ratio: number } | null>(null)
  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return
    // One in the right-click menu, or beside it to close it, gets here too, through React. It isn't
    // on the page under it, and mustn't take the focus the menu gives back.
    if (!e.currentTarget.contains(e.target as Node)) return e.preventDefault()
    const target = e.target as HTMLElement
    // ⌘-click (Ctrl-click on Windows) on a link opens it.
    const link = target.closest<HTMLElement>('.ln[data-link]')
    if (link && (isMac ? e.metaKey : e.ctrlKey)) {
      e.preventDefault()
      const href = link.dataset.link!
      if (href.startsWith('#')) {
        engine.runAndReveal({ cmd: 'goToBookmark', name: href.slice(1) }, 'top')
        engine.focus()
      } else void openExternal(href)
      return
    }
    // And so does one on a cross-reference.
    if (isMac ? e.metaKey : e.ctrlKey) {
      const { page, x, y } = pagePoint(e.clientX, e.clientY)
      const name = engine.doc.referenceAt(page, x, y)
      if (name && engine.runAndReveal({ cmd: 'goToBookmark', name }, 'top')) {
        e.preventDefault()
        engine.focus()
        return
      }
    }
    e.preventDefault()
    engine.focus()
    const handle = target.closest<HTMLElement>('.wp-handle')
    if (handle && engine.state.image) {
      const img = engine.state.image
      resize.current = { corner: handle.dataset.corner!, startX: e.clientX, startY: e.clientY, w: img.widthEmu, h: img.heightEmu, ratio: img.heightEmu / Math.max(1, img.widthEmu) }
      return
    }
    const at = pagePoint(e.clientX, e.clientY)
    const drawn = engine.overlay.drawing
    const grip = target.closest<HTMLElement>('[data-grip]')?.dataset.grip as DrawingDrag['grip'] | undefined
    if (grip && drawn) {
      setDrawing({ grip, from: drawn, startX: e.clientX, startY: e.clientY, page: drawn[0], box: boxOf(drawn), moved: false })
      return
    }
    // A drawing is clicked before the text or the header under it. Dragging moves it.
    const over = engine.doc.overDrawing(at.page, at.x, at.y)
    // What's picked in a group goes on being that. One with text is held by its edge.
    if (drawn?.[6].inside && drawn[0] === at.page && !e.shiftKey && holds(boxOf(drawn), at, 4 / zoom, over === 2)) {
      setDrawing({ grip: null, from: drawn, startX: e.clientX, startY: e.clientY, page: drawn[0], box: boxOf(drawn), moved: false, again: true })
      return
    }
    if (over && (!e.shiftKey || engine.state.textBox)) {
      const was = engine.doc.selectedDrawing()
      run({ cmd: 'click', page: at.page, x: at.x, y: at.y, extend: e.shiftKey && over === 2, count: e.detail }, false)
      const picked = engine.overlay.drawing
      const again = was !== undefined && was === engine.doc.selectedDrawing()
      if (engine.state.textBox) drag.current = { page: at.page }
      else if (picked?.[6].floating) setDrawing({ grip: null, from: picked, startX: e.clientX, startY: e.clientY, page: picked[0], box: boxOf(picked), moved: false, again })
      else if (picked && again) run({ cmd: 'pickInside', page: at.page, x: at.x, y: at.y }, false)
      return
    }
    const line = e.shiftKey ? null : edgeAt(at)
    if (line) {
      const commands = engine.loadCommands()
      commands.catch(() => {})
      if (e.detail === 2 && line.edge > 0) void commands.then(() => engine.disposed || run({ cmd: 'tableCells', set: { table: line.table, contents: true, column: line.edge - 1 } }, false), tableFailed)
      else setEdge({ ...line, startX: e.clientX, by: 0, alone: false })
      return
    }
    const area = engine.doc.headerFooterAt(at.page, at.y)
    const note = engine.doc.noteAt(at.page, at.x, at.y) ?? null
    const editingNote = engine.state.note
    if (note != null && note !== editingNote) {
      run({ cmd: 'editNote', page: at.page, x: at.x, y: at.y }, false)
      drag.current = { page: at.page }
      return
    }
    if (editingNote != null && note == null) run({ cmd: 'exitHeaderFooter' }, false)
    else if (engine.state.headerFooter && !area) run({ cmd: 'exitHeaderFooter' }, false)
    else if (!engine.state.headerFooter && area && e.detail === 2 && engine.doc.hasHeaderFooter(at.page, area)) {
      run({ cmd: 'editHeaderFooter', page: at.page, which: area }, false)
      return
    }
    run({ cmd: 'click', page: at.page, x: at.x, y: at.y, extend: e.shiftKey, count: e.detail }, false)
    const box = engine.state.control?.kind === 'checkBox' && !e.shiftKey && engine.overlay.control?.find((r) => r[0] === at.page && at.x >= r[1] && at.x <= r[1] + r[3] && at.y >= r[2] && at.y <= r[2] + r[4])
    if (box) return void engine.toggleCheckBox().catch(() => {})
    drag.current = { page: at.page }
  }
  // A line between a table's columns being dragged, to change how wide they are.
  const [edge, setEdge] = useState<EdgeDrag | null>(null)
  const edgeRef = useRef(edge)
  edgeRef.current = edge
  const edgeAt = (at: { page: number; x: number; y: number }) => {
    const hit = engine.doc.tableEdgeAt(at.page, at.x, at.y, 4 / zoom)
    return hit ? { ...(JSON.parse(hit) as TableEdge), page: at.page } : null
  }
  // A drawing being dragged, or sized by one of its handles.
  const [drawing, setDrawing] = useState<DrawingDrag | null>(null)
  const drawingRef = useRef(drawing)
  drawingRef.current = drawing
  /** Where the dragged drawing is with the pointer there: on the page under the pointer. */
  const dragged = (d: DrawingDrag, e: { clientX: number; clientY: number; shiftKey: boolean }): DrawingDrag => {
    const [dx, dy] = [(e.clientX - d.startX) / zoom, (e.clientY - d.startY) / zoom]
    if (!d.moved && Math.hypot(dx, dy) * zoom <= 3) return d
    const was = boxOf(d.from)
    if (d.grip === 'rot') {
      const p = pagePoint(e.clientX, e.clientY)
      // (The pointer can be over the page above or below.)
      const y = p.y + (tops[p.page] - tops[d.from[0]]) / zoom
      return { ...d, moved: true, box: { ...was, rot: turnedTo(was, p.x, y, e.shiftKey) } }
    }
    if (d.grip) return { ...d, moved: true, box: resized(was, d.grip, dx, dy, e.shiftKey || d.from[6].picture) }
    // In a group it stays on the group's page.
    if (d.from[6].inside) return { ...d, moved: true, box: { ...was, x: was.x + dx, y: was.y + dy } }
    const [start, now] = [pagePoint(d.startX, d.startY), pagePoint(e.clientX, e.clientY)]
    return { ...d, moved: true, page: now.page, box: { ...was, x: now.x - start.x + was.x, y: now.y - (start.y - was.y) } }
  }
  // The drawing itself goes along with its frame.
  useLayoutEffect(() => {
    if (!drawing || drawing.grip || !drawing.moved || drawing.from[6].inside) return
    const { from, page, box } = drawing
    const id = engine.doc.selectedDrawing()
    const el = id ? pageContentEls.current.get(from[0])?.querySelector<HTMLElement>(`[data-id="${id}"]`) : null
    if (!el) return
    const [x0, x1] = [from[0], page].map((p) => -sizes[p][0] / 2)
    const frame = el.closest<HTMLElement>('.docx-page')!
    frame.classList.add('moving')
    el.style.translate = `${x1 - x0 + box.x - from[1]}px ${(tops[page] - tops[from[0]]) / zoom + box.y - from[2]}px`
    return () => {
      frame.classList.remove('moving')
      el.style.translate = ''
    }
  }, [drawing, engine, sizes, tops, zoom])
  const pointer = useRef({ zoom, pagePoint, run, dragged })
  pointer.current = { zoom, pagePoint, run, dragged }
  useEffect(() => {
    let moveRaf = 0
    let pendingMove: { clientX: number; clientY: number; shiftKey: boolean } | null = null
    const flushMove = () => {
      moveRaf = 0
      const pt = pendingMove
      pendingMove = null
      if (!pt) return
      const { zoom, pagePoint, run } = pointer.current
      if (resize.current) {
        const r = resize.current
        const dx = (pt.clientX - r.startX) / zoom
        const grow = r.corner.includes('w') ? -dx : dx
        const w = Math.max(9525 * 8, r.w + grow * 9525)
        // A picture keeps its proportions as a corner is dragged.
        const el = mountRef.current?.querySelector<HTMLElement>('.wp-image-frame')
        if (el) {
          el.style.width = `${(w / 9525) * zoom}px`
          el.style.height = `${((w * r.ratio) / 9525) * zoom}px`
        }
        return
      }
      if (edgeRef.current) setEdge(moveEdge(edgeRef.current, (pt.clientX - edgeRef.current.startX) / zoom, pt.shiftKey))
      else if (drawingRef.current) setDrawing(pointer.current.dragged(drawingRef.current, pt))
      else if (!drag.current) return
      else {
        const at = pagePoint(pt.clientX, pt.clientY)
        run({ cmd: 'drag', page: at.page, x: at.x, y: at.y }, false)
      }
      // Keep the pointer's end of the selection in view while dragging past the edge.
      const sc = scrollerRef.current()
      if (sc) {
        const r = sc.getBoundingClientRect()
        if (pt.clientY > r.bottom - 20) sc.scrollTop += 16
        else if (pt.clientY < r.top + 20) sc.scrollTop -= 16
      }
    }
    const move = (e: MouseEvent) => {
      if (!resize.current && !drawingRef.current && !edgeRef.current && (!drag.current || !(e.buttons & 1))) return
      pendingMove = { clientX: e.clientX, clientY: e.clientY, shiftKey: e.shiftKey }
      if (!moveRaf) moveRaf = requestAnimationFrame(flushMove)
    }
    const up = (e: MouseEvent) => {
      // A release before the next frame still ends the selection where the pointer last was.
      if (moveRaf) {
        cancelAnimationFrame(moveRaf)
        flushMove()
      }
      pendingMove = null
      const { zoom, run } = pointer.current
      if (edgeRef.current) {
        const moved = edgeRef.current
        edgeRef.current = null
        setEdge(null)
        const set = edgeWidths(moved)
        if (Math.abs(moved.by) >= 1) void engine.loadCommands().then(() => engine.disposed || run({ cmd: 'tableCells', set }, false), tableFailed)
        return
      }
      if (drawingRef.current) {
        const { grip, page, box, moved, again, from } = pointer.current.dragged(drawingRef.current, e)
        drawingRef.current = null
        setDrawing(null)
        if (moved && grip === 'rot') run({ cmd: 'turnDrawing', rot: box.rot }, false)
        else if (moved && from[6].inside) placeInside(engine, box)
        else if (moved) run({ cmd: 'placeDrawing', page, x: box.x, y: box.y, w: box.w, h: box.h }, false)
        else if (again) {
          // Another click on a group picks what's there in it.
          const at = pointer.current.pagePoint(e.clientX, e.clientY)
          run({ cmd: 'pickInside', page: at.page, x: at.x, y: at.y }, false)
        } else paintSelection(engine)
        return
      }
      if (resize.current) {
        const r = resize.current
        resize.current = null
        const dx = (e.clientX - r.startX) / zoom
        const grow = r.corner.includes('w') ? -dx : dx
        const w = Math.max(9525 * 8, r.w + grow * 9525)
        if (Math.abs(w - r.w) > 100) run({ cmd: 'imageSize', widthEmu: Math.round(w), heightEmu: Math.round(w * r.ratio) }, false)
        else setTick((t) => t + 1)
      }
      if (drag.current) paintSelection(engine)
      drag.current = null
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
    return () => {
      if (moveRaf) cancelAnimationFrame(moveRaf)
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
    }
  }, [])

  /** Selects the picture at a point, and says what can be done with it. */
  const pictureAt = (x: number, y: number): MenuEntry[] => {
    const at = pagePoint(x, y)
    if (!pictureItems || !engine.doc.overPicture(at.page, at.x, at.y)) return []
    run({ cmd: 'click', page: at.page, x: at.x, y: at.y, extend: false, count: 1 }, false)
    return pictureItems()
  }

  /** Whether a place on screen is on what's selected. */
  const onSelection = (x: number, y: number) =>
    [...(mountRef.current?.querySelectorAll('.wp-sel') ?? [])].some((el) => {
      const r = el.getBoundingClientRect()
      return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
    })

  const copyHere = (how: 'copy' | 'cut') => {
    if (!inputRef.current) return
    copyFrom(inputRef.current, how)
    readingRef.current?.place()
  }

  const clipboardItems = (): MenuEntry[] => {
    const { hasSelection, image, drawing } = engine.state
    const disabled = !hasSelection && !image && !drawing
    return [
      { label: 'Cut', shortcut: 'Mod+X', disabled, onSelect: () => copyHere('cut') },
      { label: 'Copy', shortcut: 'Mod+C', disabled, onSelect: () => copyHere('copy') },
      {
        label: 'Paste',
        shortcut: 'Mod+V',
        onSelect: () => {
          engine.focus()
          void pasteHere((text) => !text || engine.disposed || run({ cmd: 'paste', text, json: null }))
        },
      },
    ]
  }

  // Right-click: corrections for a misspelled word, the clipboard, and what there is to do with what was clicked.
  const onContextMenu = (e: React.MouseEvent) => {
    const { clientX: x, clientY: y } = e
    e.preventDefault()
    const at = pagePoint(x, y)
    const picture = pictureAt(x, y)
    const mark = picture.length ? null : spellingAt(engine, x, y)
    // As in other apps, it picks what's there, text or a shape, unless that's selected already.
    const over = engine.doc.overDrawing(at.page, at.x, at.y)
    const drawn = engine.overlay.drawing
    const held = drawn?.[6].inside && drawn[0] === at.page && holds(boxOf(drawn), at, 4 / zoom, over === 2)
    if (!picture.length && !mark && !held && (over === 1 || !onSelection(x, y))) run({ cmd: 'click', page: at.page, x: at.x, y: at.y, extend: false, count: 1 }, false)
    // The word is selected, so the correction replaces it.
    if (mark) run({ cmd: 'select', anchor: [mark.path, mark.start], focus: [mark.path, mark.end] }, false)
    const history = historyItem(engine, x, y)
    const groups = [clipboardItems(), picture, picture.length ? [] : (textItems?.() ?? []), contentsItems(engine, at), history ? [history] : []]
    if (!mark) {
      setMenu({ x, y, items: inGroups(groups) })
      return
    }
    const revision = engine.revision
    void spellingMenu(mark.word, (word) => {
      if (engine.revision !== revision) return
      run({ cmd: 'select', anchor: [mark.path, mark.start], focus: [mark.path, mark.end] }, false)
      run({ cmd: 'insertText', text: word })
    }).then((items) => {
      if (engine.revision !== revision || !mountRef.current) return
      setMenu({ x, y, items: inGroups([items, ...groups]) })
    })
  }

  // Resting the pointer on a paragraph says who last changed it, and when.
  const lastChangeTip = useLastChangeTip(engine)

  // Links show where they go, and a hand while ⌘ (Ctrl) is held.
  const onMouseOver = (e: React.MouseEvent) => {
    const link = (e.target as HTMLElement).closest<HTMLElement>('.ln[data-link]')
    if (!link || link.title) return
    const click = keyLabel({ key: 'Click', mod: true })
    link.title = link.dataset.link!.startsWith('#') ? `${click} to go there` : `${link.dataset.link}\n${click} to open`
  }

  // Over a drawing the pointer says a click there isn't for the text.
  const hover = useRef(0)
  const onHover = (e: React.MouseEvent) => {
    if (e.buttons || hover.current) return
    const { clientX, clientY } = e
    hover.current = requestAnimationFrame(() => {
      hover.current = 0
      const mount = mountRef.current
      if (!mount || engine.disposed) return
      const at = pagePoint(clientX, clientY)
      const drawing = engine.doc.overDrawing(at.page, at.x, at.y) === 1
      mount.classList.toggle('over-drawing', drawing)
      mount.classList.toggle('over-edge', !drawing && !!edgeAt(at))
    })
  }
  useEffect(() => () => cancelAnimationFrame(hover.current), [])

  // ── Keyboard and text
  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (composing.current || e.nativeEvent.isComposing) return
    const mod = isMac ? e.metaKey : e.ctrlKey
    // As on a slide: the arrows move a selected drawing, and Escape goes back to the text it's in.
    const nudge = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key]
    if (engine.state.drawing && !mod && !e.altKey && (e.key === 'Escape' || (nudge && (engine.overlay.drawing?.[6].floating || engine.overlay.drawing?.[6].inside)))) {
      const by = e.shiftKey ? 10 : 1
      if (nudge && engine.overlay.drawing![6].inside) {
        const box = boxOf(engine.overlay.drawing!)
        placeInside(engine, { ...box, x: box.x + nudge[0] * by, y: box.y + nudge[1] * by })
      } else if (nudge) run({ cmd: 'nudgeDrawing', dx: nudge[0] * by, dy: nudge[1] * by })
      else run({ cmd: 'move', to: 'left', extend: false })
      e.preventDefault()
      e.stopPropagation()
      return
    }
    const byWord = isMac ? e.altKey : e.ctrlKey
    const extend = e.shiftKey
    const move = (to: string) => run({ cmd: 'move', to, extend })
    switch (e.key) {
      case 'ArrowLeft':
        move(isMac && e.metaKey ? 'lineStart' : byWord ? 'wordLeft' : 'left')
        break
      case 'ArrowRight':
        move(isMac && e.metaKey ? 'lineEnd' : byWord ? 'wordRight' : 'right')
        break
      case 'ArrowUp':
        move(isMac && e.metaKey ? 'docStart' : 'up')
        break
      case 'ArrowDown':
        move(isMac && e.metaKey ? 'docEnd' : 'down')
        break
      case 'Home':
        move(e.ctrlKey || e.metaKey ? 'docStart' : 'lineStart')
        break
      case 'End':
        move(e.ctrlKey || e.metaKey ? 'docEnd' : 'lineEnd')
        break
      case 'PageUp':
        move('pageUp')
        break
      case 'PageDown':
        move('pageDown')
        break
      case 'Backspace':
        if (isMac && e.metaKey) {
          if (!engine.state.hasSelection) engine.run({ cmd: 'move', to: 'lineStart', extend: true })
          run({ cmd: 'backspace', word: false })
        } else run({ cmd: 'backspace', word: byWord })
        break
      case 'Delete':
        run({ cmd: 'delete', word: byWord })
        break
      case 'Enter':
        if (mod) run({ cmd: e.shiftKey ? 'columnBreak' : 'pageBreak' })
        else run({ cmd: e.shiftKey ? 'lineBreak' : 'enter' })
        break
      case 'Tab':
        if (mod || e.altKey) return
        run({ cmd: 'tab', shift: e.shiftKey })
        break
      case 'Escape':
        if (engine.state.textBox) {
          run({ cmd: 'leaveTextBox' })
          break
        }
        if (!engine.state.headerFooter && engine.state.note == null) return
        run({ cmd: 'exitHeaderFooter' })
        break
      default: {
        if (!mod || e.altKey) return
        const k = e.key.toLowerCase()
        if (k === 'a') run({ cmd: 'selectAll' }, false)
        else if (k === 'z') run({ cmd: e.shiftKey ? 'redo' : 'undo' })
        else if (k === 'y' && !isMac) run({ cmd: 'redo' })
        else if (k === 'b' && !e.shiftKey) run({ cmd: 'toggle', what: 'bold' }, false)
        else if (k === 'i' && !e.shiftKey) run({ cmd: 'toggle', what: 'italic' }, false)
        else if (k === 'u' && !e.shiftKey) run({ cmd: 'toggle', what: 'underline' }, false)
        else return
      }
    }
    e.preventDefault()
    e.stopPropagation()
  }

  // Typed text never enters the field: the engine takes it here and the browser's insertion is
  // cancelled. React's onBeforeInput comes from textInput and keypress and has no inputType,
  // so this is a native listener (attached below).
  const onBeforeInput = (ev: InputEvent) => {
    if (readingRef.current?.changing) return
    switch (ev.inputType) {
      case 'insertText':
      case 'insertReplacementText': {
        if (composing.current || ev.isComposing) return
        const text = ev.data ?? ev.dataTransfer?.getData('text/plain') ?? ''
        ev.preventDefault()
        // The system has selected what it replaces, such as the letter that gets an accent, or a correction says it.
        // (For a typed letter that isn't to be trusted: WebKit says the end of a line for the start of the next.)
        const replaces = ev.inputType === 'insertReplacementText'
        const picked = followSelection(replaces ? ev.getTargetRanges()[0] : undefined, replaces)
        if (text) run({ cmd: 'insertText', text })
        else if (picked || (replaces && engine.state.hasSelection)) run({ cmd: 'backspace', word: false })
        break
      }
      case 'historyUndo':
        ev.preventDefault()
        run({ cmd: 'undo' })
        break
      case 'historyRedo':
        ev.preventDefault()
        run({ cmd: 'redo' })
        break
      case 'insertCompositionText':
      case 'insertFromComposition':
      case 'deleteCompositionText':
      case 'deleteByComposition':
        // At the caret, or the browser scrolls to where it puts the text.
        if (!composing.current) showComposed(0)
        break
      default:
        // Nothing else changes what's in the field. It's only a copy.
        if (!ev.isComposing) ev.preventDefault()
    }
  }
  const beforeInputRef = useRef(onBeforeInput)
  beforeInputRef.current = onBeforeInput
  useEffect(() => {
    const input = inputRef.current
    if (!input) return
    const listener = (e: InputEvent) => beforeInputRef.current(e)
    input.addEventListener('beforeinput', listener)
    return () => input.removeEventListener('beforeinput', listener)
  }, [])

  /** Takes the selection to where a screen reader, a braille display or a menu put it in the field. */
  const followSelection = (target?: StaticRange, replaces = false): boolean => {
    if (composing.current || (settling.current && !replaces) || readingRef.current?.changing || document.activeElement !== inputRef.current) return false
    const to = readingRef.current?.moved(target)
    if (to) run(to === 'all' ? { cmd: 'selectAll' } : { cmd: 'select', ...to }, to !== 'all')
    return !!to
  }
  const followRef = useRef(followSelection)
  followRef.current = followSelection
  useEffect(() => {
    const follow = () => void followRef.current()
    document.addEventListener('selectionchange', follow)
    return () => document.removeEventListener('selectionchange', follow)
  }, [])

  const onCompositionStart = () => {
    followSelection()
    composing.current = true
    composedLength.current = 0
    showComposed(0)
    inputRef.current!.parentElement!.classList.add('composing')
  }
  const composedLength = useRef(0)
  /** Puts what the browser wrote in the field in the document instead. */
  const takeTyped = (data: string | null) => {
    const { text, over, gone } = readingRef.current?.typed(data) ?? { text: data ?? inputRef.current!.textContent ?? '' }
    readingRef.current?.reset()
    const box = inputRef.current!.parentElement!
    box.classList.remove('composing')
    box.style.width = inputRef.current!.style.left = inputRef.current!.style.top = ''
    if (over) run({ cmd: 'select', ...over })
    if (text) run({ cmd: 'insertText', text })
    else if (over || gone) run({ cmd: 'backspace', word: false })
    readAgain()
  }
  const onCompositionEnd = (e: React.CompositionEvent<HTMLDivElement>) => {
    composing.current = false
    takeTyped(e.data)
  }
  const onInput = (e: React.FormEvent<HTMLDivElement>) => {
    // Anything that got into the field outside a composition was typed: take it as text. WebKitGTK
    // sends an emoji as a composition that ends without having started: onCompositionEnd takes it.
    if (readingRef.current?.changing) return
    if (composing.current) showComposed(composedLength.current)
    else if (!(e.nativeEvent as InputEvent).isComposing) takeTyped(null)
  }

  const onCopy = (e: React.ClipboardEvent, cut: boolean) => {
    if (!engine.state.hasSelection && !engine.state.image && !engine.state.drawing) return
    e.preventDefault()
    const rich = JSON.parse(engine.doc.copyRich()) as RichPara[]
    const out = engine.run<{ text: string; json: string }>({ cmd: cut ? 'cut' : 'copy' })
    e.clipboardData.setData('text/plain', out.text)
    e.clipboardData.setData(WORD_CLIPBOARD, out.json)
    putRich(e.clipboardData, rich)
  }
  const onPaste = async (e: React.ClipboardEvent) => {
    e.preventDefault()
    const text = e.clipboardData.getData('text/plain')
    if (text && pastesPlain()) return void run({ cmd: 'paste', text, json: null })
    const missing = missingPicture(e.clipboardData, WORD_CLIPBOARD)
    const files = Array.from(e.clipboardData.files).filter((f) => f.type.startsWith('image/'))
    if (files.length && !missing) {
      for (const f of files) await insertImageFile(engine, f)
      return
    }
    const json = e.clipboardData.getData(WORD_CLIPBOARD) || null
    // Text from a slide.
    const rich = (!json && e.clipboardData.getData(RICH_CLIPBOARD)) || null
    if (missing) {
      try {
        const file = await missing
        // The document may have closed while the other app sent the picture.
        if (!inputRef.current) return
        if (file) return await insertImageFile(engine, file)
      } catch (err) {
        return void pasteFailed(err)
      }
    }
    if (rich) run({ cmd: 'pasteRich', rich: JSON.parse(rich) })
    else run({ cmd: 'paste', text, json })
  }

  // Pictures dropped on the pages go in where they're dropped.
  const onDropPictures = async (read: () => Promise<File[]>, clientX: number, clientY: number) => {
    const { page, x, y } = pagePoint(clientX, clientY)
    const pictures: Awaited<ReturnType<typeof loadImage>>[] = []
    try {
      for (const file of await read()) {
        if (engine.disposed) return
        pictures.push(await loadImage(engine, file))
      }
    } catch (err) {
      return void showError(err instanceof Error ? err.message : String(err), 'Couldn’t add the picture')
    }
    if (engine.disposed) return
    // Only now that they're read, and all at once: what's selected meanwhile would be replaced.
    const note = engine.doc.overDrawing(page, x, y) ? null : (engine.doc.noteAt(page, x, y) ?? null)
    if (note !== null && note !== engine.state.note) run({ cmd: 'editNote', page, x, y }, false)
    else {
      if (engine.state.note !== null ? note === null : engine.state.headerFooter && !engine.doc.headerFooterAt(page, y)) run({ cmd: 'exitHeaderFooter' }, false)
      run({ cmd: 'click', page, x, y, extend: false, count: 1 }, false)
    }
    // A click picks the picture or shape under it, which the new picture would replace: it goes beside it.
    if (engine.state.hasSelection || engine.state.image || engine.state.drawing) {
      const { focus } = JSON.parse(engine.doc.selection()) as { focus: [number[], number] }
      run({ cmd: 'select', anchor: focus, focus }, false)
    }
    for (const pic of pictures) engine.doc.insertImage(pic.bytes, pic.type, pic.width, pic.height)
    engine.refresh()
    engine.focus()
  }
  usePictureDrops(scroller, (...drop) => void onDropPictures(...drop), true, '.docx-page')

  // ── Overlay: caret, selection, marks and the picture frame, in one layer over the pages.
  const overlay = engine.overlay
  const place = (page: number, x: number, y: number, w: number, h: number) =>
    sizes[page] ? { left: pageX(page, x), top: tops[page] + y * zoom, width: w * zoom, height: h * zoom } : { display: 'none' }
  const at4 = (b: readonly number[]) => [b[0], b[1], b[2], b[3]] as const
  const inside = (b: readonly number[], x: number, y: number, w: number, h: number) => ({ left: (x - b[0]) * zoom, top: (y - b[1]) * zoom, width: w * zoom, height: h * zoom })
  // A caret is as wide as its CSS says; in turned text it lies across, that thick.
  const caretStyle = ([page, x, y, h]: readonly [number, number, number, number], w?: number) =>
    w ? { ...place(page, x, y, w, 0), height: 2, marginLeft: 0, marginTop: -1 } : { ...place(page, x, y, 0, h), width: undefined }
  // The button that opens a list's choices, or the day of a date, at the end of its last line.
  const last = overlay.control?.at(-1)
  const picks = !!engine.state.control && !engine.state.control.locked && ['dropDown', 'comboBox', 'date'].includes(engine.state.control.kind)
  const frame = drawing ? drawing : overlay.drawing ? { page: overlay.drawing[0], box: boxOf(overlay.drawing) } : null
  // Focus mode's dimming: every page veiled but for a band across the caret's paragraph (an empty
  // paragraph has no text boxes, so the caret's line). Shown by CSS only while dimming is on.
  const c = overlay.caret
  const [winStart, winEnd] = overlayWin
  const visibleMarks = engine.marksInWindow(winStart, winEnd)
  const focusBoxes = focusDim
    ? overlay.paragraph?.length
      ? overlay.paragraph
      : c
        ? [[c[0], c[1], c[2], 1, c[3]] as const]
        : []
    : []
  const focusByPage = focusDim && focusBoxes.length ? new Map(focusBoxes.map((b) => [b[0], b])) : null
  // Everyone else's carets and selections; people whose carets are at one place share a marker.
  const { remote, peerCarets } = useMemo(() => {
    if (!places.length) return { remote: [] as { place: (typeof places)[number]; o: ReturnType<WordEngine['remoteOverlay']> }[], peerCarets: [] as ReturnType<typeof together<{ at: [number, number, number, number]; w?: number }>> }
    const rem = places.map((place) => ({ place, o: engine.remoteOverlay(place.at) }))
    const carets = together(rem.flatMap(({ place, o }) => (o.caret && sizes[o.caret[0]] ? [{ place, key: o.caret.join(), item: { at: o.caret, w: o.caretW } }] : [])))
    return { remote: rem, peerCarets: carets }
  }, [places, engine, engine.revision, sizes])

  return (
    <div className={`docx-content-mount ${usePainting(engine)}`} ref={mountRef} data-page-colors={dark ? '' : undefined} style={{ height, minWidth: width }} onMouseDown={(e) => {
        lastChangeTip.hide()
        onMouseDown(e)
      }} onMouseOver={onMouseOver} onMouseMove={(e) => {
        lastChangeTip.onMove(e)
        onHover(e)
      }} onMouseLeave={lastChangeTip.hide} onContextMenu={onContextMenu}>
      {/* A screen reader has the field below, which says what's a heading, a list or a table. */}
      <div className="docx-pages" aria-hidden>
        {/* Only the pages near the screen have frames: a 500-page document doesn't keep 500
            page boxes in the DOM. The window follows scrolling (see draw). */}
        {sizes.slice(winStart, winEnd + 1).map(([w, h], k) => {
          const i = winStart + k
          return <PageFrame key={i} index={i} width={w} height={h} top={tops[i]} zoom={zoom} shadow={shadow} els={pageContentEls.current} />
        })}
      </div>
      <div className="docx-overlay">
        {focusDim &&
          sizes.map(([w, h], i) => {
            if (i < winStart || i > winEnd) return null
            const band = focusByPage?.get(i)
            return (
              <div key={`f${i}`} className={`wp-focus ${band ? '' : 'veiled'}`} style={place(i, 0, 0, w, h)}>
                {band && <div className="wp-focus-band" style={{ top: (band[2] - 3) * zoom, height: (band[4] + 6) * zoom }} />}
              </div>
            )
          })}
        {visibleMarks.map((m, k) => {
          const style = engine.markStyles[m[5]]
          if (!style) return null
          if (style.squiggle) return <div key={`m${k}`} className="wp-mark wp-squiggle" style={place(m[0], m[1], m[2], m[3], m[4])} />
          const active = style.activeId !== undefined && style.activeId === m[6]
          return <div key={`m${k}`} className="wp-mark" style={{ ...place(m[0], m[1], m[2], m[3], m[4]), background: active ? (style.activeColor ?? style.color) : style.color }} />
        })}
        {overlay.control?.map((r, k) => <div key={`c${k}`} className="wp-control" style={place(r[0], r[1], r[2], r[3], r[4])} />)}
        {/* A selected picture shows only its frame and handles, as in a presentation. Its line's
            selection band would reach above the picture by the line's spacing. */}
        {!overlay.image &&
          !overlay.drawing &&
          !overlay.turned &&
          overlay.rects.map((r, k) => (r[0] >= winStart && r[0] <= winEnd ? <div key={k} className="wp-sel" style={place(r[0], r[1], r[2], r[3], r[4])} /> : null))}
        {/* In a box with turned text, both are turned along with it. */}
        {overlay.turned && overlay.caret && (
          <div style={{ position: 'absolute', ...place(overlay.caret[0], ...at4(overlay.turned)), rotate: `${overlay.turned[4]}deg` }}>
            {overlay.rects.map((r, k) => (
              <div key={k} className="wp-sel" style={inside(overlay.turned!, r[1], r[2], r[3], r[4])} />
            ))}
            {!engine.state.hasSelection && <div ref={caretRef} className="wp-caret" style={{ ...inside(overlay.turned, overlay.caret[1], overlay.caret[2], 0, overlay.caret[3]), width: undefined }} />}
          </div>
        )}
        {remote.map(({ place: { peer }, o }) => o.rects.map((r, k) => <PeerSelection key={`${peer.client}:${k}`} peer={peer} style={place(r[0], r[1], r[2], r[3], r[4])} />))}
        {peerCarets.map(({ peers, moves, item: { at, w } }) => (
          <PeerCaret key={peers[0].client} peers={peers} moves={moves} style={caretStyle(at, w)} />
        ))}
        {overlay.caret && !engine.state.hasSelection && !overlay.image && !overlay.drawing && !overlay.turned && (
          <div ref={caretRef} className="wp-caret" style={caretStyle(overlay.caret, overlay.caretW)} />
        )}
      </div>
      {picks && last && sizes[last[0]] && (
        <div className="wp-control-open" style={{ ...place(last[0], last[1] + last[3], last[2], 0, last[4]), width: undefined, height: undefined }} onMouseDown={(e) => (e.preventDefault(), e.stopPropagation())}>
          <IconButton
            size="sm"
            label={engine.state.control!.kind === 'date' ? 'Pick a date' : 'Choices'}
            onClick={(e) => {
              const { left, bottom } = e.currentTarget.getBoundingClientRect()
              engine.openControl?.({ x: left, y: bottom + 4 })
            }}
          >
            <ChevronDown size={14} />
          </IconButton>
        </div>
      )}
      {edge && sizes[edge.page] && <div className="wp-table-edge" style={place(edge.page, edge.x + (edge.rtl ? -edge.by : edge.by), edge.top, 0, edge.bottom - edge.top)} />}
      {overlay.image && sizes[overlay.image[0]] && (
        <div className="wp-image-frame" style={place(overlay.image[0], overlay.image[1], overlay.image[2], overlay.image[3], overlay.image[4])}>
          {['nw', 'ne', 'sw', 'se'].map((c) => (
            <div key={c} className={`wp-handle ${c}`} data-corner={c} />
          ))}
        </div>
      )}
      {overlay.editing && sizes[overlay.editing[0]] && (
        <div className="wp-drawing-frame editing" style={{ ...place(overlay.editing[0], ...at4(overlay.editing.slice(1, 5) as number[])), rotate: `${overlay.editing[5]}deg` }} />
      )}
      {frame && sizes[frame.page] && (
        <div className="wp-drawing-frame" style={{ ...place(frame.page, frame.box.x, frame.box.y, frame.box.w, frame.box.h), rotate: `${frame.box.rot}deg` }}>
          {HANDLES.map((h) => (
            <div
              key={h}
              className="wp-handle"
              data-grip={h}
              style={{ ...handlePlace(h, frame.box.w * zoom, frame.box.h * zoom), margin: '-6px 0 0 -6px', cursor: cursorFor(h, frame.box.rot) }}
            />
          ))}
          {!overlay.drawing?.[6].inside && <div className="wp-rotate" data-grip="rot" />}
        </div>
      )}
      <div className="wp-field">
        <div
          ref={inputRef}
          className="wp-input"
          data-engine-input=""
          contentEditable
          suppressContentEditableWarning
          role="textbox"
          aria-multiline
          aria-label="Document"
          tabIndex={0}
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          onFocus={readAgain}
          onKeyDown={onKeyDown}
          onInput={onInput}
          onCompositionStart={onCompositionStart}
          onCompositionUpdate={(e) => (composedLength.current = e.data.length)}
          onCompositionEnd={onCompositionEnd}
          onCopy={(e) => onCopy(e, false)}
          onCut={(e) => onCopy(e, true)}
          onPaste={(e) => void onPaste(e)}
        />
      </div>
      {lastChangeTip.tip && (
        <div className="ph-hover" role="tooltip" style={{ left: lastChangeTip.tip.x, top: lastChangeTip.tip.y }}>
          {lastChangeTip.tip.text}
        </div>
      )}
      {menu && (
        <PopoverMenu
          anchor={menu}
          items={menu.items}
          onClose={() => {
            setMenu(null)
            engine.focus()
          }}
        />
      )}
    </div>
  )
}

/** A line at the side of a table's columns (`tableEdgeAt`): on its page, the table, and how wide its columns show. */
interface TableEdge {
  table: number[]
  /** Which one, from 0 before the first column. */
  edge: number
  widths: number[]
  indent: number
  rtl: boolean
  x: number
  top: number
  bottom: number
}

/** One being dragged: how far, the way the columns run. `alone`: only the column before it changes, and the table with it. */
type EdgeDrag = TableEdge & { page: number; startX: number; by: number; alone: boolean }

/** The least a column can be, as in the engine (`LEAST` in table_cells.rs), and twips to a pixel. */
const LEAST_COLUMN = 24
const TWIPS_PER_PX = 15

function moveEdge(edge: EdgeDrag, dx: number, alone: boolean): EdgeDrag {
  const [before, after] = [edge.widths[edge.edge - 1], edge.widths[edge.edge]]
  const least = before === undefined ? -Infinity : LEAST_COLUMN - before
  const most = after === undefined || (alone && edge.edge > 0) ? Infinity : after - LEAST_COLUMN
  return { ...edge, alone, by: Math.max(Math.min(least, 0), Math.min(Math.max(most, 0), edge.rtl ? -dx : dx)) }
}

/** What to make of the table (`tableCells`) once it's let go. */
function edgeWidths({ table, edge, widths, indent, by, alone }: EdgeDrag) {
  const now = widths.map((w, i) => w + (i === edge - 1 ? by : i === edge && !(alone && edge > 0) ? -by : 0))
  return { table, widths: now.map((w) => Math.round(w * TWIPS_PER_PX)), ...(edge === 0 ? { indent: Math.round((indent + by) * TWIPS_PER_PX) } : {}) }
}

const tableFailed = () => void showError(CANT_LOAD, 'Writan couldn’t change the table')

/** A drawing's frame while it's dragged (`grip` null), sized or turned: how it was, where the pointer went down,
 * and where the frame is now. */
interface DrawingDrag {
  grip: HandleName | 'rot' | null
  from: DrawingBox
  startX: number
  startY: number
  page: number
  box: FrameBox
  moved: boolean
  /** It was selected already. */
  again?: boolean
}

/** Whether a point is in a frame, or with `edge` near its edge. */
function holds({ x, y, w, h, rot }: FrameBox, at: { x: number; y: number }, near: number, edge: boolean) {
  const [cx, cy, by] = [x + w / 2, y + h / 2, (-rot * Math.PI) / 180]
  const [dx, dy] = [at.x - cx, at.y - cy]
  const [across, down] = [Math.abs(dx * Math.cos(by) - dy * Math.sin(by)) - w / 2, Math.abs(dx * Math.sin(by) + dy * Math.cos(by)) - h / 2]
  const out = Math.max(across, down)
  return out <= near && (!edge || out >= -near)
}

/** Moves and sizes what's picked in a group. */
const placeInside = (engine: WordEngine, { x, y, w, h }: FrameBox) =>
  void engine.loadCommands().then(
    () => engine.disposed || engine.run({ cmd: 'shape', draft: { do: 'place', x, y, w, h } }),
    () => showError(CANT_LOAD, 'Writan couldn’t move the shape'),
  )

const boxOf = ([, x, y, w, h, rot]: DrawingBox): FrameBox => ({ x, y, w, h, rot })

/** The tab an editor's engine is open in. */
function tabOf(engine: WordEngine) {
  for (const [id, e] of tabEngines) if (e === engine) return id
  return null
}

/** The body paragraph at a point on screen: its Word id and text. */
function paragraphAtPoint(engine: WordEngine, x: number, y: number) {
  const at = engine.pagePoint?.(x, y)
  if (!at) return null
  const hit = JSON.parse(engine.doc.paragraphAt(at.page, at.x, at.y)) as { id: string; path: number[] } | null
  return hit
}

/** What can be done with the table of contents under the pointer. */
function contentsItems(engine: WordEngine, at: { page: number; x: number; y: number }): MenuEntry[] {
  const block = !engine.state.headerFooter && engine.state.note === null ? engine.doc.contentsAt(at.page, at.x, at.y) : undefined
  if (block === undefined) return []
  const kind = engine.doc.contentsKind(block)
  if (kind !== 'table')
    return [
      { label: `Update ${kind}`, onSelect: () => withTables(engine, () => updateContents(engine, block, false)) },
      { label: `Remove ${kind}`, onSelect: () => withTables(engine, () => removeContents(engine, block)) },
    ]
  return [
    { label: 'Update table', onSelect: () => withTables(engine, () => updateContents(engine, block, false)) },
    { label: 'Update page numbers only', onSelect: () => withTables(engine, () => updateContents(engine, block, true)) },
    { label: 'Remove table', onSelect: () => withTables(engine, () => removeContents(engine, block)) },
  ]
}

/** Runs `then` once the code for tables of contents is here. */
const withTables = (engine: WordEngine, then: () => void) =>
  void engine.loadCommands().then(
    () => engine.disposed || then(),
    () => showError(CANT_LOAD, 'Writan couldn’t change the table'),
  )

function removeContents(engine: WordEngine, block: number) {
  if (!engine.runAndReveal<boolean>({ cmd: 'removeContents', block })) void showMessage('Writan can’t remove this table on its own, so it was left as it is.', 'Remove table').then(() => engine.focus())
}

function updateContents(engine: WordEngine, block: number, pagesOnly: boolean) {
  const { tables, indexes, bibliographies } = engine.run<{ tables: number; indexes: number; bibliographies: number }>({ cmd: 'updateContents', block, pagesOnly })
  if (!tables && !indexes && !bibliographies) void showMessage('This table uses options Writan can’t follow, so it was left as it is. Update it in Word.', 'Update table').then(() => engine.focus())
}

/** "History" for the paragraph at a point, for the right-click menu. */
function historyItem(engine: WordEngine, x: number, y: number): MenuEntry | null {
  const tabId = tabOf(engine)
  const hit = tabId ? paragraphAtPoint(engine, x, y) : null
  if (!tabId || !hit) return null
  return { label: 'History', onSelect: () => showPartHistory(tabId, { kind: 'paragraph', id: hit.id, text: '' }) }
}

const REST_MS = 900

/**
 * Who last changed the paragraph under the pointer, shown once it rests there: from the file's
 * versions and, while shared, the changes others made (lib/partHistory.ts). Moving on hides it.
 */
function useLastChangeTip(engine: WordEngine) {
  const [tip, setTip] = useState<{ x: number; y: number; text: string } | null>(null)
  const timer = useRef<number | null>(null)
  const shownAt = useRef<{ x: number; y: number } | null>(null)
  const live = useRef<{ revision: number; states: Record<string, string> } | null>(null)
  const asked = useRef(0)
  const hide = () => {
    if (timer.current !== null) window.clearTimeout(timer.current)
    timer.current = null
    asked.current++
    shownAt.current = null
    setTip(null)
  }
  useEffect(() => {
    window.addEventListener('keydown', hide, true)
    window.addEventListener('wheel', hide, { passive: true })
    return () => {
      window.removeEventListener('keydown', hide, true)
      window.removeEventListener('wheel', hide)
      if (timer.current !== null) window.clearTimeout(timer.current)
    }
  }, [])
  const onMove = (e: React.MouseEvent) => {
    const { clientX: x, clientY: y, buttons } = e
    const was = shownAt.current
    if (was && Math.hypot(was.x - x, was.y - y) < 4) return
    if (was || timer.current !== null) hide()
    if (buttons) return
    timer.current = window.setTimeout(() => {
      timer.current = null
      const tabId = tabOf(engine)
      const path = tabId && useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path
      if (!path || !useSettings.getState().history || document.querySelector('.menu')) return
      const hit = paragraphAtPoint(engine, x, y)
      if (!hit) return
      if (live.current?.revision !== engine.revision) live.current = { revision: engine.revision, states: JSON.parse(engine.doc.paragraphStates()) as Record<string, string> }
      const ask = ++asked.current
      void lastChange(path, hit.id, live.current.states, () => ask === asked.current).then((change) => {
        if (!change || ask !== asked.current) return
        shownAt.current = { x, y }
        setTip({ x, y, text: describeChange(change) })
      })
    }, REST_MS)
  }
  return { tip, onMove, hide }
}

/** One page's frame. Its drawing goes in by hand (see `draw`), so it only re-renders when the
 * page moves or changes size. */
const PageFrame = memo(function PageFrame({ index, width, height, top, zoom, shadow, els }: { index: number; width: number; height: number; top: number; zoom: number; shadow: string | null; els: Map<number, HTMLDivElement> }) {
  const box = { top, width: width * zoom, height: height * zoom, left: '50%', marginLeft: -(width * zoom) / 2 }
  return (
    <>
      {/* Beside the page, which clips what's in it. */}
      {shadow && <div className="docx-page-shadow" style={{ ...box, borderImage: shadow }} />}
      <div className="docx-page" data-page-index={index} style={box}>
        <div className="docx-page-scale" style={{ width, height, transform: `scale(${zoom})` }}>
          <div
            className="docx-page-content"
            ref={(el) => {
              if (el) els.set(index, el)
              else els.delete(index)
            }}
          />
        </div>
      </div>
    </>
  )
})

/**
 * Reads a picture file and puts it in at the caret. One far wider than twice the text (a phone
 * photo) is scaled down to that, as on a slide: it still shows sharp on any screen, and it's a
 * fraction of the bytes to save, or to send to everyone in a shared document.
 */
/** Reads a picture for the page. One far bigger than the text is wide is scaled down. */
export async function loadImage(engine: WordEngine, file: File) {
  const bytes = new Uint8Array(await file.arrayBuffer())
  const type = file.type || 'image/png'
  const setup = JSON.parse(engine.doc.pageSetup()) as { pageWidthTwips: number; marginsTwips: { left: number; right: number } }
  // 15 twips to a pixel.
  const textWidth = (setup.pageWidthTwips - setup.marginsTwips.left - setup.marginsTwips.right) / 15
  return (await shrinkPicture(bytes, type, 2 * (textWidth > 0 ? textWidth : 624), Infinity)) ?? { bytes, type, width: 400, height: 300 }
}

export async function insertImageFile(engine: WordEngine, file: File) {
  const pic = await loadImage(engine, file)
  engine.doc.insertImage(pic.bytes, pic.type, pic.width, pic.height)
  engine.refresh()
}
