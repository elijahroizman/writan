// The edits made to a picture, and which marks the eraser is over.

export type Point = { x: number; y: number }
export type Rect = { x: number; y: number; w: number; h: number }
export type Edit =
  | { type: 'stroke'; tool: 'highlight' | 'pen'; color: string; width: number; points: Point[] }
  | { type: 'line'; arrow: boolean; color: string; width: number; from: Point; to: Point }
  | { type: 'box'; color: string; width: number; rect: Rect }
  /** `lines` as they were broken on screen, `size` high, in `rect`. */
  | { type: 'text'; color: string; size: number; lines: string[]; rect: Rect }
  | { type: 'crop'; rect: Rect }
  | { type: 'rotate'; turns: 1 | -1 }
  /** Takes out marks made before it. */
  | { type: 'erase'; marks: Mark[] }
export type Mark = Extract<Edit, { type: 'stroke' | 'line' | 'box' | 'text' }>

/** Whether `p` is within `reach` of the line through `points`. */
function near(points: Point[], p: Point, reach: number): boolean {
  return points.some((b, i) => {
    const a = points[Math.max(0, i - 1)]
    const dx = b.x - a.x
    const dy = b.y - a.y
    const t = Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / (dx * dx + dy * dy || 1)))
    return Math.hypot(a.x + t * dx - p.x, a.y + t * dy - p.y) <= reach
  })
}

function touches(mark: Mark, p: Point, reach: number): boolean {
  if (mark.type === 'stroke') return near(mark.points, p, mark.width / 2 + reach)
  if (mark.type === 'line') return near([mark.from, mark.to], p, mark.width / 2 + reach)
  const { x, y, w, h } = mark.rect
  if (mark.type === 'text') return p.x >= x - reach && p.x <= x + w + reach && p.y >= y - reach && p.y <= y + h + reach
  return near([{ x, y }, { x: x + w, y }, { x: x + w, y: y + h }, { x, y: y + h }, { x, y }], p, mark.width / 2 + reach)
}

/** The marks within `reach` of `p`, a place on the picture with all of `edits` made. It was `width` × `height` before them. */
export function marksAt(edits: Edit[], width: number, height: number, p: Point, reach: number): Mark[] {
  // Marks are where they were drawn, so `p` goes back through the crops and turns made since.
  const before = edits.map((e) => {
    const was = { width, height }
    if (e.type === 'crop') [width, height] = [e.rect.w, e.rect.h]
    else if (e.type === 'rotate') [width, height] = [height, width]
    return was
  })
  const found: Mark[] = []
  for (let i = edits.length - 1; i >= 0; i--) {
    const e = edits[i]
    if (e.type === 'crop') p = { x: p.x + e.rect.x, y: p.y + e.rect.y }
    else if (e.type === 'rotate') p = e.turns === 1 ? { x: p.y, y: before[i].height - p.x } : { x: before[i].width - p.y, y: p.x }
    else if (e.type !== 'erase' && touches(e, p, reach)) found.push(e)
  }
  return found
}
