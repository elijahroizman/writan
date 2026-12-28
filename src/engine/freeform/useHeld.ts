import { useEffect, useRef, useState } from 'react'
import type { Point } from './path'

/**
 * Drags one thing at a time. `drag` starts from a press; `moved` gives what it would be, for how many screen pixels
 * the pointer has gone. That's `held` until it's let go, and then `onChange` has it.
 */
export function useHeld<T>(onChange: (now: T) => void) {
  const [held, setHeld] = useState<T | null>(null)
  const stop = useRef<(() => void) | null>(null)
  useEffect(() => () => stop.current?.(), [])
  const drag = (e: React.PointerEvent, moved: (by: Point, ev: PointerEvent) => T) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    stop.current?.()
    const [x0, y0] = [e.clientX, e.clientY]
    let now: T | null = null
    const move = (ev: PointerEvent) => {
      const [dx, dy] = [ev.clientX - x0, ev.clientY - y0]
      if (!now && Math.hypot(dx, dy) <= 3) return
      now = moved([dx, dy], ev)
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
  return { held, drag }
}
