// Motion paths: `M 0 0 L 0.25 0 C … Z E`, in shares of the slide from where the shape is.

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

const short = (n: number) => String(Number(n.toFixed(5)))

export function writePath({ from, legs, closed }: Path): string {
  const p = (at: Point) => at.map(short).join(' ')
  const leg = (l: Leg) => (l.curve ? `C ${p(l.curve[0])} ${p(l.curve[1])} ${p(l.to)}` : `L ${p(l.to)}`)
  return `M ${p(from)} ${legs.map(leg).join(' ')}${closed ? ' Z' : ''}`
}

/** What draws it in an SVG, with each point through `place`. */
export function drawnPath({ from, legs }: Path, place: (p: Point) => Point): string {
  const p = (at: Point) => place(at).map((n) => n.toFixed(2)).join(' ')
  return `M${p(from)}${legs.map((l) => (l.curve ? `C${p(l.curve[0])} ${p(l.curve[1])} ${p(l.to)}` : `L${p(l.to)}`)).join('')}`
}

const onCurve = (a: number, b: number, c: number, d: number, t: number) => a * (1 - t) ** 3 + 3 * b * t * (1 - t) ** 2 + 3 * c * t * t * (1 - t) + d * t ** 3

/** Where something is some share of the way along, going as fast all the way. `aspect` is the slide's width over its height. */
export function along(path: Path, aspect: number): (share: number) => Point {
  const points: Point[] = [path.from]
  let at = path.from
  for (const { to, curve } of path.legs) {
    if (curve) for (let k = 1; k < 24; k++) points.push([0, 1].map((i) => onCurve(at[i], curve[0][i], curve[1][i], to[i], k / 24)) as Point)
    points.push(to)
    at = to
  }
  const lengths = [0]
  for (let i = 1; i < points.length; i++) lengths.push(lengths[i - 1] + Math.hypot(points[i][0] - points[i - 1][0], (points[i][1] - points[i - 1][1]) / aspect))
  const total = lengths[lengths.length - 1]
  return (share) => {
    const want = Math.max(0, Math.min(1, share)) * total
    let i = 1
    while (i < points.length - 1 && lengths[i] < want) i++
    if (i >= points.length) return points[0]
    const span = lengths[i] - lengths[i - 1]
    const k = span > 0 ? (want - lengths[i - 1]) / span : 1
    return [0, 1].map((n) => points[i - 1][n] + (points[i][n] - points[i - 1][n]) * k) as Point
  }
}

/** The same way back, starting where it ended. */
export function reversedPath({ from, legs, closed }: Path): Path {
  const points = [from, ...legs.map((l) => l.to)]
  const back = legs.map((l, i): Leg => ({ to: points[i], curve: l.curve && [l.curve[1], l.curve[0]] })).reverse()
  return { from: points[points.length - 1], legs: back, closed }
}

const shift = ([x, y]: Point, [dx, dy]: Point): Point => [x + dx, y + dy]

/** The whole path somewhere else. */
export const movedPath = ({ from, legs, closed }: Path, by: Point): Path => ({
  from: shift(from, by),
  legs: legs.map((l) => ({ to: shift(l.to, by), curve: l.curve && [shift(l.curve[0], by), shift(l.curve[1], by)] })),
  closed,
})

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

/** With a point more, halfway along a leg. */
export function splitLeg(path: Path, leg: number): Path {
  const from = leg ? path.legs[leg - 1].to : path.from
  const { to, curve } = path.legs[leg]
  const half = (a: Point, b: Point): Point => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]
  let two: Leg[]
  if (curve) {
    const [a, b, c] = [half(from, curve[0]), half(curve[0], curve[1]), half(curve[1], to)]
    const [d, e] = [half(a, b), half(b, c)]
    two = [{ to: half(d, e), curve: [a, d] }, { to, curve: [e, c] }]
  } else two = [{ to: half(from, to) }, { to }]
  return { ...path, legs: [...path.legs.slice(0, leg), ...two, ...path.legs.slice(leg + 1)] }
}

/** Without point `i`, which isn't its first. */
export function withoutPoint(path: Path, i: number): Path {
  if (path.legs.length < 2 || i < 1) return path
  const legs = path.legs.slice()
  const next = legs[i]
  const gone = legs[i - 1]
  if (next) legs[i] = { to: next.to, curve: next.curve && [gone.curve?.[0] ?? next.curve[0], next.curve[1]] }
  legs.splice(i - 1, 1)
  return { ...path, legs }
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
