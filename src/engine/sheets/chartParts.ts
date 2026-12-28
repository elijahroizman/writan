// What Writan's drawings of Excel's charts share: scales, number formats, colors and text's sizes.

import { dashes } from '../dashes'
import type { ChartAxis, ChartKind, ChartView, SeriesInk, StrokeInk } from './engine'

/** A kind of chart as it's picked: a combination chart has series of several. */
export type ChartType = ChartKind | 'combo'

/** The kind a chart is picked as. A stock chart's volume is columns beside its prices. */
export function typeOf(chart: ChartView): ChartType {
  if (chart.series.some((s) => s.kind === 'stock')) return 'stock'
  return chart.series.some((s) => s.kind !== chart.kind || s.second) ? 'combo' : chart.kind
}

export interface Inks {
  paper: string
  edge: string
  ink: string
  muted: string
  grid: string
  axis: string
}
export const FONT = 11
export const TITLE = 14

/** About how wide text is, for laying out labels without measuring. */
export const textWidth = (s: string, size = FONT) => s.length * size * 0.56

/** 1,234 · 12.9K · 4.2M, or a percent. */
export function compact(v: number, percent = false) {
  if (percent) return `${Math.round(v * 100)}%`
  const a = Math.abs(v)
  const fmt = (n: number, unit: string) => `${Number(n.toFixed(n < 10 ? 1 : 0))}${unit}`
  if (a >= 1e9) return fmt(v / 1e9, 'B')
  if (a >= 1e6) return fmt(v / 1e6, 'M')
  if (a >= 1e4) return fmt(v / 1e3, 'K')
  if (a >= 1000) return v.toLocaleString(undefined, { maximumFractionDigits: 0 })
  return String(Number(v.toPrecision(6)))
}

/**
 * Shows an axis's numbers by its format code, or null for one more involved than digits and signs, or
 * with more digits than a browser formats.
 */
export function formatter(code: string | undefined): ((v: number) => string) | null {
  // Quoted text and escaped characters stand for themselves, out of the way of the digits.
  const said: string[] = []
  const keep = (text: string) => String.fromCharCode(0xe000 + said.push(text) - 1)
  const plain = (code ?? '')
    .replace(/"([^"]*)"|\\(.)/g, (_, quoted, one) => keep(quoted ?? one))
    .replace(/\[\$([^\]-]*)[^\]]*\]/g, (_, sign) => keep(sign))
    .replace(/_.|\*.|\[(black|blue|cyan|green|magenta|red|white|yellow)\]/gi, '')
  const sections = plain.split(';').map((s) => /^([^#0?.]*)([#0?,]*)(\.[0#?]+)?(,*)([^#0?]*)$/.exec(s))
  if (!sections[0]?.[2] || sections.some((s) => !s) || /[a-df-z@/\[\]]|e[+-]/i.test(plain) || sections.some((s) => s![2].length > 20 || (s![3] ?? '').length > 20)) return null
  return (v) => {
    const own = v < 0 && sections.length > 1 ? 1 : v === 0 && sections.length > 2 ? 2 : 0
    const [, before, whole, decimals = '', scale, after] = sections[own]!
    const text = whole ? Math.abs((v * (after.includes('%') ? 100 : 1)) / 1000 ** (scale.length + (/,+$/.exec(whole)?.[0].length ?? 0))).toLocaleString('en-US', {
      useGrouping: /,[#0?]/.test(whole), minimumIntegerDigits: Math.max(1, whole.replace(/[^0]/g, '').length),
      minimumFractionDigits: decimals.replace(/[^0]/g, '').length, maximumFractionDigits: Math.max(0, decimals.length - 1),
    }) : ''
    return (v < 0 && own === 0 && /[1-9]/.test(text) ? '-' : '') + (before + text + after).replace(/[\ue000-\uf8ff]/g, (c) => said[c.charCodeAt(0) - 0xe000])
  }
}

/** How an axis shows its numbers: by its format, or shortened. */
export const shownOn = (axis: ChartAxis | undefined, percent = false) => formatter(axis?.format) ?? ((v: number) => compact(v, percent))

export const full = (v: number) => v.toLocaleString(undefined, { maximumFractionDigits: 6 })

export function clip(s: string, room: number, size = FONT) {
  if (textWidth(s, size) <= room) return s
  const n = Math.max(1, Math.floor(room / (size * 0.56)) - 1)
  return s.length > n ? `${s.slice(0, n)}…` : s
}

/** What a point says when the pointer is on it. */
export interface Said {
  title: string
  lines: { color: string; label: string; value: string }[]
}

/** Whether a series is drawn as a line or dots, not filled. */
export const isLines = (c: ChartView, look: SeriesInk) => {
  const group = c.groups?.[look.group]
  return !!group && (group.kind === 'radar' ? group.variant !== 'filled' : ['line', 'scatter', 'stock'].includes(group.kind))
}

/** Each series' color: its own, or the theme's next accent. */
export function seriesColor(c: ChartView, i: number) {
  const s = c.series[i]
  const look = s?.look
  // Columns are seen by their outline only without a fill: with none in the file, theirs is the theme's.
  const plain = look && !look.fill && c.groups?.[look.group]?.kind !== 'other'
  const own = (look && isLines(c, look) ? [look.line, look.markerFill, look.fill] : plain ? [] : [look?.fill, look?.line]).find((ink) => ink && ink !== 'none')
  return own ?? (look ? undefined : s?.color) ?? c.palette[(look?.index ?? i) % c.palette.length] ?? '#4472C4'
}

export interface PlotProps {
  inks: Inks
  chart: ChartView
  box: { left: number; top: number; right: number; bottom: number }
  show: (e: React.MouseEvent, t: Said) => void
  hide: () => void
}

export type Point = [number, number]

export interface Scale {
  ticks: number[]
  /** How far along the axis a value is, 0 to 1. */
  at: (v: number) => number
  /** Where the other axis crosses: 0, or the end nearest it. */
  base: number
}

/**
 * An axis over `data`, by the file's limits or, without them, Excel's: from 0, unless the values
 * differ by less than a sixth of the largest. A scatter chart's x axis (`fit`) needn't have 0.
 */
export function scaleOf(data: number[], axis: ChartAxis | undefined, count: number, { fit = false, zero = false, percent = false } = {}): Scale {
  let lo = Infinity
  let hi = -Infinity
  const log = axis?.log
  for (const v of data) if (!log || v > 0) [lo, hi] = [Math.min(lo, v), Math.max(hi, v)]
  if (lo > hi) [lo, hi] = log ? [1, log] : [0, 1]
  if (log) {
    const power = (v: number, round: (n: number) => number) => log ** round(Number((Math.log(v) / Math.log(log)).toPrecision(12)))
    lo = axis.min ?? power(lo, Math.floor)
    hi = axis.max ?? power(hi, Math.ceil)
    if (hi <= lo) hi = lo * log
    const ticks: number[] = []
    for (let v = lo; v <= hi * 1.0001 && ticks.length < 50; v *= log) ticks.push(v)
    return { ticks, at: turned(axis, (v) => Math.log(Math.max(v, lo * 1e-6) / lo) / Math.log(hi / lo)), base: lo }
  }
  const span = hi - lo
  if (percent) [lo, hi] = [lo < 0 ? -1 : 0, hi > 0 ? 1 : 0]
  else if (fit) [lo, hi] = span ? [lo - span / 20, hi + span / 20] : [lo - 1, hi + 1]
  else {
    const near = !zero && span > 0 && span <= Math.max(Math.abs(lo), Math.abs(hi)) / 6
    const [low, high] = [lo, hi]
    lo = low >= 0 ? (near ? low - span / 20 : 0) : low - (Math.max(high, 0) - low) / 20
    hi = high <= 0 ? (near ? high + span / 20 : 0) : high + (high - Math.min(low, 0)) / 20
  }
  lo = axis?.min ?? (axis?.max !== undefined && lo >= axis.max ? axis.max - 1 : lo)
  hi = axis?.max ?? (hi <= lo ? lo + 1 : hi)
  const raw = (hi - lo) / Math.max(1, count)
  const mag = 10 ** Math.floor(Math.log10(raw))
  const steps = [0.5, 1, 2, 5, 10].map((m) => m * mag)
  // Between limits the file sets, labels that land on both come before their number.
  const lands = (s: number) => [axis?.min, axis?.max].every((v) => v === undefined || Math.abs(v / s - Math.round(v / s)) < 1e-6)
  const set = axis?.min !== undefined || axis?.max !== undefined
  let step = (set && steps.find((s) => s >= raw / 2 && s <= raw * 2 && lands(s))) || steps.find((s) => s >= raw) || 10 * mag
  if (axis?.unit && (hi - lo) / axis.unit <= 60) step = axis.unit
  if (axis?.min === undefined) lo = Math.floor(lo / step + 1e-9) * step
  if (axis?.max === undefined) hi = lo + Math.ceil((hi - lo) / step - 1e-9) * step
  const ticks: number[] = []
  for (let i = 0; lo + i * step <= hi + step * 1e-6 && i < 62; i++) ticks.push(Number((lo + i * step).toPrecision(12)))
  return { ticks, at: turned(axis, (v) => (v - lo) / (hi - lo)), base: Math.min(hi, Math.max(lo, 0)) }
}

/** The part of a line from `a` to `b` inside a box, if any of it is. */
export function inside([x0, y0]: Point, [x1, y1]: Point, [left, top, right, bottom]: number[]): [Point, Point] | null {
  let from = 0
  let to = 1
  const [dx, dy] = [x1 - x0, y1 - y0]
  for (const [d, room] of [[-dx, x0 - left], [dx, right - x0], [-dy, y0 - top], [dy, bottom - y0]]) {
    if (d === 0 && room < 0) return null
    if (d < 0) from = Math.max(from, room / d)
    if (d > 0) to = Math.min(to, room / d)
  }
  return from > to ? null : [[x0 + from * dx, y0 + from * dy], [x0 + to * dx, y0 + to * dy]]
}

export const turned = (axis: ChartAxis | undefined, at: (v: number) => number) => (axis?.reversed ? (v: number) => 1 - at(v) : at)


/** The SVG properties of a line, in `color` when its file has none for it. */
export const strokeOf = (look: StrokeInk | undefined, color: string, width = 1) => ({
  stroke: look?.ink ?? color,
  strokeWidth: look?.width ?? width,
  strokeDasharray: dashes(look?.dash, look?.width ?? width).join(' ') || undefined,
})
