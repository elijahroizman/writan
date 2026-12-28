// The motion paths people can add, by their numbers in PowerPoint: lines a quarter of the slide long, and
// shapes a quarter of it wide, as high as they're wide.

import { writePath, type Leg, type Point } from '../../../engine/freeform/path'

const W = 0.25
const line = (...points: Point[]) => writePath({ from: [0, 0], legs: points.map((to) => ({ to })), closed: false })

/** Points round a middle, the first at its top, moved so that's where the shape is. */
function round(H: number, n: number, inner?: number): string {
  const count = inner ? n * 2 : n
  const points = Array.from({ length: count }, (_, i): Point => {
    const a = (i * 2 * Math.PI) / count
    const r = inner && i % 2 ? inner : 1
    return [(W / 2) * r * Math.sin(a), (H / 2) * (1 - r * Math.cos(a))]
  })
  return closed(points)
}

const closed = ([from, ...rest]: Point[]) => {
  const at = ([x, y]: Point): Point => [x - from[0], y - from[1]]
  return writePath({ from: [0, 0], legs: [...rest.map((p) => ({ to: at(p) })), { to: [0, 0] }], closed: true })
}
const curved = (closes: boolean, ...legs: [Point, Point, Point][]) => writePath({ from: [0, 0], legs: legs.map(([a, b, to]): Leg => ({ to, curve: [a, b] })), closed: closes })

/** Quarters of a circle are this far off their corner. */
const K = 0.5523

function circle(H: number): string {
  const [x, y] = [W / 2, H / 2]
  return curved(true,
    [[x * K, 0], [x, y * (1 - K)], [x, y]],
    [[x, y * (1 + K)], [x * K, H], [0, H]],
    [[-x * K, H], [-x, y * (1 + K)], [-x, y]],
    [[-x, y * (1 - K)], [-x * K, 0], [0, 0]],
  )
}

/** An 8 lying down, or standing when `tall`. */
function eight(H: number, tall: boolean): string {
  const [l, d] = tall ? [H / 2, W / 4] : [W / 2, H / 4]
  const p = (along: number, across: number): Point => (tall ? [across * d, along * l] : [along * l, across * d])
  return curved(true,
    [p(0, 1.35), p(0.62, 1.35), p(1, 0)],
    [p(1.38, -1.35), p(2, -1.35), p(2, 0)],
    [p(2, 1.35), p(1.38, 1.35), p(1, 0)],
    [p(0.62, -1.35), p(0, -1.35), p(0, 0)],
  )
}

const arc = (x: number, y: number, bx: number, by: number) => curved(false, [[x * 0.3 + bx, y * 0.3 + by], [x * 0.7 + bx, y * 0.7 + by], [x, y]])
const bend = (x: number, y: number, first: Point) => {
  const half: Point = [first[0] / 2, first[1] / 2]
  const end: Point = [first[0] ? x : x / 2, first[1] ? y : y / 2]
  return writePath({ from: [0, 0], legs: [{ to: half }, { to: end, curve: [[half[0] * (1 + K), half[1] * (1 + K)], [first[0] ? x : (x / 2) * (1 - K), first[1] ? y : (y / 2) * (1 - K)]] }, { to: [x, y] }], closed: false })
}

/** `H` is how high one is: as much as `W` across, or for a line as large a share of the slide. */
const SHAPES: Record<number, (H: number) => string> = {
  0: () => line([W, 0]),
  1: circle,
  3: (H) => round(H, 4),
  4: (H) => round(H, 6),
  5: (H) => round(H, 5, 0.4),
  7: (H) => closed([[0, 0], [W, 0], [W, H], [0, H]]),
  8: (H) => closed([[0, 0], [W / 2, 0], [W * 0.75, H], [-W / 4, H]]),
  9: (H) => curved(true,
    [[W * 0.1, -H * 0.25], [W / 2, -H * 0.25], [W / 2, H * 0.12]],
    [[W / 2, H * 0.38], [W * 0.15, H * 0.55], [0, H * 0.75]],
    [[-W * 0.15, H * 0.55], [-W / 2, H * 0.38], [-W / 2, H * 0.12]],
    [[-W / 2, -H * 0.25], [-W * 0.1, -H * 0.25], [0, 0]],
  ),
  10: (H) => round(H, 8),
  11: (H) => round(H, 6, 0.58),
  13: (H) => round(H, 3),
  14: (H) => closed([[0, 0], [W * 0.75, 0], [W * 0.5, H], [-W * 0.25, H]]),
  15: (H) => round(H, 5),
  16: (H) => round(H, 4, 0.4),
  17: (H) => round(H, 8, 0.7),
  18: (H) => curved(true,
    [[W * 0.05, H * 0.3], [W * 0.35, H * 0.4], [W * 0.35, H * 0.68]],
    [[W * 0.35, H * 0.86], [W * 0.19, H], [0, H]],
    [[-W * 0.19, H], [-W * 0.35, H * 0.86], [-W * 0.35, H * 0.68]],
    [[-W * 0.35, H * 0.4], [-W * 0.05, H * 0.3], [0, 0]],
  ),
  22: (H) => eight(H, true),
  24: (H) => curved(false,
    [[W * 0.4, 0], [W * 0.75, -H * 0.15], [W * 0.75, -H * 0.45]],
    [[W * 0.75, -H * 0.8], [W * 0.25, -H * 0.8], [W * 0.25, -H * 0.45]],
    [[W * 0.25, -H * 0.15], [W * 0.6, 0], [W, 0]],
  ),
  26: (H) => eight(H, false),
  32: (H) => {
    const [x, y] = [W / 3, H / 3]
    return closed([[0, 0], [x, 0], [x, y], [2 * x, y], [2 * x, 2 * y], [x, 2 * y], [x, 3 * y], [0, 3 * y], [0, 2 * y], [-x, 2 * y], [-x, y], [0, y]])
  },
  35: () => line([-W, 0]),
  36: (H) => bend(W, H, [0, H]),
  37: (H) => arc(W, 0, 0, H * 0.3),
  38: (H) => line(...Array.from({ length: 6 }, (_, i): Point => [((i + 1) * W) / 6, i % 2 ? 0 : H / 4])),
  40: (H) => curved(false, ...[0, 1, 2, 3].map((i): [Point, Point, Point] => {
    const [x, dy] = [(i * W) / 4, (i % 2 ? 1 : -1) * H * 0.4]
    return [[x + W * 0.09, dy], [x + W * 0.16, dy], [x + W / 4, 0]]
  })),
  42: (H) => line([0, H]),
  43: (H) => bend(W, -H, [W, 0]),
  44: (H) => arc(W, 0, 0, -H * 0.3),
  49: (H) => line([W, H]),
  50: (H) => bend(W, H, [W, 0]),
  51: (H) => arc(0, H, -W * 0.3, 0),
  56: (H) => line([W, -H]),
  57: (H) => bend(W, -H, [0, -H]),
  58: (H) => arc(0, H, W * 0.3, 0),
  62: (H) => line(...Array.from({ length: 8 }, (_, i): Point => [(Math.ceil((i + 1) / 2) * W) / 4, (Math.floor((i + 1) / 2) * H) / 4])),
  63: () => line([W, 0]),
  64: (H) => line([0, -H]),
}

/** Lines, arcs and turns, which go as far down as across in shares of the slide. */
const LINES = new Set([0, 35, 36, 37, 42, 43, 44, 49, 50, 51, 56, 57, 58, 62, 63, 64])

/** PowerPoint's motion path of a number, on a slide so many times as wide as it's high. */
export const shapedPath = (preset: number, aspect: number): string => (SHAPES[preset] ?? SHAPES[0])(LINES.has(preset) ? W : W * aspect)
