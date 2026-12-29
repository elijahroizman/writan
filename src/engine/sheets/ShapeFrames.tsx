// Pictures and shapes on a sheet: picking them, the frame with their handles, and dragging them.

import { useEffect, useRef, useState } from 'react'
import { cursorFor, handlePlace, HANDLES, resized, turnedTo, type HandleName } from '../frame'
import type { PictureView, SheetsEngine } from './engine'
import type { ShapePlace, ShapesView } from './shapes'

type Point = [x: number, y: number]
type Drag = { from: Point; start: ShapePlace[]; now: ShapePlace[]; handle: HandleName | 'rot' | 'move'; keep: boolean }

/** How far a press has to go to be a drag, in screen pixels. */
const SLACK = 3

/** A right-to-left sheet's pixels go from its right edge. A box turns as it does on screen all the same. */
const mirrored = <T extends { x: number; w: number }>(b: T, rtl: boolean): T => (rtl ? { ...b, x: -b.x - b.w } : b)

export interface ShapeDrags {
  /** The selected ones' boxes, as they're dragged. */
  boxes: ShapePlace[]
  /** The same, but only while one is, for drawing them there. */
  moving: ShapePlace[] | null
  down: (e: React.MouseEvent, id: number, handle?: HandleName | 'rot') => void
}

/** Moving, sizing and turning the selected shapes. `pointAt` gives a place on the sheet, in its pixels. */
export function useShapeDrags({ engine, pictures, selected, rtl, zoom, pointAt, onSelect }: {
  engine: SheetsEngine
  pictures: readonly PictureView[]
  selected: readonly number[]
  rtl: boolean
  zoom: number
  pointAt: (e: { clientX: number; clientY: number }) => Point
  onSelect: (ids: number[]) => void
}): ShapeDrags {
  const [drag, setDrag] = useState<Drag | null>(null)
  const latest = useRef({ drag, pointAt, rtl, zoom })
  latest.current = { drag, pointAt, rtl, zoom }

  const placesOf = (ids: readonly number[]): ShapePlace[] => {
    const known = engine.shapesView(ids)?.shapes
    if (known) return known.map(({ id, x, y, w, h, rot }) => ({ id, x, y, w, h, rot }))
    return pictures.filter((p) => ids.includes(p.id)).map(({ id, x, y, w, h }) => ({ id, x, y, w, h, rot: 0 }))
  }

  const down = (e: React.MouseEvent, id: number, handle?: HandleName | 'rot') => {
    e.stopPropagation()
    if (e.button !== 0) return
    e.preventDefault()
    let ids = [...selected]
    if (!handle) {
      const add = e.shiftKey || e.ctrlKey || e.metaKey
      if (add) ids = ids.includes(id) ? ids.filter((i) => i !== id) : [...ids, id]
      else if (!ids.includes(id)) ids = [id]
      onSelect(ids)
      if (!ids.includes(id)) return
    }
    const start = placesOf(ids)
    // A picture keeps its proportions when it's sized by a corner.
    const keep = engine.shapesView(ids)?.shapes[0]?.is === 'picture'
    const [x, y] = pointAt(e)
    setDrag({ from: [rtl ? -x : x, y], start, now: start, handle: handle ?? 'move', keep })
  }

  const dragging = drag !== null
  useEffect(() => {
    if (!dragging) return
    let moved = false
    const to = (e: MouseEvent, d: Drag): ShapePlace[] => {
      const { pointAt, rtl, zoom } = latest.current
      const [px, y] = pointAt(e)
      const x = rtl ? -px : px
      let [dx, dy] = [x - d.from[0], y - d.from[1]]
      if (!moved && Math.hypot(dx, dy) * zoom < SLACK) return d.start
      moved = true
      const on = d.start.map((b) => mirrored(b, rtl))
      const { handle } = d
      if (handle === 'move') {
        // Shift keeps them level or straight above, as on a slide.
        if (e.shiftKey) [dx, dy] = Math.abs(dx) > Math.abs(dy) ? [dx, 0] : [0, dy]
        return on.map((b) => mirrored({ ...b, x: b.x + dx, y: b.y + dy }, rtl))
      }
      if (handle === 'rot') return on.map((b) => mirrored({ ...b, rot: turnedTo(b, x, y, e.shiftKey) }, rtl))
      return on.map((b) => mirrored(resized(b, handle, dx, dy, d.keep !== e.shiftKey), rtl))
    }
    const move = (e: MouseEvent) => setDrag((d) => d && { ...d, now: to(e, d) })
    const up = (e: MouseEvent) => {
      const d = latest.current.drag
      setDrag(null)
      if (!d) return
      const places = to(e, d)
      if (moved) void engine.loadCommands().then(() => !engine.disposed && engine.changeShapes({ shape: 'place', places }), () => {})
    }
    const cancel = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      setDrag(null)
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
    window.addEventListener('keydown', cancel, true)
    return () => {
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
      window.removeEventListener('keydown', cancel, true)
    }
  }, [dragging, engine])

  return { boxes: drag?.now ?? (selected.length ? placesOf(selected) : []), moving: drag && drag.now !== drag.start ? drag.now : null, down }
}

type Adjusting = NonNullable<ReturnType<SheetsEngine['adjustingShape']>>

/** The yellow handles that change how a shape looks, such as how round its corners are. */
function AdjustHandles({ engine, sheet, id, handles, flipped, z, pointAt }: { engine: SheetsEngine; sheet: number; id: number; handles: ShapesView['handles']; flipped: string; z: number; pointAt: (e: { clientX: number; clientY: number }) => Point }) {
  const [now, setNow] = useState<Adjusting | null>(null)
  const down = (e: React.MouseEvent, handle: number) => {
    e.stopPropagation()
    if (e.button !== 0) return
    e.preventDefault()
    let next: Adjusting | null = null
    const move = (e: MouseEvent) => setNow((next = engine.adjustingShape(sheet, id, handle, ...pointAt(e)) ?? next))
    const up = () => {
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
      setNow(null)
      if (next) engine.changeShapes({ shape: 'adjust', id, values: next.values }, sheet)
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
  }
  return (
    <div className="sg-adjusts" style={{ scale: flipped }}>
      {now && (
        <svg>
          <path d={now.path} transform={`scale(${z})`} vectorEffect="non-scaling-stroke" />
        </svg>
      )}
      {(now?.handles ?? handles).map(([x, y], i) => (
        <span key={i} className="sg-handle adjust" style={{ left: x * z, top: y * z }} onMouseDown={(e) => down(e, i)} />
      ))}
    </div>
  )
}

/** The frames around the selected shapes. One by itself has handles. */
export function ShapeFrames({ engine, sheet, drags, view, z, pointAt }: { engine: SheetsEngine; sheet: number; drags: ShapeDrags; view: ShapesView | null; z: number; pointAt: (e: { clientX: number; clientY: number }) => Point }) {
  const one = drags.boxes.length === 1
  const shape = one ? view?.shapes[0] : null
  return (
    <>
      {drags.boxes.map((b) => (
        <div key={b.id} className="sg-frame" style={{ insetInlineStart: b.x * z, top: b.y * z, width: b.w * z, height: b.h * z, rotate: `${b.rot}deg` }}>
          {one && (
            <div className="sg-frame-handles" dir="ltr">
              {HANDLES.map((h) => (
                <span key={h} className="sg-handle" style={{ ...handlePlace(h, b.w * z, b.h * z), cursor: cursorFor(h, b.rot) }} onMouseDown={(e) => drags.down(e, b.id, h)} />
              ))}
              {shape && !drags.moving && !!view?.handles.length && <AdjustHandles engine={engine} sheet={sheet} id={b.id} handles={view.handles} flipped={`${shape.mirrored[0] ? -1 : 1} ${shape.mirrored[1] ? -1 : 1}`} z={z} pointAt={pointAt} />}
              <span className="sg-handle rot" onMouseDown={(e) => drags.down(e, b.id, 'rot')} />
            </div>
          )}
        </div>
      ))}
    </>
  )
}
