// The slides on a phone or tablet: a filmstrip under the slide (beside it in landscape). A tap
// goes to a slide; holding one picks it up, and dragging it along the strip moves it, while
// lifting it without moving shows its menu. The Add tile offers layouts for a new slide.
import { Plus } from 'lucide-react'
import { memo, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import type { SlideInfo, SlidesEngine } from '../../engine/slides/engine'
import { SlideImage } from '../../engine/slides/SlideImage'

const HOLD_MS = 450
const SLOP = 8

const landscapeQuery = typeof window !== 'undefined' ? window.matchMedia('(orientation: landscape)') : null
const subscribeLandscape = (f: () => void) => {
  landscapeQuery?.addEventListener('change', f)
  return () => landscapeQuery?.removeEventListener('change', f)
}
const isLandscape = () => !!landscapeQuery?.matches
/** Whether the screen is wider than tall: the filmstrip goes down the side. */
export const useLandscape = () => useSyncExternalStore(subscribeLandscape, isLandscape)

/**
 * `value`, held back while `calm` until it has stopped changing for `ms`: the current slide's
 * thumbnail waits for a pause in typing rather than drawing again on every key.
 */
function useCalm<T>(value: T, calm: boolean, ms = 700): T {
  const [shown, setShown] = useState(value)
  useEffect(() => {
    if (!calm) {
      setShown(value)
      return
    }
    const timer = window.setTimeout(() => setShown(value), ms)
    return () => window.clearTimeout(timer)
  }, [value, calm, ms])
  return calm ? shown : value
}

export const PhoneSlides = memo(function PhoneSlides({
  engine,
  slides,
  activeIndex,
  editing,
  compact = false,
  addOpen,
  onSelect,
  onMenu,
  onMove,
  onNew,
}: {
  engine: SlidesEngine
  slides: readonly SlideInfo[]
  activeIndex: number
  /** Text is being typed on the current slide. */
  editing: boolean
  compact?: boolean
  addOpen: boolean
  onSelect: (index: number) => void
  onMenu: (index: number, x: number, y: number) => void
  onMove: (from: number, to: number) => void
  onNew: (opener: HTMLButtonElement) => void
}) {
  const stripRef = useRef<HTMLDivElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const landscape = useLandscape()
  const vertical = landscape && !compact
  const [thumbWidth, setThumbWidth] = useState(96)
  useLayoutEffect(() => {
    const strip = stripRef.current
    if (!strip) return
    const measure = () => {
      const width = strip.clientWidth
      if (!width) return
      if (vertical) {
        // Leave room for the number and the current thumbnail's outline inside the scrollport.
        setThumbWidth(width - 38)
        return
      }
      // Three thumbnails and the pinned Add tile fit on a phone. Longer decks scroll the list.
      setThumbWidth(Math.max(44, Math.min(compact ? 62 : 120, Math.floor((width - 40) / 4))))
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(strip)
    return () => observer.disconnect()
  }, [vertical, compact])
  const activeRevision = useCalm(slides[activeIndex]?.revision ?? 0, editing)
  /** The slide held up, and where it would go. */
  const [lift, setLift] = useState<{ from: number; target: number } | null>(null)
  const lifted = useRef(false)
  const skipClick = useRef(false)

  // The current slide stays in view as it changes.
  useEffect(() => {
    listRef.current?.querySelector(`[data-index="${activeIndex}"]`)?.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'smooth' })
  }, [activeIndex, landscape, thumbWidth])

  // Once a slide is held up, the finger moves it rather than scrolling the strip. It's still
  // before the first move, so WebKit lets this stop the scroll.
  useEffect(() => {
    const list = listRef.current!
    const stop = (e: TouchEvent) => {
      if (lifted.current) e.preventDefault()
    }
    list.addEventListener('touchmove', stop, { passive: false })
    return () => list.removeEventListener('touchmove', stop)
  }, [])

  const press = (e: React.PointerEvent, index: number) => {
    if (e.button !== 0) return
    skipClick.current = false
    const list = listRef.current!
    const x0 = e.clientX
    const y0 = e.clientY
    const id = e.pointerId
    let mids: number[] = []
    let target = index
    let moved = false
    const timer = window.setTimeout(() => {
      lifted.current = true
      skipClick.current = true
      mids = Array.from(list.querySelectorAll<HTMLElement>('.phone-slide')).map((el) => {
        const r = el.getBoundingClientRect()
        return vertical ? r.top + r.height / 2 : r.left + r.width / 2
      })
      setLift({ from: index, target: index })
    }, HOLD_MS)
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== id) return
      if (!lifted.current) {
        // Scrolling the strip: not a press any more.
        if (Math.hypot(ev.clientX - x0, ev.clientY - y0) > SLOP) end()
        return
      }
      const at = vertical ? ev.clientY : ev.clientX
      if (!moved && Math.abs(at - (vertical ? y0 : x0)) < SLOP) return
      moved = true
      // Near either end, the strip scrolls along.
      const r = list.getBoundingClientRect()
      const [lo, hi] = vertical ? [r.top, r.bottom] : [r.left, r.right]
      const step = at < lo + 32 ? -10 : at > hi - 32 ? 10 : 0
      if (step) {
        if (vertical) list.scrollTop += step
        else list.scrollLeft += step
      }
      const scrolled = vertical ? list.scrollTop : list.scrollLeft
      const pos = at + scrolled - scroll0
      target = mids.findIndex((m) => pos < m)
      if (target < 0) target = mids.length
      setLift({ from: index, target })
    }
    const scroll0 = vertical ? list.scrollTop : list.scrollLeft
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== id) return
      const wasLifted = lifted.current
      end()
      if (!wasLifted || ev.type === 'pointercancel') return
      if (!moved) {
        onMenu(index, ev.clientX, ev.clientY)
        return
      }
      const to = target > index ? target - 1 : target
      if (to !== index) onMove(index, to)
    }
    const end = () => {
      window.clearTimeout(timer)
      lifted.current = false
      setLift(null)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
  }

  const addButton = (
    <button
      type="button"
      className="phone-slide-new"
      aria-label="New slide"
      aria-haspopup="menu"
      aria-expanded={addOpen}
      onClick={(event) => onNew(event.currentTarget)}
    >
      <span className="phone-slide-new-tile" style={{ width: thumbWidth, height: thumbWidth * engine.height / engine.width }}>
        <Plus size={20} aria-hidden="true" />
      </span>
      {!landscape && <span className="phone-slide-number">Add</span>}
    </button>
  )

  return (
    <div className="phone-slides-wrap" ref={stripRef} data-compact={compact || undefined}>
      <div className="phone-slides" ref={listRef} role="group" aria-label="Slide thumbnails">
        {slides.map((slide, i) => (
          <button
            type="button"
            key={slide.id}
            aria-current={i === activeIndex || undefined}
            aria-label={`Slide ${i + 1} of ${slides.length}${slide.hidden ? ', hidden' : ''}`}
            className="phone-slide"
            data-index={i}
            data-active={i === activeIndex || undefined}
            data-hidden={slide.hidden || undefined}
            data-lifted={lift?.from === i || undefined}
            data-drop={lift && lift.target === i && lift.target !== lift.from && lift.target !== lift.from + 1 ? 'before' : lift && i === slides.length - 1 && lift.target === slides.length && lift.from !== i ? 'after' : undefined}
            onPointerDown={(e) => press(e, i)}
            onContextMenu={(e) => e.preventDefault()}
            onClick={() => {
              if (skipClick.current) {
                skipClick.current = false
                return
              }
              onSelect(i)
            }}
          >
            {landscape && <span className="phone-slide-number">{i + 1}</span>}
            <span className="phone-slide-thumb">
              <SlideImage engine={engine} index={i} revision={i === activeIndex ? activeRevision : slide.revision} width={thumbWidth} />
            </span>
            {!landscape && <span className="phone-slide-number">{i + 1}</span>}
          </button>
        ))}
        {vertical && addButton}
      </div>
      {!vertical && addButton}
    </div>
  )
})
