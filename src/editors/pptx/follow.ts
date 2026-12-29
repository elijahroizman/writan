import type { SlidesEngine } from '../../engine/slides/engine'
import type { SlideInfo } from './types'

/**
 * Finds the slides at `indexes` of `was` in the deck as it is by then: someone else can move them while a menu is open or a
 * drag is going on. Lowest first, without those that are gone.
 */
export function follow(engine: SlidesEngine, was: readonly SlideInfo[], indexes: readonly number[]) {
  const ids = indexes.map((i) => was[i].id)
  return () => {
    const now = engine.slides
    const at = ids.map((id, n) => {
      const found = now.findIndex((s) => s.id === id)
      if (found >= 0 || !id.startsWith('new-') || now.length !== was.length) return found
      // A slide without a name in the file yet gets another id with each change to it. That's only in a deck nobody shares,
      // so it's still where it was.
      return was.some((s) => s.id === now[indexes[n]].id) ? -1 : indexes[n]
    })
    return at.filter((i) => i >= 0).sort((a, b) => a - b)
  }
}
