import { useEffect, useRef, useState } from 'react'
import { PopoverMenu, type MenuEntry } from '../../components/ui'
import type { PagePlace } from './DrawPath'
import { typingElsewhere, type Freeform } from './freeform'
import { closedUp, drawnPath, leversAt, movedLever, movedPoint, nearestShare, opened, pointAt, pointCount, pointKind, splitLeg, withLegCurved, withoutLeg, withoutPoint, withPointKind, type Path, type Point, type PointKind } from './path'
import { useHeld } from './useHeld'
import './freeform.css'

/** One of a shape's points: of which of its paths, and which line of that. */
interface Spot {
  part: number
  line: number
  point: number
}

const KEYS: Record<string, Point> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }

/** With one of a shape's lines something else, several or none. */
const withLine = (shape: Freeform[], { part, line }: Spot, to: Path[]): Freeform[] =>
  shape.map((f, i) => (i === part ? { ...f, lines: f.lines.flatMap((l, j) => (j === line ? to : [l])) } : f)).filter((f) => f.lines.length)

/**
 * A shape's points over its page. Dragging moves one, or the handles of the one picked, which bend its curves. Dragging
 * or double-clicking the outline adds one, and Delete or a double-click takes one away. The rest is in a menu.
 * `place` says where on the page a point of the shape is, and `find` the other way around.
 */
export function EditPoints({ shape, at: { left, top, px }, size: [W, H], place, find, onChange, onEnd }: {
  shape: Freeform[]
  at: PagePlace
  size: Point
  place: (p: Point) => Point
  find: (p: Point) => Point
  onChange: (shape: Freeform[]) => void
  onEnd: () => void
}) {
  const box = useRef<SVGSVGElement>(null)
  const { held, drag } = useHeld(onChange)
  const [picked, setPicked] = useState<Spot | null>(null)
  /** Whether the picked point's handles were set free, which can't be told from where they are. */
  const [free, setFree] = useState(false)
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null)
  const shown = held ?? shape
  /** The line a point is on, unless it's gone meanwhile. */
  const lineAt = (s: Spot, of = shape): Path | undefined => {
    const line = of[s.part]?.lines[s.line]
    return line && s.point < pointCount(line) ? line : undefined
  }
  const pick = (s: Spot | null) => {
    if (s?.part !== picked?.part || s?.line !== picked?.line || s?.point !== picked?.point) setFree(false)
    setPicked(s)
  }
  const screen = (p: Point): Point => {
    const [x, y] = place(p)
    return [x * px, y * px]
  }
  /** Where on the shape a place on the screen is. */
  const under = (e: { clientX: number; clientY: number }): Point => {
    const r = box.current!.getBoundingClientRect()
    return find([(e.clientX - r.left) / px, (e.clientY - r.top) / px])
  }
  /** A point of the shape, so many screen pixels away. */
  const moved = (p: Point, [dx, dy]: Point): Point => {
    const [x, y] = place(p)
    return find([x + dx / px, y + dy / px])
  }
  const movePoint = (line: Path, i: number, by: Point) => {
    const p = pointAt(line, i)
    const to = moved(p, by)
    return movedPoint(line, i, [to[0] - p[0], to[1] - p[1]])
  }
  const remove = (s: Spot) => {
    const line = lineAt(s)
    if (!line) return
    const less = withoutPoint(line, s.point)
    const rest = withLine(shape, s, less === line ? [] : [less])
    pick(null)
    if (rest.length) onChange(rest)
  }
  const keys = (e: KeyboardEvent) => {
    if (menu) return false
    if (e.key === 'Escape') onEnd()
    else if (e.key === 'Delete' || e.key === 'Backspace') picked && remove(picked)
    else if (KEYS[e.key]) {
      const line = picked && lineAt(picked)
      const far = (e.shiftKey ? 10 : 1) * px
      if (line) onChange(withLine(shape, picked, [movePoint(line, picked.point, [KEYS[e.key][0] * far, KEYS[e.key][1] * far])]))
    } else return false
    return true
  }
  const latest = useRef(keys)
  latest.current = keys
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (typingElsewhere(e) || !latest.current(e)) return
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    window.addEventListener('keydown', key, true)
    return () => window.removeEventListener('keydown', key, true)
  }, [])
  const openMenu = (e: React.MouseEvent, s: Spot, items: MenuEntry[]) => {
    e.preventDefault()
    e.stopPropagation()
    const line = lineAt(s)!
    const set = (label: string, ...to: Path[]): MenuEntry => ({ label, separatorBefore: true, onSelect: () => (pick(null), onChange(withLine(shape, s, to))) })
    const path = line.closed ? set('Open path', opened(line, s.point)) : set('Close path', closedUp(line))
    setMenu({ x: e.clientX, y: e.clientY, items: [...items, path, { label: 'Stop editing points', separatorBefore: true, onSelect: onEnd }] })
  }
  const pointMenu = (e: React.MouseEvent, s: Spot) => {
    const line = lineAt(s)!
    pick(s)
    const kind = (label: string, kind: 'smooth' | 'straight'): MenuEntry => ({
      label,
      separatorBefore: kind === 'smooth',
      onSelect: () => (setFree(false), onChange(withLine(shape, s, [withPointKind(line, s.point, kind)]))),
    })
    const between = leversAt(line, s.point).every(Boolean)
    openMenu(e, s, [
      { label: 'Delete point', onSelect: () => remove(s) },
      ...(between ? [kind('Smooth point', 'smooth'), kind('Straight point', 'straight'), { label: 'Corner point', onSelect: () => setFree(true) }] : []),
    ])
  }
  const legMenu = (e: React.MouseEvent, s: Spot) => {
    const line = lineAt(s)!
    const p = under(e)
    const rest = withLine(shape, s, withoutLeg(line, s.point))
    openMenu(e, s, [
      { label: 'Add point', onSelect: () => addPoint(s, p) },
      { label: 'Delete segment', disabled: !rest.length, onSelect: () => (pick(null), onChange(rest)) },
      { label: 'Straight segment', separatorBefore: true, disabled: !line.legs[s.point].curve, onSelect: () => onChange(withLine(shape, s, [withLegCurved(line, s.point, false)])) },
      { label: 'Curved segment', disabled: !!line.legs[s.point].curve, onSelect: () => (pick(s), onChange(withLine(shape, s, [withLegCurved(line, s.point, true)]))) },
    ])
  }
  const split = (s: Spot, p: Point) => splitLeg(lineAt(s)!, s.point, nearestShare(lineAt(s)!, s.point, p))
  const addPoint = (s: Spot, p: Point) => {
    pick({ ...s, point: s.point + 1 })
    onChange(withLine(shape, s, [split(s, p)]))
  }
  const dragLever = (e: React.PointerEvent, s: Spot, side: 0 | 1) => {
    const line = lineAt(s)!
    const from = leversAt(line, s.point)[side]!
    const own = free ? 'corner' : pointKind(line, s.point)
    drag(e, (by, ev) => {
      const kind: PointKind = ev.shiftKey ? 'smooth' : ev.ctrlKey || ev.metaKey ? 'straight' : ev.altKey ? 'corner' : own
      return withLine(shape, s, [movedLever(line, s.point, side, moved(from, by), kind)])
    })
  }
  const line = picked && lineAt(picked, shown)
  const levers = line ? leversAt(line, picked.point).map((h) => h && screen(h)) : []
  const spots = shown.flatMap((f, part) => f.lines.flatMap((l, line) => Array.from({ length: pointCount(l) }, (_, point) => ({ part, line, point, path: l }))))
  const isPicked = (s: Spot) => s.part === picked?.part && s.line === picked.line && s.point === picked.point
  return (
    <>
      <svg ref={box} className="path-marks" style={{ left, top, width: W * px, height: H * px }} onMouseDown={(e) => (e.preventDefault(), e.stopPropagation())}>
        <g className="path-shape picked">
          {shown.map((f, part) =>
            f.lines.map((l, line) => (
              <g key={`${part}.${line}`}>
                <path className="path-line" d={drawnPath(l, screen)} />
                {l.legs.map((leg, point) => {
                  const s = { part, line, point }
                  return (
                    <path
                      key={point}
                      className="path-grab"
                      d={drawnPath({ from: pointAt(l, point), legs: [leg], closed: false }, screen)}
                      onPointerDown={(e) => {
                        const more = split(s, under(e))
                        pick(null)
                        drag(e, (by) => (pick({ ...s, point: point + 1 }), withLine(shape, s, [movePoint(more, point + 1, by)])))
                      }}
                      onDoubleClick={(e) => addPoint(s, under(e))}
                      onContextMenu={(e) => legMenu(e, s)}
                    />
                  )
                })}
              </g>
            )),
          )}
          {levers.map((h, side) => {
            if (!h) return null
            const [x, y] = screen(pointAt(line!, picked!.point))
            return <line key={side} className="path-lever" x1={x} y1={y} x2={h[0]} y2={h[1]} />
          })}
          {levers.map((h, side) => h && <circle key={side} className="path-handle" cx={h[0]} cy={h[1]} r={3.5} onPointerDown={(e) => dragLever(e, picked!, side as 0 | 1)} />)}
          {spots.map(({ path, ...s }) => {
            const [x, y] = screen(pointAt(path, s.point))
            return (
              <rect
                key={`${s.part}.${s.line}.${s.point}`}
                className={`path-point ${isPicked(s) ? 'on' : ''}`}
                x={x - 4}
                y={y - 4}
                width={8}
                height={8}
                onPointerDown={(e) => {
                  if (e.button === 0) pick(s)
                  drag(e, (by) => withLine(shape, s, [movePoint(lineAt(s)!, s.point, by)]))
                }}
                onDoubleClick={() => remove(s)}
                onContextMenu={(e) => pointMenu(e, s)}
              />
            )
          })}
        </g>
      </svg>
      {menu && (
        // Its clicks aren't the page's, which would end this.
        <div onMouseDown={(e) => e.stopPropagation()}>
          <PopoverMenu anchor={menu} items={menu.items} onClose={() => setMenu(null)} />
        </div>
      )}
    </>
  )
}
