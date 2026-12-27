// How much of a shape PowerPoint's filters (`wipe(left)`, `wheel(4)`) show at a moment, as a CSS clip-path.

type XY = [number, number]

/** A little past the shape's box, where thick outlines reach. */
const PAST = 0.04
const at = (v: number) => `${(100 * (v * (1 + 2 * PAST) - PAST)).toFixed(2)}%`

/** Shapes one after another, as one polygon: the lines between them enclose nothing. `not`: all but them. */
function clipped(shapes: XY[][], not = false): string {
  const start: XY = [0, 0]
  const all = not ? [rect(0, 0, 1, 1), ...shapes] : shapes
  const points = all.length === 1 ? all[0] : all.flatMap((s) => [start, ...s, s[0], start])
  return points.length ? `polygon(${not ? 'evenodd,' : ''}${points.map(([x, y]) => `${at(x)} ${at(y)}`).join(',')})` : 'polygon(0 0)'
}

const rect = (x0: number, y0: number, x1: number, y1: number): XY[] => [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
/** A shape round the middle, `size` 1 to reach the corners. */
function centered(kind: string, size: number): XY[] {
  if (kind === 'box') return rect(0.5 - size / 2, 0.5 - size / 2, 0.5 + size / 2, 0.5 + size / 2)
  if (kind === 'diamond') return [[0.5, 0.5 - size], [0.5 + size, 0.5], [0.5, 0.5 + size], [0.5 - size, 0.5]]
  const r = size * Math.SQRT1_2
  return Array.from({ length: 48 }, (_, i) => [0.5 + r * Math.cos((i * Math.PI) / 24), 0.5 + r * Math.sin((i * Math.PI) / 24)])
}

/** A slice of a wheel, clockwise from the top. */
function slice(from: number, to: number): XY[] {
  const n = Math.max(2, Math.ceil((to - from) / 0.12))
  return [[0.5, 0.5], ...Array.from({ length: n + 1 }, (_, i): XY => {
    const a = from + ((to - from) * i) / n
    return [0.5 + 0.75 * Math.sin(a), 0.5 - 0.75 * Math.cos(a)]
  })]
}

/** A number from 0 to 1 for each square or bar, the same every time. */
const chance = (n: number) => {
  const v = Math.sin(n * 12.9898 + 78.233) * 43758.5453
  return v - Math.floor(v)
}

export interface Shown {
  clip?: string
  opacity?: number
  /** Moved within its own box, as shares of that. */
  slide?: XY
}

/**
 * What `filter` shows when it's `share` of the way in, or `out`: what comes in first goes out first.
 */
export function reveal(filter: string, share: number, out: boolean): Shown {
  if (share >= 1) return out ? { opacity: 0 } : {}
  const [, name = '', how = ''] = /^\s*(\w+)(?:\(([^)]*)\))?/.exec(filter) ?? []
  const p = Math.max(0, share)
  const clip = (shapes: XY[][], not = false): Shown => ({ clip: clipped(shapes, not !== out) })
  switch (name) {
    case 'wipe':
      // `up` starts at the top, as PowerPoint names its From Top.
      return clip([how === 'up' ? rect(0, 0, 1, p) : how === 'down' ? rect(0, 1 - p, 1, 1) : how === 'right' ? rect(1 - p, 0, 1, 1) : rect(0, 0, p, 1)])
    case 'slide': {
      const [dx, dy] = { fromLeft: [-1, 0], fromRight: [1, 0], fromTop: [0, -1], fromBottom: [0, 1] }[how] ?? [0, 1]
      const [x, y] = [dx, dy].map((d) => d * (out ? p : 1 - p)) as XY
      // Clipped by the box it comes out of, which stays where it is.
      return { slide: [x, y], clip: clipped([rect(Math.max(0, -x), Math.max(0, -y), Math.min(1, 1 - x), Math.min(1, 1 - y))]) }
    }
    case 'barn': {
      const h = p / 2
      if (how === 'inVertical') return clip([rect(0, 0, h, 1), rect(1 - h, 0, 1, 1)])
      if (how === 'inHorizontal') return clip([rect(0, 0, 1, h), rect(0, 1 - h, 1, 1)])
      return clip([how === 'outHorizontal' ? rect(0, 0.5 - h, 1, 0.5 + h) : rect(0.5 - h, 0, 0.5 + h, 1)])
    }
    case 'box':
    case 'circle':
    case 'diamond':
      return how === 'in' ? clip([centered(name, 1 - p)], true) : clip([centered(name, p)])
    case 'plus': {
      const h = (how === 'in' ? 1 - p : p) / 2
      const cross: XY[] = [[0.5 - h, 0], [0.5 + h, 0], [0.5 + h, 0.5 - h], [1, 0.5 - h], [1, 0.5 + h], [0.5 + h, 0.5 + h], [0.5 + h, 1], [0.5 - h, 1], [0.5 - h, 0.5 + h], [0, 0.5 + h], [0, 0.5 - h], [0.5 - h, 0.5 - h]]
      if (how !== 'in') return clip([cross])
      // From the corners in: what's left out is a cross.
      const c = p / 2
      return clip([rect(0, 0, c, c), rect(1 - c, 0, 1, c), rect(1 - c, 1 - c, 1, 1), rect(0, 1 - c, c, 1)])
    }
    case 'wedge':
      return clip([slice(-Math.PI * p, Math.PI * p)])
    case 'wheel': {
      const spokes = Math.max(1, Math.min(32, Number(how) || 1))
      const turn = (2 * Math.PI) / spokes
      return clip(Array.from({ length: spokes }, (_, i) => slice(i * turn, (i + p) * turn)))
    }
    case 'blinds': {
      const n = 6
      return clip(Array.from({ length: n }, (_, i) => (how === 'vertical' ? rect(i / n, 0, (i + p) / n, 1) : rect(0, i / n, 1, (i + p) / n))))
    }
    case 'checkerboard': {
      const [n, across] = [6, how !== 'down']
      const squares = Array.from({ length: n * (n + 1) }, (_, i) => {
        const [line, cell] = [Math.floor(i / (n + 1)), (i % (n + 1)) - (Math.floor(i / (n + 1)) % 2) / 2]
        const [from, to] = [Math.max(0, cell / n), Math.min(1, (cell + p) / n)]
        return across ? rect(from, line / n, to, (line + 1) / n) : rect(line / n, from, (line + 1) / n, to)
      })
      return clip(squares.filter((s) => s[2][0] > s[0][0] && s[2][1] > s[0][1]))
    }
    case 'randombar': {
      const n = 48
      const bars = Array.from({ length: n }, (_, i) => i).filter((i) => chance(i) < p)
      return clip(bars.map((i) => (how === 'vertical' ? rect(i / n, 0, (i + 1) / n, 1) : rect(0, i / n, 1, (i + 1) / n))))
    }
    case 'dissolve': {
      const n = 14
      const squares = Array.from({ length: n * n }, (_, i) => i).filter((i) => chance(i) < p)
      return clip(squares.map((i) => rect((i % n) / n, Math.floor(i / n) / n, ((i % n) + 1) / n, (Math.floor(i / n) + 1) / n)))
    }
    case 'strips': {
      const [right, up] = [how.endsWith('Left'), how.startsWith('up')]
      const n = 12
      const stairs = Array.from({ length: n }, (_, i) => {
        // `downLeft` starts at the top right.
        const w = Math.max(0, Math.min(1, (out ? 1 - p : p) * 2 - i / n))
        const y = up ? 1 - (i + 1) / n : i / n
        return right ? rect(1 - w, y, 1, y + 1 / n) : rect(0, y, w, y + 1 / n)
      })
      // These go out the way they came in.
      return { clip: clipped(stairs.filter((s) => s[1][0] > s[0][0])) }
    }
    default:
      return { opacity: out ? 1 - p : p }
  }
}
