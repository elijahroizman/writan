// Pictures and shapes on a sheet: the frame with their handles, and adjustment handles.

import { useState } from 'react'
import { cursorFor, handlePlace, HANDLES } from '../frame'
import type { SheetsEngine } from './engine'
import type { ShapeDrags } from './shapeDrags'
import type { ShapesView } from './shapes'

export { useShapeDrags, type ShapeDrags } from './shapeDrags'

type Point = [x: number, y: number]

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
