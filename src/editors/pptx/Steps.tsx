import type { ReactNode } from 'react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { SlidesEngine } from '../../engine/slides/engine'
import { showSteps } from './animations/player'
import { playSounds } from './animations/sounds'
import type { AnimationStep } from './animations/steps'

/** A drawn slide shown as it is after `done` animation steps, with step `done` playing if `play`. */
export function Steps({ engine, steps, done, play, children }: { engine: SlidesEngine; steps: readonly AnimationStep[]; done: number; play: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  // Media finishing inside the slide redraws its HTML, dropping the visibility styles. Counting
  // those redraws applies the animation state to the fresh frames without restarting other renders.
  const [drawing, setDrawing] = useState(0)
  useEffect(() => {
    const surface = ref.current?.querySelector('.slide-surface')
    if (!surface) return
    const observer = new MutationObserver(() => setDrawing((n) => n + 1))
    observer.observe(surface, { childList: true })
    return () => observer.disconnect()
  }, [])
  useLayoutEffect(() => {
    if (!ref.current || !steps.length) return
    return showSteps(ref.current, steps, done, play, engine)
  }, [engine, steps, done, play, drawing])
  // Not again when only the drawing is new.
  useEffect(() => (play && done > 0 ? playSounds(engine, steps[done - 1]) : undefined), [engine, steps, done, play])
  return (
    <div ref={ref} style={{ display: 'contents' }}>
      {children}
    </div>
  )
}
