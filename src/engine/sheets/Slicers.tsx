// A sheet's slicers and timelines. The engine draws them, like the other shapes. Over each here are its
// buttons, which it says the places of once the pointer or the keyboard is there: a workbook's slicers are
// drawn again with every change to their table, and that has to stay quick.

import { FunnelX, ListChecks } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent } from 'react'
import { isMac } from '../../lib/platform'
import type { PictureView, SheetsEngine } from './engine'
import { picks, type SliceOp } from './slicer'

export interface SlicerActions {
  /** Selects one, to move it and show its settings. Null for none. */
  select: (name: string | null) => void
  change: (name: string, op: SliceOp) => void
  menu: (name: string, x: number, y: number) => void
}

type Box = { x: number; y: number; w: number; h: number }
const HANDLES = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'] as const

export const SlicerBox = memo(function SlicerBox({ engine, sheet, picture, html, z, rtl, selected, copy, actions }: {
  engine: SheetsEngine
  sheet: number
  picture: PictureView
  html: string
  z: number
  rtl: boolean
  selected: boolean
  /** It's drawn again over frozen cells, where the one over the rest has the keyboard. */
  copy: boolean
  actions: SlicerActions
}) {
  const name = picture.slicer!
  const root = useRef<HTMLDivElement>(null)
  const [near, setNear] = useState(false)
  const [within, setWithin] = useState(false)
  const [several, setSeveral] = useState(false)
  const [box, setBox] = useState<Box | null>(null)
  const [span, setSpan] = useState<[number, number] | null>(null)
  const last = useRef<string | null>(null)
  const stop = useRef<(() => void) | null>(null)
  useEffect(() => () => stop.current?.(), [])
  // One that was just added can be past the edge.
  useEffect(() => {
    if (selected && !near && !copy) root.current!.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selected])
  const used = (near || within || selected || !!span) && !engine.readOnly
  const view = used ? engine.slicersOf(sheet).find((v) => v.name === name) : undefined
  const at = box ?? picture

  /** Follows the pointer until it's let go. `done` gets whether it moved. */
  const follow = (e: ReactPointerEvent, move: (dx: number, dy: number, ev: PointerEvent) => void, done: (moved: boolean) => void) => {
    const [x0, y0] = [e.clientX, e.clientY]
    let moved = false
    const onMove = (ev: PointerEvent) => {
      moved ||= Math.hypot(ev.clientX - x0, ev.clientY - y0) > 3
      if (moved) move(((ev.clientX - x0) / z) * (rtl ? -1 : 1), (ev.clientY - y0) / z, ev)
    }
    const end = (ev: Event) => {
      stop.current?.()
      done(moved && ev.type === 'pointerup')
    }
    stop.current = () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', end)
      window.removeEventListener('pointercancel', end)
      stop.current = null
    }
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', end)
    window.addEventListener('pointercancel', end)
  }
  const drag = (e: ReactPointerEvent, handle: string) => {
    e.stopPropagation()
    if (e.button !== 0) return
    actions.select(name)
    if (engine.readOnly) return
    const { x, y, w, h } = picture
    let now: Box = { x, y, w, h }
    follow(
      e,
      (dx, dy) => {
        if (handle === 'move') now = { x: Math.max(0, x + dx), y: Math.max(0, y + dy), w, h }
        else {
          const [left, right] = [handle.includes('w'), handle.includes('e')]
          const [top, bottom] = [handle === 'n' || handle.startsWith('n'), handle.startsWith('s')]
          const [nw, nh] = [Math.max(40, w + (right ? dx : left ? -dx : 0)), Math.max(40, h + (bottom ? dy : top ? -dy : 0))]
          now = { x: left ? Math.max(0, x + w - nw) : x, y: top ? Math.max(0, y + h - nh) : y, w: nw, h: nh }
        }
        setBox(now)
      },
      (moved) => {
        if (moved) actions.change(name, { do: 'place', ...now })
        setBox(null)
      },
    )
  }
  const pick = (key: string, e: { shiftKey: boolean; metaKey: boolean; ctrlKey: boolean }) => {
    if (!view) return
    const how = e.shiftKey ? 'to' : several || (isMac ? e.metaKey : e.ctrlKey) ? 'toggle' : 'only'
    const keys = picks(view, key, how, last.current)
    if (how !== 'to') last.current = key
    actions.change(name, { do: 'pick', keys })
  }
  const periods = view?.line?.periods ?? []
  const range = (a: number, b: number) => actions.change(name, { do: 'range', from: periods[Math.min(a, b)][5], to: periods[Math.max(a, b)][6] })
  // From a period over others, or one end of what's picked, which stays on its side of the other.
  const picked = periods.flatMap((p, i) => (p[7] ? [i] : []))
  const pickPeriods = (e: ReactPointerEvent, i: number, end?: 'from' | 'to') => {
    e.stopPropagation()
    if (e.button !== 0) return
    const line = view!.line!
    if (!end && e.shiftKey && line.from) {
      const [from, to] = [periods[i][5] < line.from ? periods[i][5] : line.from, periods[i][6] > line.to! ? periods[i][6] : line.to!]
      return actions.change(name, { do: 'range', from, to })
    }
    const start = end === 'from' ? picked[picked.length - 1] : end ? picked[0] : i
    let to = i
    const layer = e.currentTarget.parentElement!.getBoundingClientRect()
    setSpan([start, i])
    follow(
      e,
      (_dx, _dy, ev) => {
        const x = (ev.clientX - layer.left) / z
        const over = periods.findIndex(([px, , w]) => x < px + w)
        to = over < 0 ? periods.length - 1 : over
        if (end) to = end === 'from' ? Math.min(to, start) : Math.max(to, start)
        setSpan([start, to])
      },
      () => {
        setSpan(null)
        if (!end) range(start, to)
        else if (to !== i) actions.change(name, { do: 'range', from: line.from!, to: line.to!, [end]: periods[to][end === 'from' ? 5 : 6] })
      },
    )
  }
  const scroll = (to: number) => view && engine.scrollSlicer(name, Math.max(0, Math.min(view.past, to)))

  // The wheel scrolls its buttons, and the sheet once they're all there.
  const wheel = useRef<(e: WheelEvent) => void>(undefined)
  wheel.current = (e) => {
    if (!view?.past || e.ctrlKey) return
    const by = Math.sign(e.deltaY || e.deltaX)
    const to = view.first + by
    if (!by || to < 0 || to > view.past) return
    e.preventDefault()
    e.stopPropagation()
    scroll(to)
  }
  useEffect(() => {
    const el = root.current
    const on = (e: WheelEvent) => wheel.current?.(e)
    el?.addEventListener('wheel', on, { passive: false })
    return () => el?.removeEventListener('wheel', on)
  }, [])

  const onKey = (e: ReactKeyboardEvent) => {
    const mod = isMac ? e.metaKey : e.ctrlKey
    const own = e.target === e.currentTarget
    const step = e.shiftKey ? 10 : 1
    const arrows: Record<string, [number, number]> = { ArrowLeft: [rtl ? step : -step, 0], ArrowRight: [rtl ? -step : step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }
    if (mod && e.key.toLowerCase() === 'z') engine.run({ cmd: e.shiftKey ? 'redo' : 'undo' })
    else if (e.key === 'Escape') actions.select(null)
    else if (own && selected && (e.key === 'Delete' || e.key === 'Backspace')) actions.change(name, { do: 'remove' })
    else if (own && selected && arrows[e.key]) {
      const { x, y, w, h } = picture
      actions.change(name, { do: 'place', x: Math.max(0, x + arrows[e.key][0]), y: Math.max(0, y + arrows[e.key][1]), w, h })
    } else if (!own && arrows[e.key]) {
      // Between its buttons, and on to those it has to scroll to.
      const all = [...root.current!.querySelectorAll<HTMLElement>('[data-item]')]
      const forward = e.key === 'ArrowDown' || e.key === 'ArrowRight'
      const next = all[all.indexOf(e.target as HTMLElement) + (forward ? 1 : -1)]
      if (next) next.focus({ preventScroll: true })
      else scroll((view?.first ?? 0) + (forward ? 1 : -1))
    } else return e.stopPropagation()
    e.preventDefault()
    e.stopPropagation()
  }
  const all = view?.slicer?.items ?? []
  return (
    <div
      ref={root}
      className={`sg-slicer ${selected ? 'on' : ''}`}
      role="group"
      aria-label={view?.caption ?? name}
      aria-hidden={copy || undefined}
      tabIndex={copy ? -1 : 0}
      title={view?.locked}
      style={{ insetInlineStart: at.x * z, top: at.y * z, width: at.w * z, height: at.h * z }}
      onPointerEnter={() => setNear(true)}
      onPointerLeave={() => setNear(false)}
      onFocus={() => setWithin(true)}
      onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setWithin(false)}
      onPointerDown={(e) => drag(e, 'move')}
      // The cells under it aren't what's clicked.
      onMouseDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onKeyDown={onKey}
      onContextMenu={(e) => {
        e.preventDefault()
        e.stopPropagation()
        actions.select(name)
        actions.menu(name, e.clientX, e.clientY)
      }}
    >
      <div className="sg-slicer-in" style={{ width: at.w, height: at.h, transform: `scale(${z})` }}>
        {/* The engine's escaped markup, as the cells are. */}
        <div className="sg-shape" style={{ width: at.w, height: at.h }} dangerouslySetInnerHTML={{ __html: html }} />
        {!box && !view?.locked && (
          <>
            {view?.slicer?.buttons.map(([i, x, y, w, h]) => (
              <button
                key={all[i].key}
                type="button"
                data-item=""
                className="sg-slice"
                aria-pressed={all[i].on}
                aria-label={all[i].label}
                title={all[i].label}
                style={{ left: x, top: y, width: w, height: h }}
                onPointerDown={(e) => e.stopPropagation()}
                onClick={(e) => pick(all[i].key, e)}
              />
            ))}
            {periods.map(([x, y, w, h, label, from, , was], i) => {
              const on = span ? i >= Math.min(...span) && i <= Math.max(...span) : was
              return (
                <button
                  key={from}
                  type="button"
                  data-item=""
                  className={`sg-slice ${span && on ? 'in' : ''}`}
                  aria-pressed={on}
                  aria-label={label}
                  title={label}
                  style={{ left: x, top: y - 32, width: w, height: h + 32 }}
                  onPointerDown={(e) => pickPeriods(e, i)}
                  onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), range(i, i))}
                />
              )
            })}
            {view?.line?.from &&
              !span &&
              (['from', 'to'] as const).map((end) => {
                const i = picked[end === 'from' ? 0 : picked.length - 1]
                // Only an end that shows: what's picked can go on past either side.
                if (i === undefined || periods[i][end === 'from' ? 5 : 6] !== view.line![end]) return null
                const [x, y, w, h] = periods[i]
                return <span key={end} className="sg-slice-end" style={{ left: x + (end === 'to' ? w : 0) - 4, top: y, height: h }} onPointerDown={(e) => pickPeriods(e, i, end)} />
              })}
            {view?.header && (
              <div className="sg-slicer-acts" onPointerDown={(e) => e.stopPropagation()}>
                {view.slicer && (
                  <button type="button" className={several ? 'on' : ''} aria-pressed={several} aria-label="Pick several" title="Pick several" onClick={() => setSeveral(!several)}>
                    <ListChecks size={14} />
                  </button>
                )}
                <button
                  type="button"
                  disabled={!view.filtered}
                  aria-label="Clear filter"
                  title="Clear filter"
                  onClick={() => actions.change(name, view.timeline ? { do: 'range', from: null, to: null } : { do: 'pick', keys: null })}
                >
                  <FunnelX size={14} />
                </button>
              </div>
            )}
          </>
        )}
      </div>
      {selected && !engine.readOnly && HANDLES.map((h) => <span key={h} className={`sg-handle ${h}`} onPointerDown={(e) => drag(e, h)} />)}
    </div>
  )
})
