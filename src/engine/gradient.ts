// The gradients (and patterns, for text) the engine fills with, read back from the CSS it writes them in
// (crates/office-slides/src/view/fills.rs, and Excel's data bars) for what isn't a web page: a
// canvas, and the check that text reads on what's behind it.

import { parseColor } from '../lib/themeRuntime'

type Rgba = [number, number, number, number]

/** A gradient in a box: along a line, or out from a point in an ellipse. */
export interface Gradient {
  /** Where it starts and, for a line, ends; and an ellipse's radii. */
  from: [number, number]
  to?: [number, number]
  radii?: [number, number]
  stops: { at: number; color: Rgba }[]
}

const COLOR = String.raw`#[0-9a-f]{3,8}|rgba?\([^)]*\)`
const STOP = new RegExp(String.raw`,\s*(${COLOR})(?:\s+(-?[\d.]+)%)?`, 'gi')
const LINE = /^linear-gradient\((-?[\d.]+)deg/
const ROUND = /^radial-gradient\((circle|ellipse)(?:\s+([\d.]+)px)?(?:\s+([\d.]+)px)?\s+at\s+(-?[\d.]+)(px|%)\s+(-?[\d.]+)(px|%)/

/** Reads the gradient `css` fills a `w` by `h` box with, or null for anything else. */
export function parseGradient(css: string, w: number, h: number): Gradient | null {
  if (!css.includes('gradient(')) return null
  const stops: Gradient['stops'] = []
  for (const [, color, at] of css.matchAll(STOP)) {
    const c = parseColor(color)
    if (c) stops.push({ at: at === undefined ? NaN : Number(at) / 100, color: c })
  }
  if (!stops.length) return null
  stops.forEach((s, i) => {
    if (Number.isNaN(s.at)) s.at = stops.length > 1 ? i / (stops.length - 1) : 0
  })
  const line = LINE.exec(css)
  if (line) {
    const a = (Number(line[1]) * Math.PI) / 180
    const [dx, dy] = [Math.sin(a), -Math.cos(a)]
    const half = (Math.abs(dx) * w + Math.abs(dy) * h) / 2
    return { from: [w / 2 - dx * half, h / 2 - dy * half], to: [w / 2 + dx * half, h / 2 + dy * half], stops }
  }
  const round = ROUND.exec(css)
  if (!round) return null
  const at = (v: string, unit: string, size: number) => (unit === '%' ? (Number(v) / 100) * size : Number(v))
  const from: [number, number] = [at(round[4], round[5], w), at(round[6], round[7], h)]
  // Without a size, out to the furthest corner.
  const rx = round[2] ? Number(round[2]) : Math.hypot(Math.max(from[0], w - from[0]), Math.max(from[1], h - from[1]))
  return { from, radii: [rx, round[1] === 'ellipse' && round[3] ? Number(round[3]) : rx], stops }
}

/** The gradient's color at a point of its box. */
export function gradientAt(g: Gradient, x: number, y: number): Rgba {
  let t = 0
  if (g.to) {
    const [dx, dy] = [g.to[0] - g.from[0], g.to[1] - g.from[1]]
    t = ((x - g.from[0]) * dx + (y - g.from[1]) * dy) / (dx * dx + dy * dy || 1)
  } else if (g.radii) t = Math.hypot((x - g.from[0]) / (g.radii[0] || 1), (y - g.from[1]) / (g.radii[1] || 1))
  const after = g.stops.findIndex((s) => s.at > t)
  if (after === 0) return g.stops[0].color
  if (after === -1) return g.stops[g.stops.length - 1].color
  const [a, b] = [g.stops[after - 1], g.stops[after]]
  const k = (t - a.at) / (b.at - a.at)
  return a.color.map((v, i) => v + (b.color[i] - v) * k) as Rgba
}

/** What fills text on a canvas with the gradient `css` over a box: a line's, or a circle's. */
export function gradientInk(ctx: Pick<CanvasRenderingContext2D, 'createLinearGradient' | 'createRadialGradient'>, css: string, x: number, y: number, w: number, h: number): CanvasGradient | undefined {
  const g = parseGradient(css, w, h)
  if (!g) return undefined
  const [fx, fy] = [x + g.from[0], y + g.from[1]]
  const ink = g.to ? ctx.createLinearGradient(fx, fy, x + g.to[0], y + g.to[1]) : ctx.createRadialGradient(fx, fy, 0, fx, fy, g.radii![0])
  for (const { at, color: [r, gr, b, a] } of g.stops) ink.addColorStop(Math.min(1, Math.max(0, at)), `rgba(${r}, ${gr}, ${b}, ${a})`)
  return ink
}

/**
 * What fills text on a canvas, drawn `scale` times as big, with a pattern: the outline `dots` in one color over
 * another, in squares `size` big from (`x`, `y`).
 */
export function patternInk(ctx: Pick<CanvasRenderingContext2D, 'createPattern'>, [front, behind]: [string, string], dots: string, size: number, x: number, y: number, scale: number): CanvasPattern | undefined {
  const square = document.createElement('canvas')
  square.width = square.height = Math.max(1, Math.round(size * scale))
  const on = square.getContext('2d')!
  on.fillStyle = behind
  on.fillRect(0, 0, square.width, square.height)
  on.scale(square.width / size, square.height / size)
  on.fillStyle = front
  on.fill(new Path2D(dots))
  const pattern = ctx.createPattern(square, 'repeat')
  pattern?.setTransform(new DOMMatrix().translate(x, y).scale(size / square.width))
  return pattern ?? undefined
}

/**
 * Fills a rectangle of a canvas with a CSS color or one of these gradients, and `past` pixels around
 * it with what a gradient is at its edges.
 */
export function fillRect(ctx: CanvasRenderingContext2D, css: string, x: number, y: number, w: number, h: number, past = 0) {
  const g = parseGradient(css, w, h)
  if (!g) {
    ctx.fillStyle = css
    ctx.fillRect(x, y, w, h)
    return
  }
  // The outer stops can be past the ends, which a canvas's can't.
  const lo = Math.min(0, ...g.stops.map((s) => s.at))
  const span = Math.max(1, ...g.stops.map((s) => s.at)) - lo
  const along = (t: number): [number, number] => [g.from[0] + (g.to![0] - g.from[0]) * t, g.from[1] + (g.to![1] - g.from[1]) * t]
  const paint = g.to ? ctx.createLinearGradient(...along(lo), ...along(lo + span)) : ctx.createRadialGradient(0, 0, 0, 0, 0, 1)
  for (const { at, color: [r, gr, b, a] } of g.stops) paint.addColorStop(g.to ? (at - lo) / span : Math.min(1, Math.max(0, at)), `rgba(${r}, ${gr}, ${b}, ${a})`)
  ctx.save()
  ctx.beginPath()
  ctx.rect(x - past, y - past, w + 2 * past, h + 2 * past)
  ctx.clip()
  ctx.translate(x, y)
  ctx.fillStyle = paint
  if (g.radii) {
    const [rx, ry] = g.radii.map((r) => r || 1)
    ctx.translate(...g.from)
    ctx.scale(rx, ry)
    ctx.fillRect((-g.from[0] - past) / rx, (-g.from[1] - past) / ry, (w + 2 * past) / rx, (h + 2 * past) / ry)
  } else ctx.fillRect(-past, -past, w + 2 * past, h + 2 * past)
  ctx.restore()
}
