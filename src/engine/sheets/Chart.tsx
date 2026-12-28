// A chart on a sheet, drawn as SVG from what the engine says it shows (ChartView), with axes, a legend
// and a tooltip. Radar charts and surfaces are in chartPlots.tsx.
// Charts sit on the sheet's paper, in the workbook theme's colors, as in Excel. On a dark page the
// paper, text and lines turn with it, and bars and lines keep their colors where they show.

import { memo, useMemo, useState } from 'react'
import type { DarkPage } from '../pageColorMap'
import { mapCss } from '../pageColorMap'
import { dashes } from '../dashes'
import { contrast, parseColor } from '../../lib/themeRuntime'
import { clip, compact, FONT, formatter, full, inside, isLines, scaleOf, seriesColor, shownOn, strokeOf, textWidth, TITLE, turned, type Inks, type PlotProps, type Point, type Said, type Scale } from './chartParts'
import { bandsOf, curve, Marker, RadarPlot, SurfacePlot } from './chartPlots'
import type { ChartAxis, ChartDates, ChartGroup, ChartKind, ChartSeries, ChartView, SeriesInk, StrokeInk } from './engine'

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
const strokeOn = (look: StrokeInk, dark: DarkPage, as: 'mark' | 'ink'): StrokeInk => ({ ...look, ink: look.ink && mapCss(look.ink, as, dark) })
/** A chart in the colors of a dark page. */
function darkened(c: ChartView, dark: DarkPage): ChartView {
  const bar = (fill: string | undefined) => fill && markOn(fill, dark)
  return {
    ...c,
    palette: c.palette.map((p) => markOn(p, dark)),
    series: c.series.map((s) => ({
      ...s,
      color: s.color && markOn(s.color, dark),
      look: s.look && inkOn(s.look, dark, isLines(c, s.look)),
      trends: s.trends?.map((t) => ({ ...t, look: strokeOn(t.look, dark, 'mark') })),
      errors: s.errors?.map((e) => ({ ...e, look: strokeOn(e.look, dark, 'ink') })),
    })),
    groups: c.groups?.map((g) => ({
      ...g,
      highLow: g.highLow && strokeOn(g.highLow, dark, 'ink'),
      drop: g.drop && strokeOn(g.drop, dark, 'ink'),
      upDown: g.upDown && { ...g.upDown, up: bar(g.upDown.up), down: bar(g.upDown.down), upLine: strokeOn(g.upDown.upLine, dark, 'ink'), downLine: strokeOn(g.upDown.downLine, dark, 'ink') },
      bands: g.bands?.map(([i, b]) => [i, markOn(b, dark)]),
    })),
  }
}
/** An entry of the legend: a square in a color, or a line. */
interface LegendItem {
  label: string
  color: string
  line?: StrokeInk
}

interface Tip extends Said {
  x: number
  y: number
}

const listedOf = (c: ChartView) => (c.listed ?? c.series.map((_, i) => i)).filter((i) => !c.series[i].hidden)

/** The one series a pie shows. */
const pieSeries = (c: ChartView) => c.series.find((s) => !s.hidden)

/** A pie's slice takes its own color, or the theme's in turn. */
const sliceColor = (c: ChartView, i: number) => pieSeries(c)?.look?.points?.find(([p]) => p === i)?.[1] ?? c.palette[i % c.palette.length]

export const ChartSvg = memo(function ChartSvg({ chart: real, width, height, dark = null }: { chart: ChartView; width: number; height: number; dark?: DarkPage | null }) {
  const inks = useMemo(() => (dark ? inksOn(dark) : PAPER), [dark])
  const chart = useMemo(() => (dark ? darkened(real, dark) : real), [real, dark])
  const [tip, setTip] = useState<Tip | null>(null)
  const pie = chart.kind === 'pie' || chart.kind === 'doughnut'
  const surface = chart.kind === 'surface'
  const beside = chart.legend === 'right' || chart.legend === 'left'
  // What the legend lists: series and then their trendlines, a pie's categories, or a surface's bands.
  const legendItems = useMemo((): LegendItem[] => {
    if (pie) return chart.categories.map((c, i) => ({ label: c || `${i + 1}`, color: sliceColor(chart, i) }))
    if (surface) return beside ? bandsOf(chart).reverse() : bandsOf(chart)
    const lines = chart.series.flatMap((s, i) => (s.hidden ? [] : (s.trends ?? []).filter((t) => t.points.length && !t.unlisted).map((t) => ({ label: t.called, color: t.look.ink ?? seriesColor(chart, i), line: t.look }))))
    return [...listedOf(chart).map((i) => ({ label: chart.series[i].name, color: seriesColor(chart, i) })), ...lines]
  }, [chart, pie, surface, beside])
  const pad = 12
  let top = pad
  let left = pad
  let right = width - pad
  let bottom = height - pad
  const title = chart.title?.trim()
  if (title) top += TITLE + 10
  const legend = chart.legend && legendItems.length > 0 ? chart.legend : null
  const legendRows: (LegendItem & { x: number; y: number })[] = []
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
        legendRows.push({ ...it, x, y: y0 + ri * 16 })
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

  const show = (e: React.MouseEvent, t: Said) => {
    const box = (e.currentTarget as SVGElement).ownerSVGElement!.getBoundingClientRect()
    setTip({ x: e.clientX - box.left, y: e.clientY - box.top, ...t })
  }
  const hide = () => setTip(null)

  let plot: React.ReactNode
  if (pie) plot = <PiePlot inks={inks} chart={chart} box={{ left, top, right, bottom }} show={show} hide={hide} />
  else if (surface) plot = <SurfacePlot inks={inks} chart={chart} box={{ left, top, right, bottom }} show={show} hide={hide} />
  else if (chart.kind === 'radar') plot = <RadarPlot inks={inks} chart={chart} box={{ left, top, right, bottom }} show={show} hide={hide} />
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
            {it.line ? <line x1={-1} x2={11} y1={-3.5} y2={-3.5} {...strokeOf(it.line, it.color, 2)} /> : <rect x={0} y={-8} width={9} height={9} rx={2} fill={it.color} />}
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

/** A slice's outline, from one angle to another. */
function slicePath(cx: number, cy: number, r: number, hole: number, a: number, a2: number) {
  const p = (ang: number, rad: number) => `${cx + rad * Math.cos(ang)} ${cy + rad * Math.sin(ang)}`
  const large = a2 - a > Math.PI ? 1 : 0
  if (a2 - a >= Math.PI * 2 - 1e-6)
    return `M ${p(0, r)} A ${r} ${r} 0 1 1 ${p(Math.PI, r)} A ${r} ${r} 0 1 1 ${p(0, r)} Z` + (hole ? ` M ${p(0, hole)} A ${hole} ${hole} 0 1 0 ${p(Math.PI, hole)} A ${hole} ${hole} 0 1 0 ${p(0, hole)} Z` : '')
  return hole
    ? `M ${p(a, r)} A ${r} ${r} 0 ${large} 1 ${p(a2, r)} L ${p(a2, hole)} A ${hole} ${hole} 0 ${large} 0 ${p(a, hole)} Z`
    : `M ${cx} ${cy} L ${p(a, r)} A ${r} ${r} 0 ${large} 1 ${p(a2, r)} Z`
}

function PiePlot({ inks, chart, box, show, hide }: PlotProps) {
  const s = pieSeries(chart)
  if (!s) return null
  const split = chart.kind === 'pie' ? chart.groups?.[0]?.split : undefined
  const values = s.values.map((v) => (split ? Math.abs(v ?? 0) : v && v > 0 ? v : 0))
  const total = values.reduce((a, b) => a + b, 0)
  const outside = s.look?.labels?.some(([, , place]) => place === 'outEnd')
  const [right, up] = split ? [split.x + split.half[0], Math.max(1, split.half[1])] : [1, 1]
  const [w, h] = [box.right - box.left, box.bottom - box.top]
  const r = Math.max(4, Math.min(w / (1 + right), h / 2 / up) - (outside ? 20 : 2))
  const cx = (box.left + box.right) / 2 - (r * (right - 1)) / 2
  const cy = (box.top + box.bottom) / 2
  const hole = chart.kind === 'doughnut' ? r * 0.55 : 0
  if (!total) return <circle cx={cx} cy={cy} r={r} fill="none" stroke={inks.grid} />
  const others = split ? split.second.reduce((sum, i) => sum + values[i], 0) : 0
  // The one after the last stands for the second pie or bar in the first.
  const valueOf = (i: number) => (i === values.length ? others : values[i])
  const labelOf = (i: number): [string, string | null] | undefined => {
    if (i === values.length) return s.look?.other
    const own = s.look?.labels?.find(([p]) => p === i)
    return own && [own[1], own[2]]
  }
  const labels: React.ReactNode[] = []
  const say = (i: number, x: number, y: number, inside: boolean, anchor: 'start' | 'middle' = 'middle') => {
    const fill = parseColor(sliceColor(chart, i))
    const light = inside && fill && contrast([fill[0], fill[1], fill[2]], [255, 255, 255]) > 3
    labels.push(
      <text key={`t${i}`} x={x} y={y + 4} textAnchor={anchor} fill={!inside ? inks.ink : light ? '#ffffff' : '#262626'} pointerEvents="none">
        {labelOf(i)![0]}
      </text>,
    )
  }
  const part = (i: number) => {
    const color = sliceColor(chart, i)
    const v = valueOf(i)
    return {
      fill: color,
      stroke: inks.paper,
      strokeWidth: 2,
      onMouseMove: (e: React.MouseEvent) => show(e, { title: i === values.length ? 'Other' : (chart.categories[i] ?? ''), lines: [{ color, label: '', value: `${full(v)} (${Math.round((v / total) * 1000) / 10}%)` }] }),
      onMouseLeave: hide,
    }
  }
  const slices = (all: number[], start: number, x: number, r: number) => {
    const sum = all.reduce((a, i) => a + valueOf(i), 0)
    let a = start
    return all.map((i) => {
      if (!valueOf(i)) return null
      const from = a
      a += (valueOf(i) / sum) * Math.PI * 2
      const [mid, place] = [(from + a) / 2, labelOf(i)?.[1]]
      const far = place === 'outEnd' ? r + 10 : hole ? (r + hole) / 2 : r * 0.65
      if (labelOf(i)) say(i, x + far * Math.cos(mid), cy + far * Math.sin(mid), place !== 'outEnd')
      return <path key={i} d={slicePath(x, cy, r, hole, from, a)} fillRule="evenodd" {...part(i)} />
    })
  }
  if (!split) {
    return (
      <g>
        {slices(values.map((_, i) => i), -Math.PI / 2, cx, r)}
        {labels}
      </g>
    )
  }
  const [x, halfW, halfH] = [cx + r * split.x, r * split.half[0], r * split.half[1]]
  let y = cy + halfH
  const first = [...values.keys()].filter((i) => !split.second.includes(i))
  return (
    <g>
      {split.line &&
        [1, -1].map((side) => {
          const [[x1, y1], [x2, y2]] = split.line!
          return <line key={side} x1={cx + r * x1} y1={cy + r * y1 * side} x2={cx + r * x2} y2={cy + r * y2 * side} {...strokeOf(chart.groups![0].joins, inks.grid)} />
        })}
      {slices([...first, values.length], (others / total) * Math.PI, cx, r)}
      {split.bar
        ? split.second.map((i) => {
            if (!values[i]) return null
            const tall = (2 * halfH * values[i]) / others
            y -= tall
            const out = labelOf(i)?.[1] === 'outEnd'
            if (labelOf(i)) say(i, out ? x + halfW + 6 : x, y + tall / 2, !out, out ? 'start' : 'middle')
            return <rect key={i} x={x - halfW} y={y} width={2 * halfW} height={tall} {...part(i)} />
          })
        : slices(split.second, -Math.PI / 2, x, halfH)}
      {labels}
    </g>
  )
}

/** `items` that fit in `room`, one in so many. */
const everyFit = (count: number, each: number, room: number) => Math.max(1, Math.ceil((count * each) / Math.max(1, room)))

/** Areas are drawn first, then columns, lines and dots, as Excel stacks them. */
const DEPTH: Partial<Record<ChartKind, number>> = { area: 0, column: 1, bar: 1, line: 2, stock: 2, scatter: 3, bubble: 3 }
/** Whether a kind's points have an x value, not a category. */
const hasX = (kind: ChartKind) => kind === 'scatter' || kind === 'bubble'

/** The categories some groups share, and where they are. */
interface Along {
  look: ChartAxis
  labels: string[]
  dates?: ChartDates
  /** How many places there are, and the points in the order of theirs. */
  places: number
  /** How many of them come before the first point, for a trendline that starts there. */
  before: number
  placed: number[]
  named: [number, string][]
}

function alongOf(look: ChartAxis, labels: string[], dates: ChartDates | undefined, n: number): Along {
  // On a date axis points are at their dates, in that order, and its labels are at theirs.
  const placed = dates ? dates.at.flatMap((p, i) => (p === null ? [] : [i])).sort((a, b) => dates.at[a]! - dates.at[b]!) : Array.from({ length: n }, (_, i) => i)
  return { look, labels, dates, places: dates?.places ?? n, before: 0, placed, named: dates?.labels ?? labels.map((c, i) => [i, c]) }
}

/** A series as it's plotted: where each value starts and ends. */
type Plotted = ChartSeries & { index: number; base: number[]; tops: (number | null)[] }

/** The ends of error bars around a value, in shares when it's one of a whole. */
const endsOf = (wholes: number[], value: number, end: [number, number], i: number) => end.map((d) => value + d / (wholes[i] || 1))

/** The values an axis takes in for a series: its own, its error bars' and its trendlines'. */
function reachOf(g: ChartGroup & { wholes: number[] }, s: Plotted) {
  const values = padded(g, s.tops.filter((v): v is number => v !== null && Number.isFinite(v)))
  // Most have neither, and can have thousands of points.
  if (!s.errors && !s.trends) return values
  const bars = (s.errors ?? []).filter((e) => !e.x).flatMap((e) => e.ends.flatMap((end, i) => (end && s.tops[i] != null ? endsOf(g.wholes, s.tops[i]!, end, i) : [])))
  return [...values, ...bars, ...(s.trends ?? []).flatMap((t) => t.points.map((p) => p[1]))]
}

/** Values, and room around them for most of each bubble. */
function padded(g: ChartGroup, values: number[]) {
  if (g.kind !== 'bubble' || !values.length) return values
  const [lo, hi] = [Math.min(...values), Math.max(...values)]
  const room = ((hi - lo || Math.abs(hi) || 1) * 0.15 * (g.scale ?? 100)) / 100
  return [...values, lo - room, hi + room]
}

const PLAIN_AXIS: ChartAxis = { id: '', categories: false, reversed: false, hidden: false, far: false }

function AxisPlot({ inks, chart, box, show, hide }: PlotProps) {
  const groups: ChartGroup[] = chart.groups ?? [{ kind: chart.kind, grouping: chart.grouping, x: PLAIN_AXIS, y: PLAIN_AXIS, overlap: chart.grouping === 'standard' ? 0 : 100, between: true }]
  const blanks = chart.blanks ?? 'gap'
  const layers = groups
    .map((g) => ({ ...g, stacked: g.grouping !== 'standard' && !hasX(g.kind), percent: g.grouping === 'percentStacked' && !hasX(g.kind) }))
    .map((g, i) => ({ ...g, series: chart.series.map((s, index) => ({ ...s, index, base: [] as number[], tops: [] as (number | null)[] })).filter((s) => !s.hidden && (s.look?.group ?? 0) === i), wholes: [] as number[] }))
    .filter((g) => g.series.length && DEPTH[g.kind] !== undefined)
    // What's on the second axes comes after the rest.
    .sort((a, b) => Number(a.series[0].second) - Number(b.series[0].second))
  if (!layers.length) return null
  const flat = layers.filter((g) => !hasX(g.kind))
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
    if (g.percent) g.wholes = totals
    for (const s of g.series) {
      if (hasX(g.kind)) {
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
  const horizontal = flat.some((g) => g.kind === 'bar')
  // Each value axis's scale, over every group on it.
  const down = Math.max(2, Math.floor((box.bottom - box.top) / 40))
  const across = Math.max(2, Math.floor((box.right - box.left) / 70))
  const present = (v: number | null): v is number => v !== null && Number.isFinite(v)
  const scales = new Map<string, Scale & { percent: boolean; look: ChartAxis }>()
  for (const g of layers) {
    if (scales.has(g.y.id)) continue
    const on = layers.filter((o) => o.y.id === g.y.id)
    const percent = on.every((o) => o.percent)
    const data = on.flatMap((o) => o.series.flatMap((s) => reachOf(o, s)))
    scales.set(g.y.id, { ...scaleOf(data, g.y, horizontal ? across : down, { percent, zero: on.some((o) => o.kind === 'area') }), percent, look: g.y })
  }
  const xOf = (s: { x: (number | null)[] | null; values: (number | null)[] }) => s.x ?? s.values.map((_, i) => i + 1)
  const dots = layers.filter((g) => hasX(g.kind))
  const xScales = new Map<string, Scale>()
  for (const g of dots) {
    // Dots on a chart's categories count them from 1.
    if ((g.x.categories || g.x.deleted) && n) xScales.set(g.x.id, { ticks: [], at: turned(g.x, (v) => (v - 0.5) / n), base: 0 })
    else if (!xScales.has(g.x.id)) {
      const data = dots.filter((o) => o.x.id === g.x.id).flatMap((o) => o.series.flatMap((s) => { const at = xOf(s); if (!s.errors && !s.trends) return padded(o, at.filter(present)); return [...padded(o, at.filter(present)), ...(s.trends ?? []).flatMap((t) => t.points.map((p) => p[0])), ...(s.errors ?? []).filter((e) => e.x).flatMap((e) => e.ends.flatMap((end, i) => (end && present(at[i]) ? [at[i]! + end[0], at[i]! + end[1]] : [])))] }))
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
  // A trendline that goes on past the points gets places for that.
  for (const g of flat) {
    const line = g.series.flatMap((s) => (s.trends ?? []).flatMap((t) => t.points.map((p) => p[0])))
    if (!line.length) continue
    const axis = alongFor(g)
    const [first, last] = [-axis.before, axis.places - axis.before - 1]
    const half = g.kind === 'area' && !g.between ? 0 : 0.5
    const more = Math.max(0, Math.ceil(first - half - Math.min(...line) - 1e-6))
    axis.places += more + Math.max(0, Math.ceil(Math.max(...line) - last - half - 1e-6))
    axis.before += more
  }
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
  // The second value axis's goes on the other side.
  const farTitle = far && chart.secondTitle?.trim()
  const right = box.right - 4 - (horizontal ? overW : widest(far) + (farTitle ? FONT + 4 : 0))
  const top = box.top + 4 + ((horizontal ? far : over) ? FONT + 8 : 0) + (horizontal && farTitle ? FONT + 4 : 0)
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
    const { dates, places, before } = a
    const { look } = scaleFor(a)
    const on = flat.filter((g) => scaleFor(alongFor(g)) === scaleFor(a))
    const between = !on.length || places < 2 || on.some((g) => g.kind === 'column' || g.kind === 'bar' || g.between)
    const along = (from: number) => {
      const place = from + before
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

  if (farTitle)
    els.push(
      <text key="ft" transform={horizontal ? `translate(${(left + right) / 2} ${box.top + FONT})` : `translate(${box.right - 2} ${(top + bottom) / 2}) rotate(-90)`} textAnchor="middle" fill={inks.muted}>
        {clip(farTitle, horizontal ? w : h)}
      </text>,
    )

  const listed = listedOf(chart).map((index) => ({ s: chart.series[index], index })).filter(({ s }) => !hasX(groups[s.look?.group ?? 0]?.kind))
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
  // Trendlines and error bars, over what they're of.
  const fitted: React.ReactNode[] = []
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
  const within = [left - 0.5, top - 0.5, right + 0.5, bottom + 0.5]
  /** A series' error bars at one of its points, `flip` when its values go across. */
  const errorBars = (g: (typeof layers)[number], s: Plotted, i: number, [px, py]: Point, valuePos: (v: number) => number, flip: boolean) => {
    for (const [k, e] of (s.errors ?? []).entries()) {
      const end = e.ends[i]
      const from = e.x ? xOf(s)[i] : s.tops[i]
      if (!end || from == null || e.look.ink === 'none') continue
      const x = xScales.get(g.x.id)
      const ends = e.x ? end.map((d) => left + x!.at(from + d) * w) : endsOf(g.wholes, from, end, i).map(valuePos)
      const wide = e.x || flip
      const at = (v: number, off: number): Point => (wide ? [v, py + off] : [px + off, v])
      const parts = [inside(at(ends[0], 0), at(ends[1], 0), within)]
      // A cap at each end that goes somewhere.
      if (e.caps) for (const v of ends.filter((_, side) => end[side] !== 0)) if (inside(at(v, 0), at(v, 0), within)) parts.push([at(v, -4), at(v, 4)])
      const d = parts.flatMap((p) => (p ? [`M ${p[0].join(' ')} L ${p[1].join(' ')}`] : [])).join(' ')
      if (d) fitted.push(<path key={`e${s.index}-${k}-${i}`} d={d} fill="none" {...strokeOf(e.look, inks.ink)} pointerEvents="none" />)
    }
  }
  /** Where trendlines' labels are: their bottom right corner, width and height. */
  const said: number[][] = []
  /** A series' trendlines, through `to` for where their points are, with what they say at their ends. */
  const trendlines = (s: Plotted, to: (p: Point) => Point) => {
    for (const [k, t] of (s.trends ?? []).entries()) {
      if (!t.points.length || t.look.ink === 'none') continue
      const points = t.points.map(to)
      let d = ''
      let last: Point | null = null
      let end: Point | null = null
      for (let i = 1; i < points.length; i++) {
        const piece = inside(points[i - 1], points[i], within)
        if (!piece) continue
        d += `${end && last && end[0] === piece[0][0] && end[1] === piece[0][1] ? '' : `M ${piece[0].join(' ')} `}L ${piece[1].join(' ')} `
        end = last = piece[1]
      }
      if (d) fitted.push(<path key={`t${s.index}-${k}`} d={d} fill="none" {...strokeOf(t.look, seriesColor(chart, s.index), 2)} strokeLinecap="round" pointerEvents="none" />)
      if (!end || !t.label) continue
      const wide = Math.max(...t.label.map((l) => textWidth(l)))
      const tall = t.label.length * (FONT + 2)
      const x = Math.max(left + wide + 4, Math.min(right - 2, end[0]))
      let y = Math.max(top + FONT * t.label.length + 2, end[1] - 6)
      // Clear of the ones that are there.
      for (const [bx, by, bw, bh] of said) if (x - wide < bx && bx - bw < x && y - tall < by && by - bh < y) y = by - bh > top + tall ? by - bh : by + tall
      said.push([x, y, wide, tall])
      t.label.forEach((l, line) => labels.push(<text key={`q${s.index}-${k}-${line}`} x={x} y={y - (t.label!.length - 1 - line) * (FONT + 2)} textAnchor="end" fill={inks.ink} pointerEvents="none">{l}</text>))
    }
  }
  const inOrder = [...layers].sort((a, b) => Number(a.y.id !== first.y.id) - Number(b.y.id !== first.y.id) || DEPTH[a.kind]! - DEPTH[b.kind]!)
  for (const g of inOrder) {
    const y = scales.get(g.y.id)!
    const zero = y.base
    const axis = alongFor(g)
    const { look: catAxis, placed, band, along, catPos } = axisFor(g)
    const valuePos = (v: number) => (horizontal ? left + y.at(v) * w : bottom - y.at(v) * h)
    // The file's limits can leave part of a column or line out.
    const inPlot = (p: number) => (horizontal ? Math.min(right, Math.max(left, p)) : Math.min(bottom, Math.max(top, p)))
    if (g.kind === 'column' || g.kind === 'bar') {
      const count = g.stacked ? 1 : g.series.length
      const apart = 1 - g.overlap / 100
      const thick = Math.max(1, band / (1 + (count - 1) * apart + (g.gap ?? 150) / 100))
      const all = thick * (1 + (count - 1) * apart)
      const columnAt = (i: number, si: number) => {
        const offset = g.stacked ? 0 : si * thick * apart
        // From the bottom up in a bar chart, as its categories are.
        return g.kind === 'bar' && !catAxis.reversed ? catPos(i) + all / 2 - offset - thick : catPos(i) - all / 2 + offset
      }
      g.series.forEach((s, si) => {
        for (const i of placed) {
          const v = s.tops[i]
          if (v == null) continue
          const middle = columnAt(i, si) + thick / 2
          if (s.errors) errorBars(g, s, i, horizontal ? [valuePos(v), middle] : [middle, valuePos(v)], valuePos, horizontal)
          const a = inPlot(valuePos(g.stacked ? s.base[i] : zero))
          const b = inPlot(valuePos(v))
          const size = Math.abs(b - a)
          const own = s.look?.points?.find(([p]) => p === i)?.[1]
          const fill = own ?? s.look?.fill ?? seriesColor(chart, s.index)
          const edge = s.look?.line
          if (size < 0.5 || (fill === 'none' && (!edge || edge === 'none'))) continue
          const c = columnAt(i, si)
          // Stacked columns are a pixel apart, unless the file outlines them.
          const inset = g.stacked && !edge && size > 3 && g.gap !== 0 ? 0.5 : 0
          const gap = !g.stacked && !s.look && count > 1 && thick > 6 ? 1 : 0
          const from = Math.min(a, b) + inset
          const rect = g.kind === 'bar' ? { x: from, y: c + gap, width: size - 2 * inset, height: thick - 2 * gap } : { x: c + gap, y: from, width: thick - 2 * gap, height: size - 2 * inset }
          label(s.look, `b${s.index}-${i}`, i, g.kind === 'bar' ? [b, middle] : [middle, b], { size, along: (g.kind === 'bar') === b > a ? 1 : -1, bar: g.kind === 'bar', stacked: g.stacked, fill })
          marks.push(
            <rect key={`b${s.index}-${i}`} {...rect} fill={fill} shapeRendering={g.gap === 0 ? 'crispEdges' : undefined} stroke={edge} strokeWidth={edge && edge !== 'none' ? (s.look?.width ?? 1) : undefined} onMouseMove={(e) => show(e, tipFor(axis, i))} onMouseLeave={hide} />,
          )
        }
        const off = columnAt(0, si) + thick / 2 - catPos(0)
        trendlines(s, ([x, v]) => (horizontal ? [valuePos(v), along(x) + off] : [along(x) + off, valuePos(v)]))
      })
      continue
    }
    for (const i of g.highLow || g.drop || g.upDown ? placed : []) {
      const values = g.series.flatMap((s) => (s.tops[i] == null ? [] : [s.tops[i]!]))
      if (!values.length) continue
      const x = catPos(i)
      const [low, high] = [inPlot(valuePos(Math.min(...values))), inPlot(valuePos(Math.max(...values)))]
      if (g.drop) marks.push(<line key={`d${g.y.id}-${i}`} x1={x} x2={x} y1={high} y2={inPlot(valuePos(zero))} {...strokeOf(g.drop, inks.muted)} />)
      if (g.highLow) marks.push(<line key={`hl${g.y.id}-${i}`} x1={x} x2={x} y1={high} y2={low} {...strokeOf(g.highLow, inks.muted)} />)
      const [open, close] = [g.series[0].tops[i], g.series[g.series.length - 1].tops[i]]
      if (!g.upDown || open == null || close == null) continue
      const up = close >= open
      const [a, b] = [inPlot(valuePos(open)), inPlot(valuePos(close))]
      const wide = Math.max(1, band / (1 + g.upDown.gap / 100))
      marks.push(<rect key={`ud${g.y.id}-${i}`} x={x - wide / 2} y={Math.min(a, b)} width={wide} height={Math.max(1, Math.abs(a - b))} fill={(up ? g.upDown.up : g.upDown.down) ?? (up ? inks.paper : inks.ink)} {...strokeOf(up ? g.upDown.upLine : g.upDown.downLine, inks.muted)} />)
    }
    const x = xScales.get(g.x.id)
    for (const s of g.kind === 'area' && g.stacked ? [...g.series].reverse() : g.series) {
      const color = seriesColor(chart, s.index)
      const line = s.look?.line
      const xs = xOf(s)
      const at = (i: number): Point | null => {
        const v = s.tops[i]
        const across = hasX(g.kind) ? xs[i] : i
        if (!present(v) || !present(across)) return null
        const at = hasX(g.kind) ? left + x!.at(across) * w : catPos(i)
        return horizontal && !hasX(g.kind) ? [valuePos(v), at] : [at, valuePos(v)]
      }
      const order = hasX(g.kind) ? s.values.keys() : placed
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
      if (s.errors) for (const { p, i } of points) errorBars(g, s, i, p, valuePos, horizontal && !hasX(g.kind))
      trendlines(s, ([across, v]) => (hasX(g.kind) ? [left + x!.at(across) * w, valuePos(v)] : [along(across), valuePos(v)]))
      if (g.kind !== 'area' && s.look?.labels) for (const { p, i } of points) label(s.look, `l${s.index}-${i}`, i, p)
      const out = ([x, y]: Point) => x < left - 1 || x > right + 1 || y < top - 1 || y > bottom + 1
      if (g.kind === 'area') {
        if (!points.length) continue
        const outline = [...points.map(({ p }) => p), ...points.map(({ i }): Point => [catPos(i), valuePos(g.stacked ? s.base[i] : zero)]).reverse()]
        marks.push(<path key={`a${s.index}`} d={`M ${outline.map((p) => `${p[0]} ${inPlot(p[1])}`).join(' L ')} Z`} fill={s.look?.fill ?? color} {...(line ? stroke : {})} />)
        continue
      }
      // Without the file's word on it, a scatter chart is dots alone.
      const joined = g.kind !== 'bubble' && (g.kind !== 'scatter' || !!s.look)
      const round = s.look?.smooth && points.length > 2 && points.length === s.values.length && !points.some(({ p }) => out(p))
      if (joined && line !== 'none' && d) marks.push(<path key={`l${s.index}`} d={round ? curve(points.map(({ p }) => p)) : d} fill="none" {...stroke} strokeLinecap={s.look?.dash ? undefined : 'round'} pointerEvents="none" />)
      if ((g.kind === 'line' || g.kind === 'stock') && (s.look ? s.look.marker : points.length <= 40))
        for (const { p, i } of points) if (!out(p)) marks.push(<Marker key={`p${s.index}-${i}`} look={s.look} at={p} color={color} paper={inks.paper} />)
    }
  }
  // The baseline, over the columns' ends.
  const zero = values.at(values.base)
  marks.push(horizontal ? <line key="axis" x1={left + zero * w} x2={left + zero * w} y1={top} y2={bottom} stroke={inks.axis} /> : <line key="axis" x1={left} x2={right} y1={bottom - zero * h} y2={bottom - zero * h} stroke={inks.axis} />)
  // Hover bands, one per category.
  if (flat.some((g) => g.kind === 'line' || g.kind === 'area' || g.kind === 'stock'))
    stops.forEach((stop, k) => {
      // Between dates, the nearest one's.
      const edge = (next: Stop | undefined, side: number) => (next ? (stop.at + next.at) / 2 : stop.at + (side * axes.get(stop.points[0][0])!.band) / 2)
      const [a, b] = [edge(stops[k - 1], -1), edge(stops[k + 1], 1)]
      marks.push(<rect key={`h${k}`} x={Math.min(a, b)} y={top} width={Math.abs(b - a)} height={h} fill="transparent" onMouseMove={(e) => show(e, tipOf(stop))} onMouseLeave={hide} />)
    })
  /** Bubbles, the largest first so the small ones show. The widest takes a quarter of the plot, as in Excel. */
  const bubbles = (g: (typeof layers)[number]) => {
    const [x, y] = [xScales.get(g.x.id)!, scales.get(g.y.id)!]
    const size = (s: Plotted, i: number) => (s.sizes?.length ? (s.sizes[i] ?? 0) : 1)
    const most = Math.max(0, ...g.series.flatMap((s) => s.values.map((_, i) => Math.abs(size(s, i)))))
    const all = g.series.flatMap((s) =>
      xOf(s).flatMap((v, i) => {
        const [value, big] = [s.tops[i], size(s, i)]
        if (!present(v) || value == null || !big || !most || (big < 0 && !g.negative)) return []
        const [tx, ty] = [x.at(v), y.at(value)]
        if (tx < 0 || tx > 1 || ty < 0 || ty > 1) return []
        const share = Math.abs(big) / most
        return [{ s, i, v, value, big, at: [left + tx * w, bottom - ty * h] as Point, r: ((Math.min(w, h) / 8) * (g.scale ?? 100) * (g.widths ? share : Math.sqrt(share))) / 100 }]
      }),
    )
    return all.sort((a, b) => b.r - a.r).map(({ s, i, v, value, big, at: [cx, cy], r }) => {
      const color = seriesColor(chart, s.index)
      const fill = big < 0 ? inks.paper : (s.look?.points?.find(([p]) => p === i)?.[1] ?? s.look?.fill ?? color)
      label(s.look, `u${s.index}-${i}`, i, [cx, cy])
      return (
        <g key={`u${s.index}-${i}`} onMouseMove={(e) => show(e, { title: s.name, lines: [{ color, label: '', value: `${full(v)}, ${full(value)} (${full(big)})` }] })} onMouseLeave={hide}>
          <circle cx={cx} cy={cy} r={r} fill={fill} stroke={s.look?.line ?? (big < 0 ? color : 'none')} strokeWidth={s.look?.width ?? 1} />
          {/* The light on a ball. */}
          {g.variant === 'shaded' && [0.62, 0.42, 0.22].map((part) => <circle key={part} cx={cx - r * 0.28 * (1 - part)} cy={cy - r * 0.34 * (1 - part)} r={r * part} fill="#ffffff" fillOpacity={0.16} pointerEvents="none" />)}
        </g>
      )
    })
  }
  for (const g of dots) {
    const x = xScales.get(g.x.id)!
    const y = scales.get(g.y.id)!
    if (g.kind === 'bubble') {
      marks.push(...bubbles(g))
      continue
    }
    for (const s of g.series) {
      const color = s.look?.markerFill ?? seriesColor(chart, s.index)
      const shape = s.look?.marker && (s.look.symbol || s.look.size) ? s.look : null
      const marked = s.look ? s.look.marker : true
      xOf(s).forEach((v, i) => {
        const value = s.tops[i] ?? null
        if (!present(v) || !present(value)) return
        const [tx, ty] = [x.at(v), y.at(value)]
        if (tx < 0 || tx > 1 || ty < 0 || ty > 1) return
        // A shape of its own goes on top, and the pointer finds the dot under it.
        if (shape) fitted.push(<Marker key={`m${s.index}-${i}`} look={shape} at={[left + tx * w, bottom - ty * h]} color={color} paper={inks.paper} />)
        marks.push(
          <circle
            key={`s${s.index}-${i}`}
            cx={left + tx * w}
            cy={bottom - ty * h}
            r={4}
            fill={marked && !shape && color !== 'none' ? color : 'transparent'}
            stroke={!marked || shape ? 'none' : color === 'none' ? seriesColor(chart, s.index) : inks.paper}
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
      {fitted}
      {labels}
    </g>
  )
}
