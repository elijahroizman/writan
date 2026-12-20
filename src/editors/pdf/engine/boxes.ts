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

type Figure = { box: Box; count: number; blocks: number }
type Bounds = { left: number; top: number; right: number; bottom: number; maxLeft: number; minRight: number; first: number }

// Group nearby boxes by horizontal band and then x. Store the bounds of each
// range so a search can skip whole bands or runs of boxes along a row.
// Leaves keep their original indices even when a figure grows or disappears.
function indexBoxes(boxes: Box[]) {
  const order = boxes.map((_, i) => i).sort((a, b) =>
    Math.floor(boxes[a].y / 64) - Math.floor(boxes[b].y / 64) || boxes[a].x - boxes[b].x)
  const base = 2 ** Math.ceil(Math.log2(Math.max(1, boxes.length)))
  const leaves: number[] = []
  const tree: (Bounds | undefined)[] = new Array(2 * base)
  const bounds = (b: Box, first: number): Bounds => ({
    left: b.x, top: b.y, right: b.x + b.w, bottom: b.y + b.h, maxLeft: b.x, minRight: b.x + b.w, first,
  })
  const refresh = (node: number) => {
    const a = tree[node * 2]
    const b = tree[node * 2 + 1]
    tree[node] = !a ? b : !b ? a : {
      left: Math.min(a.left, b.left), top: Math.min(a.top, b.top),
      right: Math.max(a.right, b.right), bottom: Math.max(a.bottom, b.bottom),
      maxLeft: Math.max(a.maxLeft, b.maxLeft), minRight: Math.min(a.minRight, b.minRight),
      first: Math.min(a.first, b.first),
    }
  }
  order.forEach((i, k) => {
    leaves[i] = base + k
    tree[base + k] = bounds(boxes[i], i)
  })
  for (let node = base - 1; node; node--) refresh(node)
  const update = (i: number, box?: Box) => {
    let node = leaves[i]
    tree[node] = box && bounds(box, i)
    while (node > 1) {
      node >>= 1
      refresh(node)
    }
  }
  // For text any matching leaf suffices. For figures test candidates and
  // return the earliest match in the original order.
  const find = (visit: (b: Bounds) => boolean, accept?: (i: number) => boolean) => {
    let best = Infinity
    const search = (node: number) => {
      const b = tree[node]
      if (!b || b.first >= best || !visit(b)) return
      if (node >= base) {
        if (!accept || accept(b.first)) best = b.first
        return
      }
      search(node * 2)
      if (accept || best === Infinity) search(node * 2 + 1)
    }
    search(1)
    return best
  }
  return { update, find }
}

/** Join side-by-side icons without swallowing text or changing PDF paint order. */
export function mergeFigureRows(figures: Figure[], fragments: Box[], pageArea: number): Figure[] {
  if (figures.length < 2) return figures
  const rows = indexBoxes(figures.map((f) => f.box))
  const text = indexBoxes(fragments)
  const live: (Figure | undefined)[] = figures.slice()
  for (let start = 0; start < live.length; start++) {
    // No earlier pair can merge. After a join only the new box can change
    // that, so follow it even if its first member precedes this position.
    let i = start
    while (live[i]) {
      const a = live[i]!.box
      const j = rows.find(
        // Search only the two ends, even when the row has grown very wide.
        (b) => b.top < a.y + a.h && b.bottom > a.y &&
          ((b.left - (a.x + a.w) <= 64 && b.maxLeft - (a.x + a.w) >= -2) ||
           (a.x - b.right <= 64 && a.x - b.minRight >= -2)),
        (k) => {
          if (k === i) return false
          const b = live[k]!.box
          const ovY = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y)
          if (ovY < Math.min(a.h, b.h) * 0.45) return false
          const gap = Math.max(b.x - (a.x + a.w), a.x - (b.x + b.w))
          if (gap < -2 || gap > 64) return false
          const joined = unionBox(a, b)
          if (joined.w * joined.h > pageArea * 0.6) return false
          if (gap <= 0) return true
          const x = Math.min(a.x + a.w, b.x + b.w)
          return text.find((t) => x < t.right && t.left < x + gap && joined.y < t.bottom && t.top < joined.y + joined.h) === Infinity
        },
      )
      if (j === Infinity) break
      const first = Math.min(i, j)
      const last = Math.max(i, j)
      const p = live[first]!
      const q = live[last]!
      live[first] = { box: unionBox(p.box, q.box), count: p.count + q.count, blocks: p.blocks + q.blocks }
      live[last] = undefined
      rows.update(first, live[first].box)
      rows.update(last)
      i = first
    }
  }
  return live.filter((f) => f !== undefined)
}
