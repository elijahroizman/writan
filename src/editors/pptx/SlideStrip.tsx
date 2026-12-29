import { ChevronDown, MessageSquare, Sparkles, Star } from 'lucide-react'
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { PeerDots } from '../../collab/cursors'
import { usePlaces } from '../../collab/state'
import { TextField } from '../../components/ui'
import { panelWidth } from '../../components/Workbench'
import { isMac } from '../../lib/platform'
import { follow } from './follow'
import { transitionLabel } from './transitions'
import { webKit } from '../../engine/host'
import type { SectionInfo, SlideInfo, SlidesEngine } from '../../engine/slides/engine'
import { undoKey } from '../../engine/slides/SlideCanvas'
import { copySlides, keepCut } from '../../engine/slides/slideClipboard'
import { SlideImage } from '../../engine/slides/SlideImage'

/** How a click picks slides: on its own, added to or taken from the picked ones, or a run from the last pick. */
export type PickMode = 'only' | 'toggle' | 'range'

// Keep in sync with `.slide-list` / `.slide-item` spacing in pptx.css.
const LIST_PAD_TOP = 4
const LIST_PAD_BOTTOM = 4
const ITEM_PAD_Y = 8
const ITEM_GAP = 2
const OVERSCAN = 4
const SECTION_HEIGHT = 28

const thumbnailWidth = (listWidth: number) => Math.max(80, Math.floor(listWidth - 26))

/** A line of the strip: a section's heading, or a slide. */
type Row = { section: SectionInfo; at: number; start: number } | { slide: number; section?: SectionInfo }

/** The strip's lines, and where each starts below the first; the last number is where they end. */
function layOut(count: number, sections: readonly SectionInfo[], collapsed: ReadonlySet<string>, stride: number) {
  const rows: Row[] = []
  const tops: number[] = [0]
  const add = (row: Row, height: number) => {
    rows.push(row)
    tops.push(tops[tops.length - 1] + height)
  }
  if (!sections.length) for (let i = 0; i < count; i++) add({ slide: i }, stride)
  let start = 0
  sections.forEach((section, at) => {
    add({ section, at, start }, SECTION_HEIGHT + ITEM_GAP)
    if (!collapsed.has(section.id)) for (let i = start; i < start + section.count; i++) add({ slide: i, section }, stride)
    start += section.count
  })
  return { rows, tops }
}

/** A line's slide or section, by id. */
const lineId = (row: Row | undefined, slides: readonly SlideInfo[]) => (!row ? null : 'slide' in row ? slides[row.slide].id : row.section.id)
const lineOf = (rows: readonly Row[], slides: readonly SlideInfo[], id: string) => rows.findIndex((row) => lineId(row, slides) === id)

/** Between two lines: `below` the one with the id `line`, or above it. Without one, it's the start or the end. */
type Place = { line: string | null; below: boolean }
/** The number of the line that's under a place now, or -1. */
const under = (rows: readonly Row[], slides: readonly SlideInfo[], { line, below }: Place) => {
  if (line === null) return below ? 0 : rows.length
  const at = lineOf(rows, slides, line)
  return at >= 0 && below ? at + 1 : at
}

/** The first slide of the section at `at`. */
const startOf = (sections: readonly SectionInfo[], at: number) => sections.slice(0, at).reduce((n, s) => n + s.count, 0)

/** The last line that starts at or above `y`. */
function rowAt(tops: readonly number[], y: number) {
  let [low, high] = [0, tops.length - 2]
  while (low < high) {
    const mid = (low + high + 1) >> 1
    if (tops[mid] <= y) low = mid
    else high = mid - 1
  }
  return low
}

/**
 * Left sidebar: virtualized slide strip, click to go, drag to reorder, right-click for more.
 * ⌘-click (Ctrl on Windows) and shift-click pick several; Delete removes the picked slides.
 * A section's heading picks its slides, drags them along, and folds them away.
 */
export const SlideStrip = memo(function SlideStrip({
  engine,
  slides,
  sections,
  activeIndex,
  selected,
  renaming,
  onSelect,
  onSelectSection,
  onMove,
  onMoveSection,
  onRename,
  onMenu,
  onSectionMenu,
  onDelete,
}: {
  engine: SlidesEngine
  slides: readonly SlideInfo[]
  sections: readonly SectionInfo[]
  activeIndex: number
  selected: readonly number[]
  /** The section whose name is being typed. */
  renaming: string | null
  onSelect: (index: number, mode: PickMode) => void
  onSelectSection: (start: number, count: number) => void
  onMove: (from: number, to: number, section?: string) => void
  onMoveSection: (id: string, to: number) => void
  /** Without a name, the old one stays. */
  onRename: (id: string, name: string | null) => void
  onMenu: (index: number, x: number, y: number) => void
  onSectionMenu: (at: number, x: number, y: number) => void
  onDelete: () => void
}) {
  const listRef = useRef<HTMLDivElement>(null)
  const dragCleanupRef = useRef<(() => void) | null>(null)
  /** The id of the slide or section that's dragged, and where it goes. */
  const [dragged, setDrag] = useState<{ id: string; to: Place } | null>(null)
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(() => new Set())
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

  const { rows, tops } = useMemo(() => layOut(slides.length, sections, collapsed, stride), [slides.length, sections, collapsed, stride])
  const geomRef = useRef({ rows, tops, itemHeight, slides, collapsed })
  geomRef.current = { rows, tops, itemHeight, slides, collapsed }
  const rowOf = (index: number) => geomRef.current.rows.findIndex((row) => 'slide' in row && row.slide === index)

  // A slide gone to in a folded section unfolds it, unless its heading was what picked it.
  const headingPicked = useRef(false)
  useEffect(() => {
    const picked = headingPicked.current
    headingPicked.current = false
    if (picked) return
    let start = 0
    const section = sections.find((s) => activeIndex < (start += s.count))
    if (section) setCollapsed((now) => (now.has(section.id) ? new Set([...now].filter((id) => id !== section.id)) : now))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeIndex])

  useEffect(() => {
    const list = listRef.current
    const scroller = list?.closest<HTMLElement>('.sidebar-scroll')
    const { tops, itemHeight: h } = geomRef.current
    const row = rowOf(activeIndex)
    if (!list || !scroller || row < 0) return
    const listTopInScroller = scroller.scrollTop + list.getBoundingClientRect().top - scroller.getBoundingClientRect().top
    const itemTop = listTopInScroller + LIST_PAD_TOP + tops[row]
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
  }, [activeIndex, measured, collapsed])

  useEffect(() => () => dragCleanupRef.current?.(), [])

  // WebKit asks before it sends the clipboard's events, since nothing on the page is selected.
  useEffect(() => {
    const list = listRef.current!
    const allow = (e: Event) => e.target === list && e.preventDefault()
    const asked = ['beforecopy', 'beforecut', 'beforepaste']
    asked.forEach((type) => list.addEventListener(type, allow))
    return () => asked.forEach((type) => list.removeEventListener(type, allow))
  }, [])
  const onCopy = (e: React.ClipboardEvent, cut: boolean) => {
    // Not from a section's name being typed.
    if (e.target !== listRef.current || !copySlides(engine, selected, e.clipboardData)) return
    e.preventDefault()
    if (!cut) return
    keepCut()
    onDelete()
  }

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

  const count = rows.length
  const rawStart = rowAt(tops, view.top - LIST_PAD_TOP) - overscan
  const rawEnd = rowAt(tops, view.top + view.height - LIST_PAD_TOP) + 1 + overscan
  const start = count ? Math.max(0, Math.min(count - 1, rawStart)) : 0
  const end = count ? Math.max(start, Math.min(count - 1, rawEnd)) : -1
  // A deck this short has nearly all its thumbnails there wherever the strip is (pptx.css).
  const kept = webKit && overscan > 0 && count <= Math.ceil(view.height / stride) + 2 * overscan
  const paddingTop = LIST_PAD_TOP + tops[start]
  const paddingBottom = LIST_PAD_BOTTOM + tops[count] - tops[end + 1]

  /**
   * Follows a press on the slide or section `id`: `onClick` if it lets go where it was, or `onDrop` with the strip's lines and
   * the one it goes before, out of those `gap` gives for how far down the strip the pointer is. Someone else can change the
   * slides meanwhile, so the place is kept by the id of the line above it (`below`), or else under it.
   */
  const startDrag = (e: React.PointerEvent, id: string, below: boolean, gap: (y: number) => number, onClick: () => void, onDrop: (rows: Row[], target: number) => void) => {
    const host = listRef.current!
    dragCleanupRef.current?.()
    const pointerId = e.pointerId
    const startY = e.clientY
    let dragging = false
    let finished = false
    let to: Place = { line: null, below }
    const scroller = host.closest<HTMLElement>('.sidebar-scroll')
    try {
      host.setPointerCapture(pointerId)
    } catch {
      // Synthetic pointer events in tests may not have an active pointer to capture.
    }
    const line = (y: number) => gap(y - host.getBoundingClientRect().top - LIST_PAD_TOP)
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return
      if (!dragging && Math.abs(ev.clientY - startY) < 6) return
      dragging = true
      const { rows, slides } = geomRef.current
      to = { line: lineId(rows[line(ev.clientY) - (below ? 1 : 0)], slides), below }
      setDrag({ id, to })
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
      if (!wasDragging) return onClick()
      const now = layOut(engine.slides.length, engine.sections, geomRef.current.collapsed, stride).rows
      const target = under(now, engine.slides, to)
      onDrop(now, target < 0 ? Math.min(line(ev.clientY), now.length) : target)
    }
    dragCleanupRef.current = cleanup
    host.addEventListener('pointermove', move)
    host.addEventListener('pointerup', up)
    host.addEventListener('pointercancel', cancel)
    host.addEventListener('lostpointercapture', cancel)
  }

  const pressSlide = (e: React.PointerEvent, index: number) => {
    if (e.button !== 0) return
    listRef.current!.focus({ preventScroll: true })
    const mode: PickMode = e.shiftKey ? 'range' : (isMac ? e.metaKey : e.ctrlKey) ? 'toggle' : 'only'
    if (mode !== 'only') return onSelect(index, mode)
    // The slide shows on release, with its photos ready by then.
    engine.preparePhotos(index)
    const now = follow(engine, slides, [index])
    // Below each line whose middle is above the pointer, but never above the first section's heading.
    const gap = (y: number) => {
      const { rows, tops, itemHeight } = geomRef.current
      const row = rowAt(tops, y)
      const height = 'slide' in rows[row] ? itemHeight : SECTION_HEIGHT
      return Math.max(rows[0].section ? 1 : 0, y > tops[row] + height / 2 ? row + 1 : row)
    }
    const pick = () => now().forEach((index) => onSelect(index, 'only'))
    // It goes in the section of the line above it.
    // Saving what was typed can have given it another id.
    const { id } = engine.slides[now()[0]] ?? slides[index]
    startDrag(e, id, true, gap, pick, (rows, target) => {
      const [index] = now()
      if (index === undefined) return
      const above = rows[Math.max(target, rows[0].section ? 1 : 0) - 1]
      const section = above?.section
      const at = !above ? 0 : 'slide' in above ? above.slide + 1 : above.start + (geomRef.current.collapsed.has(above.section.id) ? above.section.count : 0)
      const to = at > index ? at - 1 : at
      const own = engine.sections.find((_, i) => index < startOf(engine.sections, i + 1))
      if (to !== index || section?.id !== own?.id) onMove(index, to, section?.id)
    })
  }

  const pressSection = (e: React.PointerEvent, id: string) => {
    if (e.button !== 0) return
    listRef.current!.focus({ preventScroll: true })
    const now = () => engine.sections.findIndex((s) => s.id === id)
    // Where each section starts, and the end.
    const starts = (rows: readonly Row[]) => [...rows.flatMap((r, i) => ('slide' in r ? [] : [i])), rows.length]
    const gap = (y: number) => {
      const { rows, tops } = geomRef.current
      const all = starts(rows)
      return all[all.slice(1).filter((next, i) => y > (tops[all[i]] + tops[next]) / 2).length]
    }
    const pick = () => {
      const at = now()
      if (!engine.sections[at]?.count) return
      const start = startOf(engine.sections, at)
      headingPicked.current = engine.state.active !== start
      onSelectSection(start, engine.sections[at].count)
    }
    startDrag(e, id, false, gap, pick, (rows, target) => {
      const [at, place] = [now(), starts(rows).indexOf(target)]
      const to = place > at ? place - 1 : place
      if (at >= 0 && place >= 0 && to !== at) onMoveSection(id, to)
    })
  }

  const target = dragged ? under(rows, slides, dragged.to) : -1
  // A section is dragged with its slides.
  const dropClass = (row: number) =>
    `${target === row ? 'drop-before' : ''} ${target === count && row === count - 1 ? 'drop-after' : ''} ${dragged && [lineId(rows[row], slides), rows[row].section?.id].includes(dragged.id) ? 'dragging' : ''}`

  const visibleItems: React.ReactNode[] = []
  for (let n = start; n <= end; n++) {
    const row = rows[n]
    if (!('slide' in row)) {
      const { id, name, count } = row.section
      const folded = collapsed.has(id)
      visibleItems.push(
        <div
          key={id}
          role="presentation"
          style={{ height: SECTION_HEIGHT }}
          className={`slide-section ${folded ? 'folded' : ''} ${dropClass(n)}`}
          onPointerDown={renaming === id ? undefined : (e) => pressSection(e, id)}
          onContextMenu={(e) => {
            if (renaming === id) return
            e.preventDefault()
            onSectionMenu(row.at, e.clientX, e.clientY)
          }}
        >
          <button
            type="button"
            tabIndex={-1}
            aria-expanded={!folded}
            aria-label={folded ? `Show ${name}` : `Hide ${name}`}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={() => setCollapsed((now) => (now.has(id) ? new Set([...now].filter((x) => x !== id)) : new Set([...now, id])))}
          >
            <ChevronDown size={13} aria-hidden />
          </button>
          {renaming === id ? (
            <SectionName name={name} onDone={(name) => onRename(id, name)} />
          ) : (
            <>
              <span className="slide-section-name" title={name}>
                {name}
              </span>
              <span className="block-count">{count}</span>
            </>
          )}
        </div>,
      )
      continue
    }
    const i = row.slide
    const slide = slides[i]
    if (!slide) continue
    const isSelected = selectedSet.has(i)
    const peers = peersBySlide?.get(slide.id) ?? EMPTY_PEERS
    visibleItems.push(
      <div
        key={slide.id}
        data-index={i}
        role="option"
        aria-selected={isSelected}
        style={{ height: itemHeight }}
        className={`slide-item ${i === activeIndex ? 'active' : ''} ${selected.length > 1 && isSelected ? 'picked' : ''} ${slide.hidden ? 'hidden-slide' : ''} ${dropClass(n)}`}
        onPointerDown={(e) => pressSlide(e, i)}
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
          {slide.animated && (
            <span className="slide-transition-mark" title="Animations">
              <Star size={10} />
            </span>
          )}
          {!!openComments(slide) && (
            <span className="slide-transition-mark" title={openComments(slide) === 1 ? '1 comment' : `${openComments(slide)} comments`}>
              <MessageSquare size={10} />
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
      onCopy={(e) => onCopy(e, false)}
      onCut={(e) => onCopy(e, true)}
      onKeyDown={(e) => {
        if (e.key === 'Delete' || e.key === 'Backspace') onDelete()
        else if (['ArrowDown', 'ArrowUp', 'ArrowRight', 'ArrowLeft'].includes(e.key)) {
          const step = e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : -1
          // Past headings, and slides folded away.
          let row = rowOf(activeIndex)
          if (row < 0) row = rows.findLastIndex((r) => !('slide' in r) && r.start <= activeIndex)
          do row += step
          while (rows[row] && !('slide' in rows[row]))
          const to = rows[row]
          const next = to && 'slide' in to ? to.slide : -1
          if (next >= 0) onSelect(next, e.shiftKey ? 'range' : 'only')
        } else if (!undoKey(engine, e)) return
        // The slide editor listens on the window; these keys are the sidebar's.
        e.preventDefault()
        e.stopPropagation()
      }}
    >
      {visibleItems}
    </div>
  )
})

/** A section's name being typed: Enter or a click elsewhere takes it, Escape doesn't. */
function SectionName({ name, onDone }: { name: string; onDone: (name: string | null) => void }) {
  const cancelled = useRef(false)
  return (
    <TextField
      aria-label="Section name"
      defaultValue={name}
      autoFocus
      onFocus={(e) => e.currentTarget.select()}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key !== 'Enter' && e.key !== 'Escape') return
        cancelled.current = e.key === 'Escape'
        e.currentTarget.blur()
      }}
      onBlur={(e) => onDone(cancelled.current ? null : e.currentTarget.value.trim() || null)}
    />
  )
}

/** How many comments on a slide aren't resolved. */
const openComments = (slide: SlideInfo) => slide.comments?.filter((c) => !c.resolved).length ?? 0

const EMPTY_PEERS: never[] = []
