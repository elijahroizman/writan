// Box arithmetic for the PDFium worker, kept apart from it so it runs without PDFium.

import type { Box } from './protocol'

export const overlaps = (a: Box, b: Box, pad = 0) => a.x - pad < b.x + b.w && b.x - pad < a.x + a.w && a.y - pad < b.y + b.h && b.y - pad < a.y + a.h

export const unionBox = (a: Box, b: Box): Box => {
  const x = Math.min(a.x, b.x)
  const y = Math.min(a.y, b.y)
  return { x, y, w: Math.max(a.x + a.w, b.x + b.w) - x, h: Math.max(a.y + a.h, b.y + b.h) - y }
}

const hasNaN = (b: Box) => Number.isNaN(b.x) || Number.isNaN(b.y) || Number.isNaN(b.w) || Number.isNaN(b.h)

/**
 * Joins boxes that touch (within `pad`) until none do, joined boxes included: two boxes that
 * each touch a third end up together, and so does a box that only touches what two others
 * make together. Each result is in the place of the first item in it.
 *
 * Each round finds every touching pair in one sweep from left to right, which only compares
 * boxes that overlap across, and joins them all at once; rounds repeat while joined boxes touch.
 */
export function mergeBoxes<T extends { box: Box }>(items: T[], pad: number, join: (a: T, b: T) => T): T[] {
  let groups = items
  for (;;) {
    const n = groups.length
    const parent = Array.from({ length: n }, (_, i) => i)
    const root = (i: number) => {
      while (parent[i] !== i) i = parent[i] = parent[parent[i]]
      return i
    }
    // A box with a NaN side touches nothing.
    const order = groups.flatMap((g, i) => (hasNaN(g.box) ? [] : [i]))
    order.sort((a, b) => {
      const [p, q] = [groups[a].box.x, groups[b].box.x]
      return p < q ? -1 : p > q ? 1 : a - b
    })
    let merged = false
    let active: number[] = []
    for (const i of order) {
      const b = groups[i].box
      // A box that ends (with the pad) before this one starts can't touch it or any after it.
      active = active.filter((j) => !(groups[j].box.x + groups[j].box.w <= b.x - pad))
      for (const j of active) {
        if (!overlaps(groups[j].box, b, pad)) continue
        const [ri, rj] = [root(i), root(j)]
        if (ri === rj) continue
        parent[Math.max(ri, rj)] = Math.min(ri, rj)
        merged = true
      }
      active.push(i)
    }
    if (!merged) return groups
    // Join each group's members in order, in the place of its first.
    const joined = new Map<number, T>()
    for (let i = 0; i < n; i++) {
      const r = root(i)
      const into = joined.get(r)
      joined.set(r, into ? join(into, groups[i]) : groups[i])
    }
    groups = [...joined.values()]
  }
}
