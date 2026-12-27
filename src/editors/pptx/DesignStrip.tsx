import { memo, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { panelWidth } from '../../components/Workbench'
import type { DesignInfo, SlidesEngine } from '../../engine/slides/engine'
import { undoKey } from '../../engine/slides/SlideCanvas'
import { SlideImage } from '../../engine/slides/SlideImage'

/** Left sidebar while layouts are edited: each master, and its layouts set in under it. */
export const DesignStrip = memo(function DesignStrip({
  engine,
  designs,
  activeIndex,
  onSelect,
  onMenu,
}: {
  engine: SlidesEngine
  designs: readonly DesignInfo[]
  activeIndex: number
  onSelect: (index: number) => void
  onMenu: (index: number, x: number, y: number) => void
}) {
  const list = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(() => panelWidth('left') - 20)
  useLayoutEffect(() => {
    const observer = new ResizeObserver(() => list.current?.clientWidth && setWidth(list.current.clientWidth))
    observer.observe(list.current!)
    return () => observer.disconnect()
  }, [])
  useEffect(() => {
    list.current?.querySelector('.slide-item.active')?.scrollIntoView({ block: 'nearest' })
  }, [activeIndex])
  return (
    <div
      className="slide-list design-list"
      ref={list}
      role="listbox"
      aria-label="Layouts"
      tabIndex={0}
      onKeyDown={(e) => {
        const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key]
        const next = step && designs[designs.findIndex((d) => d.index === activeIndex) + step]
        if (next) onSelect(next.index)
        else if (!step && !undoKey(engine, e)) return
        // The slide editor listens on the window; these keys are the sidebar's.
        e.preventDefault()
        e.stopPropagation()
      }}
    >
      {designs.map((d) => (
        <div
          key={d.id}
          role="option"
          aria-selected={d.index === activeIndex}
          aria-label={d.name}
          className={`slide-item ${d.master ? 'master' : ''} ${d.index === activeIndex ? 'active' : ''}`}
          onClick={() => onSelect(d.index)}
          onContextMenu={(e) => {
            e.preventDefault()
            onSelect(d.index)
            onMenu(d.index, e.clientX, e.clientY)
          }}
        >
          <div className="slide-thumb">
            <SlideImage engine={engine} index={d.index} revision={d.revision} width={Math.max(80, Math.floor(width - (d.master ? 8 : 28)))} />
          </div>
          <span className="design-name">{d.name}</span>
        </div>
      ))}
    </div>
  )
})
