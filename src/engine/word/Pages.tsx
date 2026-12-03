// The Word page view: pages stacked in a scrolling column, drawn from the engine's display lists
// only while they're near the screen, with the caret and selection over them and a hidden text
// field taking the keyboard (and the input method's composition, which shows at the caret).

import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import type { MenuEntry } from '../../components/ui'
import { PopoverMenu } from '../../components/ui'
import { shrinkPicture } from '../../lib/pictures'
import { isMac, isMobile, openExternal, shortcut } from '../../lib/platform'
import { spellingMenu } from '../../lib/spelling'
import { dimming, useFocus } from '../../state/focus'
import { PeerCaret, PeerSelection, together } from '../../collab/cursors'
import { usePlaces } from '../../collab/session'
import { itemsHtml } from '../paint'
import type { WordEngine } from './engine'
import { spellingAt, watchSpelling } from './spelling'
import { copiedJson, rememberCopy, TextMirror, wordAround } from './phone'

/** Space above the first page and between pages, before zoom. */
const PAGE_TOP = 24
const PAGE_GAP = 16
/** Space beside the pages: on a phone, the same as the fit in react.tsx leaves, so a page is centred. */
const PAGE_SIDE = isMobile ? 6 : 24
/** Screen View (react.tsx) is one strip of text as wide as the view: its "pages" are stretches
 * of it, one right below the next. */
const SCREEN_TOP = 16
/** Pages this far beyond the screen stay drawn; further ones are dropped. */
const KEEP = 3

export const WORD_CLIPBOARD = 'application/x-workspace-word'

/** The open-licensed faces the page draws Office's fonts with (css_family in
 * crates/office-engine/src/style.rs), for the empty page's cue. */
const FACES: Record<string, string> = { calibri: 'Carlito', cambria: 'Caladea', arial: 'Liberation Sans', 'times new roman': 'Liberation Serif' }

/** The empty page's "Start typing…" in the font typing will use, so it reads as the text to come. */
function cueFont(font: string | null) {
  if (!font) return undefined
  const face = FACES[font.toLowerCase()]
  const serif = !/sans/i.test(font) && /serif|times|cambria|georgia|garamond|book/i.test(font)
  return [`"${font.replace(/"/g, '')}"`, face && `"${face}"`, serif ? 'serif' : 'sans-serif'].filter(Boolean).join(', ')
}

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

interface Props {
  engine: WordEngine
  zoom: number
  /** Screen View: the engine's pages are stretches of one strip of text the view's width. */
  screen?: boolean
  /** The scrolling element (the viewport). */
  scroller: () => HTMLElement | null
  /** A phone's edit menu over a selection: the app's commands on its second page, after ›. */
  selectionMore?: () => { label: string; run: () => void }[]
}

export function Pages({ engine, zoom, screen = false, scroller, selectionMore }: Props) {
  const TOP = screen ? SCREEN_TOP : PAGE_TOP
  const GAP = screen ? 0 : PAGE_GAP
  const SIDE = screen ? 0 : PAGE_SIDE
  const mountRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const caretRef = useRef<HTMLDivElement>(null)
  const painted = useRef(new Map<number, string>())
  const pageContentEls = useRef(new Map<number, HTMLDivElement>())
  const [, setTick] = useState(0)
  const [overlayWin, setOverlayWin] = useState<[number, number]>([0, 16])
  const overlayWinRef = useRef<[number, number]>([0, 16])
  const composing = useRef(false)
  const scrollAfter = useRef(false)
  /** The viewport's scroll position and height, read on scroll and resize (never right after a
   * DOM change, which would make the browser lay out every page at once). */
  const view = useRef({ top: 0, height: 0 })
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null)
  const focusDim = useFocus(dimming)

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
    return { tops: t, height: y + (isMobile ? 120 : 48), width: maxW * zoom + SIDE * 2 }
  }, [sizes, zoom, TOP, GAP, SIDE])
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
    const sig = `${engine.revision}:${engine.mediaVersion}`
    let paintedNow = false
    for (let i = first; i <= last; i++) {
      const el = pageContentEls.current.get(i)
      const was = painted.current.get(i)
      if (!el || was === sig) continue
      // A page already on screen is only sent again when its drawing changed.
      const p = engine.paint(i, was === undefined || !el.firstChild || was.split(':')[1] !== String(engine.mediaVersion))
      if (p) {
        el.innerHTML = itemsHtml(p.items, engine.styles, engine.media.url)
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
    const [ws, we] = overlayWinRef.current
    if (Math.max(0, first - KEEP) < ws || Math.min(sizes.length - 1, last + KEEP) > we) {
      const next: [number, number] = [Math.max(0, first - KEEP * 2), Math.min(sizes.length - 1, last + KEEP * 2)]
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
  }, [engine, sizes, tops, zoom, TOP, GAP])

  useLayoutEffect(() => {
    // Pages that no longer exist drop out of the bookkeeping.
    for (const [i] of painted.current) if (i >= sizes.length) painted.current.delete(i)
    draw()
    // overlayWin: frames that just came into the window mount empty and are drawn here.
  }, [engine.revision, engine.mediaVersion, sizes, tops, zoom, overlayWin])

  useLayoutEffect(() => {
    placeInput()
    // Not while an input method composes: changing the field would end the composition.
    if (!composing.current) mirror?.sync()
    if (caretRef.current && caretRef.current.getAnimations) {
      for (const anim of caretRef.current.getAnimations()) anim.currentTime = 0
    }
    if (scrollAfter.current) {
      scrollAfter.current = false
      revealCaret()
    }
  }, [engine.tick, sizes, tops, zoom])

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
    const input = inputRef.current
    if (!input) return
    const c = engine.overlay.caret
    if (!c || !sizes[c[0]]) return
    const [page, x, cy, h] = c
    input.style.left = pageX(page, x)
    input.style.top = `${(tops[page] ?? 0) + cy * zoom}px`
    input.style.height = `${h * zoom}px`
    input.style.fontSize = `${Math.max(10, h * zoom * 0.75)}px`
  }

  /** Pixels at the bottom of `sc` covered by mobile chrome (keyboard, bottom sheet, visible bottom pill, or home indicator). */
  const mobileBottomOcclusion = (sc: HTMLElement) => {
    if (!isMobile) return 0
    const r = sc.getBoundingClientRect()
    const vv = window.visualViewport
    const screenBottom = vv ? vv.offsetTop + vv.height : window.innerHeight
    const kb = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--m-keyboard')) || 0
    const home = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--m-home-inset')) || 0
    let foot = Math.min(r.bottom, screenBottom - (kb > 0 ? 0 : home), window.innerHeight - kb)
    for (const sel of ['.workbench > .pane.left', '.workbench > .pane.right', '.m-share-sheet']) {
      const sr = document.querySelector<HTMLElement>(sel)?.getBoundingClientRect()
      if (sr && sr.height > 0 && sr.top > r.top + r.height * 0.2 && sr.width > window.innerWidth * 0.6) {
        foot = Math.min(foot, sr.top)
      }
    }
    const pill = document.querySelector<HTMLElement>('.m-pill')
    if (pill && !pill.closest('.m-shell[data-pill-hidden]')) {
      const wrap = pill.closest<HTMLElement>('.m-pill-wrap') ?? pill
      const pr = pill.getBoundingClientRect()
      if (pr.height > 0 && parseFloat(getComputedStyle(wrap).opacity) > 0.1 && pr.top > window.innerHeight / 2) {
        foot = Math.min(foot, pr.top - 8)
      }
    }
    return Math.max(0, r.bottom - foot)
  }

  /** Scrolls the caret, selection or active element fully above the pill, any open sheet, keyboard and home indicator. */
  const revealCaret = () => {
    const sc = scroller()
    const o = engine.overlay
    let page = -1
    let minY = Infinity
    let maxY = -Infinity
    if (o.caret) {
      page = o.caret[0]
      minY = (tops[page] ?? 0) + o.caret[2] * zoom
      maxY = minY + o.caret[3] * zoom
    } else if (o.rects.length) {
      for (const [p, , ry, , rh] of o.rects) {
        const y0 = (tops[p] ?? 0) + ry * zoom
        const y1 = y0 + rh * zoom
        if (y0 < minY) {
          minY = y0
          page = p
        }
        if (y1 > maxY) maxY = y1
      }
    } else if (o.image) {
      page = o.image[0]
      minY = (tops[page] ?? 0) + o.image[2] * zoom
      maxY = minY + o.image[4] * zoom
    }
    if (!sc || page < 0 || !Number.isFinite(minY)) return
    const scrollTop = sc.scrollTop
    const height = sc.clientHeight || view.current.height
    const typewriter = useFocus.getState().typewriter
    // Only scroll when the caret is out of view: setting the scroll position lays the page out.
    if (typewriter) {
      const want = (minY + maxY) / 2 - height * 0.45
      if (Math.abs(want - scrollTop) > 2) sc.scrollTop = want
      return
    }
    const padBottom = isMobile ? Math.max(24, mobileBottomOcclusion(sc) + 20) : 72
    const safeTop = scrollTop + 24
    const safeBottom = scrollTop + height - padBottom
    if (minY < safeTop) sc.scrollTop = Math.max(0, minY - 40)
    else if (maxY > safeBottom) sc.scrollTop = Math.max(0, Math.min(maxY - height + padBottom + 16, minY - 32))
  }
  const revealCaretRef = useRef(revealCaret)
  revealCaretRef.current = revealCaret

  const run = (cmd: Record<string, unknown> & { cmd: string }, reveal = true) => {
    scrollAfter.current = reveal
    return engine.run(cmd)
  }
  const runRef = useRef(run)
  runRef.current = run
  /** On a phone, the text field holds the text around the caret for the keyboard (phone.ts). */
  const mirror = useMemo(() => (isMobile ? new TextMirror(engine, () => inputRef.current, (cmd) => runRef.current(cmd)) : null), [engine])
  /** Shift was held with the last key, for Return on a keyboard plugged into a phone or tablet. */
  const shiftKey = useRef(false)

  // ── Pointer
  const drag = useRef<{ page: number } | null>(null)
  const resize = useRef<{ corner: string; startX: number; startY: number; w: number; h: number; ratio: number } | null>(null)
  /** When a finger last lifted: the mouse events a browser makes from a tap follow it, and the
   * touch handlers below have dealt with the tap already. */
  const lastTouch = useRef(-Infinity)

  /**
   * A click or tap at a point: into a note or out of one, out of a header or footer, or on the
   * text. Answers the point on the page, or null when it opened a header or footer instead.
   */
  const pointAt = (clientX: number, clientY: number, count: number, extend: boolean) => {
    const at = pagePoint(clientX, clientY)
    const area = engine.doc.headerFooterAt(at.page, at.y)
    const note = engine.doc.noteAt(at.page, at.y) ?? null
    const editingNote = engine.state.note
    if (note != null && note !== editingNote) {
      run({ cmd: 'editNote', page: at.page, x: at.x, y: at.y }, false)
      return at
    }
    if (editingNote != null && note == null) run({ cmd: 'exitHeaderFooter' }, false)
    else if (engine.state.headerFooter && !area) run({ cmd: 'exitHeaderFooter' }, false)
    else if (!engine.state.headerFooter && area && count === 2 && engine.doc.hasHeaderFooter(at.page, area)) {
      run({ cmd: 'editHeaderFooter', page: at.page, which: area }, false)
      return null
    }
    run({ cmd: 'click', page: at.page, x: at.x, y: at.y, extend, count }, false)
    return at
  }

  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return
    const target = e.target as HTMLElement
    if (target.closest('.wp-edit-menu')) return
    // A tap's own mouse events: the touch handlers placed the caret and set the keyboard.
    if (isMobile && performance.now() - lastTouch.current < 1000) {
      e.preventDefault()
      return
    }
    // ⌘-click (Ctrl-click on Windows) on a link opens it.
    const link = target.closest<HTMLElement>('.ln[data-link]')
    if (link && (isMac ? e.metaKey : e.ctrlKey)) {
      e.preventDefault()
      const href = link.dataset.link!
      if (!href.startsWith('#')) void openExternal(href)
      return
    }
    e.preventDefault()
    inputRef.current?.focus({ preventScroll: true })
    const handle = target.closest<HTMLElement>('.wp-handle')
    if (handle && engine.state.image) {
      const img = engine.state.image
      resize.current = { corner: handle.dataset.corner!, startX: e.clientX, startY: e.clientY, w: img.widthEmu, h: img.heightEmu, ratio: img.heightEmu / Math.max(1, img.widthEmu) }
      return
    }
    const at = pointAt(e.clientX, e.clientY, e.detail, e.shiftKey)
    if (at) drag.current = { page: at.page }
  }
  const pointer = useRef({ zoom, pagePoint, run, pointAt })
  pointer.current = { zoom, pagePoint, run, pointAt }
  useEffect(() => {
    let moveRaf = 0
    let pendingMove: { clientX: number; clientY: number } | null = null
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
      if (!drag.current) return
      const at = pagePoint(pt.clientX, pt.clientY)
      run({ cmd: 'drag', page: at.page, x: at.x, y: at.y }, false)
      // Keep the pointer's end of the selection in view while dragging past the edge.
      const sc = scrollerRef.current()
      if (sc) {
        const r = sc.getBoundingClientRect()
        if (pt.clientY > r.bottom - 20) sc.scrollTop += 16
        else if (pt.clientY < r.top + 20) sc.scrollTop -= 16
      }
    }
    const move = (e: MouseEvent) => {
      if (!resize.current && (!drag.current || !(e.buttons & 1))) return
      pendingMove = { clientX: e.clientX, clientY: e.clientY }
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
      if (resize.current) {
        const r = resize.current
        resize.current = null
        const dx = (e.clientX - r.startX) / zoom
        const grow = r.corner.includes('w') ? -dx : dx
        const w = Math.max(9525 * 8, r.w + grow * 9525)
        if (Math.abs(w - r.w) > 100) run({ cmd: 'imageSize', widthEmu: Math.round(w), heightEmu: Math.round(w * r.ratio) }, false)
        else setTick((t) => t + 1)
      }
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

  // ── Touch (phones and tablets). The touch handlers take every gesture, as iOS's text views do:
  // - A tap places the caret and brings up the keyboard. A tap on a picture selects it and puts
  //   the keyboard away; a tap clear of the text (a margin, below the last line) puts it away too.
  //   A tap on the caret, or in the selection, shows the edit menu; a tap on a misspelled word
  //   selects it and offers corrections.
  // - A double tap selects a word and a triple tap a paragraph; dragging on without lifting
  //   extends the selection, from a word a character at a time.
  // - A long press puts the caret under the finger and moves it with the finger.
  // - The selection's handles move its ends, and a picture's corners resize it.
  // The selection is drawn in the same frame as the finger moves (flushSync), so it keeps up.
  const [editMenu, setEditMenu] = useState<EditMenu | null>(null)
  const editMenuRef = useRef(editMenu)
  editMenuRef.current = editMenu
  /** The edit menu's page: a selection's Cut, Copy and Paste, then › to Select All and the app's commands. */
  const [menuPage, setMenuPage] = useState<0 | 1>(0)
  useEffect(() => setMenuPage(0), [editMenu])
  const menuRef = useRef<HTMLDivElement>(null)
  /** Shows the edit menu for what's selected, the caret or the picture. */
  const showMenuRef = useRef(() => {})
  showMenuRef.current = () => {
    setEditMenu({ kind: engine.state.image ? 'picture' : engine.state.hasSelection ? 'selection' : 'caret' })
  }

  /** The part of the screen the document shows in, clear of the breadcrumb, the pill, open sheets and the
   * keyboard, in client coordinates. */
  const visibleArea = () => {
    const sc = scroller()
    const vv = window.visualViewport
    const screenBottom = vv ? vv.offsetTop + vv.height : window.innerHeight
    if (!sc) return { left: 0, top: 0, right: window.innerWidth, bottom: screenBottom }
    const r = sc.getBoundingClientRect()
    const cs = getComputedStyle(sc)
    const occluded = mobileBottomOcclusion(sc)
    return {
      left: Math.max(0, r.left + parseFloat(cs.paddingLeft)),
      top: Math.max(0, r.top + parseFloat(cs.paddingTop)),
      right: Math.min(window.innerWidth, r.right - parseFloat(cs.paddingRight)),
      bottom: Math.min(screenBottom, r.bottom - Math.max(parseFloat(cs.paddingBottom), occluded)),
    }
  }

  /**
   * Puts the edit menu over the selection (or the caret, or the picture), as iOS does: above it,
   * clear of the start handle, or below it when there's no room above, or over it when it fills
   * the screen. Always 12 px inside the visible area, so never under the breadcrumb or the pill.
   */
  const placeMenu = () => {
    const el = menuRef.current
    const mount = mountRef.current
    const o = engine.overlay
    if (!el || !mount || !engine.toClient) return
    const boxes = o.image ? [o.image] : o.rects.length ? o.rects : o.caret ? [[o.caret[0], o.caret[1], o.caret[2], 0, o.caret[3]] as const] : []
    if (!boxes.length) return void (el.style.visibility = 'hidden')
    let left = Infinity
    let right = -Infinity
    let top = Infinity
    let bottom = -Infinity
    for (const [page, x, y, w, h] of boxes) {
      const a = engine.toClient(page, x, y)
      left = Math.min(left, a.x)
      right = Math.max(right, a.x + w * zoom)
      top = Math.min(top, a.y)
      bottom = Math.max(bottom, a.y + h * zoom)
    }
    const area = visibleArea()
    const M = 12
    // Leave room for the handle and the callout's arrow between the menu and selected text.
    const gap = engine.state.hasSelection && !o.image ? 21 : 10
    const w = el.offsetWidth
    const h = el.offsetHeight
    let side: 'above' | 'below' | 'over' = 'above'
    let y = top - gap - h
    if (y < area.top + M) {
      side = 'below'
      y = bottom + gap
      // Taller than the screen: over the middle of what shows of it.
      if (y + h > area.bottom - M) {
        side = 'over'
        y = (Math.max(top, area.top) + Math.min(bottom, area.bottom)) / 2 - h / 2
      }
    }
    const clamped = Math.max(area.top + M, Math.min(y, area.bottom - M - h))
    // Pushed off the selection to stay on the screen: the pointer would point at nothing.
    if (clamped !== y) side = 'over'
    y = clamped
    const mid = (Math.max(left, area.left) + Math.min(right, area.right)) / 2
    const x = Math.max(area.left + M, Math.min(mid - w / 2, area.right - M - w))
    const r = mount.getBoundingClientRect()
    el.style.left = `${x - r.left}px`
    el.style.top = `${y - r.top}px`
    el.dataset.side = side
    // The pointer under the selection's middle, kept off the rounded corners.
    el.style.setProperty('--arrow-x', `${Math.max(16, Math.min(mid - x, w - 16))}px`)
    // Nothing of the selection on the screen: no menu to point at it.
    el.style.visibility = bottom < area.top || top > area.bottom ? 'hidden' : 'visible'
  }
  const placeMenuRef = useRef(placeMenu)
  placeMenuRef.current = placeMenu
  useLayoutEffect(() => {
    if (editMenu) placeMenu()
  })
  useEffect(() => {
    // The keyboard coming up or a bottom sheet opening changes what's visible: keep the caret/selection above it.
    if (!isMobile) return
    const vv = window.visualViewport
    const onResize = () => {
      if (editMenuRef.current) placeMenuRef.current()
      if (document.activeElement === inputRef.current) revealCaretRef.current()
    }
    vv?.addEventListener('resize', onResize)
    const shell = mountRef.current?.closest('.m-shell')
    let sheetTimer = 0
    const mo = shell
      ? new MutationObserver(() => {
          if (!shell.hasAttribute('data-sheet')) return
          window.clearTimeout(sheetTimer)
          sheetTimer = window.setTimeout(() => {
            if (document.activeElement === inputRef.current || engine.state.hasSelection) revealCaretRef.current()
          }, 120)
        })
      : null
    if (shell && mo) mo.observe(shell, { attributes: true, attributeFilter: ['data-sheet'] })
    return () => {
      vv?.removeEventListener('resize', onResize)
      window.clearTimeout(sheetTimer)
      mo?.disconnect()
    }
  }, [engine])

  useEffect(() => {
    const mount = mountRef.current
    if (!isMobile || !mount) return
    type Mode = 'pending' | 'scroll' | 'caret' | 'units' | 'handle' | 'resize'
    let t: { x: number; y: number; mode: Mode; timer: number; count: number; dx: number; dy: number; menu: EditMenu | null } | null = null
    /** The last tap: when, where, how many in a row, and the point on the page it was on. A
     * double tap selects the word the first tap was on, even if the keyboard coming up moved it. */
    let last: { time: number; x: number; y: number; count: number; at: { page: number; x: number; y: number } | null } = { time: 0, x: 0, y: 0, count: 0, at: null }
    let raf = 0
    let at = { x: 0, y: 0 }
    let resizing: { corner: string; startX: number; w: number; h: number; ratio: number } | null = null
    /** Shows the edit menu again once a scroll that hid it settles. */
    let reshow: { menu: EditMenu; tick: number; timer: number } | null = null
    const input = () => inputRef.current
    const editing = () => !!input() && document.activeElement === input()
    const keyboard = (up: boolean) => {
      const el = input()
      if (!el) return
      if (up) el.focus({ preventScroll: true })
      else if (document.activeElement === el) el.blur()
    }
    /** Runs a selection command and draws it now, in this frame. */
    const now = (cmd: Record<string, unknown> & { cmd: string }) => flushSync(() => void pointer.current.run(cmd, false))
    const resizedWidth = (clientX: number) => {
      const r = resizing!
      const dx = (clientX - r.startX) / pointer.current.zoom
      return Math.max(9525 * 8, r.w + (r.corner.includes('w') ? -dx : dx) * 9525)
    }
    const step = () => {
      raf = 0
      if (!t) return
      const { pagePoint, zoom } = pointer.current
      if (t.mode === 'resize') {
        // The frame follows the finger; the picture changes size when it lifts.
        const el = mountRef.current?.querySelector<HTMLElement>('.wp-image-frame')
        if (el && resizing) {
          const w = resizedWidth(at.x)
          el.style.width = `${(w / 9525) * zoom}px`
          el.style.height = `${((w * resizing.ratio) / 9525) * zoom}px`
        }
        return
      }
      const p = pagePoint(at.x - t.dx, at.y - t.dy)
      if (t.mode === 'caret') now({ cmd: 'click', page: p.page, x: p.x, y: p.y, extend: false, count: 1 })
      else if (t.mode === 'units') now({ cmd: 'dragUnits', page: p.page, x: p.x, y: p.y })
      else if (t.mode === 'handle') now({ cmd: 'drag', page: p.page, x: p.x, y: p.y })
      // Held near the top or bottom of what's visible, it scrolls on, and the selection with it.
      const sc = scrollerRef.current()
      if (sc) {
        const area = visibleArea()
        const speed = at.y > area.bottom - 40 ? at.y - (area.bottom - 40) : at.y < area.top + 40 ? at.y - (area.top + 40) : 0
        if (speed) {
          const before = sc.scrollTop
          sc.scrollTop += Math.max(-20, Math.min(20, speed / 2))
          if (sc.scrollTop !== before && !raf) raf = requestAnimationFrame(step)
        }
      }
    }
    const cancel = () => {
      if (t) window.clearTimeout(t.timer)
      if (raf) cancelAnimationFrame(raf)
      raf = 0
      t = null
      resizing = null
    }
    /** Starts moving one end of the selection: the other end stays where it is. */
    const grabHandle = (handle: HTMLElement, x: number, y: number) => {
      const sel = JSON.parse(engine.doc.selection()) as { anchor: [number[], number]; focus: [number[], number] }
      const before = (a: [number[], number], b: [number[], number]) => {
        for (let i = 0; i < Math.min(a[0].length, b[0].length); i++) if (a[0][i] !== b[0][i]) return a[0][i] < b[0][i]
        return a[0].length !== b[0].length ? a[0].length < b[0].length : a[1] <= b[1]
      }
      const [first, second] = before(sel.anchor, sel.focus) ? [sel.anchor, sel.focus] : [sel.focus, sel.anchor]
      const start = handle.dataset.end === 'start'
      pointer.current.run({ cmd: 'select', anchor: start ? second : first, focus: start ? first : second }, false)
      // The finger is on the handle's knob, above or below the line: aim at the line.
      const r = handle.getBoundingClientRect()
      return { dx: x - (r.left + r.width / 2), dy: y - (r.top + r.height / 2) }
    }
    /** The point is in the selected text. */
    const inSelection = (x: number, y: number) => {
      if (!engine.state.hasSelection || engine.state.image) return false
      const p = pointer.current.pagePoint(x, y)
      return engine.overlay.rects.some(([page, rx, ry, rw, rh]) => page === p.page && p.x >= rx - 4 && p.x <= rx + rw + 4 && p.y >= ry - 4 && p.y <= ry + rh + 4)
    }
    /** A single tap at a point; `menu` was showing when the finger came down (and hid). */
    const tap = (x: number, y: number, menu: EditMenu | null) => {
      const { pagePoint, run, pointAt } = pointer.current
      const wasEditing = editing()
      const p = pagePoint(x, y)
      // Clear of the text while typing: done typing.
      if (wasEditing && !engine.state.image && engine.doc.blankAt(p.page, p.x, p.y)) {
        keyboard(false)
        return
      }
      // In the selection: the menu, on or off; the selection stays.
      if (inSelection(x, y)) {
        keyboard(true)
        if (!menu) showMenuRef.current()
        return
      }
      // A misspelled word: selected, with its corrections in the menu.
      const mark = spellingAt(engine, x, y)
      if (mark && !engine.state.headerFooter && engine.state.note == null) {
        run({ cmd: 'select', anchor: [mark.path, mark.start], focus: [mark.path, mark.end] }, false)
        keyboard(true)
        const tick = engine.tick
        void spellingMenu(mark.word, (word) => {
          run({ cmd: 'select', anchor: [mark.path, mark.start], focus: [mark.path, mark.end] }, false)
          run({ cmd: 'insertText', text: word })
        }).then((items) => {
          // Moved on meanwhile.
          if (engine.tick !== tick) return
          const end = items.findIndex((i) => i.separatorBefore)
          const guesses = items.slice(0, end < 0 ? items.length : end).filter((i) => !i.disabled)
          setEditMenu(guesses.length ? { kind: 'spelling', guesses: guesses.slice(0, 3).map((g) => ({ label: g.label, run: g.onSelect })) } : { kind: 'selection' })
        })
        return
      }
      const caretBefore = !engine.state.hasSelection && !engine.state.image ? engine.doc.selection() : null
      if (!pointAt(x, y, 1, false)) return
      if (engine.state.image) {
        // A picture: selected, with its menu, and no keyboard to type over it.
        keyboard(false)
        showMenuRef.current()
        return
      }
      keyboard(true)
      requestAnimationFrame(() => revealCaretRef.current())
      // On the caret again: the menu (Select, Select All, Paste), on or off.
      if (wasEditing && !menu && caretBefore !== null && caretBefore === engine.doc.selection()) showMenuRef.current()
    }
    const onStart = (e: TouchEvent) => {
      const target = e.target as HTMLElement
      // The edit menu's buttons work as buttons.
      if (target.closest('.wp-edit-menu')) return
      if (e.touches.length !== 1) return cancel()
      const touch = e.touches[0]
      const { clientX: x, clientY: y } = touch
      const menu = editMenuRef.current
      if (reshow) window.clearTimeout(reshow.timer)
      reshow = null
      setEditMenu(null)
      const corner = target.closest<HTMLElement>('.wp-handle')
      const img = engine.state.image
      const shown = engine.overlay.image
      if (corner && img && shown) {
        e.preventDefault()
        // From the size it shows at: in Screen View a wide picture shows shrunk to the screen.
        const [w, h] = [shown[3] * 9525, shown[4] * 9525]
        resizing = { corner: corner.dataset.corner!, startX: x, w, h, ratio: h / Math.max(1, w) }
        t = { x, y, mode: 'resize', timer: 0, count: 0, dx: 0, dy: 0, menu }
        return
      }
      const time = performance.now()
      const again = time - last.time < 380 && Math.hypot(x - last.x, y - last.y) < 28
      const count = again ? Math.min(3, last.count + 1) : 1
      // A third tap on a word a double tap selected is a triple tap, not a grab of its handle.
      const handle = !again && target.closest<HTMLElement>('.wp-sel-handle')
      if (handle) {
        e.preventDefault()
        t = { x, y, mode: 'handle', timer: 0, count: 0, menu, ...grabHandle(handle, x, y) }
        return
      }
      t = { x, y, mode: 'pending', timer: 0, count, dx: 0, dy: 0, menu }
      if (count >= 2) {
        // No scrolling, no zooming and no mouse events for this one: it selects, at the place
        // the first tap was on.
        e.preventDefault()
        const p = last.at ?? pointer.current.pagePoint(x, y)
        now({ cmd: 'click', page: p.page, x: p.x, y: p.y, extend: false, count })
        t.mode = 'units'
        return
      }
      t.timer = window.setTimeout(() => {
        if (t?.mode !== 'pending') return
        t.mode = 'caret'
        at = { x: t.x, y: t.y }
        step()
      }, 450)
    }
    const onMove = (e: TouchEvent) => {
      if (!t) return
      if (e.touches.length !== 1) return cancel()
      const touch = e.touches[0]
      if (t.mode === 'pending') {
        // Moved before the long press: it's a scroll.
        if (Math.hypot(touch.clientX - t.x, touch.clientY - t.y) > 10) {
          window.clearTimeout(t.timer)
          t.mode = 'scroll'
        }
        return
      }
      if (t.mode === 'scroll') return
      e.preventDefault()
      at = { x: touch.clientX, y: touch.clientY }
      if (!raf) raf = requestAnimationFrame(step)
    }
    const onEnd = (e: TouchEvent) => {
      if (!t) return
      window.clearTimeout(t.timer)
      if (raf) {
        cancelAnimationFrame(raf)
        step()
      }
      const { mode, x, y, count, menu } = t
      const touch = e.changedTouches[0]
      lastTouch.current = performance.now()
      t = null
      // A tap counts towards a double tap.
      last =
        mode === 'pending'
          ? { time: performance.now(), x, y, count: 1, at: pointer.current.pagePoint(x, y) }
          : mode === 'units'
            ? { ...last, time: performance.now(), x, y, count }
            : { time: 0, x: 0, y: 0, count: 0, at: null }
      if (mode === 'pending') {
        // The browser's mouse events and click follow (for comments); onMouseDown ignores them.
        tap(x, y, menu)
      } else if (mode === 'resize' && resizing && touch) {
        e.preventDefault()
        const w = resizedWidth(touch.clientX)
        if (Math.abs(w - resizing.w) > 100) pointer.current.run({ cmd: 'imageSize', widthEmu: Math.round(w), heightEmu: Math.round(w * resizing.ratio) }, false)
        else setTick((n) => n + 1)
        showMenuRef.current()
      } else if (mode === 'caret' || mode === 'units' || mode === 'handle') {
        e.preventDefault()
        // Lifting the finger is when the keyboard may come up; a picture has none.
        keyboard(!engine.state.image)
        // iOS shows the menu after a selection, not after moving the caret.
        if (mode !== 'caret' || engine.state.image) showMenuRef.current()
      } else if (mode === 'scroll' && menu) {
        // Scrolling hid the menu; it comes back once the page settles.
        reshow = { menu, tick: engine.tick, timer: 0 }
        settle()
      }
      resizing = null
    }
    const settle = () => {
      if (!reshow) return
      window.clearTimeout(reshow.timer)
      reshow.timer = window.setTimeout(() => {
        if (reshow && engine.tick === reshow.tick && !t) setEditMenu(reshow.menu)
        reshow = null
      }, 180)
    }
    const onScroll = () => {
      // A finger scrolling hides the menu; a scroll it didn't make (the keyboard coming up)
      // leaves it where it is, over the selection.
      if (t?.mode === 'scroll') setEditMenu(null)
      settle()
    }
    const sc = scrollerRef.current()
    mount.addEventListener('touchstart', onStart, { passive: false })
    mount.addEventListener('touchmove', onMove, { passive: false })
    mount.addEventListener('touchend', onEnd, { passive: false })
    mount.addEventListener('touchcancel', cancel)
    sc?.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      cancel()
      if (reshow) window.clearTimeout(reshow.timer)
      mount.removeEventListener('touchstart', onStart)
      mount.removeEventListener('touchmove', onMove)
      mount.removeEventListener('touchend', onEnd)
      mount.removeEventListener('touchcancel', cancel)
      sc?.removeEventListener('scroll', onScroll)
    }
  }, [engine])

  // The edit menu's commands. Copy and Cut go through the text field's own copy (onCopy), which
  // puts the document's formatting on the clipboard too, when the keyboard is up; otherwise
  // (a picture) straight to the clipboard, without bringing the keyboard up.
  const menuCommand = async (what: MenuCommand) => {
    const typing = document.activeElement === inputRef.current
    const picture = !!engine.state.image
    setEditMenu(null)
    if (what === 'cut' || what === 'copy') {
      let done = false
      if (typing) {
        try {
          done = document.execCommand(what)
        } catch {
          done = false
        }
      }
      if (!done) {
        const out = run({ cmd: what }) as { text: string; json: string }
        rememberCopy(out.text, out.json)
        await navigator.clipboard?.writeText(out.text).catch(() => {})
      }
    } else if (what === 'delete') {
      run({ cmd: 'backspace', word: false })
    } else if (what === 'paste') {
      const text = await navigator.clipboard?.readText().catch(() => null)
      if (text != null) run({ cmd: 'paste', text, json: copiedJson(text) })
      if (!picture) inputRef.current?.focus({ preventScroll: true })
    } else if (what === 'selectAll') {
      run({ cmd: 'selectAll' }, false)
      showMenuRef.current()
    } else {
      const ctx = engine.caretContext()
      if (!ctx) return
      // The word at the caret, or the one just before it, as iOS does after a space.
      let [a, b] = wordAround(ctx.text, ctx.offset)
      if (a === b) [a, b] = wordAround(ctx.text, ctx.text.slice(0, ctx.offset).trimEnd().length)
      if (a === b) return
      run({ cmd: 'select', anchor: [ctx.path, a], focus: [ctx.path, b] }, false)
      showMenuRef.current()
    }
  }

  const onContextMenu = (e: React.MouseEvent) => {
    const mark = spellingAt(engine, e.clientX, e.clientY)
    if (!mark) return
    e.preventDefault()
    const { clientX: x, clientY: y } = e
    // The word is selected, as other apps do, so the correction replaces it.
    run({ cmd: 'select', anchor: [mark.path, mark.start], focus: [mark.path, mark.end] }, false)
    void spellingMenu(mark.word, (word) => {
      run({ cmd: 'select', anchor: [mark.path, mark.start], focus: [mark.path, mark.end] }, false)
      run({ cmd: 'insertText', text: word })
    }).then((items) => items.length && setMenu({ x, y, items }))
  }

  // Links show where they go, and a hand while ⌘ (Ctrl) is held.
  const onMouseOver = (e: React.MouseEvent) => {
    const link = (e.target as HTMLElement).closest<HTMLElement>('.ln[data-link]')
    if (link && !link.title) link.title = `${link.dataset.link}\n${shortcut('⌘Click')} to open`
  }

  // ── Keyboard and text
  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (composing.current || e.nativeEvent.isComposing) return
    if (editMenu) setEditMenu(null)
    const mod = isMac ? e.metaKey : e.ctrlKey
    shiftKey.current = e.shiftKey
    // On a phone, Return and backspace come through the text field (onBeforeInput, onInput), in
    // step with the keyboard's corrections.
    if (mirror && (e.key === 'Enter' || e.key === 'Backspace') && !mod && !e.altKey) return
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
        if (mod) run({ cmd: 'pageBreak' })
        else run({ cmd: e.shiftKey ? 'lineBreak' : 'enter' })
        break
      case 'Tab':
        if (mod || e.altKey) return
        run({ cmd: 'tab', shift: e.shiftKey })
        break
      case 'Escape':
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

  const onBeforeInput = (e: React.FormEvent<HTMLTextAreaElement>) => {
    const ev = e.nativeEvent as InputEvent
    if (mirror) {
      if (editMenu) setEditMenu(null)
      switch (ev.inputType) {
        case 'insertParagraph':
        case 'insertLineBreak':
          e.preventDefault()
          run({ cmd: ev.inputType === 'insertLineBreak' && shiftKey.current ? 'lineBreak' : 'enter' })
          shiftKey.current = false
          return
        case 'deleteContentBackward':
        case 'deleteWordBackward':
        case 'deleteSoftLineBackward':
        case 'deleteHardLineBackward':
          // Nothing of the field's before its caret (the document's start, or a picture
          // selected): the document's backspace, which also takes a first bullet off.
          if (mirror.atStart()) {
            e.preventDefault()
            run({ cmd: 'backspace', word: false })
          }
          return
        case 'historyUndo':
        case 'historyRedo':
          break
        default:
          // Typing, corrections and suggestions change the field; onInput takes them from there.
          return
      }
    }
    switch (ev.inputType) {
      case 'insertText':
      case 'insertReplacementText': {
        if (composing.current) return
        const text = ev.data ?? ev.dataTransfer?.getData('text/plain') ?? ''
        e.preventDefault()
        if (text) run({ cmd: 'insertText', text })
        break
      }
      case 'historyUndo':
        e.preventDefault()
        run({ cmd: 'undo' })
        break
      case 'historyRedo':
        e.preventDefault()
        run({ cmd: 'redo' })
        break
      case 'insertParagraph':
      case 'insertLineBreak':
        e.preventDefault()
        break
    }
  }

  const onCompositionStart = () => {
    composing.current = true
    // On a phone the composition goes into the document as it's typed (onInput).
    if (!mirror) inputRef.current?.classList.add('composing')
  }
  const onCompositionEnd = (e: React.CompositionEvent<HTMLTextAreaElement>) => {
    composing.current = false
    if (mirror) {
      mirror.apply(false)
      return
    }
    const input = inputRef.current!
    input.classList.remove('composing')
    const text = e.data || input.value
    input.value = ''
    if (text) run({ cmd: 'insertText', text })
  }
  const onInput = () => {
    if (mirror) {
      mirror.apply(composing.current)
      return
    }
    // Anything that got into the field outside a composition was typed: take it as text.
    const input = inputRef.current!
    if (composing.current || !input.value) return
    const text = input.value
    input.value = ''
    run({ cmd: 'insertText', text })
  }

  const onCopy = (e: React.ClipboardEvent, cut: boolean) => {
    if (!engine.state.hasSelection && !engine.state.image) return
    e.preventDefault()
    const out = engine.run<{ text: string; json: string }>({ cmd: cut ? 'cut' : 'copy' })
    if (isMobile) rememberCopy(out.text, out.json)
    e.clipboardData.setData('text/plain', out.text)
    e.clipboardData.setData(WORD_CLIPBOARD, out.json)
  }
  const onPaste = async (e: React.ClipboardEvent) => {
    e.preventDefault()
    const files = Array.from(e.clipboardData.files).filter((f) => f.type.startsWith('image/'))
    if (files.length) {
      for (const f of files) await insertImageFile(engine, f)
      return
    }
    const json = e.clipboardData.getData(WORD_CLIPBOARD) || null
    run({ cmd: 'paste', text: e.clipboardData.getData('text/plain'), json })
  }

  // ── Overlay: caret, selection, marks and the picture frame, in one layer over the pages.
  const overlay = engine.overlay
  const place = (page: number, x: number, y: number, w: number, h: number) =>
    sizes[page] ? { left: pageX(page, x), top: tops[page] + y * zoom, width: w * zoom, height: h * zoom } : { display: 'none' }
  // Focus mode's dimming: every page veiled but for a band across the caret's paragraph (an empty
  // paragraph has no text boxes, so the caret's line). Shown by CSS only while dimming is on.
  const c = overlay.caret
  const [winStart, winEnd] = overlayWin
  const focusBoxes = focusDim
    ? overlay.paragraph?.length
      ? overlay.paragraph
      : c
        ? [[c[0], c[1], c[2], 1, c[3]] as const]
        : []
    : []
  const focusByPage = focusDim && focusBoxes.length ? new Map(focusBoxes.map((b) => [b[0], b])) : null
  // Everyone else's carets and selections; people whose carets are at one place share a marker.
  const remote = places.map((place) => ({ place, o: engine.remoteOverlay(place.at) }))
  const peerCarets = together(remote.flatMap(({ place, o }) => (o.caret && sizes[o.caret[0]] ? [{ place, key: o.caret.join(), item: o.caret }] : [])))
  const emptyDoc = useMemo(() => {
    if (!isMobile || sizes.length !== 1) return false
    if (engine.doc.wordCount() > 0) return false
    const ctx = engine.caretContext()
    return !!ctx && ctx.text.length === 0 && ctx.prev === null
  }, [engine, sizes.length, engine.revision])
  const showEmptyCue = emptyDoc && !!overlay.caret && !engine.state.hasSelection && !overlay.image && !engine.state.table

  return (
    <div
      className={`docx-content-mount${screen ? ' screen-view' : ''}`}
      data-empty={showEmptyCue ? '' : undefined}
      ref={mountRef}
      style={{ height, minWidth: width }}
      onMouseDown={onMouseDown}
      onMouseOver={onMouseOver}
      onContextMenu={onContextMenu}
    >
      <div className="docx-pages">
        {/* Only the pages near the screen have frames: a 500-page document doesn't keep 500
            page boxes in the DOM. The window follows scrolling (see draw). */}
        {sizes.slice(winStart, winEnd + 1).map(([w, h], k) => {
          const i = winStart + k
          return <PageFrame key={i} index={i} width={w} height={h} top={tops[i]} zoom={zoom} els={pageContentEls.current} />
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
        {overlay.marks?.map((m, k) => {
          if (m[0] < winStart || m[0] > winEnd) return null
          const style = engine.markStyles[m[5]]
          if (!style) return null
          if (style.squiggle) return <div key={`m${k}`} className="wp-mark wp-squiggle" style={place(m[0], m[1], m[2], m[3], m[4])} />
          const active = style.activeId !== undefined && style.activeId === m[6]
          return <div key={`m${k}`} className="wp-mark" style={{ ...place(m[0], m[1], m[2], m[3], m[4]), background: active ? (style.activeColor ?? style.color) : style.color }} />
        })}
        {/* A selected picture shows only its frame and handles, as in a presentation. Its line's
            selection band would reach above the picture by the line's spacing. */}
        {!overlay.image &&
          overlay.rects.map((r, k) => (r[0] >= winStart && r[0] <= winEnd ? <div key={k} className="wp-sel" style={place(r[0], r[1], r[2], r[3], r[4])} /> : null))}
        {remote.map(({ place: { peer }, o }) => o.rects.map((r, k) => <PeerSelection key={`${peer.client}:${k}`} peer={peer} style={place(r[0], r[1], r[2], r[3], r[4])} />))}
        {peerCarets.map(({ peers, moves, item: pc }) => (
          <PeerCaret key={peers[0].client} peers={peers} moves={moves} style={{ ...place(pc[0], pc[1], pc[2], 0, pc[3]), width: undefined }} />
        ))}
        {overlay.caret && !engine.state.hasSelection && !overlay.image && (
          <div ref={caretRef} className="wp-caret" style={{ ...place(overlay.caret[0], overlay.caret[1], overlay.caret[2], 0, overlay.caret[3]), width: undefined }} />
        )}
        {showEmptyCue && overlay.caret && (
          <div
            className="wp-empty-placeholder"
            aria-hidden="true"
            style={{
              left: pageX(overlay.caret[0], overlay.caret[1] + 5),
              top: tops[overlay.caret[0]] + overlay.caret[2] * zoom,
              lineHeight: `${overlay.caret[3] * zoom}px`,
              fontSize: `${Math.max(15, Math.min(18, overlay.caret[3] * zoom * 0.78))}px`,
              fontFamily: cueFont(engine.state.font),
            }}
          >
            Start typing…
          </div>
        )}
      </div>
      {overlay.image && sizes[overlay.image[0]] && (
        <div className="wp-image-frame" style={place(overlay.image[0], overlay.image[1], overlay.image[2], overlay.image[3], overlay.image[4])}>
          {['nw', 'ne', 'sw', 'se'].map((c) => (
            <div key={c} className={`wp-handle ${c}`} data-corner={c} />
          ))}
        </div>
      )}
      {/* A phone's selection handles, at the selection's ends (see the touch effect). */}
      {isMobile &&
        engine.state.hasSelection &&
        !overlay.image &&
        selEnds(overlay.rects).map(([which, r]) =>
          sizes[r[0]] ? (
            <div
              key={which}
              className={`wp-sel-handle ${which}`}
              data-end={which}
              style={{ left: pageX(r[0], which === 'start' ? r[1] : r[1] + r[3]), top: tops[r[0]] + r[2] * zoom, height: r[4] * zoom }}
            />
          ) : null,
        )}
      {editMenu && (
        // Placed by placeMenu once it's measured; hidden until then.
        <div ref={menuRef} className="wp-edit-menu" role="menu" style={{ visibility: 'hidden' }} onMouseDown={(e) => e.preventDefault()}>
          <div className="wp-edit-menu-items">
            {editMenu.kind === 'spelling'
              ? editMenu.guesses.map((g) => (
                  <button
                    key={g.label}
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setEditMenu(null)
                      g.run()
                    }}
                  >
                    {g.label}
                  </button>
                ))
              : editMenu.kind === 'selection' && selectionMore && menuPage === 1
                ? [
                    <button key="back" type="button" role="menuitem" className="wp-edit-more" aria-label="Back" onClick={() => setMenuPage(0)}>
                      <ChevronLeft size={16} aria-hidden="true" />
                    </button>,
                    <button key="selectAll" type="button" role="menuitem" onClick={() => void menuCommand('selectAll')}>
                      Select All
                    </button>,
                    ...selectionMore().map((item) => (
                      <button
                        key={item.label}
                        type="button"
                        role="menuitem"
                        onClick={() => {
                          setEditMenu(null)
                          item.run()
                        }}
                      >
                        {item.label}
                      </button>
                    )),
                  ]
                : [
                    ...MENUS[editMenu.kind].map(([what, label]) => (
                      <button key={what} type="button" role="menuitem" onClick={() => void menuCommand(what)}>
                        {label}
                      </button>
                    )),
                    ...(editMenu.kind === 'selection' && selectionMore
                      ? [
                          <button key="more" type="button" role="menuitem" className="wp-edit-more" aria-label="More" onClick={() => setMenuPage(1)}>
                            <ChevronRight size={16} aria-hidden="true" />
                          </button>,
                        ]
                      : []),
                  ]}
          </div>
        </div>
      )}
      <textarea
        ref={inputRef}
        className="wp-input"
        data-engine-input=""
        aria-label="Document"
        // A phone's keyboard corrects, suggests and capitalises from the text the field holds
        // (phone.ts); the desktop has its own spelling (spelling.ts).
        autoCapitalize={mirror ? 'sentences' : 'off'}
        autoComplete="off"
        autoCorrect={mirror ? 'on' : 'off'}
        spellCheck={!!mirror}
        onFocus={() => mirror?.sync()}
        onKeyDown={onKeyDown}
        onBeforeInput={onBeforeInput}
        onInput={onInput}
        onCompositionStart={onCompositionStart}
        onCompositionEnd={onCompositionEnd}
        onCopy={(e) => onCopy(e, false)}
        onCut={(e) => onCopy(e, true)}
        onPaste={(e) => void onPaste(e)}
      />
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

/** What the phone's edit menu offers: for a selection, the caret, a picture, or a misspelled
 * word's corrections. */
type EditMenu = { kind: 'selection' | 'caret' | 'picture' } | { kind: 'spelling'; guesses: { label: string; run: () => void }[] }

type MenuCommand = 'cut' | 'copy' | 'paste' | 'delete' | 'select' | 'selectAll'

const MENUS: Record<'selection' | 'caret' | 'picture', [MenuCommand, string][]> = {
  selection: [
    ['cut', 'Cut'],
    ['copy', 'Copy'],
    ['paste', 'Paste'],
  ],
  caret: [
    ['select', 'Select'],
    ['selectAll', 'Select All'],
    ['paste', 'Paste'],
  ],
  picture: [
    ['cut', 'Cut'],
    ['copy', 'Copy'],
    ['delete', 'Delete'],
  ],
}

/** The selection's first and last boxes, (page, x, y, width, height): where its handles go. */
function selEnds(rects: [number, number, number, number, number][]): ['start' | 'end', [number, number, number, number, number]][] {
  if (!rects.length) return []
  const top = (r: (typeof rects)[number]) => r[0] * 1e7 + r[2] * 1e3 + r[1] / 1e3
  const bottom = (r: (typeof rects)[number]) => r[0] * 1e7 + (r[2] + r[4]) * 1e3 + (r[1] + r[3]) / 1e3
  let first = rects[0]
  let last = rects[0]
  for (const r of rects) {
    if (top(r) < top(first)) first = r
    if (bottom(r) > bottom(last)) last = r
  }
  return [
    ['start', first],
    ['end', last],
  ]
}

/** One page's frame. Its drawing goes in by hand (see `draw`), so it only re-renders when the
 * page moves or changes size. */
const PageFrame = memo(function PageFrame({ index, width, height, top, zoom, els }: { index: number; width: number; height: number; top: number; zoom: number; els: Map<number, HTMLDivElement> }) {
  return (
    <div
      className="docx-page"
      data-page-index={index}
      style={{ top, width: width * zoom, height: height * zoom, left: '50%', marginLeft: -(width * zoom) / 2 }}
    >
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
  )
})

/**
 * Reads a picture file and puts it in at the caret. One far wider than twice the text (a phone
 * photo) is scaled down to that, as on a slide: it still shows sharp on any screen, and it's a
 * fraction of the bytes to save, or to send to everyone in a shared document.
 */
export async function insertImageFile(engine: WordEngine, file: File) {
  const bytes = new Uint8Array(await file.arrayBuffer())
  const type = file.type || 'image/png'
  const setup = JSON.parse(engine.doc.pageSetup()) as { pageWidthTwips: number; marginsTwips: { left: number; right: number } }
  // 15 twips to a pixel.
  const textWidth = (setup.pageWidthTwips - setup.marginsTwips.left - setup.marginsTwips.right) / 15
  const pic = (await shrinkPicture(bytes, type, 2 * (textWidth > 0 ? textWidth : 624), Infinity)) ?? { bytes, type, width: 400, height: 300 }
  engine.doc.insertImage(pic.bytes, pic.type, pic.width, pic.height)
  engine.refresh()
}
