// Outlines and paths as points to draw and change: a motion path, a freeform, or any shape whose points are edited.

export type Point = [number, number]
/** A line, or a curve with its two handles, to a point. */
export type Leg = { to: Point; curve?: [Point, Point] }
export interface Path {
  from: Point
  legs: Leg[]
  closed: boolean
}

export function readPath(text: string): Path {
  const tokens = text.match(/[A-Za-z]|[-+]?\d*\.?\d+(?:[eE][-+]?\d+)?/g) ?? []
  const path: Path = { from: [0, 0], legs: [], closed: false }
  let i = 0
  let at: Point = [0, 0]
  let command = ''
  let begun = false
  const number = () => Number(tokens[i++])
  const point = (relative: boolean): Point => (relative ? [at[0] + number(), at[1] + number()] : [number(), number()])
  while (i < tokens.length) {
    if (/^[A-Za-z]$/.test(tokens[i])) command = tokens[i++]
    const relative = command === command.toLowerCase()
    const kind = command.toUpperCase()
    const need = kind === 'C' ? 6 : kind === 'M' || kind === 'L' ? 2 : 0
    if (!need) {
      if (kind === 'Z') path.closed = true
      if (kind === 'Z' || kind === 'E') command = ''
      if (tokens[i] !== undefined && !/^[A-Za-z]$/.test(tokens[i])) break
      continue
    }
    if (tokens.slice(i, i + need).some((t) => t === undefined || /^[A-Za-z]$/.test(t)) || i + need > tokens.length) break
    if (kind === 'C') {
      const curve: [Point, Point] = [point(relative), point(relative)]
      const to = point(relative)
      path.legs.push({ to, curve })
      at = to
    } else {
      at = point(relative)
      if (kind === 'M' && !begun) path.from = at
      else path.legs.push({ to: at })
    }
    begun = true
    // More points after the first are lines.
    if (kind === 'M') command = relative ? 'l' : 'L'
  }
  if (path.closed) {
    const end = path.legs.at(-1)?.to
    if (end && Math.hypot(end[0] - path.from[0], end[1] - path.from[1]) > 1e-4) path.legs.push({ to: path.from })
  }
  return path
}

/** The paths of an outline that starts anew at each `M`, or null for one with more in it than M, L, C and Z. */
export function readOutline(text: string): Path[] | null {
  if (!/^\s*M[MLCZ\d\s.,e+-]*$/.test(text)) return null
  const paths = text.split(/(?=M)/).filter((t) => t.trim()).map(readPath)
  const whole = paths.every((p) => p.legs.length && p.legs.every((l) => [l.to, ...(l.curve ?? [])].flat().every(Number.isFinite)))
  return whole ? paths : null
}

export function writePath({ from, legs, closed }: Path, digits = 5): string {
  const p = (at: Point) => at.map((n) => String(Number(n.toFixed(digits)))).join(' ')
  const leg = (l: Leg) => (l.curve ? `C ${p(l.curve[0])} ${p(l.curve[1])} ${p(l.to)}` : `L ${p(l.to)}`)
  return `M ${p(from)} ${legs.map(leg).join(' ')}${closed ? ' Z' : ''}`
}

/** What draws it in an SVG, with each point through `place`. */
export function drawnPath({ from, legs }: Path, place: (p: Point) => Point): string {
  const p = (at: Point) => place(at).map((n) => n.toFixed(2)).join(' ')
  return `M${p(from)}${legs.map((l) => (l.curve ? `C${p(l.curve[0])} ${p(l.curve[1])} ${p(l.to)}` : `L${p(l.to)}`)).join('')}`
}

const shift = ([x, y]: Point, [dx, dy]: Point): Point => [x + dx, y + dy]

/** With every point of it through `place`. */
export const mapped = ({ from, legs, closed }: Path, place: (p: Point) => Point): Path => ({
  from: place(from),
  legs: legs.map((l) => ({ to: place(l.to), curve: l.curve && [place(l.curve[0]), place(l.curve[1])] })),
  closed,
})

/** The whole path somewhere else. */
export const movedPath = (path: Path, by: Point) => mapped(path, (p) => shift(p, by))

/** With point `i` moved (0 is where it starts), its curves' handles beside it too. On a closed path the first is also the last. */
export function movedPoint(path: Path, i: number, by: Point): Path {
  const legs = path.legs.map((l) => ({ ...l }))
  const move = (n: number) => {
    const [into, out] = [legs[n - 1], legs[n]]
    if (into) legs[n - 1] = { to: shift(into.to, by), curve: into.curve && [into.curve[0], shift(into.curve[1], by)] }
    if (out?.curve) legs[n] = { ...legs[n], curve: [shift(out.curve[0], by), legs[n].curve![1]] }
  }
  const last = legs.length
  move(i)
  if (path.closed && (i === 0 || i === last)) move(i === 0 ? last : 0)
  const start = i === 0 || (path.closed && i === last)
  return { ...path, from: start ? shift(path.from, by) : path.from, legs }
}

/** With one of a curve's two handles moved. */
export function movedHandle(path: Path, leg: number, which: 0 | 1, by: Point): Path {
  return { ...path, legs: path.legs.map((l, n) => (n === leg && l.curve ? { ...l, curve: l.curve.map((c, w) => (w === which ? shift(c, by) : c)) as [Point, Point] } : l)) }
}

/** With a point more, some share of the way along a leg. */
export function splitLeg(path: Path, leg: number, share = 0.5): Path {
  const from = pointAt(path, leg)
  const { to, curve } = path.legs[leg]
  const part = (a: Point, b: Point): Point => [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share]
  let two: Leg[]
  if (curve) {
    const [a, b, c] = [part(from, curve[0]), part(curve[0], curve[1]), part(curve[1], to)]
    const [d, e] = [part(a, b), part(b, c)]
    two = [{ to: part(d, e), curve: [a, d] }, { to, curve: [e, c] }]
  } else two = [{ to: part(from, to) }, { to }]
  return { ...path, legs: [...path.legs.slice(0, leg), ...two, ...path.legs.slice(leg + 1)] }
}

/** Without point `i`, unless nothing would be left. */
export function withoutPoint(path: Path, i: number): Path {
  if (path.legs.length < (path.closed ? 3 : 2)) return path
  const legs = path.legs.slice()
  const [into, out] = legsAt(path, i)
  if (into < 0) return { ...path, from: legs[0].to, legs: legs.slice(1) }
  if (out < 0) return { ...path, legs: legs.slice(0, -1) }
  const { to } = legs[out]
  legs[into] = legs[into].curve || legs[out].curve ? { to, curve: [handlesOf(path, into)[0], handlesOf(path, out)[1]] } : { to }
  legs.splice(out, 1)
  return { ...path, from: i ? path.from : to, legs }
}

/** The points of a line drawn by hand that matter, no further than `off` from the others. */
export function simplified(points: readonly Point[], off: number): Point[] {
  if (points.length < 3) return points.slice()
  const [a, z] = [points[0], points[points.length - 1]]
  const long = Math.hypot(z[0] - a[0], z[1] - a[1])
  let [at, far] = [0, off]
  points.forEach((p, i) => {
    const d = long ? Math.abs((z[0] - a[0]) * (a[1] - p[1]) - (a[0] - p[0]) * (z[1] - a[1])) / long : Math.hypot(p[0] - a[0], p[1] - a[1])
    if (d > far) [at, far] = [i, d]
  })
  return at ? [...simplified(points.slice(0, at + 1), off).slice(0, -1), ...simplified(points.slice(at), off)] : [a, z]
}

/** Where point `i` is. A closed path's last leg goes back to point 0, which isn't counted again. */
export const pointAt = (path: Path, i: number): Point => (i ? path.legs[i - 1].to : path.from)
export const pointCount = (path: Path) => path.legs.length + (path.closed ? 0 : 1)

/** The legs that end and start at point `i`, or -1. */
const legsAt = (path: Path, i: number): [number, number] => [i ? i - 1 : path.closed ? path.legs.length - 1 : -1, i < path.legs.length ? i : -1]

const between = (a: Point, b: Point, k: number): Point => [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]
const apart = (a: Point, b: Point) => Math.hypot(b[0] - a[0], b[1] - a[1])

/** A leg's handles. A straight one's are on it. */
function handlesOf(path: Path, leg: number): [Point, Point] {
  const [a, { to, curve }] = [pointAt(path, leg), path.legs[leg]]
  return curve ?? [between(a, to, 1 / 3), between(a, to, 2 / 3)]
}

/** The handles before and after point `i`. */
export function leversAt(path: Path, i: number): [Point | null, Point | null] {
  const [into, out] = legsAt(path, i)
  return [into < 0 ? null : handlesOf(path, into)[1], out < 0 ? null : handlesOf(path, out)[0]]
}

/** Smooth: its handles are opposite and as long. Straight: only opposite. */
export type PointKind = 'smooth' | 'straight' | 'corner'

export function pointKind(path: Path, i: number): PointKind {
  const [a, b] = leversAt(path, i)
  if (!a || !b || legsAt(path, i).some((leg) => !path.legs[leg].curve)) return 'corner'
  const p = pointAt(path, i)
  const [before, after] = [apart(p, a), apart(p, b)]
  const turned = Math.abs((p[0] - a[0]) * (b[1] - p[1]) - (p[1] - a[1]) * (b[0] - p[0]))
  const onward = (p[0] - a[0]) * (b[0] - p[0]) + (p[1] - a[1]) * (b[1] - p[1]) > 0
  if (!onward || turned > 0.02 * before * after) return 'corner'
  return Math.abs(before - after) <= 0.02 * Math.max(before, after) ? 'smooth' : 'straight'
}

/** With the handle before (0) or after (1) point `i` somewhere else, and the other as its kind has it. */
export function movedLever(path: Path, i: number, side: 0 | 1, to: Point, kind: PointKind): Path {
  const legs = path.legs.slice()
  const at = legsAt(path, i)
  const put = (side: 0 | 1, to: Point) => {
    if (at[side] < 0) return
    const curve = handlesOf({ ...path, legs }, at[side])
    legs[at[side]] = { ...legs[at[side]], curve: side ? [to, curve[1]] : [curve[0], to] }
  }
  const p = pointAt(path, i)
  const other = leversAt(path, i)[1 - side]
  put(side, to)
  const long = apart(p, to)
  if (kind !== 'corner' && other && long) put((1 - side) as 0 | 1, between(p, to, kind === 'smooth' ? -1 : -apart(p, other) / long))
  return { ...path, legs }
}

/** With point `i` smooth or straight, going the way from the one handle to the other. */
export function withPointKind(path: Path, i: number, kind: 'smooth' | 'straight'): Path {
  const [a, b] = leversAt(path, i)
  if (!a || !b || !apart(a, b)) return path
  const p = pointAt(path, i)
  const long = (h: Point) => (kind === 'smooth' ? (apart(p, a) + apart(p, b)) / 2 : apart(p, h)) / apart(a, b)
  const way = (k: number): Point => [p[0] + (b[0] - a[0]) * k, p[1] + (b[1] - a[1]) * k]
  return movedLever(movedLever(path, i, 0, way(-long(a)), 'corner'), i, 1, way(long(b)), 'corner')
}

/** With a leg straight, or one that can be bent. */
export function withLegCurved(path: Path, leg: number, curved: boolean): Path {
  return { ...path, legs: path.legs.map((l, i) => (i !== leg ? l : curved ? { ...l, curve: handlesOf(path, i) } : { to: l.to })) }
}

/** What's left without a leg: a closed path opens there, and an open one can come apart. */
export function withoutLeg(path: Path, leg: number): Path[] {
  const [before, after] = [path.legs.slice(0, leg), path.legs.slice(leg + 1)]
  const next = path.legs[leg].to
  const parts = path.closed ? [{ from: next, legs: [...after, ...before], closed: false }] : [{ ...path, legs: before }, { ...path, from: next, legs: after }]
  return parts.filter((p) => p.legs.length)
}

/** A closed path that starts and ends at point `i`, without being closed. */
export const opened = (path: Path, i: number): Path => ({ from: pointAt(path, i), legs: [...path.legs.slice(i), ...path.legs.slice(0, i)], closed: false })

/** With a line back to where it starts, unless it ends there. */
export function closedUp(path: Path): Path {
  const back = apart(pointAt(path, path.legs.length), path.from) < 0.01
  return { from: path.from, legs: back ? path.legs.map((l, i) => (i === path.legs.length - 1 ? { ...l, to: path.from } : l)) : [...path.legs, { to: path.from }], closed: true }
}

/** How far along a leg the place on it nearest `p` is. */
export function nearestShare(path: Path, leg: number, p: Point): number {
  const from = pointAt(path, leg)
  const { to } = path.legs[leg]
  const [a, b] = handlesOf(path, leg)
  const far = (t: number) => Math.hypot(...([0, 1] as const).map((n) => onCurve(from[n], a[n], b[n], to[n], t) - p[n]))
  let best = 0.5
  for (let i = 1; i < 64; i++) if (far(i / 64) < far(best)) best = i / 64
  return best
}

export const onCurve = (a: number, b: number, c: number, d: number, t: number) => a * (1 - t) ** 3 + 3 * b * t * (1 - t) ** 2 + 3 * c * t * t * (1 - t) + d * t ** 3

/** A smooth curve through points. Where it would turn by more than `sharpest` degrees it has a corner instead. */
export function smoothed(points: readonly Point[], closed = false, sharpest = 180): Path {
  const n = points.length
  /** The way the curve goes at a point, or null for a corner or an end. */
  const way = (i: number): Point | null => {
    if (!closed && (i === 0 || i === n - 1)) return null
    const [a, p, b] = [points[(i + n - 1) % n], points[i], points[(i + 1) % n]]
    const [before, after] = [apart(a, p) || 1, apart(p, b) || 1]
    const [u, v]: Point[] = [[(p[0] - a[0]) / before, (p[1] - a[1]) / before], [(b[0] - p[0]) / after, (b[1] - p[1]) / after]]
    const long = Math.hypot(u[0] + v[0], u[1] + v[1])
    // Two directions `turn` apart add up to 2·cos(turn / 2).
    return long / 2 <= Math.cos((sharpest * Math.PI) / 360) + 1e-6 ? null : [(u[0] + v[0]) / long, (u[1] + v[1]) / long]
  }
  const ways = points.map((_, i) => way(i))
  const legs = points.slice(closed ? 0 : 1).map((_, k): Leg => {
    const [i, j] = [k, (k + 1) % n]
    const [p, q] = [points[i], points[j]]
    const third = apart(p, q) / 3
    const a = ways[i] && shift(p, [ways[i][0] * third, ways[i][1] * third])
    const b = ways[j] && shift(q, [-ways[j][0] * third, -ways[j][1] * third])
    return a || b ? { to: q, curve: [a ?? between(p, b!, 0.5), b ?? between(q, a!, 0.5)] } : { to: q }
  })
  return { from: points[0], legs, closed }
}

/** A line drawn by hand, as curves about `off` from it, with corners where it turns sharply. */
export const fitted = (points: readonly Point[], off: number) => smoothed(simplified(points, off), false, 80)
