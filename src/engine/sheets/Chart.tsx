// A chart on a sheet, drawn as SVG from what the engine says it shows (ChartView): columns,
// bars, lines, areas, pies, doughnuts and scatter plots, with axes, a legend and a tooltip.
// Charts sit on the sheet's paper, in the workbook theme's colors, as in Excel. On a dark page the
// paper, text and lines turn with it, and bars and lines keep their colors where they show.

import { memo, useMemo, useState } from 'react'
import type { DarkPage } from '../pageColorMap'
import { mapCss } from '../pageColorMap'
import { dashes } from '../dashes'
import { contrast, parseColor } from '../../lib/themeRuntime'
import type { ChartAxis, ChartDates, ChartGroup, ChartKind, ChartView, SeriesInk } from './engine'

interface Inks {
  paper: string
  edge: string
  ink: string
  muted: string
  grid: string
  axis: string
}
const PAPER: Inks = { paper: '#ffffff', edge: '#d9d9d9', ink: '#404040', muted: '#6b6b6b', grid: '#e3e3e3', axis: '#bfbfbf' }
const inksOn = (dark: DarkPage): Inks => ({
  paper: mapCss(PAPER.paper, 'fill', dark),
  edge: mapCss(PAPER.edge, 'border', dark),
  ink: mapCss(PAPER.ink, 'ink', dark),
  muted: mapCss(PAPER.muted, 'ink', dark),
  grid: mapCss(PAPER.grid, 'border', dark),
  axis: mapCss(PAPER.axis, 'border', dark),
})
const markOn = (color: string, dark: DarkPage) => mapCss(color, 'mark', dark)
/** A line around a column, or a fill, may be white to hide on paper: then it hides on the dark page. */
const inkOn = (ink: SeriesInk, dark: DarkPage, lines: boolean): SeriesInk => ({
  ...ink,
  fill: ink.fill && markOn(ink.fill, dark),
  line: ink.line && (lines ? markOn(ink.line, dark) : mapCss(ink.line, 'border', dark)),
  markerFill: ink.markerFill && markOn(ink.markerFill, dark),
  points: ink.points?.map(([i, c]) => [i, markOn(c, dark)]),
})
const FONT = 11
const TITLE = 14

/** About how wide text is, for laying out labels without measuring. */
const textWidth = (s: string, size = FONT) => s.length * size * 0.56

/** 1,234 · 12.9K · 4.2M, or a percent. */
function compact(v: number, percent = false) {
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
function formatter(code: string | undefined): ((v: number) => string) | null {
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
const shownOn = (axis: ChartAxis | undefined, percent = false) => formatter(axis?.format) ?? ((v: number) => compact(v, percent))

const full = (v: number) => v.toLocaleString(undefined, { maximumFractionDigits: 6 })

function clip(s: string, room: number, size = FONT) {
  if (textWidth(s, size) <= room) return s
  const n = Math.max(1, Math.floor(room / (size * 0.56)) - 1)
  return s.length > n ? `${s.slice(0, n)}…` : s
}

interface Tip {
  x: number
  y: number
  title: string
  lines: { color: string; label: string; value: string }[]
}

/** Whether a series is drawn as a line or dots, not filled. */
const isLines = (c: ChartView, look: SeriesInk) => ['line', 'scatter'].includes(c.groups?.[look.group]?.kind ?? '')

/** Each series' color: its own, or the theme's next accent. */
function seriesColor(c: ChartView, i: number) {
  const s = c.series[i]
  const look = s?.look
  // Columns are seen by their outline only without a fill: with none in the file, theirs is the theme's.
  const plain = look && !look.fill && c.groups?.[look.group]?.kind !== 'other'
  const own = (look && isLines(c, look) ? [look.line, look.markerFill, look.fill] : plain ? [] : [look?.fill, look?.line]).find((ink) => ink && ink !== 'none')
  return own ?? (look ? undefined : s?.color) ?? c.palette[(look?.index ?? i) % c.palette.length] ?? '#4472C4'
}

const listedOf = (c: ChartView) => (c.listed ?? c.series.map((_, i) => i)).filter((i) => !c.series[i].hidden)

/** The one series a pie shows. */
const pieSeries = (c: ChartView) => c.series.find((s) => !s.hidden)

/** A pie's slice takes its own color, or the theme's in turn. */
const sliceColor = (c: ChartView, i: number) => pieSeries(c)?.look?.points?.find(([p]) => p === i)?.[1] ?? c.palette[i % c.palette.length]

export const ChartSvg = memo(function ChartSvg({ chart: real, width, height, dark = null }: { chart: ChartView; width: number; height: number; dark?: DarkPage | null }) {
  const inks = useMemo(() => (dark ? inksOn(dark) : PAPER), [dark])
  const chart = useMemo(
    () => (dark ? { ...real, palette: real.palette.map((c) => markOn(c, dark)), series: real.series.map((s) => ({ ...s, color: s.color && markOn(s.color, dark), look: s.look && inkOn(s.look, dark, isLines(real, s.look)) })) } : real),
    [real, dark],
  )
  const [tip, setTip] = useState<Tip | null>(null)
  const pie = chart.kind === 'pie' || chart.kind === 'doughnut'
  // What the legend lists: series, or a pie's categories.
  const legendItems = useMemo(
    () =>
      pie
        ? chart.categories.map((c, i) => ({ label: c || `${i + 1}`, color: sliceColor(chart, i) }))
        : listedOf(chart).map((i) => ({ label: chart.series[i].name, color: seriesColor(chart, i) })),
    [chart, pie],
  )
  const pad = 12
  let top = pad
  let left = pad
  let right = width - pad
  let bottom = height - pad
  const title = chart.title?.trim()
  if (title) top += TITLE + 10
  const legend = chart.legend && legendItems.length > 0 ? chart.legend : null
  const legendRows: { label: string; color: string; x: number; y: number }[] = []
  if (legend === 'bottom' || legend === 'top') {
    // Rows of swatches, centered.
    const items = legendItems.map((it) => ({ ...it, w: 14 + Math.min(textWidth(it.label), 140) + 14 }))
    const rows: (typeof items)[] = [[]]
    let rowW = 0
    for (const it of items) {
      if (rowW + it.w > width - 2 * pad && rows[rows.length - 1].length) {
        rows.push([])
        rowW = 0
      }
      rows[rows.length - 1].push(it)
      rowW += it.w
    }
    const shown = rows.slice(0, 3)
    const h = shown.length * 16 + 6
    const y0 = legend === 'bottom' ? bottom - h + 12 : top + 2
    shown.forEach((row, ri) => {
      const total = row.reduce((s, it) => s + it.w, 0)
      let x = (width - total) / 2
      for (const it of row) {
        legendRows.push({ label: it.label, color: it.color, x, y: y0 + ri * 16 })
        x += it.w
      }
    })
    if (legend === 'bottom') bottom -= h + 4
    else top += h
  } else if (legend === 'right' || legend === 'left') {
    const w = Math.min(Math.max(...legendItems.map((it) => textWidth(it.label))) + 24, width * 0.35)
    const n = Math.min(legendItems.length, Math.floor((bottom - top) / 18))
    const y0 = (top + bottom) / 2 - (n * 18) / 2 + 6
    legendItems.slice(0, n).forEach((it, i) => legendRows.push({ ...it, label: clip(it.label, w - 20), x: legend === 'right' ? right - w + 6 : left, y: y0 + i * 18 }))
    if (legend === 'right') right -= w + 6
    else left += w + 6
  }

  const show = (e: React.MouseEvent, t: Omit<Tip, 'x' | 'y'>) => {
    const box = (e.currentTarget as SVGElement).ownerSVGElement!.getBoundingClientRect()
    setTip({ x: e.clientX - box.left, y: e.clientY - box.top, ...t })
  }
  const hide = () => setTip(null)

  let plot: React.ReactNode
  if (pie) plot = <PiePlot inks={inks} chart={chart} box={{ left, top, right, bottom }} show={show} hide={hide} />
  else if (chart.kind === 'other' && !chart.groups?.some((g) => DEPTH[g.kind] !== undefined)) plot = <text x={width / 2} y={(top + bottom) / 2} textAnchor="middle" fill={inks.muted} fontSize={12}>This kind of chart isn’t shown here</text>
  else plot = <AxisPlot inks={inks} chart={chart} box={{ left, top, right, bottom }} show={show} hide={hide} />

  return (
    <div className="sg-chart-svg" onMouseLeave={hide}>
      <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} fontFamily="Calibri, Carlito, 'Segoe UI', sans-serif" fontSize={FONT}>
        <rect x={0.5} y={0.5} width={width - 1} height={height - 1} fill={inks.paper} stroke={inks.edge} />
        {title && (
          <text x={width / 2} y={pad + TITLE} textAnchor="middle" fill={inks.ink} fontSize={TITLE}>
            {clip(title, width - 2 * pad, TITLE)}
          </text>
        )}
        {plot}
        {legendRows.map((it, i) => (
          <g key={i} transform={`translate(${it.x} ${it.y})`}>
            <rect x={0} y={-8} width={9} height={9} rx={2} fill={it.color} />
            <text x={14} y={0} fill={inks.ink}>
              {clip(it.label, 140)}
            </text>
          </g>
        ))}
      </svg>
      {tip && (
        <div className="sg-chart-tip" style={{ left: Math.min(tip.x + 12, width - 140), top: Math.max(4, tip.y - 12) }}>
          {tip.title && <strong>{tip.title}</strong>}
          {tip.lines.map((l, i) => (
            <span key={i}>
              <i style={{ background: l.color }} />
              {l.label && <em>{l.label}</em>}
              {l.value}
            </span>
          ))}
        </div>
      )}
    </div>
  )
})

interface PlotProps {
  inks: Inks
  chart: ChartView
  box: { left: number; top: number; right: number; bottom: number }
  show: (e: React.MouseEvent, t: Omit<Tip, 'x' | 'y'>) => void
  hide: () => void
}

function PiePlot({ inks, chart, box, show, hide }: PlotProps) {
  const s = pieSeries(chart)
  if (!s) return null
  const values = s.values.map((v) => (v && v > 0 ? v : 0))
  const total = values.reduce((a, b) => a + b, 0)
  const cx = (box.left + box.right) / 2
  const cy = (box.top + box.bottom) / 2
  const outside = s.look?.labels?.some(([, , place]) => place === 'outEnd')
  const r = Math.max(4, Math.min(box.right - box.left, box.bottom - box.top) / 2 - (outside ? 20 : 2))
  const hole = chart.kind === 'doughnut' ? r * 0.55 : 0
  if (!total) return <circle cx={cx} cy={cy} r={r} fill="none" stroke={inks.grid} />
  let a = -Math.PI / 2
  const labels = (s.look?.labels ?? []).flatMap(([i, text, place]) => {
    if (!values[i]) return []
    const mid = -Math.PI / 2 + ((values.slice(0, i).reduce((x, y) => x + y, 0) + values[i] / 2) / total) * Math.PI * 2
    const far = place === 'outEnd' ? r + 10 : hole ? (r + hole) / 2 : r * 0.65
    const fill = parseColor(sliceColor(chart, i))
    const light = place !== 'outEnd' && fill && contrast([fill[0], fill[1], fill[2]], [255, 255, 255]) > 3
    return [
      <text key={`t${i}`} x={cx + far * Math.cos(mid)} y={cy + far * Math.sin(mid) + 4} textAnchor="middle" fill={place === 'outEnd' ? inks.ink : light ? '#ffffff' : '#262626'} pointerEvents="none">
        {text}
      </text>,
    ]
  })
  return (
    <g>
      {values.map((v, i) => {
        if (!v) return null
        const sweep = (v / total) * Math.PI * 2
        const a2 = a + sweep
        const p = (ang: number, rad: number) => `${cx + rad * Math.cos(ang)} ${cy + rad * Math.sin(ang)}`
        const large = sweep > Math.PI ? 1 : 0
        const d =
          sweep >= Math.PI * 2 - 1e-6
            ? `M ${p(0, r)} A ${r} ${r} 0 1 1 ${p(Math.PI, r)} A ${r} ${r} 0 1 1 ${p(0, r)} Z` + (hole ? ` M ${p(0, hole)} A ${hole} ${hole} 0 1 0 ${p(Math.PI, hole)} A ${hole} ${hole} 0 1 0 ${p(0, hole)} Z` : '')
            : hole
              ? `M ${p(a, r)} A ${r} ${r} 0 ${large} 1 ${p(a2, r)} L ${p(a2, hole)} A ${hole} ${hole} 0 ${large} 0 ${p(a, hole)} Z`
              : `M ${cx} ${cy} L ${p(a, r)} A ${r} ${r} 0 ${large} 1 ${p(a2, r)} Z`
        a = a2
        const color = sliceColor(chart, i)
        return (
          <path
            key={i}
            d={d}
            fill={color}
            stroke={inks.paper}
            strokeWidth={2}
            fillRule="evenodd"
            onMouseMove={(e) => show(e, { title: chart.categories[i] ?? '', lines: [{ color, label: '', value: `${full(v)} (${Math.round((v / total) * 1000) / 10}%)` }] })}
            onMouseLeave={hide}
          />
        )
      })}
      {labels}
    </g>
  )
}

type Point = [number, number]

interface Scale {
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
function scaleOf(data: number[], axis: ChartAxis | undefined, count: number, { fit = false, zero = false, percent = false } = {}): Scale {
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
function inside([x0, y0]: Point, [x1, y1]: Point, [left, top, right, bottom]: number[]): [Point, Point] | null {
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

const turned = (axis: ChartAxis | undefined, at: (v: number) => number) => (axis?.reversed ? (v: number) => 1 - at(v) : at)

/** `items` that fit in `room`, one in so many. */
const everyFit = (count: number, each: number, room: number) => Math.max(1, Math.ceil((count * each) / Math.max(1, room)))

/** Areas are drawn first, then columns, lines and dots, as Excel stacks them. */
const DEPTH: Partial<Record<ChartKind, number>> = { area: 0, column: 1, bar: 1, line: 2, scatter: 3 }

/** The categories some groups share, and where they are. */
interface Along {
  look: ChartAxis
  labels: string[]
  dates?: ChartDates
  /** How many places there are, and the points in the order of theirs. */
  places: number
  placed: number[]
  named: [number, string][]
}

function alongOf(look: ChartAxis, labels: string[], dates: ChartDates | undefined, n: number): Along {
  // On a date axis points are at their dates, in that order, and its labels are at theirs.
  const placed = dates ? dates.at.flatMap((p, i) => (p === null ? [] : [i])).sort((a, b) => dates.at[a]! - dates.at[b]!) : Array.from({ length: n }, (_, i) => i)
  return { look, labels, dates, places: dates?.places ?? n, placed, named: dates?.labels ?? labels.map((c, i) => [i, c]) }
}

const PLAIN_AXIS: ChartAxis = { id: '', categories: false, reversed: false, hidden: false, far: false }

function AxisPlot({ inks, chart, box, show, hide }: PlotProps) {
  const groups: ChartGroup[] = chart.groups ?? [{ kind: chart.kind, grouping: chart.grouping, x: PLAIN_AXIS, y: PLAIN_AXIS, overlap: chart.grouping === 'standard' ? 0 : 100, between: true }]
  const blanks = chart.blanks ?? 'gap'
  const layers = groups
    .map((g) => ({ ...g, stacked: g.grouping !== 'standard' && g.kind !== 'scatter', percent: g.grouping === 'percentStacked' && g.kind !== 'scatter' }))
    .map((g, i) => ({ ...g, series: chart.series.map((s, index) => ({ ...s, index, base: [] as number[], tops: [] as (number | null)[] })).filter((s) => !s.hidden && (s.look?.group ?? 0) === i) }))
    .filter((g) => g.series.length && DEPTH[g.kind] !== undefined)
  if (!layers.length) return null
  const flat = layers.filter((g) => g.kind !== 'scatter')
  // A second group can have categories of its own.
  const ownOf = (g: ChartGroup) => chart.ownCategories?.find((o) => o.axis === g.x.id)
  const longest = (labels: string[], on: typeof flat) => Math.max(labels.length, ...on.flatMap((g) => g.series.map((s) => s.values.length)))
  const shared = flat.filter((g) => !ownOf(g))
  const n = shared.length ? longest(chart.categories, shared) : 0
  const countOf = (g: ChartGroup) => {
    const own = ownOf(g)
    return own ? (own.dates?.at.length ?? longest(own.categories, flat.filter((o) => o.x.id === own.axis))) : n
  }

  // Values as plotted: stacked series start where the ones before them in their group end.
  for (const g of layers) {
    const count = countOf(g)
    const up = new Array(count).fill(0)
    const down = new Array(count).fill(0)
    const totals = Array.from({ length: count }, (_, i) => g.series.reduce((sum, s) => sum + Math.abs(s.values[i] ?? 0), 0))
    for (const s of g.series) {
      if (g.kind === 'scatter') {
        s.tops = blanks === 'zero' ? s.values.map((v) => v ?? 0) : s.values
        continue
      }
      for (let i = 0; i < count; i++) {
        let v = s.values[i] ?? (g.kind === 'area' || blanks === 'zero' ? 0 : null)
        if (v !== null && g.percent) v = totals[i] ? v / totals[i] : 0
        const acc = (v ?? 0) >= 0 ? up : down
        s.base[i] = g.stacked ? acc[i] : 0
        s.tops[i] = v === null ? null : s.base[i] + v
        if (g.stacked) acc[i] = s.tops[i] ?? acc[i]
      }
    }
  }

  const first = layers[0]
  const horizontal = first.kind === 'bar'
  // Each value axis's scale, over every group on it.
  const down = Math.max(2, Math.floor((box.bottom - box.top) / 40))
  const across = Math.max(2, Math.floor((box.right - box.left) / 70))
  const present = (v: number | null): v is number => v !== null && Number.isFinite(v)
  const scales = new Map<string, Scale & { percent: boolean; look: ChartAxis }>()
  for (const g of layers) {
    if (scales.has(g.y.id)) continue
    const on = layers.filter((o) => o.y.id === g.y.id)
    const percent = on.every((o) => o.percent)
    const data = on.flatMap((o) => o.series.flatMap((s) => s.tops.filter(present)))
    scales.set(g.y.id, { ...scaleOf(data, g.y, g.kind === 'bar' ? across : down, { percent, zero: on.some((o) => o.kind === 'area') }), percent, look: g.y })
  }
  const xOf = (s: { x: (number | null)[] | null; values: (number | null)[] }) => s.x ?? s.values.map((_, i) => i + 1)
  const dots = layers.filter((g) => g.kind === 'scatter')
  const xScales = new Map<string, Scale>()
  for (const g of dots) {
    // Dots on a chart's categories count them from 1.
    if (g.x.categories && n) xScales.set(g.x.id, { ticks: [], at: turned(g.x, (v) => (v - 0.5) / n), base: 0 })
    else if (!xScales.has(g.x.id)) {
      const data = dots.filter((o) => o.x.id === g.x.id).flatMap((o) => o.series.flatMap((s) => xOf(s).filter(present)))
      xScales.set(g.x.id, scaleOf(data, g.x, across, { fit: true }))
    }
  }

  // Room for labels: values beside or under the plot, a second axis across from the first.
  const labelled = [...scales.values()].filter((s) => !s.look.hidden)
  // Two on one side would be over each other, so the other goes across.
  const near = labelled.find((s) => !s.look.far) ?? (labelled.length > 1 ? labelled[0] : undefined)
  const far = labelled.find((s) => s !== near)
  const widest = (s: (Scale & { percent: boolean; look: ChartAxis }) | undefined) => (s ? Math.max(...s.ticks.map((t) => textWidth(shownOn(s.look, s.percent)(t)))) + 6 : 0)
  const catAxis = (flat[0] ?? first).x
  const catLabels = chart.categories.length ? chart.categories : Array.from({ length: n }, (_, i) => String(i + 1))
  const base = alongOf(shared[0]?.x ?? catAxis, catLabels, chart.dates, n)
  const owned = new Map<string, Along>()
  for (const g of flat) {
    const own = ownOf(g)
    if (own && !owned.has(own.axis)) owned.set(own.axis, alongOf(g.x, own.categories, own.dates, countOf(g)))
  }
  const alongFor = (g: ChartGroup) => owned.get(g.x.id) ?? base
  const main = flat.length ? alongFor(flat[0]) : base
  const { named } = main
  // Another one's labels go across from it, unless the file hides them.
  const over = [...(shared.length ? [base] : []), ...owned.values()].find((a) => a !== main && !a.look.hidden)
  const catW = horizontal && !catAxis.hidden ? Math.min(Math.max(...named.map(([, c]) => textWidth(c)), 10), (box.right - box.left) * 0.3) + 6 : 0
  const sideW = horizontal ? catW : widest(near)
  const above = horizontal || catAxis.hidden || main !== base ? [] : (chart.above ?? [])
  const overW = horizontal && over ? Math.min(Math.max(...over.named.map(([, c]) => textWidth(c)), 10), (box.right - box.left) * 0.3) + 6 : 0
  const under = horizontal ? (near ? FONT + 6 : 0) : FONT + 8 + (above.length ? FONT + 4 : 0)
  // Axis titles sit where the axes are: along the bottom, turned on the side — when the
  // plot still fits with them. A tight chart keeps its plot and drops the titles.
  const xTitle = (horizontal ? chart.valTitle : chart.catTitle)?.trim()
  const yTitle = (horizontal ? chart.catTitle : chart.valTitle)?.trim()
  const right = box.right - 4 - (horizontal ? overW : widest(far))
  const top = box.top + 4 + ((horizontal ? far : over) ? FONT + 8 : 0)
  const showX = !!xTitle && box.bottom - under - (FONT + 8) - top >= 10
  const showY = !!yTitle && right - box.left - sideW - (FONT + 6) >= 10
  const left = box.left + sideW + (showY ? FONT + 6 : 0)
  const bottom = box.bottom - under - (showX ? FONT + 8 : 0)
  const w = right - left
  const h = bottom - top
  if (w < 10 || h < 10) return null

  const els: React.ReactNode[] = []
  // Gridlines, at the first group's values if those show, and value labels.
  const values = scales.get(first.y.id)!
  const ruled = labelled.length && !labelled.includes(values) ? (near ?? far) : values
  for (const s of new Set([near ?? far, far, labelled.length ? undefined : values])) {
    if (!s) continue
    const lines = s === ruled
    const shown = shownOn(s.look, s.percent)
    for (const t of s.ticks) {
      const p = horizontal ? left + s.at(t) * w : bottom - s.at(t) * h
      const label = !s.look.hidden && shown(t)
      els.push(
        <g key={`g${s === far ? 'f' : ''}${t}`}>
          {lines && (horizontal ? <line x1={p} x2={p} y1={top} y2={bottom} stroke={inks.grid} /> : <line x1={left} x2={right} y1={p} y2={p} stroke={inks.grid} />)}
          {label && (
            <text x={horizontal ? p : s === far ? right + 6 : left - 6} y={horizontal ? (s === far ? top - 8 : bottom + FONT + 4) : p + 4} textAnchor={horizontal ? 'middle' : s === far ? 'start' : 'end'} fill={inks.muted}>
              {label}
            </text>
          )}
        </g>,
      )
    }
  }
  // Excel lists a bar chart's categories from the bottom up.
  // A deleted axis leaves its groups on the first one's scale.
  const scaleFor = (a: Along) => (a.look.deleted ? base : a)
  const laid = (a: Along) => {
    const { dates, places } = a
    const { look } = scaleFor(a)
    const on = flat.filter((g) => scaleFor(alongFor(g)) === scaleFor(a))
    const between = !on.length || places < 2 || on.some((g) => g.kind === 'column' || g.kind === 'bar' || g.between)
    const along = (place: number) => {
      const t = between ? (place + 0.5) / places : place / (places - 1)
      return horizontal ? (look.reversed ? top + t * h : bottom - t * h) : look.reversed ? right - t * w : left + t * w
    }
    return { ...a, look, band: (horizontal ? h : w) / Math.max(1, places), along, catPos: (i: number) => along(dates ? (dates.at[i] ?? 0) : i) }
  }
  const axes = new Map([base, ...owned.values()].map((a) => [a, laid(a)]))
  const axisFor = (g: ChartGroup) => axes.get(alongFor(g))!
  const { band, along, catPos } = axes.get(main)!
  /** One in so many of an axis's labels that fit beside each other, and the room for each. */
  const fitting = ({ named, band }: { named: [number, string][]; band: number }, each: number): [number, number] => {
    const apart = named.length > 1 ? ((named[named.length - 1][0] - named[0][0]) / (named.length - 1)) * band : w
    const step = everyFit(named.length, each, named.length * apart)
    return [step, apart * step]
  }
  const wide = (named: [number, string][]) => Math.max(...named.map(([, c]) => Math.min(textWidth(c), 120))) + 8
  if (flat.length && !catAxis.hidden) {
    // Category labels, skipping some when they'd overlap.
    const [step, room] = fitting({ named, band }, horizontal ? FONT + 2 : wide(named))
    named.forEach(([place, c], i) => {
      if (i % step) return
      els.push(
        horizontal ? (
          <text key={`c${i}`} x={left - 6} y={along(place) + 4} textAnchor="end" fill={inks.muted}>
            {clip(c, catW - 6)}
          </text>
        ) : (
          <text key={`c${i}`} x={along(place)} y={bottom + FONT + 6} textAnchor="middle" fill={inks.muted}>
            {clip(c, room - 4)}
          </text>
        ),
      )
    })
    // The level over them: its name under the ones it covers, and a line between.
    for (const [name, from, to] of above) {
      const [a, b] = [catPos(from), catPos(to - 1)]
      const edge = Math.min(a, b) - band / 2
      els.push(
        <g key={`o${from}`}>
          {from > 0 && <line x1={catAxis.reversed ? Math.max(a, b) + band / 2 : edge} x2={catAxis.reversed ? Math.max(a, b) + band / 2 : edge} y1={bottom} y2={bottom + 2 * FONT + 8} stroke={inks.axis} />}
          <text x={(a + b) / 2} y={bottom + 2 * FONT + 10} textAnchor="middle" fill={inks.muted}>
            {clip(name, band * (to - from) - 4)}
          </text>
        </g>,
      )
    }
  } else if (!horizontal) {
    // A scatter chart's x axis is numbers too.
    const g = dots.find((g) => !g.x.hidden && !g.x.categories)
    const shown = formatter(g?.x.format) ?? ((t: number) => (Math.abs(t) < 1e4 ? String(t) : compact(t)))
    for (const t of (g && xScales.get(g.x.id)?.ticks) || [])
      els.push(
        <text key={`x${t}`} x={left + xScales.get(g!.x.id)!.at(t) * w} y={bottom + FONT + 4} textAnchor="middle" fill={inks.muted}>
          {shown(t)}
        </text>,
      )
  }
  if (over) {
    const axis = axes.get(over)!
    const [step, room] = fitting(axis, horizontal ? FONT + 2 : wide(axis.named))
    axis.named.forEach(([place, c], i) => {
      if (i % step) return
      const at = axis.along(place)
      els.push(
        <text key={`f${i}`} x={horizontal ? right + 6 : at} y={horizontal ? at + 4 : top - 10} textAnchor={horizontal ? 'start' : 'middle'} fill={inks.muted}>
          {clip(c, horizontal ? overW - 6 : room - 4)}
        </text>,
      )
    })
  }
  if (showX && xTitle)
    els.push(
      <text key="xt" x={(left + right) / 2} y={box.bottom - 4} textAnchor="middle" fill={inks.muted}>
        {clip(xTitle, w)}
      </text>,
    )
  if (showY && yTitle)
    els.push(
      <text key="yt" transform={`translate(${box.left + FONT} ${(top + bottom) / 2}) rotate(-90)`} textAnchor="middle" fill={inks.muted}>
        {clip(yTitle, h)}
      </text>,
    )

  const listed = listedOf(chart).map((index) => ({ s: chart.series[index], index })).filter(({ s }) => groups[s.look?.group ?? 0]?.kind !== 'scatter')
  // The points at one place, of every axis with some there.
  type Stop = { at: number; points: [Along, number][] }
  const stops: Stop[] = []
  const each = [...new Set(flat.map(alongFor))].flatMap((a) => a.placed.map((i): Stop => ({ at: axes.get(a)!.catPos(i), points: [[a, i]] })))
  for (const s of each.sort((a, b) => a.at - b.at)) {
    const last = stops[stops.length - 1]
    if (last && s.at - last.at < 0.5 && !last.points.some(([a]) => a === s.points[0][0])) last.points.push(...s.points)
    else stops.push(s)
  }
  const tipOf = ({ points }: Stop) => ({
    title: points[0][0].labels[points[0][1]] ?? '',
    lines: listed.flatMap(({ s, index }) => {
      const point = points.find(([a]) => a === alongFor(groups[s.look?.group ?? 0]))
      return point ? [{ color: seriesColor(chart, index), label: s.name, value: s.values[point[1]] == null ? '—' : full(s.values[point[1]]!) }] : []
    }),
  })
  const tipFor = (axis: Along, i: number) => tipOf(stops.find((s) => s.points.some(([a, p]) => a === axis && p === i)) ?? { at: 0, points: [[axis, i]] })
  const marks: React.ReactNode[] = []
  const labels: React.ReactNode[] = []
  // A point's label: over a line or dot, past a column's end, or where the file puts it.
  const label = (s: SeriesInk | undefined, key: string, i: number, [x, y]: Point, column?: { size: number; along: 1 | -1; bar: boolean; stacked: boolean; fill: string }) => {
    const found = s?.labels?.find(([p]) => p === i)
    if (!found || x < left - 1 || x > right + 1 || y < top - 1 || y > bottom + 1) return
    const [, text, asked] = found
    const place = asked ?? (column ? (column.stacked ? 'ctr' : 'outEnd') : 't')
    let [dx, dy] = place === 't' ? [0, -9] : place === 'b' ? [0, 9] : place === 'l' ? [-7, 0] : place === 'r' ? [7, 0] : [0, 0]
    let anchor: 'start' | 'middle' | 'end' = place === 'r' ? 'start' : place === 'l' ? 'end' : 'middle'
    if (column) {
      // How far from the column's end, back towards its foot.
      const back = place === 'ctr' ? column.size / 2 : place === 'inEnd' ? 8 : place === 'inBase' ? column.size - 8 : -8
      if (column.bar) {
        dx = -column.along * back
        anchor = place === 'outEnd' ? (column.along > 0 ? 'start' : 'end') : 'middle'
      } else dy = column.along * back
    }
    const inside = column && place !== 'outEnd' && column.fill !== 'none'
    const color = inside ? parseColor(column.fill) : null
    labels.push(
      <text key={key} x={x + dx} y={y + dy + 4} textAnchor={anchor} fill={color ? (contrast([color[0], color[1], color[2]], [255, 255, 255]) > 3 ? '#ffffff' : '#262626') : inks.ink} pointerEvents="none">
        {text}
      </text>,
    )
  }
  const inOrder = [...layers].sort((a, b) => Number(a.y.id !== first.y.id) - Number(b.y.id !== first.y.id) || DEPTH[a.kind]! - DEPTH[b.kind]!)
  for (const g of inOrder) {
    const y = scales.get(g.y.id)!
    const zero = y.base
    const axis = alongFor(g)
    const { look: catAxis, placed, band, catPos } = axisFor(g)
    const valuePos = (v: number) => (g.kind === 'bar' ? left + y.at(v) * w : bottom - y.at(v) * h)
    // The file's limits can leave part of a column or line out.
    const inPlot = (p: number) => (g.kind === 'bar' ? Math.min(right, Math.max(left, p)) : Math.min(bottom, Math.max(top, p)))
    if (g.kind === 'column' || g.kind === 'bar') {
      const count = g.stacked ? 1 : g.series.length
      const apart = 1 - g.overlap / 100
      const thick = Math.max(1, band / (1 + (count - 1) * apart + (g.gap ?? 150) / 100))
      const all = thick * (1 + (count - 1) * apart)
      g.series.forEach((s, si) => {
        for (const i of placed) {
          const v = s.tops[i]
          if (v == null) continue
          const a = inPlot(valuePos(g.stacked ? s.base[i] : zero))
          const b = inPlot(valuePos(v))
          const size = Math.abs(b - a)
          const own = s.look?.points?.find(([p]) => p === i)?.[1]
          const fill = own ?? s.look?.fill ?? seriesColor(chart, s.index)
          const edge = s.look?.line
          if (size < 0.5 || (fill === 'none' && (!edge || edge === 'none'))) continue
          const offset = g.stacked ? 0 : si * thick * apart
          // From the bottom up in a bar chart, as its categories are.
          const c = g.kind === 'bar' && !catAxis.reversed ? catPos(i) + all / 2 - offset - thick : catPos(i) - all / 2 + offset
          // Stacked columns are a pixel apart, unless the file outlines them.
          const inset = g.stacked && !edge && size > 3 && g.gap !== 0 ? 0.5 : 0
          const gap = !g.stacked && !s.look && count > 1 && thick > 6 ? 1 : 0
          const from = Math.min(a, b) + inset
          const rect = g.kind === 'bar' ? { x: from, y: c + gap, width: size - 2 * inset, height: thick - 2 * gap } : { x: c + gap, y: from, width: thick - 2 * gap, height: size - 2 * inset }
          const middle = c + thick / 2
          label(s.look, `b${s.index}-${i}`, i, g.kind === 'bar' ? [b, middle] : [middle, b], { size, along: (g.kind === 'bar') === b > a ? 1 : -1, bar: g.kind === 'bar', stacked: g.stacked, fill })
          marks.push(
            <rect key={`b${s.index}-${i}`} {...rect} fill={fill} shapeRendering={g.gap === 0 ? 'crispEdges' : undefined} stroke={edge} strokeWidth={edge && edge !== 'none' ? (s.look?.width ?? 1) : undefined} onMouseMove={(e) => show(e, tipFor(axis, i))} onMouseLeave={hide} />,
          )
        }
      })
      continue
    }
    const x = xScales.get(g.x.id)
    for (const s of g.kind === 'area' && g.stacked ? [...g.series].reverse() : g.series) {
      const color = seriesColor(chart, s.index)
      const line = s.look?.line
      const xs = xOf(s)
      const at = (i: number): Point | null => {
        const v = s.tops[i]
        const across = g.kind === 'scatter' ? xs[i] : i
        if (!present(v) || !present(across)) return null
        return [g.kind === 'scatter' ? left + x!.at(across) * w : catPos(i), valuePos(v)]
      }
      const order = g.kind === 'scatter' ? s.values.keys() : placed
      const stroke = { stroke: line ?? color, strokeWidth: s.look?.width ?? 2, strokeDasharray: dashes(s.look?.dash, s.look?.width ?? 2).join(' ') || undefined, strokeLinejoin: 'round' as const }
      // Lines break where there's no value, unless the file joins over them.
      const points: { p: Point; i: number }[] = []
      let d = ''
      let last: Point | null = null
      let end: Point | null = null
      for (const i of order) {
        const p = at(i)
        const piece = last && p && inside(last, p, [left, top, right, bottom])
        if (piece) {
          const [a, b] = piece
          d += `${end && end[0] === a[0] && end[1] === a[1] ? '' : `M ${a[0]} ${a[1]} `}L ${b[0]} ${b[1]} `
          end = b
        }
        if (p) points.push({ p, i })
        if (p || blanks !== 'span') last = p
      }
      if (g.kind !== 'area' && s.look?.labels) for (const { p, i } of points) label(s.look, `l${s.index}-${i}`, i, p)
      const out = ([x, y]: Point) => x < left - 1 || x > right + 1 || y < top - 1 || y > bottom + 1
      if (g.kind === 'area') {
        if (!points.length) continue
        const outline = [...points.map(({ p }) => p), ...points.map(({ i }): Point => [catPos(i), valuePos(g.stacked ? s.base[i] : zero)]).reverse()]
        marks.push(<path key={`a${s.index}`} d={`M ${outline.map((p) => `${p[0]} ${inPlot(p[1])}`).join(' L ')} Z`} fill={s.look?.fill ?? color} {...(line ? stroke : {})} />)
        continue
      }
      // Without the file's word on it, a scatter chart is dots alone.
      const joined = g.kind === 'line' || !!s.look
      if (joined && line !== 'none' && d) marks.push(<path key={`l${s.index}`} d={d} fill="none" {...stroke} strokeLinecap={s.look?.dash ? undefined : 'round'} pointerEvents="none" />)
      if (g.kind === 'line' && (s.look ? s.look.marker : points.length <= 40))
        for (const { p, i } of points) if (!out(p)) marks.push(<circle key={`p${s.index}-${i}`} cx={p[0]} cy={p[1]} r={3} fill={s.look?.markerFill ?? color} stroke={inks.paper} strokeWidth={s.look?.markerFill ? 0 : 1.5} />)
    }
  }
  // The baseline, over the columns' ends.
  const zero = values.at(values.base)
  marks.push(horizontal ? <line key="axis" x1={left + zero * w} x2={left + zero * w} y1={top} y2={bottom} stroke={inks.axis} /> : <line key="axis" x1={left} x2={right} y1={bottom - zero * h} y2={bottom - zero * h} stroke={inks.axis} />)
  // Hover bands, one per category.
  if (flat.some((g) => g.kind === 'line' || g.kind === 'area'))
    stops.forEach((stop, k) => {
      // Between dates, the nearest one's.
      const edge = (next: Stop | undefined, side: number) => (next ? (stop.at + next.at) / 2 : stop.at + (side * axes.get(stop.points[0][0])!.band) / 2)
      const [a, b] = [edge(stops[k - 1], -1), edge(stops[k + 1], 1)]
      marks.push(<rect key={`h${k}`} x={a} y={top} width={b - a} height={h} fill="transparent" onMouseMove={(e) => show(e, tipOf(stop))} onMouseLeave={hide} />)
    })
  for (const g of dots) {
    const x = xScales.get(g.x.id)!
    const y = scales.get(g.y.id)!
    for (const s of g.series) {
      const color = s.look?.markerFill ?? seriesColor(chart, s.index)
      const marked = s.look ? s.look.marker : true
      xOf(s).forEach((v, i) => {
        const value = s.tops[i] ?? null
        if (!present(v) || !present(value)) return
        const [tx, ty] = [x.at(v), y.at(value)]
        if (tx < 0 || tx > 1 || ty < 0 || ty > 1) return
        marks.push(
          <circle
            key={`s${s.index}-${i}`}
            cx={left + tx * w}
            cy={bottom - ty * h}
            r={4}
            fill={marked && color !== 'none' ? color : 'transparent'}
            stroke={!marked ? 'none' : color === 'none' ? seriesColor(chart, s.index) : inks.paper}
            strokeWidth={color === 'none' ? 1 : 2}
            onMouseMove={(e) => show(e, { title: s.name, lines: [{ color, label: '', value: `${full(v)}, ${full(value)}` }] })}
            onMouseLeave={hide}
          />,
        )
      })
    }
  }
  return (
    <g>
      {els}
      {marks}
      {labels}
    </g>
  )
}
