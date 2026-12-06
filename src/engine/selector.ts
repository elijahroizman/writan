// Fine-grained React subscriptions for document engines: components subscribe only to the slice
// they read, comparing snapshots structurally so unrelated caret/selection ticks skip re-renders.

import { useLayoutEffect, useRef, useSyncExternalStore } from 'react'

export interface SubscribableEngine {
  subscribe: (f: () => void) => () => void
  tick: number
}

const NO_SUB = () => () => {}

function isPlainObject(v: object): boolean {
  const proto = Object.getPrototypeOf(v)
  return proto === Object.prototype || proto === null
}

/**
 * Structural equality for selector snapshots: primitives by `Object.is`, arrays and plain objects
 * recursively (up to depth 4 so nested tuples like `image.crop` or `text.rects` stay stable).
 */
export function selectorEqual(a: unknown, b: unknown, depth = 0): boolean {
  if (Object.is(a, b)) return true
  if (depth >= 4 || !a || !b || typeof a !== 'object' || typeof b !== 'object') return false
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false
    for (let i = 0; i < a.length; i++) {
      if (!selectorEqual(a[i], b[i], depth + 1)) return false
    }
    return true
  }
  if (Array.isArray(b) || !isPlainObject(a) || !isPlainObject(b)) return false
  const ka = Object.keys(a)
  const kb = Object.keys(b)
  if (ka.length !== kb.length) return false
  const ao = a as Record<string, unknown>
  const bo = b as Record<string, unknown>
  for (let i = 0; i < ka.length; i++) {
    const k = ka[i]
    if (!Object.prototype.hasOwnProperty.call(bo, k) || !selectorEqual(ao[k], bo[k], depth + 1)) return false
  }
  return true
}

/**
 * Subscribes to a slice of `engine`: re-renders only when `pick(engine)` produces a value not
 * structurally equal to the previous snapshot. Each render binds its own `snapshot` closure to
 * its own `pick` without mutating refs during render, so suspended concurrent renders never
 * corrupt the committed subscription and closed-over prop changes recompute immediately.
 */
export function useEngineSelector<E extends SubscribableEngine, T>(
  engine: E | null,
  pick: (engine: E) => T,
  fallback: T,
): T {
  const committed = useRef<{ engine: E; value: T } | null>(null)
  let localTick = -1
  let localValue: T = fallback
  let hasLocal = false
  const snapshot = () => {
    if (!engine) return fallback
    if (hasLocal && localTick === engine.tick) return localValue
    const value = pick(engine)
    const hasPrev = hasLocal || committed.current?.engine === engine
    const prev = hasLocal ? localValue : committed.current?.value
    if (hasPrev && selectorEqual(prev, value)) {
      localTick = engine.tick
      localValue = prev as T
      hasLocal = true
      return localValue
    }
    localTick = engine.tick
    localValue = value
    hasLocal = true
    return value
  }
  const selected = useSyncExternalStore(engine?.subscribe ?? NO_SUB, snapshot)
  useLayoutEffect(() => {
    committed.current = engine ? { engine, value: selected } : null
  }, [engine, selected])
  return selected
}
