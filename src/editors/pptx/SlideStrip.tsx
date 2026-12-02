import { Plus, Sparkles } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import { PeerDots } from '../../collab/cursors'
import { usePlaces } from '../../collab/session'
import { isMac, isMobile } from '../../lib/platform'
import { transitionLabel } from './transitions'
import type { SlideInfo, SlidesEngine } from '../../engine/slides/engine'
import { SlideImage } from '../../engine/slides/SlideImage'

/** How a click picks slides: on its own, added to or taken from the picked ones, or a run from the last pick. */
export type PickMode = 'only' | 'toggle' | 'range'

/**
 * Left sidebar: every slide, click to go, drag to reorder, right-click for more.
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
  onNew,
}: {
  engine: SlidesEngine
  slides: readonly SlideInfo[]
  activeIndex: number
  selected: readonly number[]
  onSelect: (index: number, mode: PickMode) => void
  onMove: (from: number, to: number) => void
  onMenu: (index: number, x: number, y: number) => void
  onDelete: () => void
  /** A phone's "Add slide" at the end of the grid. */
  onNew?: () => void
}) {
  const listRef = useRef<HTMLDivElement>(null)
  const [drag, setDrag] = useState<{ from: number; target: number } | null>(null)
  const [thumbWidth, setThumbWidth] = useState(196)
  // Who's on which slide, while the presentation is shared.
  const places = usePlaces(engine)
  const peersOn = (id: string) => places.filter((p) => (p.at as { slide?: string } | null)?.slide === id).map((p) => p.peer)

  // Thumbnails fill the sidebar, which the user can resize.
  useEffect(() => {
    const list = listRef.current!
    const observer = new ResizeObserver(() => {
      if (list.clientWidth === 0) return
      if (isMobile) {
        // A phone's sheet shows them in a grid, two or three across (pptx.css).
        const cols = list.clientWidth >= 560 ? 3 : 2
        list.style.setProperty('--slide-cols', String(cols))
        setThumbWidth(Math.max(80, Math.floor((list.clientWidth - 32 - (cols - 1) * 12) / cols - 24)))
        return
      }
      setThumbWidth(Math.max(80, Math.floor(list.clientWidth - 40)))
    })
    observer.observe(list)
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    listRef.current?.querySelector(`[data-index="${activeIndex}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [activeIndex])

  /** A finger in the phone's Slides panel, the overview: a tap goes to the slide; holding one
   * picks it up, and dragging it moves it through the grid, while lifting it without moving shows
   * its menu (as the filmstrip does, PhoneSlides.tsx); anything else is scrolling. */
  const lifted = useRef(false)
  useEffect(() => {
    if (!isMobile) return
    const list = listRef.current!
    // Once a slide is held up, the finger moves it rather than scrolling. It's still before the
    // first move, so WebKit lets this stop the scroll.
    const stop = (e: TouchEvent) => {
      if (lifted.current) e.preventDefault()
    }
    list.addEventListener('touchmove', stop, { passive: false })
    return () => list.removeEventListener('touchmove', stop)
  }, [])
  const touch = (e: React.PointerEvent, index: number) => {
    const { pointerId: id, clientX: x0, clientY: y0 } = e
    const scroller = listRef.current!.closest<HTMLElement>('.sidebar-scroll')
    let held = false
    let moved = false
    let target = index
    let boxes: DOMRect[] = []
    let scroll0 = 0
    const timer = window.setTimeout(() => {
      held = true
      lifted.current = true
      onSelect(index, 'only')
      boxes = Array.from(listRef.current!.querySelectorAll<HTMLElement>('.slide-item')).map((el) => el.getBoundingClientRect())
      scroll0 = scroller?.scrollTop ?? 0
      setDrag({ from: index, target: index })
    }, 450)
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== id) return
      if (!held) {
        if (Math.hypot(ev.clientX - x0, ev.clientY - y0) > 8) end()
        return
      }
      if (!moved && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 8) return
      moved = true
      // Near the top or bottom, the panel scrolls along.
      if (scroller) {
        const r = scroller.getBoundingClientRect()
        if (ev.clientY < r.top + 36) scroller.scrollTop -= 10
        else if (ev.clientY > r.bottom - 36) scroller.scrollTop += 10
      }
      // The nearest slide, and which side of it the finger is on.
      const y = ev.clientY + (scroller?.scrollTop ?? 0) - scroll0
      let best = 0
      let dist = Infinity
      boxes.forEach((b, i) => {
        const d = Math.hypot(ev.clientX - (b.left + b.width / 2), y - (b.top + b.height / 2))
        if (d < dist) [best, dist] = [i, d]
      })
      const b = boxes[best]
      target = b && ev.clientX > b.left + b.width / 2 ? best + 1 : best
      setDrag({ from: index, target })
    }
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== id) return
      const tapped = !held && ev.type === 'pointerup'
      const wasHeld = held
      end()
      if (tapped) onSelect(index, 'only')
      else if (wasHeld && ev.type === 'pointerup') {
        if (!moved) onMenu(index, ev.clientX, ev.clientY)
        else {
          const to = target > index ? target - 1 : target
          if (to !== index) onMove(index, to)
        }
      }
    }
    const end = () => {
      window.clearTimeout(timer)
      lifted.current = false
      setDrag(null)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
  }

  const startDrag = (e: React.PointerEvent, index: number) => {
    if (e.button !== 0) return
    if (isMobile && e.pointerType !== 'mouse') return touch(e, index)
    listRef.current?.focus({ preventScroll: true })
    const mode: PickMode = e.shiftKey ? 'range' : (isMac ? e.metaKey : e.ctrlKey) ? 'toggle' : 'only'
    if (mode !== 'only') {
      onSelect(index, mode)
      return
    }
    const startY = e.clientY
    const el = e.currentTarget as HTMLElement
    let dragging = false
    let target = index
    let midpoints: number[] | null = null
    let lastScrollTop = 0
    const scroller = listRef.current!.closest('.sidebar-scroll')
    const measureMidpoints = () => {
      const items = Array.from(listRef.current!.querySelectorAll<HTMLElement>('.slide-item'))
      midpoints = items.map((item) => {
        const r = item.getBoundingClientRect()
        return r.top + r.height / 2
      })
      lastScrollTop = scroller?.scrollTop ?? 0
    }
    const move = (ev: PointerEvent) => {
      if (!dragging && Math.abs(ev.clientY - startY) < 6) return
      if (!dragging) {
        el.setPointerCapture(e.pointerId)
        measureMidpoints()
      }
      dragging = true
      const scrollDelta = (scroller?.scrollTop ?? 0) - lastScrollTop
      const cy = ev.clientY + scrollDelta
      const mids = midpoints!
      target = mids.length
      for (let i = 0; i < mids.length; i++) {
        if (cy < mids[i]) {
          target = i
          break
        }
      }
      setDrag({ from: index, target })
      if (scroller) {
        const r = scroller.getBoundingClientRect()
        if (ev.clientY < r.top + 30) scroller.scrollTop -= 12
        else if (ev.clientY > r.bottom - 30) scroller.scrollTop += 12
      }
    }
    const up = () => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
      el.removeEventListener('pointercancel', up)
      setDrag(null)
      if (!dragging) {
        onSelect(index, 'only')
        return
      }
      const to = target > index ? target - 1 : target
      if (to !== index) onMove(index, to)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
    el.addEventListener('pointercancel', up)
  }

  return (
    <div
      className="slide-list"
      ref={listRef}
      style={{ '--slide-aspect': `${engine.width} / ${engine.height}` } as React.CSSProperties}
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
      {slides.map((slide, i) => (
        <div
          key={slide.id}
          data-index={i}
          role="option"
          aria-selected={selected.includes(i)}
          className={`slide-item ${i === activeIndex ? 'active' : ''} ${selected.length > 1 && selected.includes(i) ? 'picked' : ''} ${slide.hidden ? 'hidden-slide' : ''} ${drag?.target === i ? 'drop-before' : ''} ${
            drag && drag.target === slides.length && i === slides.length - 1 ? 'drop-after' : ''
          } ${drag?.from === i ? 'dragging' : ''}`}
          onPointerDown={(e) => startDrag(e, i)}
          onContextMenu={(e) => {
            e.preventDefault()
            // Right-clicking one of several picked slides acts on all of them.
            if (!selected.includes(i)) onSelect(i, 'only')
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
            <PeerDots peers={peersOn(slide.id)} />
          </span>
          <div className="slide-thumb">
            <SlideImage engine={engine} index={i} revision={slide.revision} width={thumbWidth} />
          </div>
        </div>
      ))}
      {isMobile && onNew && (
        <div className="slide-item slide-add-row">
          <span className="slide-number" aria-hidden="true" />
          <button type="button" className="slide-add" onClick={onNew}>
            <span className="slide-add-tile">
              <Plus size={22} />
            </span>
            Add slide
          </button>
        </div>
      )}
    </div>
  )
})
