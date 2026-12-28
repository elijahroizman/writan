import { useEffect, useMemo } from 'react'
import { DrawPath, type PagePlace } from '../freeform/DrawPath'
import { EditPoints } from '../freeform/EditPoints'
import { stopFreeform, useFreeformIn } from '../freeform/freeform'
import type { Path, Point } from '../freeform/path'
import { intoBox, outOfBox } from '../frame'
import type { SlidesEngine } from './engine'

/** What drawing a freeform, or editing the points of the shape selected, puts over the slide. */
export function SlideFreeform({ engine, at, slide, revision, frames, editing, onDrawn }: { engine: SlidesEngine; at: PagePlace; slide: string | null; revision: number; frames: string[]; editing: boolean; onDrawn: () => void }) {
  const { tool, pointsOf } = useFreeformIn(engine)
  const size: Point = [engine.width, engine.height]
  const points = useMemo(
    () => (pointsOf && frames.length === 1 && frames[0] === pointsOf && !editing ? engine.shapePoints(pointsOf) : null),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [engine, pointsOf, frames, editing, slide, revision],
  )
  useEffect(() => {
    if (pointsOf && !points) stopFreeform()
  }, [pointsOf, points])
  if (tool) {
    const end = (path: Path | null) => {
      stopFreeform()
      if (path) engine.run({ cmd: 'insertFreeform', shape: [{ lines: [path] }] })
      onDrawn()
    }
    return <DrawPath key={slide} tool={tool} at={at} size={size} onEnd={end} />
  }
  if (!points) return null
  const { shape, box } = points
  return (
    <EditPoints key={pointsOf} shape={shape} at={at} size={size} place={(p) => outOfBox(box, p)} find={(p) => intoBox(box, p)} onChange={(shape) => engine.run({ cmd: 'points', id: Number(pointsOf), shape })} onEnd={stopFreeform} />
  )
}
