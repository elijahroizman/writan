// The edits made to a picture, and where its marks are: what the pointer is over, and how a mark
// is moved and resized.

export type Point = { x: number; y: number }
export type Rect = { x: number; y: number; w: number; h: number }
export type Edit =
  | { type: 'stroke'; tool: 'highlight' | 'pen'; color: string; width: number; points: Point[] }
  | { type: 'line'; arrow: boolean; color: string; width: number; from: Point; to: Point }
  | { type: 'box'; color: string; width: number; rect: Rect }
  /** `text` as typed, and `lines` as it was broken on screen, `size` high, in `rect`. */
  | { type: 'text'; color: string; size: number; text: string; lines: string[]; rect: Rect }
  /** What's under it can't be read: blurred, or black. */
  | { type: 'hide'; how: 'blur' | 'black'; rect: Rect }
  | { type: 'crop'; rect: Rect }
  | { type: 'rotate'; turns: 1 | -1 }
  /** Marks made before it that are different now, or, with null, erased. */
  | { type: 'change'; marks: [was: Mark, now: Mark | null][] }
export type Mark = Extract<Edit, { type: 'stroke' | 'line' | 'box' | 'text' | 'hide' }>
/** An edit that shows on the picture. */
export type Shown = Exclude<Edit, { type: 'change' }>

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

export const inside = ({ x, y, w, h }: Rect, p: Point, reach: number) => p.x >= x - reach && p.x <= x + w + reach && p.y >= y - reach && p.y <= y + h + reach

/** Clockwise from the top left. */
const corners = ({ x, y, w, h }: Rect): Point[] => [{ x, y }, { x: x + w, y }, { x: x + w, y: y + h }, { x, y: y + h }]

export function normalize(a: Point, b: Point): Rect {
  return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) }
}

/** `r` where `m`, which only moves and makes quarter turns, puts it. */
export function mapRect(m: DOMMatrix, { x, y, w, h }: Rect): Rect {
  return normalize(m.transformPoint({ x, y }), m.transformPoint({ x: x + w, y: y + h }))
}

function touches(mark: Mark, p: Point, reach: number): boolean {
  if (mark.type === 'stroke') return near(mark.points, p, mark.width / 2 + reach)
  if (mark.type === 'line') return near([mark.from, mark.to], p, mark.width / 2 + reach)
  if (mark.type !== 'box') return inside(mark.rect, p, reach)
  const [first, ...rest] = corners(mark.rect)
  return near([first, ...rest, first], p, mark.width / 2 + reach)
}

/** The marks in `edits`, the top one first, each with what takes a place in it to where that is on the picture now. It was `width` × `height` before them. */
export function placed(edits: Shown[], width: number, height: number): { mark: Mark; to: DOMMatrix }[] {
  const before = edits.map((e) => {
    const was = { width, height }
    if (e.type === 'crop') [width, height] = [e.rect.w, e.rect.h]
    else if (e.type === 'rotate') [width, height] = [height, width]
    return was
  })
  // Marks are where they were drawn: the crops and turns made since move them.
  let to = new DOMMatrix()
  const found: { mark: Mark; to: DOMMatrix }[] = []
  for (let i = edits.length - 1; i >= 0; i--) {
    const e = edits[i]
    if (e.type === 'crop') to = to.translate(-e.rect.x, -e.rect.y)
    else if (e.type === 'rotate') to = to.multiply(new DOMMatrix(e.turns === 1 ? [0, 1, -1, 0, before[i].height, 0] : [0, -1, 1, 0, 0, before[i].width]))
    else found.push({ mark: e, to })
  }
  return found
}

/** The marks within `reach` of `p`, a place on the picture with all of `edits` made, the top one first. */
export const marksAt = (edits: Shown[], width: number, height: number, p: Point, reach: number): Mark[] =>
  placed(edits, width, height).filter(({ mark, to }) => touches(mark, to.inverse().transformPoint(p), reach)).map(({ mark }) => mark)

export function boundsOf(mark: Mark): Rect {
  if (mark.type === 'line') return normalize(mark.from, mark.to)
  if (mark.type !== 'stroke') return mark.rect
  let [left, top, right, bottom] = [Infinity, Infinity, -Infinity, -Infinity]
  for (const { x, y } of mark.points) [left, top, right, bottom] = [Math.min(left, x), Math.min(top, y), Math.max(right, x), Math.max(bottom, y)]
  return { x: left, y: top, w: right - left, h: bottom - top }
}

/** Where a mark is taken hold of to resize it: a line by its ends, the others by their corners. */
export const gripsOf = (mark: Mark): Point[] => (mark.type === 'line' ? [mark.from, mark.to] : corners(boundsOf(mark)))

export function moved(mark: Mark, dx: number, dy: number): Mark {
  const by = (p: Point) => ({ x: p.x + dx, y: p.y + dy })
  if (mark.type === 'line') return { ...mark, from: by(mark.from), to: by(mark.to) }
  if (mark.type === 'stroke') return { ...mark, points: mark.points.map(by) }
  return { ...mark, rect: { ...mark.rect, ...by(mark.rect) } }
}

/** `mark` with its grip `i` at `p`. Text keeps its shape, and nothing gets smaller than `least`. */
export function resized(mark: Mark, i: number, p: Point, least: number): Mark {
  if (mark.type === 'line') return { ...mark, [i ? 'to' : 'from']: { x: p.x, y: p.y } }
  const was = boundsOf(mark)
  // The corner across stays where it is.
  const fixed = corners(was)[(i + 2) % 4]
  const right = i === 1 || i === 2
  const down = i >= 2
  let w = Math.max(least, right ? p.x - fixed.x : fixed.x - p.x)
  let h = Math.max(least, down ? p.y - fixed.y : fixed.y - p.y)
  if (mark.type === 'text') {
    const by = Math.max(w / was.w, h / was.h)
    ;[w, h] = [was.w * by, was.h * by]
  }
  const rect = { x: right ? fixed.x : fixed.x - w, y: down ? fixed.y : fixed.y - h, w, h }
  if (mark.type === 'text') return { ...mark, size: mark.size * (w / was.w), rect }
  if (mark.type !== 'stroke') return { ...mark, rect }
  // A level or upright stroke has nothing to stretch the other way.
  return { ...mark, points: mark.points.map((q) => ({ x: was.w ? rect.x + ((q.x - was.x) / was.w) * w : q.x, y: was.h ? rect.y + ((q.y - was.y) / was.h) * h : q.y })) }
}
