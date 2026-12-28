// What only motion paths need of a path (engine/freeform/path.ts), which theirs are in shares of the slide.

import { onCurve, type Leg, type Path, type Point } from '../../../engine/freeform/path'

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
