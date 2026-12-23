import { Sparkles } from 'lucide-react'
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { PeerDots } from '../../collab/cursors'
import { usePlaces } from '../../collab/state'
import { panelWidth } from '../../components/Workbench'
import { isMac } from '../../lib/platform'
import { transitionLabel } from './transitions'
import { webKit } from '../../engine/host'
import type { SlideInfo, SlidesEngine } from '../../engine/slides/engine'
import { SlideImage } from '../../engine/slides/SlideImage'

/** How a click picks slides: on its own, added to or taken from the picked ones, or a run from the last pick. */
export type PickMode = 'only' | 'toggle' | 'range'

// Keep in sync with `.slide-list` / `.slide-item` spacing in pptx.css.
const LIST_PAD_TOP = 4
const LIST_PAD_BOTTOM = 4
const ITEM_PAD_Y = 8
const ITEM_GAP = 2
const OVERSCAN = 4

const thumbnailWidth = (listWidth: number) => Math.max(80, Math.floor(listWidth - 26))

/**
 * Left sidebar: virtualized slide strip, click to go, drag to reorder, right-click for more.
 * ⌘-click (Ctrl on Windows) and shift-click pick several; Delete removes the picked slides.
 */
export const SlideStrip = memo(function SlideStrip({
  engine,
  slides,
  activeIndex,
  selected,
  onSelect,
  onMove,
  onMenu,
  onDelete,
}: {
  engine: SlidesEngine
  slides: readonly SlideInfo[]
  activeIndex: number
  selected: readonly number[]
  onSelect: (index: number, mode: PickMode) => void
  onMove: (from: number, to: number) => void
  onMenu: (index: number, x: number, y: number) => void
  onDelete: () => void
}) {
  const listRef = useRef<HTMLDivElement>(null)
  const dragCleanupRef = useRef<(() => void) | null>(null)
  const [drag, setDrag] = useState<{ from: number; target: number } | null>(null)
  // Start at the saved panel width minus the pane (8px) and section (2 x 6px) padding.
  // Measuring below still accounts for scrollbars and later resizes.
  const [thumbWidth, setThumbWidth] = useState(() => thumbnailWidth(panelWidth('left') - 20))
  const [measured, setMeasured] = useState(false)
  const [view, setView] = useState({ top: 0, height: 900 })
  // Who's on which slide, while the presentation is shared.
  const places = usePlaces(engine)
  const peersBySlide = useMemo(() => {
    if (!places.length) return null
    const map = new Map<string, (typeof places)[number]['peer'][]>()
    for (const p of places) {
      const id = (p.at as { slide?: string } | null)?.slide
      if (!id) continue
      const list = map.get(id)
      if (list) list.push(p.peer)
      else map.set(id, [p.peer])
    }
    return map
  }, [places])
  const selectedSet = useMemo(() => new Set(selected), [selected])

  const thumbHeight = (engine.height * thumbWidth) / engine.width
  const itemHeight = thumbHeight + ITEM_PAD_Y
  const stride = itemHeight + ITEM_GAP

  // Thumbnails fill the sidebar, which the user can resize.
  useLayoutEffect(() => {
    const list = listRef.current!
    const syncWidth = () => {
      if (list.clientWidth === 0) return
      setThumbWidth(thumbnailWidth(list.clientWidth))
      setMeasured(true)
    }
    syncWidth()
    const observer = new ResizeObserver(syncWidth)
    observer.observe(list)
    return () => observer.disconnect()
  }, [])

  // Track the visible window inside `.sidebar-scroll` so only nearby thumbnails mount in DOM.
  useEffect(() => {
    const list = listRef.current
    const scroller = list?.closest<HTMLElement>('.sidebar-scroll')
    if (!list || !scroller) return
    let raf = 0
    const measure = () => {
      raf = 0
      const listTopInScroller = scroller.scrollTop + list.getBoundingClientRect().top - scroller.getBoundingClientRect().top
      const top = Math.max(0, scroller.scrollTop - listTopInScroller)
      const height = scroller.clientHeight || 900
      setView((v) => (v.top === top && v.height === height ? v : { top, height }))
    }
    const onScroll = () => {
      raf ||= requestAnimationFrame(measure)
    }
    scroller.addEventListener('scroll', onScroll, { passive: true })
    const ro = new ResizeObserver(onScroll)
    ro.observe(scroller)
    measure()
    return () => {
      cancelAnimationFrame(raf)
      scroller.removeEventListener('scroll', onScroll)
      ro.disconnect()
    }
  }, [])

  const geomRef = useRef({ stride, itemHeight, count: slides.length })
  geomRef.current = { stride, itemHeight, count: slides.length }

  useEffect(() => {
    const list = listRef.current
    const scroller = list?.closest<HTMLElement>('.sidebar-scroll')
    const { stride: s, itemHeight: h, count: n } = geomRef.current
    if (!list || !scroller || activeIndex < 0 || activeIndex >= n) return
    const listTopInScroller = scroller.scrollTop + list.getBoundingClientRect().top - scroller.getBoundingClientRect().top
    const itemTop = listTopInScroller + LIST_PAD_TOP + activeIndex * s
    const itemBottom = itemTop + h
    if (itemTop < scroller.scrollTop) {
      scroller.scrollTop = Math.max(0, itemTop - LIST_PAD_TOP)
    } else if (itemBottom > scroller.scrollTop + scroller.clientHeight) {
      scroller.scrollTop = itemBottom - scroller.clientHeight + 8
    }
    // A jump beyond the mounted thumbnails would otherwise show a blank strip until
    // the scroll event and its animation frame catch up. Keep normal scrolling batched.
    if (!list.querySelector('.slide-item.active') && scroller.clientHeight) {
      setView({ top: Math.max(0, scroller.scrollTop - listTopInScroller), height: scroller.clientHeight })
    }
  }, [activeIndex, measured])

  useEffect(() => () => dragCleanupRef.current?.(), [])

  // The slide itself shows first, with its own thumbnail, which is the same drawing. The other
  // thumbnails in view are drawn a frame after it, and the ones just past them a frame later.
  const [stage, setStage] = useState(0)
  useEffect(() => {
    if (stage === 2) return
    let timer = 0
    const raf = requestAnimationFrame(() => (timer = window.setTimeout(() => setStage(stage + 1), 0)))
    return () => {
      cancelAnimationFrame(raf)
      clearTimeout(timer)
    }
  }, [stage])
  const overscan = stage === 2 ? OVERSCAN : 0

  const count = slides.length
  const rawStart = count ? Math.floor(Math.max(0, view.top - LIST_PAD_TOP) / stride) - overscan : 0
  const rawEnd = count ? Math.ceil(Math.max(0, view.top + view.height - LIST_PAD_TOP) / stride) + overscan : -1
  const start = count ? Math.max(0, Math.min(count - 1, rawStart)) : 0
  const end = count ? Math.max(start, Math.min(count - 1, rawEnd)) : -1
  // A deck this short has nearly all its thumbnails there wherever the strip is (pptx.css).
  const kept = webKit && overscan > 0 && count <= Math.ceil(view.height / stride) + 2 * overscan
  const paddingTop = LIST_PAD_TOP + start * stride
  const paddingBottom = count ? LIST_PAD_BOTTOM + Math.max(0, count - 1 - end) * stride : LIST_PAD_BOTTOM

  const startDrag = (e: React.PointerEvent, index: number) => {
    if (e.button !== 0) return
    const host = listRef.current!
    host.focus({ preventScroll: true })
    const mode: PickMode = e.shiftKey ? 'range' : (isMac ? e.metaKey : e.ctrlKey) ? 'toggle' : 'only'
    if (mode !== 'only') {
      onSelect(index, mode)
      return
    }
    dragCleanupRef.current?.()
    const pointerId = e.pointerId
    const startY = e.clientY
    // The slide shows on release, with its photos ready by then.
    engine.preparePhotos(index)
    let dragging = false
    let finished = false
    let target = index
    const scroller = host.closest<HTMLElement>('.sidebar-scroll')
    try {
      host.setPointerCapture(pointerId)
    } catch {
      // Synthetic pointer events in tests may not have an active pointer to capture.
    }
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return
      if (!dragging && Math.abs(ev.clientY - startY) < 6) return
      dragging = true
      const { stride: s, itemHeight: h, count: n } = geomRef.current
      const relY = ev.clientY - host.getBoundingClientRect().top - LIST_PAD_TOP
      target = Math.max(0, Math.min(n, Math.floor((relY - h / 2) / s) + 1))
      setDrag({ from: index, target })
      if (scroller) {
        const r = scroller.getBoundingClientRect()
        if (ev.clientY < r.top + 30) scroller.scrollTop -= 12
        else if (ev.clientY > r.bottom - 30) scroller.scrollTop += 12
      }
    }
    const cleanup = () => {
      if (finished) return
      finished = true
      host.removeEventListener('pointermove', move)
      host.removeEventListener('pointerup', up)
      host.removeEventListener('pointercancel', cancel)
      host.removeEventListener('lostpointercapture', cancel)
      if (dragCleanupRef.current === cleanup) dragCleanupRef.current = null
      if (host.hasPointerCapture(pointerId)) {
        host.releasePointerCapture(pointerId)
      }
      setDrag(null)
    }
    const cancel = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return
      cleanup()
    }
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return
      const wasDragging = dragging
      cleanup()
      if (!wasDragging) {
        onSelect(index, 'only')
        return
      }
      const to = target > index ? target - 1 : target
      if (to !== index) onMove(index, to)
    }
    dragCleanupRef.current = cleanup
    host.addEventListener('pointermove', move)
    host.addEventListener('pointerup', up)
    host.addEventListener('pointercancel', cancel)
    host.addEventListener('lostpointercapture', cancel)
  }

  const visibleItems: React.ReactNode[] = []
  for (let i = start; i <= end; i++) {
    const slide = slides[i]
    const isSelected = selectedSet.has(i)
    const peers = peersBySlide?.get(slide.id) ?? EMPTY_PEERS
    visibleItems.push(
      <div
        key={slide.id}
        data-index={i}
        role="option"
        aria-selected={isSelected}
        style={{ height: itemHeight }}
        className={`slide-item ${i === activeIndex ? 'active' : ''} ${selected.length > 1 && isSelected ? 'picked' : ''} ${slide.hidden ? 'hidden-slide' : ''} ${drag?.target === i ? 'drop-before' : ''} ${
          drag && drag.target === slides.length && i === slides.length - 1 ? 'drop-after' : ''
        } ${drag?.from === i ? 'dragging' : ''}`}
        onPointerDown={(e) => startDrag(e, i)}
        onContextMenu={(e) => {
          e.preventDefault()
          // Right-clicking one of several picked slides acts on all of them.
          if (!selectedSet.has(i)) onSelect(i, 'only')
          onMenu(i, e.clientX, e.clientY)
        }}
      >
        <span className="slide-number">
          {i + 1}
          {transitionLabel(slide.transition) && (
            <span className="slide-transition-mark" title={`Transition: ${transitionLabel(slide.transition)}`}>
              <Sparkles size={10} />
            </span>
          )}
          <PeerDots peers={peers} />
        </span>
        <div className={kept ? 'slide-thumb kept' : 'slide-thumb'}>
          {stage || i === activeIndex ? (
            <SlideImage engine={engine} index={i} revision={slide.revision} width={thumbWidth} lazy={false} />
          ) : (
            <div className="slide-preview" style={{ width: thumbWidth, height: thumbHeight }} />
          )}
        </div>
      </div>,
    )
  }

  return (
    <div
      className="slide-list"
      ref={listRef}
      style={{ paddingTop, paddingBottom }}
      role="listbox"
      aria-label="Slides"
      aria-multiselectable
      tabIndex={0}
      onKeyDown={(e) => {
        if (e.key === 'Delete' || e.key === 'Backspace') onDelete()
        else if (['ArrowDown', 'ArrowUp', 'ArrowRight', 'ArrowLeft'].includes(e.key)) {
          const next = activeIndex + (e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : -1)
          if (next >= 0 && next < slides.length) onSelect(next, e.shiftKey ? 'range' : 'only')
        } else return
        // The slide editor listens on the window; these keys are the sidebar's.
        e.preventDefault()
        e.stopPropagation()
      }}
    >
      {visibleItems}
    </div>
  )
})

const EMPTY_PEERS: never[] = []
