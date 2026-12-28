import { useEffect, useRef, useState } from 'react'
import { typingElsewhere, type DrawTool } from './freeform'
import { closedUp, drawnPath, fitted, pointAt, smoothed, type Leg, type Path, type Point } from './path'
import './freeform.css'

/** Where a page is in what scrolls it, and how many screen pixels one of its own takes. */
export interface PagePlace {
  left: number
  top: number
  px: number
}

/** How near the start, in screen pixels, a path is closed. */
const NEAR = 8

/**
 * A path drawn over a page, in the page's pixels. With `freeform` a click adds a point and dragging draws, with
 * `curve` it bends through the points clicked, and `scribble` is one drag. A double-click or Enter ends it, and a click
 * where it starts closes it. One that starts `from` a place stays open.
 */
export function DrawPath({ tool, at: { left, top, px }, size: [W, H], from, onEnd }: { tool: DrawTool; at: PagePlace; size: Point; from?: Point; onEnd: (path: Path | null) => void }) {
  const box = useRef<SVGSVGElement>(null)
  const [start, setStart] = useState<Point | null>(from ?? null)
  /** What each click and drag added. */
  const [steps, setSteps] = useState<Leg[][]>([])
  const [pointer, setPointer] = useState<Point | null>(null)
  const stroke = useRef<{ points: Point[]; first: boolean; moved: boolean } | null>(null)
  const built = (more: Leg[] = [], closed = false): Path => {
    const legs = [...steps.flat(), ...more]
    const path = { from: start!, legs, closed: false }
    if (tool === 'curve') return smoothed([start!, ...legs.map((l) => l.to)], closed)
    return closed ? closedUp(path) : path
  }
  const finish = (path: Path | null) => onEnd(path?.legs.length ? path : null)
  const keys = { Enter: () => finish(start && built()), Escape: () => onEnd(null), Backspace: () => (steps.length || from ? setSteps(steps.slice(0, -1)) : setStart(null)) }
  const latest = useRef(keys)
  latest.current = keys
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const act = latest.current[e.key as keyof typeof keys]
      if (!act || typingElsewhere(e)) return
      act()
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    window.addEventListener('keydown', key, true)
    return () => window.removeEventListener('keydown', key, true)
  }, [])
  const point = (e: React.PointerEvent): Point => {
    const r = box.current!.getBoundingClientRect()
    return [(e.clientX - r.left) / px, (e.clientY - r.top) / px]
  }
  const near = (a: Point, b: Point, screen: number) => Math.hypot(a[0] - b[0], a[1] - b[1]) * px <= screen
  const place = ([x, y]: Point): Point => [x * px, y * px]
  /** Whether what's drawn closes when it ends at `p`. */
  const closes = (p: Point, points: number) => !from && !!start && points > 2 && near(p, start, NEAR)
  const drawn = stroke.current?.moved ? stroke.current.points.map((to) => ({ to })) : pointer && tool !== 'scribble' ? [{ to: pointer }] : []
  const live = start && built(drawn)
  const count = steps.flat().length + 1
  const corners = start ? [start, ...steps.map((s) => s[s.length - 1].to)] : []
  const closing = !!pointer && closes(pointer, count + (stroke.current?.points.length ?? 0))
  const hand = 1.5 / px
  return (
    <svg
      ref={box}
      className="path-marks drawing"
      style={{ left, top, width: W * px, height: H * px }}
      onMouseDown={(e) => (e.preventDefault(), e.stopPropagation())}
      onContextMenu={(e) => (e.preventDefault(), e.stopPropagation())}
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.currentTarget.setPointerCapture(e.pointerId)
        const p = point(e)
        stroke.current = { points: [p], first: !start, moved: false }
        if (!start) setStart(p)
      }}
      onPointerMove={(e) => {
        const s = stroke.current
        const p = point(e)
        if (s && tool !== 'curve' && (s.moved || !near(p, s.points[0], 4))) {
          s.moved = true
          s.points.push(p)
        }
        setPointer(p)
      }}
      onPointerCancel={() => (stroke.current = null)}
      onPointerUp={() => {
        const s = stroke.current
        stroke.current = null
        if (!s || !start) return
        const [p] = s.points
        if (s.moved) {
          const { legs } = fitted(s.points, hand)
          const step = s.first || near(p, pointAt({ from: start, legs: steps.flat(), closed: false }, count - 1), 4) ? legs : [{ to: p }, ...legs]
          if (closes(s.points[s.points.length - 1], count + s.points.length)) {
            step[step.length - 1] = { ...step[step.length - 1], to: start }
            return finish(built(step, true))
          }
          return tool === 'scribble' ? finish(built(step)) : setSteps([...steps, step])
        }
        if (tool === 'scribble') return setStart(null)
        if (closes(p, count)) return finish(built([], true))
        // The second press of a double-click is where the first was.
        if (!s.first && !near(p, corners[corners.length - 1], 4)) setSteps([...steps, [{ to: p }]])
      }}
      onDoubleClick={() => finish(start && built())}
    >
      <rect x={-left} y={-top} width={W * px + 2 * left} height={H * px + 2 * top} fill="transparent" />
      <g className="path-shape picked">
        {live && <path className="path-line" d={drawnPath(live, place)} />}
        {corners.map((p, i) => {
          const [x, y] = place(p)
          return <rect key={i} className={`path-point still ${i === 0 && closing ? 'closing' : ''}`} x={x - 4} y={y - 4} width={8} height={8} />
        })}
      </g>
    </svg>
  )
}
