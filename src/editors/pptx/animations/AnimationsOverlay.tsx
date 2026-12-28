// What animating puts over the slide being edited: the paths of the selected shapes, which can be changed
// there, one being drawn, and the slide with its animations playing.

import { useEffect, useMemo, useRef, useState } from 'react'
import { useEngineSelector } from '../../../engine/selector'
import type { AnimationSequence, Element, SlidesEngine } from '../../../engine/slides/engine'
import { SlideImage } from '../../../engine/slides/SlideImage'
import { Steps } from '../Steps'
import { drawn } from './AnimationsSection'
import { drawnPath, movedHandle, movedPath, movedPoint, readPath, simplified, splitLeg, withoutPoint, writePath, type Path, type Point } from './motionPath'
import { pickedRow, rowsOf, type AnimatingProps, type Row } from './rows'
import { quiet } from './sounds'
import { slideSteps, stepDuration, type AnimationStep } from './steps'
import './animations.css'

/** Where the slide is in the canvas, and how many screen pixels a slide pixel takes. */
export interface CanvasPlace {
  left: number
  top: number
  px: number
}

const NO_LIST: AnimationSequence[] = []

export function AnimationsOverlay({ engine, at, state, onState }: AnimatingProps & { engine: SlidesEngine; at: CanvasPlace }) {
  const { index, revision, list, frames, elements } = useEngineSelector(
    engine,
    (e) => ({ index: e.state.active, revision: e.slides[e.state.active]?.revision ?? 0, list: e.animations(e.state.active), frames: e.state.frames, elements: e.elements }),
    { index: 0, revision: 0, list: NO_LIST, frames: [] as string[], elements: [] as Element[] },
  )
  const rows = rowsOf(list)
  const picked = pickedRow(rows, state.picked, frames)
  const [W, H] = [engine.width, engine.height]
  const els = new Map(elements.map((el) => [el.id, el]))
  const middle = (id: string): Point | null => {
    const el = els.get(id)
    return el ? [el.x + el.width / 2, el.y + el.height / 2] : null
  }
  if (state.playing) return <Playing engine={engine} index={index} revision={revision} list={list} at={at} run={state.playing} onEnd={() => onState({ playing: null })} />
  if (state.drawing) {
    const from = middle(state.drawing.frames[0])
    const finish = (path: Path | null) => {
      const places = path && state.drawing ? drawn(engine, index, state.drawing, writePath(path)) : null
      onState({ drawing: null, ...(places ? { picked: places, playing: { places } } : {}) })
    }
    return from && <Drawing key={index} at={at} size={[W, H]} from={from} onEnd={finish} />
  }
  const shown = rows.filter((r) => r.effect.path && r.effect.frame && frames.includes(r.effect.frame))
  if (!shown.length || engine.state.editing) return null
  return (
    <svg className="motion-paths" style={{ left: at.left, top: at.top, width: W * at.px, height: H * at.px }}>
      {shown.map((r) => {
        const from = middle(r.effect.frame!)
        return (
          from && (
            <PathMarks
              key={r.places[0].join()}
              row={r}
              picked={r === picked}
              from={from}
              size={[W, H]}
              px={at.px}
              onPick={() => onState({ picked: r.places })}
              onChange={(path) => engine.animate(index, { do: 'set', on: r.places, path: writePath(path) })}
            />
          )
        )
      })}
    </svg>
  )
}

/** One shape's path. The picked one's points move by dragging; a double-click on its line adds one, and on a point takes it away. */
function PathMarks({ row, picked, from, size: [W, H], px, onPick, onChange }: { row: Row; picked: boolean; from: Point; size: Point; px: number; onPick: () => void; onChange: (path: Path) => void }) {
  const text = row.effect.path!
  const [held, setHeld] = useState<Path | null>(null)
  const saved = readPath(text)
  const path = held ?? saved
  const place = ([x, y]: Point): Point => [(from[0] + x * W) * px, (from[1] + y * H) * px]
  const stop = useRef<(() => void) | null>(null)
  useEffect(() => () => stop.current?.(), [])
  const drag = (e: React.PointerEvent, moved: (by: Point) => Path) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    onPick()
    const [x0, y0] = [e.clientX, e.clientY]
    let now: Path | null = null
    const move = (ev: PointerEvent) => {
      const [dx, dy] = [ev.clientX - x0, ev.clientY - y0]
      if (!now && Math.hypot(dx, dy) <= 3) return
      now = moved([dx / px / W, dy / px / H])
      setHeld(now)
    }
    const end = (ev: PointerEvent) => {
      stop.current?.()
      setHeld(null)
      if (now && ev.type !== 'pointercancel') onChange(now)
    }
    stop.current = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', end)
      window.removeEventListener('pointercancel', end)
      stop.current = null
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', end)
    window.addEventListener('pointercancel', end)
  }
  const points = [path.from, ...path.legs.map((l) => l.to)]
  // A closed path's last point is its first.
  const ends = path.closed ? points.length - 1 : points.length
  const placed = points.map(place)
  // Drawn by hand, a path has too many points for the curves' handles to help.
  const handles = path.legs.length <= 12
  return (
    // The slide's own clicks and menu aren't for it.
    <g className={`motion-path ${picked ? 'picked' : ''}`} onMouseDown={(e) => (e.preventDefault(), e.stopPropagation())}>
      {picked && handles &&
        path.legs.flatMap((l, i) =>
          l.curve
            ? ([0, 1] as const).map((w) => {
                const [a, b] = [placed[i + w], place(l.curve![w])]
                return <line key={`${i}.${w}`} className="motion-lever" x1={a[0]} y1={a[1]} x2={b[0]} y2={b[1]} />
              })
            : [],
        )}
      <path className="motion-line" d={drawnPath(path, place)} />
      {path.legs.map((_, i) => (
        <path
          key={i}
          className="motion-grab"
          d={drawnPath({ from: points[i], legs: [path.legs[i]], closed: false }, place)}
          onPointerDown={(e) => drag(e, (by) => movedPath(saved, by))}
          onDoubleClick={() => picked && onChange(splitLeg(saved, i))}
        />
      ))}
      {picked && handles &&
        path.legs.flatMap((l, i) =>
          l.curve
            ? ([0, 1] as const).map((w) => {
                const [x, y] = place(l.curve![w])
                return <circle key={`${i}.${w}`} className="motion-handle" cx={x} cy={y} r={3.5} onPointerDown={(e) => drag(e, (by) => movedHandle(saved, i, w, by))} />
              })
            : [],
        )}
      {placed.slice(0, ends).map(([x, y], i) => {
        // Where the shape itself is, dragging moves the shape.
        const still = !picked || (i === 0 && Math.hypot(...path.from) < 0.005)
        return (
          <rect
            key={i}
            className={`motion-point ${still ? 'still' : ''}`}
            x={x - 4}
            y={y - 4}
            width={8}
            height={8}
            onPointerDown={(e) => drag(e, (by) => movedPoint(saved, i, by))}
            onDoubleClick={() => onChange(withoutPoint(saved, i))}
          />
        )
      })}
    </g>
  )
}

/** A path drawn from a shape's middle: a click adds a point, dragging draws, and a double-click or Enter ends it. */
function Drawing({ at: { left, top, px }, size: [W, H], from, onEnd }: { at: CanvasPlace; size: Point; from: Point; onEnd: (path: Path | null) => void }) {
  const box = useRef<SVGSVGElement>(null)
  const [points, setPoints] = useState<Point[]>([])
  const [pointer, setPointer] = useState<Point | null>(null)
  const stroke = useRef<{ x: number; y: number; points: Point[] } | null>(null)
  const latest = useRef(points)
  latest.current = points
  const end = useRef(onEnd)
  end.current = onEnd
  const finish = () => {
    const legs = latest.current.map((to) => ({ to }))
    end.current(legs.length ? { from: [0, 0], legs, closed: false } : null)
  }
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Enter') finish()
      else if (e.key === 'Escape') end.current(null)
      else if (e.key === 'Backspace') setPoints((p) => p.slice(0, -1))
      else return
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    window.addEventListener('keydown', key, true)
    return () => window.removeEventListener('keydown', key, true)
  }, [])
  const point = (e: React.PointerEvent): Point => {
    const r = box.current!.getBoundingClientRect()
    return [((e.clientX - r.left) / px - from[0]) / W, ((e.clientY - r.top) / px - from[1]) / H]
  }
  const place = ([x, y]: Point): Point => [(from[0] + x * W) * px, (from[1] + y * H) * px]
  const all: Point[] = [...points, ...(stroke.current?.points ?? []), ...(pointer ? [pointer] : [])]
  return (
    <svg
      ref={box}
      className="motion-paths drawing"
      style={{ left, top, width: W * px, height: H * px }}
      onMouseDown={(e) => (e.preventDefault(), e.stopPropagation())}
      onContextMenu={(e) => (e.preventDefault(), e.stopPropagation())}
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.currentTarget.setPointerCapture(e.pointerId)
        stroke.current = { x: e.clientX, y: e.clientY, points: [] }
      }}
      onPointerMove={(e) => {
        const s = stroke.current
        const p = point(e)
        if (s && (s.points.length || Math.hypot(e.clientX - s.x, e.clientY - s.y) > 4)) s.points.push(p)
        setPointer(p)
      }}
      onPointerUp={(e) => {
        const s = stroke.current
        stroke.current = null
        if (!s) return
        if (s.points.length) return setPoints((was) => [...was, ...simplified(s.points, 0.004)])
        // The second press of a double-click is where the first was.
        const [x, y] = point(e)
        const last = points.at(-1)
        if (!last || Math.hypot((x - last[0]) * W, (y - last[1]) * H) * px > 4) setPoints([...points, [x, y]])
      }}
      onDoubleClick={finish}
    >
      <g className="motion-path picked">
        <path className="motion-line" d={drawnPath({ from: [0, 0], legs: all.map((to) => ({ to })), closed: false }, place)} />
        {[[0, 0] as Point, ...points].map((p, i) => {
          const [x, y] = place(p)
          return <rect key={i} className="motion-point still" x={x - 4} y={y - 4} width={8} height={8} />
        })}
      </g>
    </svg>
  )
}

/** A moment between one click's animations and the next one's, and before the slide is back. */
const PAUSE = 400

/** The slide with its animations playing over it, all of them or some. A click or a key ends it. */
function Playing({ engine, index, revision, list, at: { left, top, px }, run, onEnd }: {
  engine: SlidesEngine
  index: number
  revision: number
  list: readonly AnimationSequence[]
  at: CanvasPlace
  run: NonNullable<AnimatingProps['state']['playing']>
  onEnd: () => void
}) {
  // The list as it was asked for: what changes meanwhile ends it, and another run starts over.
  const steps = useMemo<AnimationStep[]>(() => {
    const { places } = run
    if (!places) {
      const { main, triggered } = slideSteps(list)
      return [...main, ...triggered]
    }
    const some = places.flatMap(([s, i]) => list[s]?.effects[i] ?? []).map((e, i) => ({ ...e, delayMs: i ? e.delayMs : 0 }))
    return slideSteps([{ effects: some }]).main.slice()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [run])
  const [progress, setProgress] = useState({ run, done: 1 })
  const done = progress.run === run ? progress.done : 1
  const end = useRef(onEnd)
  end.current = onEnd
  useEffect(() => quiet, [])
  const asked = useRef({ run, index, revision })
  useEffect(() => {
    if (asked.current.run !== run) asked.current = { run, index, revision }
    else if (index !== asked.current.index || revision !== asked.current.revision) end.current()
  }, [run, index, revision])
  useEffect(() => {
    const timer = window.setTimeout(() => (done < steps.length ? setProgress({ run, done: done + 1 }) : end.current()), steps.length ? stepDuration(steps[done - 1]) + PAUSE : 0)
    return () => window.clearTimeout(timer)
  }, [done, steps, run])
  useEffect(() => {
    const stop = () => end.current()
    window.addEventListener('pointerdown', stop, true)
    window.addEventListener('keydown', stop, true)
    return () => {
      window.removeEventListener('pointerdown', stop, true)
      window.removeEventListener('keydown', stop, true)
    }
  }, [])
  return (
    <div className="sc-slide" data-animating="" style={{ left, top, width: engine.width * px, height: engine.height * px }}>
      <Steps engine={engine} steps={steps} done={done} play>
        <SlideImage engine={engine} index={index} revision={revision} width={engine.width * px} lazy={false} />
      </Steps>
    </div>
  )
}
