import { Expand, ZoomIn } from 'lucide-react'
import type { ReactNode } from 'react'
import { forwardRef, memo, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { wheelZoomFactor } from '../../../lib/pinch'
import { isMobile } from '../../../lib/platform'
import { Priority } from '../engine/client'
import type { Box, PageInfo } from '../engine/protocol'
import type { DocStore } from '../engine/store'
import type { Layout, TextExtent, ZoomMode } from './layout'
import { clampZoom, computeLayout, CSS_UNITS, fitZoom, mostVisible, pageAt, pageLeft, pagesIn, READING_MARGIN, readingZoom, stepZoom } from './layout'
import { clearTextSelection } from './layers'
import { PageRenderer } from './PageRenderer'
import './viewer.css'

export interface ViewerHandle {
  /** Scroll to a page and make it the current page; `y` is points from the page's top. */
  goTo(index: number, y?: number): void
  /** Scroll just enough to show `box` (points) on page `index`. */
  reveal(index: number, box: Box): void
  setZoom(zoom: number | ZoomMode): void
  step(dir: 1 | -1): void
  zoomBy(factor: number): void
  /** The page and spot (points) under a point on screen, if any. */
  hitTest(clientX: number, clientY: number): { index: number; x: number; y: number } | null
  /** Hold a page in place, and keep it the current page, across an edit that reshapes it. */
  hold(index: number): void
}

export interface PageSlot {
  index: number
  page: PageInfo
  /** CSS pixels per point. */
  unit: number
}

interface Props {
  store: DocStore
  pages: PageInfo[]
  /** False while the tab is in the background and its drawings have been let go. */
  awake: boolean
  className?: string
  onPageChange(index: number): void
  onZoomChange(zoom: number): void
  /** Layers drawn over each page (text, links, annotations, tools). */
  renderPage(slot: PageSlot): ReactNode
  /**
   * Remembers where the view was under this key, and goes back there when a viewer with the
   * same key mounts again (a PDF reloaded in place, like a LaTeX build opened in its own tab).
   */
  positionKey?: string
}

type Anchor = { index: number; u: number; v: number; px: number; py: number }

/** The page at the top of the view, how far down it, and the zoom, by `positionKey`. */
const positions = new Map<string, { index: number; v: number; zoom: number }>()

/** Scrolling, virtualized list of pages with pinch zoom. Only pages near the window exist in the DOM. */
export const Viewer = forwardRef<ViewerHandle, Props>(function Viewer({ store, pages, awake, className, onPageChange, onZoomChange, renderPage, positionKey }, ref) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const [viewport, setViewport] = useState({ width: 0, height: 0 })
  /**
   * A fixed zoom, or a fit mode measured against one page (the current one when it was chosen).
   * An upright phone opens at the reading zoom: the page's text, not its paper, across the screen.
   */
  const [zoomState, setZoomState] = useState<{ zoom: number; mode: ZoomMode | null; fitIndex: number }>({ zoom: 1, mode: isMobile && innerHeight > innerWidth ? 'reading' : 'auto', fitIndex: 0 })
  const [range, setRange] = useState<[number, number]>([0, -1])
  const [current, setCurrent] = useState(0)
  const fitPage = pages[Math.min(zoomState.fitIndex, pages.length - 1)]
  /** Where the fitted page's text runs across it, for the reading zoom, once its text is read. */
  const [extent, setExtent] = useState<{ key: number; text: TextExtent | null } | null>(null)
  const fitText = extent && fitPage && extent.key === fitPage.key ? extent.text : null
  const zoom = zoomState.mode && viewport.width ? fitZoom(zoomState.mode, fitPage, viewport, fitText) : zoomState.zoom
  const layout = useMemo(() => computeLayout(pages, zoom, viewport.width), [pages, zoom, viewport.width])
  const layoutRef = useRef(layout)
  layoutRef.current = layout
  /** Where to put the view after the next layout (zoom origin, or the spot at the top before an edit). */
  const pendingAnchor = useRef<Anchor | null>(null)
  const topAnchor = useRef<Anchor | null>(null)
  const listeners = useRef(new Set<() => void>())
  const currentRef = useRef(0)
  /** A page the user just edited or went to stays current until they scroll or click. */
  const held = useRef(false)
  /** A position from an earlier viewer to go back to, once there is a layout to put it in. */
  const restore = useRef(positionKey ? positions.get(positionKey) : undefined)

  useEffect(() => onZoomChange(zoom), [zoom, onZoomChange])

  // The reading zoom: the fitted page's text, read for its extent. Its left edge goes a margin
  // in from the view's, where the eye starts each line.
  const readingKey = zoomState.mode === 'reading' && fitPage ? fitPage.key : null
  useEffect(() => {
    if (readingKey === null || extent?.key === readingKey) return
    const index = Math.min(zoomState.fitIndex, pages.length - 1)
    const page = pages[index]
    let live = true
    void store.getText(index).then(
      (runs) => {
        if (!live) return
        let x0 = Infinity
        let x1 = -Infinity
        for (const r of runs) {
          if (r.vertical || !r.text.trim()) continue
          x0 = Math.min(x0, r.box.x)
          x1 = Math.max(x1, r.box.x + r.box.w)
        }
        const text = x1 > x0 ? { x0: Math.max(0, x0), x1: Math.min(page.width, x1) } : null
        if (text) {
          const el = scrollRef.current
          const l = layoutRef.current
          const top = el && l.tops.length ? topAnchor.current : null
          pendingAnchor.current = { index, u: text.x0 / page.width, v: top && top.index === index ? top.v : 0, px: READING_MARGIN, py: 0 }
        }
        setExtent({ key: page.key, text })
      },
      () => live && setExtent({ key: page.key, text: null }),
    )
    return () => {
      live = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [readingKey, store])

  // ── Track what's on screen.
  const update = useCallback(() => {
    const el = scrollRef.current
    const l = layoutRef.current
    if (!el || !l.tops.length) return
    const top = el.scrollTop
    const bottom = top + el.clientHeight
    const overscan = el.clientHeight
    const [first, last] = pagesIn(l, Math.max(0, top - overscan), bottom + overscan)
    setRange((r) => (r[0] === first && r[1] === last ? r : [first, last]))
    if (currentRef.current >= l.tops.length) held.current = false
    const now = held.current ? currentRef.current : mostVisible(l, top, bottom)
    if (now !== currentRef.current) {
      currentRef.current = now
      setCurrent(now)
      onPageChange(now)
    }
    const i = pageAt(l, top + 1)
    topAnchor.current = { index: i, u: 0.5, v: (top - l.tops[i]) / l.heights[i], px: el.clientWidth / 2, py: 0 }
    // Until the old position is back, scrolling hasn't started from it, so don't overwrite it.
    if (positionKey && !restore.current) positions.set(positionKey, { index: i, v: topAnchor.current.v, zoom: l.zoom })
    for (const fn of listeners.current) fn()
  }, [onPageChange, positionKey])

  useEffect(() => {
    const el = scrollRef.current!
    let frame = 0
    const onScroll = () => {
      frame ||= requestAnimationFrame(() => {
        frame = 0
        update()
      })
    }
    el.addEventListener('scroll', onScroll, { passive: true })
    const release = () => {
      held.current = false
    }
    // WebView2 and Chromium keep the selection when the click lands between pages.
    const onDown = (e: PointerEvent) => {
      if (e.button === 0 && !(e.target as Element).closest('.page')) clearTextSelection(el)
    }
    el.addEventListener('pointerdown', onDown)
    for (const type of ['wheel', 'pointerdown', 'keydown', 'touchstart']) el.addEventListener(type, release, { passive: true })
    const resize = new ResizeObserver(() => {
      if (!el.clientWidth) return // hidden
      pendingAnchor.current ??= topAnchor.current
      setViewport((v) => (v.width === el.clientWidth && v.height === el.clientHeight ? v : { width: el.clientWidth, height: el.clientHeight }))
    })
    resize.observe(el)
    return () => {
      cancelAnimationFrame(frame)
      el.removeEventListener('scroll', onScroll)
      el.removeEventListener('pointerdown', onDown)
      for (const type of ['wheel', 'pointerdown', 'keydown', 'touchstart']) el.removeEventListener(type, release)
      resize.disconnect()
    }
  }, [update])

  // After a layout change, put the anchored spot back where it was, then refresh what's visible.
  useLayoutEffect(() => {
    const el = scrollRef.current!
    const content = contentRef.current!
    content.style.transform = ''
    content.style.transformOrigin = ''
    let a = pendingAnchor.current
    pendingAnchor.current = null
    const back = restore.current
    if (back && layout.tops.length && viewport.width) {
      restore.current = undefined
      const i = Math.min(back.index, layout.tops.length - 1)
      const anchor = { index: i, u: 0.5, v: back.v, px: el.clientWidth / 2, py: 0 }
      if (Math.abs(back.zoom - layout.zoom) < 1e-6) a = anchor
      else {
        // The zoom comes first; the next layout puts the spot back.
        pendingAnchor.current = anchor
        setZoomState({ zoom: clampZoom(back.zoom), mode: null, fitIndex: i })
      }
    }
    if (a && layout.tops.length) {
      const i = Math.min(a.index, layout.tops.length - 1)
      el.scrollLeft = pageLeft(layout, i) + a.u * layout.widths[i] - a.px
      el.scrollTop = layout.tops[i] + a.v * layout.heights[i] - a.py
    }
    update()
  }, [layout, update])

  // A zoom that left the layout as it was (already at 800%, the same fit) has nothing to restore.
  // Runs after the effect above, so a real change has used its anchor by now.
  useLayoutEffect(() => {
    pendingAnchor.current = null
  }, [zoomState])

  // When pages change shape (rotate, delete…), keep the page at the top of the window steady.
  const prevPages = useRef(pages)
  if (prevPages.current !== pages) {
    prevPages.current = pages
    pendingAnchor.current ??= topAnchor.current
  }

  // ── Zoom
  const anchorAt = useCallback((clientX: number, clientY: number): Anchor | null => {
    const el = scrollRef.current
    const l = layoutRef.current
    if (!el || !l.tops.length) return null
    const r = el.getBoundingClientRect()
    const px = clientX - r.left
    const py = clientY - r.top
    const y = el.scrollTop + py
    const i = pageAt(l, y)
    return { index: i, u: (el.scrollLeft + px - pageLeft(l, i)) / l.widths[i], v: (y - l.tops[i]) / l.heights[i], px, py }
  }, [])

  const zoomTo = useCallback(
    (zoom: number, mode: ZoomMode | null, clientX?: number, clientY?: number) => {
      const el = scrollRef.current
      if (!el) return
      const r = el.getBoundingClientRect()
      pendingAnchor.current = anchorAt(clientX ?? r.left + r.width / 2, clientY ?? r.top + r.height / 2)
      setZoomState({ zoom: clampZoom(zoom), mode, fitIndex: currentRef.current })
    },
    [anchorAt],
  )

  // Pinch (gesture events in WebKit, ctrl+wheel in Chromium) scales the drawn pages with a CSS
  // transform while the fingers move. The real zoom, which re-lays out and redraws, happens once
  // when they stop.
  useEffect(() => {
    const el = scrollRef.current!
    const content = contentRef.current!
    let gesture: { start: number; factor: number; x: number; y: number } | null = null
    let gestureActive = false
    let wheelTimer = 0
    const begin = (clientX: number, clientY: number) => {
      const r = el.getBoundingClientRect()
      gesture = { start: layoutRef.current.zoom, factor: 1, x: clientX, y: clientY }
      content.style.transformOrigin = `${el.scrollLeft + clientX - r.left}px ${el.scrollTop + clientY - r.top}px`
    }
    const preview = (factor: number) => {
      if (!gesture) return
      gesture.factor = clampZoom(gesture.start * factor) / gesture.start
      content.style.transform = `scale(${gesture.factor})`
    }
    const commit = () => {
      if (!gesture) return
      const g = gesture
      gesture = null
      if (Math.abs(g.factor - 1) < 0.005) {
        content.style.transform = ''
        return
      }
      zoomTo(g.start * g.factor, null, g.x, g.y)
    }
    type GestureEvent = Event & { scale: number; clientX: number; clientY: number }
    const onGestureStart = (e: Event) => {
      e.preventDefault()
      // A phone's pinch is the touch events' (below); this only keeps the page itself from zooming.
      if (isMobile) return
      gestureActive = true
      const g = e as GestureEvent
      begin(g.clientX, g.clientY)
    }
    const onGestureChange = (e: Event) => {
      e.preventDefault()
      if (!isMobile) preview((e as GestureEvent).scale)
    }
    const onGestureEnd = (e: Event) => {
      e.preventDefault()
      if (isMobile) return
      gestureActive = false
      commit()
    }
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return
      e.preventDefault()
      if (gestureActive) return
      if (!gesture) begin(e.clientX, e.clientY)
      preview(gesture!.factor * wheelZoomFactor(e))
      window.clearTimeout(wheelTimer)
      wheelTimer = window.setTimeout(commit, 150)
    }
    el.addEventListener('gesturestart', onGestureStart)
    el.addEventListener('gesturechange', onGestureChange)
    el.addEventListener('gestureend', onGestureEnd)
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => {
      window.clearTimeout(wheelTimer)
      el.removeEventListener('gesturestart', onGestureStart)
      el.removeEventListener('gesturechange', onGestureChange)
      el.removeEventListener('gestureend', onGestureEnd)
      el.removeEventListener('wheel', onWheel)
    }
  }, [zoomTo])

  // A phone: two fingers zoom and move the pages together, whatever tool is on, on iOS and Android
  // alike. The spot first under the fingers stays under them: the view scrolls with them, and a
  // transform scales the pages around that spot (and moves them past where scrolling stops). The
  // real zoom is laid out once, when a finger lifts.
  useEffect(() => {
    if (!isMobile) return
    const el = scrollRef.current!
    const content = contentRef.current!
    let pinch: { zoom: number; dist: number; ox: number; oy: number; factor: number; x: number; y: number } | null = null
    const fingers = (t: TouchList) => ({ x: (t[0].clientX + t[1].clientX) / 2, y: (t[0].clientY + t[1].clientY) / 2, d: Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY) })
    const onStart = (e: TouchEvent) => {
      if (e.touches.length !== 2 || pinch) return
      const f = fingers(e.touches)
      const r = el.getBoundingClientRect()
      pinch = { zoom: layoutRef.current.zoom, dist: Math.max(f.d, 1), ox: el.scrollLeft + f.x - r.left, oy: el.scrollTop + f.y - r.top, factor: 1, x: f.x, y: f.y }
      content.style.transformOrigin = `${pinch.ox}px ${pinch.oy}px`
      content.style.willChange = 'transform'
      if (e.cancelable) e.preventDefault()
    }
    const onMove = (e: TouchEvent) => {
      if (!pinch || e.touches.length < 2) return
      if (e.cancelable) e.preventDefault()
      const f = fingers(e.touches)
      const r = el.getBoundingClientRect()
      pinch.factor = clampZoom(pinch.zoom * (f.d / pinch.dist)) / pinch.zoom
      pinch.x = f.x
      pinch.y = f.y
      const sx = pinch.ox - (f.x - r.left)
      const sy = pinch.oy - (f.y - r.top)
      el.scrollLeft = sx
      el.scrollTop = sy
      content.style.transform = `translate(${el.scrollLeft - sx}px, ${el.scrollTop - sy}px) scale(${pinch.factor})`
    }
    const onEnd = (e: TouchEvent) => {
      if (!pinch || e.touches.length >= 2) return
      const p = pinch
      pinch = null
      content.style.willChange = ''
      if (Math.abs(p.factor - 1) < 0.01) {
        content.style.transform = ''
        content.style.transformOrigin = ''
        return
      }
      const l = layoutRef.current
      const r = el.getBoundingClientRect()
      const i = pageAt(l, p.oy)
      pendingAnchor.current = { index: i, u: (p.ox - pageLeft(l, i)) / l.widths[i], v: (p.oy - l.tops[i]) / l.heights[i], px: p.x - r.left, py: p.y - r.top }
      setZoomState({ zoom: clampZoom(p.zoom * p.factor), mode: null, fitIndex: currentRef.current })
    }
    el.addEventListener('touchstart', onStart, { passive: false })
    el.addEventListener('touchmove', onMove, { passive: false })
    el.addEventListener('touchend', onEnd)
    el.addEventListener('touchcancel', onEnd)
    return () => {
      el.removeEventListener('touchstart', onStart)
      el.removeEventListener('touchmove', onMove)
      el.removeEventListener('touchend', onEnd)
      el.removeEventListener('touchcancel', onEnd)
    }
  }, [])

  /** Make a page current and hold it there until the user scrolls or clicks in the viewer. */
  const select = (index: number) => {
    held.current = true
    if (currentRef.current === index) return
    currentRef.current = index
    setCurrent(index)
    onPageChange(index)
  }

  useImperativeHandle(
    ref,
    () => ({
      goTo(index, y) {
        const el = scrollRef.current
        const l = layoutRef.current
        if (!el || !Number.isInteger(index) || index < 0 || index >= l.tops.length) return
        // The scroll alone may not change the current page: it may not move at all (the page is
        // already at the top), may stop short (near the end), or a held page would win.
        select(index)
        el.scrollTop = l.tops[index] + (y !== undefined ? y * l.unit - 8 : -8)
      },
      reveal(index, box) {
        const el = scrollRef.current
        const l = layoutRef.current
        if (!el || index >= l.tops.length) return
        select(index)
        const top = l.tops[index] + box.y * l.unit
        const bottom = top + box.h * l.unit
        if (top < el.scrollTop + 40 || bottom > el.scrollTop + el.clientHeight - 100) el.scrollTop = top - el.clientHeight / 3
        const left = pageLeft(l, index) + box.x * l.unit
        if (left < el.scrollLeft || left + box.w * l.unit > el.scrollLeft + el.clientWidth) el.scrollLeft = left - el.clientWidth / 3
      },
      setZoom(zoom) {
        if (typeof zoom === 'number') zoomTo(zoom, null)
        else {
          zoomTo(layoutRef.current.zoom, zoom)
          // Fitting a whole page also brings its top into view.
          if (zoom === 'page-fit') pendingAnchor.current = { index: currentRef.current, u: 0.5, v: 0, px: viewport.width / 2, py: 16 }
        }
      },
      step(dir) {
        zoomTo(stepZoom(layoutRef.current.zoom, dir), null)
      },
      zoomBy(factor) {
        zoomTo(layoutRef.current.zoom * factor, null)
      },
      hold(index) {
        const el = scrollRef.current
        const l = layoutRef.current
        if (!el || index >= l.tops.length) return
        held.current = true
        currentRef.current = index
        setCurrent(index)
        onPageChange(index)
        pendingAnchor.current = { index, u: 0.5, v: 0, px: el.clientWidth / 2, py: Math.max(8, l.tops[index] - el.scrollTop) }
      },
      hitTest(clientX, clientY) {
        const el = scrollRef.current
        const l = layoutRef.current
        if (!el || !l.tops.length) return null
        const r = el.getBoundingClientRect()
        const y = el.scrollTop + clientY - r.top
        const i = pageAt(l, y)
        const x = el.scrollLeft + clientX - r.left - pageLeft(l, i)
        const py = y - l.tops[i]
        if (x < 0 || py < 0 || x > l.widths[i] || py > l.heights[i]) return null
        return { index: i, x: x / l.unit, y: py / l.unit }
      },
    }),
    [zoomTo, viewport, onPageChange],
  )

  const slots: number[] = []
  if (awake && viewport.width) for (let i = range[0]; i <= range[1] && i < pages.length; i++) slots.push(i)

  // An upright phone's way between the reading zoom and the whole page's width: a button at the
  // view's top corner, there while the pages move and for a moment after, as iOS shows a page
  // number. Only where the two differ, which is a page with wide margins.
  const upright = isMobile && viewport.width > 0 && viewport.height > viewport.width
  const widthZoom = fitPage ? viewport.width / (fitPage.width * CSS_UNITS) : 1
  const differs = upright && !!fitText && readingZoom(widthZoom, viewport.width, fitText) > widthZoom * 1.04
  const reading = zoomState.mode === 'reading'
  const [chip, setChip] = useState({ top: 0, right: 0, shown: false })
  useEffect(() => {
    const el = scrollRef.current
    if (!differs || !el || (!reading && zoomState.mode !== 'page-width')) {
      setChip((c) => (c.shown ? { ...c, shown: false } : c))
      return
    }
    let timer = 0
    const show = () => {
      const r = el.getBoundingClientRect()
      setChip({ top: r.top + 10, right: innerWidth - r.right + 12, shown: true })
      window.clearTimeout(timer)
      timer = window.setTimeout(() => setChip((c) => ({ ...c, shown: false })), 2500)
    }
    show()
    el.addEventListener('scroll', show, { passive: true })
    return () => {
      window.clearTimeout(timer)
      el.removeEventListener('scroll', show)
    }
  }, [differs, reading, zoomState.mode])

  return (
    <div ref={scrollRef} className={`pdf-container ${className ?? ''}`} tabIndex={-1}>
      <div ref={contentRef} className="pdf-pages" style={{ width: layout.width, height: layout.height }}>
        {slots.map((i) => (
          <PageView
            key={pages[i].key}
            store={store}
            index={i}
            page={pages[i]}
            layout={layout}
            scrollRef={scrollRef}
            listeners={listeners.current}
            priority={pagePriority(i, current, layout, scrollRef.current)}
          >
            {renderPage({ index: i, page: pages[i], unit: layout.unit })}
          </PageView>
        ))}
      </div>
      {differs && (
        <button
          type="button"
          className="pdf-fit-chip"
          data-shown={chip.shown ? '' : undefined}
          style={{ top: chip.top, right: chip.right }}
          aria-label={reading ? 'Show the whole page' : 'Fit the text to the screen'}
          onClick={() => {
            const el = scrollRef.current
            const index = currentRef.current
            const l = layoutRef.current
            if (!el || !l.tops.length) return
            const v = Math.max(0, (el.scrollTop - l.tops[index]) / l.heights[index])
            if (reading) {
              pendingAnchor.current = { index, u: 0.5, v, px: el.clientWidth / 2, py: 0 }
              setZoomState({ zoom: layoutRef.current.zoom, mode: 'page-width', fitIndex: index })
            } else {
              pendingAnchor.current = fitText && fitPage ? { index, u: fitText.x0 / fitPage.width, v, px: READING_MARGIN, py: 0 } : null
              setZoomState({ zoom: layoutRef.current.zoom, mode: 'reading', fitIndex: zoomState.fitIndex })
            }
          }}
        >
          {reading ? <Expand size={17} /> : <ZoomIn size={17} />}
        </button>
      )}
    </div>
  )
})

function pagePriority(i: number, current: number, l: Layout, el: HTMLElement | null) {
  if (!el) return Priority.visible + Math.abs(i - current)
  const onScreen = l.tops[i] < el.scrollTop + el.clientHeight && l.tops[i] + l.heights[i] > el.scrollTop
  return (onScreen ? Priority.visible : Priority.nearby) + Math.min(9, Math.abs(i - current))
}

const PageView = memo(function PageView({
  store,
  index,
  page,
  layout,
  scrollRef,
  listeners,
  priority,
  children,
}: {
  store: DocStore
  index: number
  page: PageInfo
  layout: Layout
  scrollRef: React.RefObject<HTMLDivElement | null>
  listeners: Set<() => void>
  priority: number
  children: ReactNode
}) {
  const rev = useSyncExternalStore(
    (cb) => store.subscribeKey(page.key, cb),
    () => store.rev(page.key),
  )
  const pageRef = useRef<HTMLDivElement>(null)
  const hostRef = useRef<HTMLDivElement>(null)
  const renderer = useRef<PageRenderer | null>(null)
  const top = layout.tops[index]
  const left = pageLeft(layout, index)
  const width = layout.widths[index]
  const height = layout.heights[index]
  const geometry = useRef({ top, left })
  geometry.current = { top, left }

  // A selection that ends on this page would snap to the page list once the page is gone, and
  // swallow whatever pages are put back before it.
  useLayoutEffect(() => {
    const el = pageRef.current!
    return () => clearTextSelection(el)
  }, [])

  useEffect(() => {
    const r = new PageRenderer(hostRef.current!, pageRef.current!, store)
    renderer.current = r
    const onViewport = () => {
      const el = scrollRef.current
      if (!el) return
      const g = geometry.current
      r.setVisibleRect({ x: el.scrollLeft - g.left, y: el.scrollTop - g.top, w: el.clientWidth, h: el.clientHeight })
    }
    listeners.add(onViewport)
    onViewport()
    return () => {
      listeners.delete(onViewport)
      r.destroy()
      renderer.current = null
    }
  }, [store, scrollRef, listeners])

  useEffect(() => {
    renderer.current!.update({ page, rev, unit: layout.unit, priority })
    const el = scrollRef.current
    if (el) renderer.current!.setVisibleRect({ x: el.scrollLeft - left, y: el.scrollTop - top, w: el.clientWidth, h: el.clientHeight })
  }, [page, rev, layout.unit, priority, scrollRef, left, top])

  return (
    <div
      ref={pageRef}
      className="page"
      data-page-number={index + 1}
      style={{ top, left, width, height, ['--u' as string]: layout.unit }}
    >
      <div ref={hostRef} className="page-canvas" />
      {children}
    </div>
  )
})
