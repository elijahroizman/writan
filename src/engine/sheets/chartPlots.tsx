// The plots of a sheet's charts that aren't along two straight axes, radar charts and surfaces, and the
// shapes points are marked with.

import { clip, FONT, full, scaleOf, seriesColor, shownOn, textWidth, turned, type PlotProps, type Point, type Scale } from './chartParts'
import type { ChartAxis, ChartView, SeriesInk } from './engine'

/** Half a marker's width in pixels, when its file doesn't say. */
const MARK = 3

/** A point's marker, in the shape and size its file gives it. */
export function Marker({ look, at: [x, y], color, paper }: { look: SeriesInk | undefined; at: Point; color: string; paper: string }) {
  const r = look?.size ? (look.size * 2) / 3 : MARK
  const fill = look?.markerFill ?? color
  if (fill === 'none') return null
  const box = (w: number, h: number) => `M ${x - w} ${y - h} H ${x + w} V ${y + h} H ${x - w} Z`
  const cross = `M ${x - r} ${y - r} L ${x + r} ${y + r} M ${x + r} ${y - r} L ${x - r} ${y + r}`
  const shapes: Record<string, string> = {
    square: box(r, r),
    dash: box(r, r / 4),
    dot: `M ${x} ${y - r / 4} H ${x + r} V ${y + r / 4} H ${x} Z`,
    diamond: `M ${x} ${y - r} L ${x + r} ${y} L ${x} ${y + r} L ${x - r} ${y} Z`,
    triangle: `M ${x} ${y - r} L ${x + r} ${y + r} L ${x - r} ${y + r} Z`,
  }
  const lines: Record<string, string> = { x: cross, plus: `M ${x - r} ${y} H ${x + r} M ${x} ${y - r} V ${y + r}`, star: `${cross} M ${x} ${y - r} V ${y + r}` }
  const symbol = look?.symbol ?? ''
  if (lines[symbol]) return <path d={lines[symbol]} fill="none" stroke={fill} strokeWidth={1.2} pointerEvents="none" />
  if (shapes[symbol]) return <path d={shapes[symbol]} fill={fill} pointerEvents="none" />
  return <circle cx={x} cy={y} r={r} fill={fill} stroke={paper} strokeWidth={look?.markerFill ? 0 : 1.5} pointerEvents="none" />
}

/** A curve through points, as Office rounds a line. */
export function curve(points: Point[]) {
  let d = `M ${points[0][0]} ${points[0][1]}`
  for (let i = 0; i + 1 < points.length; i++) {
    const [a, z] = [points[i], points[i + 1]]
    const [before, after] = [points[Math.max(0, i - 1)], points[Math.min(points.length - 1, i + 2)]]
    d += ` C ${a[0] + (z[0] - before[0]) / 6} ${a[1] + (z[1] - before[1]) / 6} ${z[0] - (after[0] - a[0]) / 6} ${z[1] - (after[1] - a[1]) / 6} ${z[0]} ${z[1]}`
  }
  return d
}

const PLAIN: ChartAxis = { id: '', categories: false, reversed: false, hidden: false, far: false }
const path = (points: Point[]) => `M ${points.map((p) => p.join(' ')).join(' L ')}`

export function RadarPlot({ inks, chart, box, show, hide }: PlotProps) {
  const series = chart.series.map((s, index) => ({ ...s, index })).filter((s) => !s.hidden && s.kind === 'radar')
  const n = Math.max(chart.categories.length, ...series.map((s) => s.values.length))
  const groups = chart.groups ?? []
  const main = groups[series[0]?.look?.group ?? 0]
  if (!n || !series.length) return null
  const names = Array.from({ length: n }, (_, i) => chart.categories[i] || String(i + 1))
  const named = !main?.x.hidden
  // Room above and below for the names, and at the sides for as much of them as fits.
  const [w, h] = [box.right - box.left, box.bottom - box.top]
  const side = named ? Math.min(Math.max(...names.map((c) => textWidth(c))) + 8, w * 0.28) : 4
  const r = Math.max(8, Math.min(w / 2 - side, h / 2 - (named ? FONT + 8 : 4)))
  const [cx, cy] = [(box.left + box.right) / 2, (box.top + box.bottom) / 2]
  const at = (i: number, t: number): Point => [cx + r * t * Math.sin((i / n) * Math.PI * 2), cy - r * t * Math.cos((i / n) * Math.PI * 2)]
  const scale = scaleOf(series.flatMap((s) => s.values.filter((v) => v !== null)), main?.y, Math.max(2, Math.floor(r / 26)))
  const said = shownOn(main?.y)
  const round = Array.from({ length: n }, (_, i) => i)
  const ring = (t: number) => `${path(round.map((i) => at(i, t)))} Z`
  return (
    <g>
      {scale.ticks.map((t) => <path key={t} d={ring(scale.at(t))} fill="none" stroke={inks.grid} />)}
      {round.map((i) => <path key={i} d={path([[cx, cy], at(i, 1)])} stroke={inks.grid} />)}
      {series.map((s) => {
        const group = groups[s.look?.group ?? 0]
        const filled = group?.variant === 'filled'
        const color = seriesColor(chart, s.index)
        const points = round.map((i): Point | null => {
          const v = s.values[i] ?? (filled || chart.blanks === 'zero' ? 0 : null)
          return v === null ? null : at(i, Math.min(1, Math.max(0, scale.at(v))))
        })
        const there = points.filter((p) => p !== null)
        // A gap opens the line, unless the file joins over it.
        const whole = there.length === n || chart.blanks === 'span'
        const d = !there.length ? '' : whole ? `${path(there)} Z` : round.flatMap((i) => { const [a, b] = [points[i], points[(i + 1) % n]]; return a && b ? [path([a, b])] : [] }).join(' ')
        const line = s.look?.line ?? (filled ? 'none' : color)
        return (
          <g key={s.index} pointerEvents="none">
            {d && <path d={d} fill={filled ? (s.look?.fill ?? color) : 'none'} stroke={line} strokeWidth={s.look?.width ?? 2} strokeLinejoin="round" />}
            {!filled && s.look?.marker && points.map((p, i) => p && <Marker key={i} look={s.look} at={p} color={color} paper={inks.paper} />)}
          </g>
        )
      })}
      {named && names.map((c, i) => {
        const [x, y] = at(i, 1 + 8 / r)
        const across = Math.sin((i / n) * Math.PI * 2)
        const down = -Math.cos((i / n) * Math.PI * 2)
        return (
          <text key={i} x={x} y={y + (down > 0.5 ? FONT - 2 : down < -0.5 ? 0 : 4)} textAnchor={Math.abs(across) < 0.1 ? 'middle' : across > 0 ? 'start' : 'end'} fill={inks.muted}>
            {clip(c, Math.abs(across) < 0.1 ? w / 2 : side)}
          </text>
        )
      })}
      {!main?.y.hidden && scale.ticks.map((t) => <text key={t} x={cx - 5} y={cy - scale.at(t) * r + 4} textAnchor="end" fill={inks.muted}>{said(t)}</text>)}
      {round.map((i) => (
        <path
          key={i}
          d={`${path([[cx, cy], at(i - 0.5, 1.1), at(i, 1.1), at(i + 0.5, 1.1)])} Z`}
          fill="transparent"
          onMouseMove={(e) => show(e, { title: names[i], lines: series.map((s) => ({ color: seriesColor(chart, s.index), label: s.name, value: s.values[i] == null ? '—' : full(s.values[i]!) })) })}
          onMouseLeave={hide}
        />
      ))}
    </g>
  )
}

const surfaceOf = (chart: ChartView) => chart.series.filter((s) => !s.hidden)
const surfaceScale = (chart: ChartView): Scale => scaleOf(surfaceOf(chart).flatMap((s) => s.values.map((v) => v ?? 0)), { ...(chart.groups?.[0]?.y ?? PLAIN), reversed: false }, 6)

/** A surface's bands, from one of its axis's labels to the next: their colors, and what the legend calls them. */
export function bandsOf(chart: ChartView) {
  const { ticks } = surfaceScale(chart)
  const own = chart.groups?.[0]?.bands ?? []
  const said = shownOn(chart.groups?.[0]?.y)
  return ticks.slice(1).map((to, i) => ({ from: ticks[i], to, label: `${said(ticks[i])}–${said(to)}`, color: own.find(([b]) => b === i)?.[1] ?? chart.palette[i % chart.palette.length] }))
}

type Corner = { p: Point; v: number }

/** The part of a shape between two values, which change evenly across it. */
function between(shape: Corner[], from: number, to: number): Corner[] {
  const cut = (corners: Corner[], limit: number, up: boolean) =>
    corners.flatMap((a, i) => {
      const b = corners[(i + 1) % corners.length]
      const inside = (c: Corner) => (up ? c.v >= limit : c.v <= limit)
      const out = inside(a) ? [a] : []
      if (inside(a) !== inside(b)) {
        const t = (limit - a.v) / (b.v - a.v)
        out.push({ p: [a.p[0] + (b.p[0] - a.p[0]) * t, a.p[1] + (b.p[1] - a.p[1]) * t], v: limit })
      }
      return out
    })
  return cut(cut(shape, from, true), to, false)
}

/** The most categories a surface is drawn through. */
const MOST = 120

export function SurfacePlot({ inks, chart, box, show, hide }: PlotProps) {
  const series = surfaceOf(chart)
  const count = Math.max(0, ...series.map((s) => s.values.length))
  const rows = series.length
  const group = chart.groups?.[0]
  if (rows < 2 || count < 2) return null
  const every = Math.ceil(count / MOST)
  const cols = Array.from({ length: Math.ceil(count / every) }, (_, i) => i * every)
  const scale = surfaceScale(chart)
  const bands = bandsOf(chart)
  const variant = group?.variant ?? 'plain'
  const wires = variant === 'wireframe' || variant === 'wireContour'
  const [turn, tilt] = (variant === 'contour' || variant === 'wireContour' ? [0, 90] : (group?.view ?? [20, 15])).map((d) => (d * Math.PI) / 180)
  const above = tilt > 1.4
  // Turned around the values' axis, then tilted towards whoever looks.
  const seen = (x: number, z: number, y: number) => {
    const [a, b, up] = [x - 0.5, z - 0.5, (y - 0.5) * 0.6]
    const [across, deep] = [a * Math.cos(turn) + b * Math.sin(turn), b * Math.cos(turn) - a * Math.sin(turn)]
    return { x: across, y: -(up * Math.cos(tilt) + deep * Math.sin(tilt)), deep: deep * Math.cos(tilt) - up * Math.sin(tilt) }
  }
  const ends = [0, 1]
  const corners = ends.flatMap((x) => ends.flatMap((z) => ends.map((y) => seen(x, z, y))))
  const range = (of: number[]) => [Math.min(...of), Math.max(...of)]
  const [[x0, x1], [y0, y1]] = [range(corners.map((c) => c.x)), range(corners.map((c) => c.y))]
  const said = shownOn(group?.y)
  const names = cols.map((c) => chart.categories[c] || String(c + 1))
  const roomOf = (texts: string[], most: number) => Math.min(Math.max(...texts.map((t) => textWidth(t))) + 10, most)
  const wide = box.right - box.left
  const valued = !above && !group?.y.hidden
  const left = box.left + (valued ? roomOf(scale.ticks.map(said), wide * 0.2) : 6)
  const right = box.right - roomOf(series.map((s) => s.name), wide * 0.25)
  const [top, bottom] = [box.top + 6, box.bottom - (group?.x.hidden ? 6 : FONT + 10)]
  if (right - left < 20 || bottom - top < 20) return null
  const on = (x: number, z: number, y: number): Point => {
    const p = seen(x, z, y)
    return [left + ((p.x - x0) / (x1 - x0)) * (right - left), top + ((p.y - y0) / (y1 - y0)) * (bottom - top)]
  }
  // The walls behind it: the side and the end that are farther away.
  const farZ = seen(0.5, 1, 0).deep >= seen(0.5, 0, 0).deep ? 1 : 0
  const farX = seen(1, 0.5, 0).deep >= seen(0, 0.5, 0).deep ? 1 : 0
  const nearZ = 1 - farZ
  const outer = on(1, nearZ, 0)[0] >= on(0, nearZ, 0)[0] ? 1 : 0
  const across = turned(group?.x, (t: number) => t)
  const xAt = cols.map((c) => across(c / (count - 1)))
  const zAt = (r: number) => r / (rows - 1)
  const height = (r: number, c: number) => series[r].values[cols[c]] ?? 0
  const corner = (r: number, c: number): Corner => ({ p: on(xAt[c], zAt(r), scale.at(height(r, c))), v: height(r, c) })

  const cells = Array.from({ length: rows - 1 }, (_, r) => cols.slice(1).map((_, c) => ({ r, c, deep: seen((xAt[c] + xAt[c + 1]) / 2, (zAt(r) + zAt(r + 1)) / 2, 0).deep }))).flat().sort((a, b) => b.deep - a.deep)
  const value = [on(0, 0, 0), on(1, 0, 0), on(0, 1, 0), on(1, 1, 0)].map((p, i): [number, number, number] => [p[0], i % 2, i >> 1]).sort((a, b) => a[0] - b[0])[0]
  const step = Math.max(1, Math.ceil((names.length * (Math.max(...names.map((c) => Math.min(textWidth(c), 90))) + 8)) / Math.max(1, Math.abs(on(1, nearZ, 0)[0] - on(0, nearZ, 0)[0]))))
  const deepRoom = Math.abs(on(outer, 1, 0)[1] - on(outer, 0, 0)[1])
  const rowStep = Math.max(1, Math.ceil((rows * (FONT + 1)) / Math.max(1, deepRoom)))
  const label = (r: number, c: number) => ({ title: names[c], lines: [{ color: bands.find((b) => height(r, c) <= b.to)?.color ?? inks.muted, label: series[r].name, value: series[r].values[cols[c]] == null ? '—' : full(height(r, c)) }] })
  return (
    <g>
      {!above && scale.ticks.map((t) => <path key={t} d={path([on(farX, nearZ, scale.at(t)), on(farX, farZ, scale.at(t)), on(1 - farX, farZ, scale.at(t))])} fill="none" stroke={inks.grid} />)}
      <path d={`${path([on(0, 0, 0), on(1, 0, 0), on(1, 1, 0), on(0, 1, 0)])} Z`} fill="none" stroke={inks.axis} />
      {cells.map(({ r, c }) => {
        const [a, b, d, e] = [corner(r, c), corner(r, c + 1), corner(r + 1, c + 1), corner(r + 1, c)]
        const quad = [a, b, d, e]
        const middle: Corner = { p: [(a.p[0] + b.p[0] + d.p[0] + e.p[0]) / 4, (a.p[1] + b.p[1] + d.p[1] + e.p[1]) / 4], v: (a.v + b.v + d.v + e.v) / 4 }
        const [low, high] = range(quad.map((q) => q.v))
        const inBand = bands.map((band, i) => ({ ...band, from: i ? band.from : -Infinity, to: i + 1 < bands.length ? band.to : Infinity })).filter((band) => band.to >= low && band.from <= high)
        return (
          <g key={`${r}-${c}`} onMouseMove={(ev) => show(ev, label(r, c))} onMouseLeave={hide}>
            {inBand.map((band) => {
              if (wires) {
                // Each edge once: the far ones belong to the next cells.
                const edges = [[a, b], [a, e], ...(r === rows - 2 ? [[e, d]] : []), ...(c === cols.length - 2 ? [[b, d]] : [])]
                const parts = edges.flatMap((edge) => { const part = between(edge, band.from, band.to); return part.length > 1 ? [path(part.map((q) => q.p))] : [] })
                return parts.length ? <path key={band.label} d={parts.join(' ')} fill="none" stroke={band.color} strokeWidth={1.5} /> : null
              }
              const parts = quad.flatMap((q, i) => { const part = between([q, quad[(i + 1) % 4], middle], band.from, band.to); return part.length > 2 ? [`${path(part.map((k) => k.p))} Z`] : [] })
              // Its own thin outline closes the seams between the parts.
              return parts.length ? <path key={band.label} d={parts.join(' ')} fill={band.color} stroke={band.color} strokeWidth={0.6} strokeLinejoin="round" /> : null
            })}
            {!wires && <path d={`${path(quad.map((q) => q.p))} Z`} fill="none" stroke="#000000" strokeOpacity={0.22} strokeWidth={0.6} pointerEvents="none" />}
          </g>
        )
      })}
      {valued && scale.ticks.map((t) => { const [x, y] = on(value[1], value[2], scale.at(t)); return <text key={t} x={x - 6} y={y + 4} textAnchor="end" fill={inks.muted}>{said(t)}</text> })}
      {!group?.x.hidden && names.map((c, i) => { const [x, y] = on(xAt[i], nearZ, 0); return i % step ? null : <text key={i} x={x} y={y + FONT + 4} textAnchor="middle" fill={inks.muted}>{clip(c, 90)}</text> })}
      {series.map((s, r) => { const [x, y] = on(outer, zAt(r), 0); return r % rowStep ? null : <text key={r} x={x + 6} y={y + 4} fill={inks.muted}>{clip(s.name, box.right - x - 8)}</text> })}
    </g>
  )
}
