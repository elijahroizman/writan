// The notes that always show, over the cells: each in its box, with a line to its cell. One can be dragged,
// and made another size once its cell is picked.

import { memo, useRef } from 'react'
import type { CellComment, Geometry, SheetsEngine } from './engine'
import { type NoteBox, noteAnchor, noteBox, noteFill, NoteText } from './noteLook'

/** A note being moved or resized, and its box so far. */
export type NoteDrag = { id: string; box: NoteBox } | null

const HANDLES = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w']

export const SheetNotes = memo(function SheetNotes({
  engine,
  notes,
  g,
  z,
  active,
  drag,
  reaches,
  onDrag,
  onPick,
  onMenu,
}: {
  engine: SheetsEngine
  notes: CellComment[]
  /** Goes up as pictures arrive. */
  mediaVersion: number
  g: Geometry
  z: number
  /** The picked cell's. */
  active: string | null
  drag: NoteDrag
  /** Whether a box shows in the part of the grid these are in. */
  reaches: (box: NoteBox) => boolean
  onDrag: (drag: NoteDrag) => void
  onPick: (note: CellComment) => void
  onMenu: (x: number, y: number) => void
}) {
  const from = useRef<{ id: string; handle: string; x: number; y: number; box: NoteBox; now: NoteBox } | null>(null)
  const down = (e: React.PointerEvent, c: CellComment, handle: string) => {
    e.stopPropagation()
    if (e.button !== 0) return
    onPick(c)
    if (engine.readOnly) return
    e.currentTarget.setPointerCapture(e.pointerId)
    const box = noteBox(g, c)
    from.current = { id: c.id, handle, x: e.clientX, y: e.clientY, box, now: box }
  }
  const move = (e: React.PointerEvent) => {
    const d = from.current
    if (!d) return
    e.stopPropagation()
    const dx = ((e.clientX - d.x) / z) * (g.rtl ? -1 : 1)
    const dy = (e.clientY - d.y) / z
    const { x, y, w, h } = d.box
    const [end, start] = g.rtl ? ['w', 'e'] : ['e', 'w']
    const now = { x, y, w, h }
    if (d.handle === 'move') Object.assign(now, { x: Math.max(0, x + dx), y: Math.max(0, y + dy) })
    if (d.handle !== 'move' && d.handle.includes(end)) now.w = Math.max(20, w + dx)
    if (d.handle.includes('s')) now.h = Math.max(14, h + dy)
    if (d.handle !== 'move' && d.handle.includes(start)) {
      now.w = Math.max(20, Math.min(x + w, w - dx))
      now.x = x + w - now.w
    }
    if (d.handle.includes('n')) {
      now.h = Math.max(14, Math.min(y + h, h - dy))
      now.y = y + h - now.h
    }
    d.now = now
    onDrag({ id: d.id, box: now })
  }
  const up = (c: CellComment, put: boolean) => {
    const d = from.current
    from.current = null
    if (!d) return
    onDrag(null)
    if (put && (['x', 'y', 'w', 'h'] as const).some((k) => Math.round(d.now[k]) !== Math.round(d.box[k]))) {
      engine.comment(engine.state.sheet, { do: 'place', on: c.id, anchor: noteAnchor(g, c, d.now) })
    }
  }
  return notes.map((c) => {
    const box = drag?.id === c.id ? drag.box : noteBox(g, c)
    const [cx, cy] = [g.x(c.end[1] + 1), g.y(c.row)]
    const bx = box.x > cx ? box.x : Math.min(cx, box.x + box.w)
    const by = Math.max(box.y, Math.min(cy, box.y + box.h))
    const line = { x: Math.min(cx, bx), y: Math.min(cy, by), w: Math.abs(bx - cx), h: Math.abs(by - cy) }
    const [x, y] = [Math.min(box.x, line.x), Math.min(box.y, line.y)]
    if (!reaches({ x, y, w: Math.max(box.x + box.w, line.x + line.w) - x, h: Math.max(box.y + box.h, line.y + line.h) - y })) return null
    const falls = bx > cx === by > cy
    const on = active === c.id
    const picture = c.look?.picture && engine.media.url(c.look.picture[0])
    const behind = picture ? { backgroundImage: `url("${picture}")`, backgroundSize: c.look?.picture?.[1] ? undefined : '100% 100%' } : undefined
    return (
      <div key={c.id}>
        <svg className="sg-note-line" style={{ insetInlineStart: line.x * z, top: line.y * z, width: line.w * z + 1, height: line.h * z + 1, transform: g.rtl ? 'scaleX(-1)' : undefined }} aria-hidden="true">
          <line x1={0} x2={line.w * z} y1={falls ? 0 : line.h * z} y2={falls ? line.h * z : 0} />
        </svg>
        <div
          className={`sg-note ${on ? 'on' : ''}`}
          role="note"
          style={{ insetInlineStart: box.x * z, top: box.y * z, width: box.w * z, height: box.h * z }}
          onPointerDown={(e) => down(e, c, 'move')}
          onPointerMove={move}
          onPointerUp={() => up(c, true)}
          onPointerCancel={() => up(c, false)}
          // The cells keep the keyboard, and aren't picked under it.
          onMouseDown={(e) => {
            e.preventDefault()
            e.stopPropagation()
          }}
          onContextMenu={(e) => {
            e.preventDefault()
            e.stopPropagation()
            onPick(c)
            onMenu(e.clientX, e.clientY)
          }}
        >
          <div className="sg-note-text" style={{ width: box.w, height: box.h, transform: `scale(${z})`, backgroundColor: noteFill(c), ...behind }}>
            <NoteText note={c} named />
          </div>
          {on && !engine.readOnly && HANDLES.map((h) => <span key={h} className={`sg-handle ${h}`} onPointerDown={(e) => down(e, c, h)} />)}
        </div>
      </div>
    )
  })
})
