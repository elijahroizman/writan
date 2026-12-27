import type { ChartGrouping, ChartInfo, ChartKind, ChartTable } from '../../engine/slides/engine'

/** The charts Writan makes, as PowerPoint names them. */
export const CHART_KINDS: { kind: ChartKind; grouping: ChartGrouping; label: string }[] = [
  { kind: 'column', grouping: 'standard', label: 'Column' },
  { kind: 'column', grouping: 'stacked', label: 'Stacked column' },
  { kind: 'column', grouping: 'percentStacked', label: '100% stacked column' },
  { kind: 'bar', grouping: 'standard', label: 'Bar' },
  { kind: 'bar', grouping: 'stacked', label: 'Stacked bar' },
  { kind: 'bar', grouping: 'percentStacked', label: '100% stacked bar' },
  { kind: 'line', grouping: 'standard', label: 'Line' },
  { kind: 'area', grouping: 'standard', label: 'Area' },
  { kind: 'area', grouping: 'stacked', label: 'Stacked area' },
  { kind: 'pie', grouping: 'standard', label: 'Pie' },
  { kind: 'doughnut', grouping: 'standard', label: 'Doughnut' },
  { kind: 'scatter', grouping: 'standard', label: 'Scatter' },
]

/** A chart's data as it is, to change some of it. */
export function tableOf(chart: ChartInfo): ChartTable {
  const all = chart.series
  const rows = Math.max(1, ...all.map((s) => s.values.length))
  const at = Array.from({ length: rows }, (_, i) => i)
  // Points can each have an x of their own; other series share the first's categories.
  const own = all.every((s) => s.numeric) && all.some((s) => s.categories.join() !== all[0].categories.join())
  const bubbles = all.some((s) => s.sizes.length > 0)
  return {
    kind: chart.kind ?? undefined,
    grouping: chart.grouping,
    categories: at.map((i) => all[0]?.categories[i] ?? ''),
    groups: chart.groups?.map((g) => at.map((i) => g[i] ?? '')),
    series: all.map((s, from) => ({
      name: s.name,
      values: at.map((i) => s.values[i] ?? null),
      x: own ? at.map((i) => s.categories[i] ?? '') : undefined,
      sizes: bubbles ? at.map((i) => numberIn(s.sizes[i])) : undefined,
      from,
    })),
    tracked: true,
  }
}

const numberIn = (text: string | undefined) => (text?.trim() && Number.isFinite(Number(text)) ? Number(text) : null)

/** A name for a new series or row that none has. */
export function freshName(start: string, taken: readonly string[]) {
  let n = taken.length + 1
  while (taken.includes(`${start} ${n}`)) n++
  return `${start} ${n}`
}

const points = (table: ChartTable, numeric: boolean) => numeric || table.kind === 'scatter' || table.series.some((s) => s.x || s.sizes)

/** With a row more at the end. `numeric`: its categories are numbers. */
export function withRow(table: ChartTable, numeric: boolean): ChartTable {
  const count = table.categories.length
  return {
    ...table,
    categories: [...table.categories, points(table, numeric) ? '' : freshName('Category', table.categories)],
    groups: table.groups?.map((g) => [...g, '']),
    series: table.series.map((s) => ({ ...s, values: [...s.values, null], x: s.x && [...s.x, ''], sizes: s.sizes && [...s.sizes, 1] })),
    rows: [...(table.rows ?? Array.from({ length: count }, (_, i) => i)), null],
  }
}

export function withoutRow(table: ChartTable, row: number): ChartTable {
  const rest = <T>(list: readonly T[]) => list.filter((_, i) => i !== row)
  const next = row + 1 < table.categories.length
  return {
    ...table,
    categories: rest(table.categories),
    // A group said on this row goes on with the next one, when that's in it.
    groups: table.groups?.map((g) => rest(next && g[row] && !g[row + 1] ? g.map((text, i) => (i === row + 1 ? g[row] : text)) : g)),
    series: table.series.map((s) => ({ ...s, values: rest(s.values), x: s.x && rest(s.x), sizes: s.sizes && rest(s.sizes) })),
    rows: rest(table.rows ?? table.categories.map((_, i) => i)),
  }
}

export function withSeries(table: ChartTable): ChartTable {
  const like = table.series[0]
  const blank = table.categories.map(() => null)
  return { ...table, series: [...table.series, { name: freshName('Series', table.series.map((s) => s.name)), values: blank, x: like?.x && table.categories.map(() => ''), sizes: like?.sizes && table.categories.map(() => 1) }] }
}

/** Where a cell of a chart's data is: its row, -1 for the names, and what of which series it is. */
export interface DataCell {
  row: number
  what: 'x' | 'value' | 'size'
  series: number
}

/**
 * `table` with cells copied from a spreadsheet put in from a cell on. It grows to fit, with series only when it
 * `growsSeries`. Null when a value isn't a number.
 */
export function pasted(table: ChartTable, from: DataCell, text: string, numeric: boolean, growsSeries = true): ChartTable | null {
  const cells = text.replace(/\r\n?/g, '\n').replace(/\n$/, '').split('\n').map((line) => line.split('\t'))
  // The columns as they're laid out: the categories, then each series' own.
  const columns = (t: ChartTable) => {
    const own = t.series.some((s) => s.x)
    const each = t.series.flatMap((s, series): Omit<DataCell, 'row'>[] => [...(own ? [{ what: 'x', series } as const] : []), { what: 'value', series }, ...(s.sizes ? [{ what: 'size', series } as const] : [])])
    return own ? each : [{ what: 'x', series: 0 } as const, ...each]
  }
  const own = table.series.some((s) => s.x)
  const start = columns(table).findIndex((c) => c.what === from.what && (c.series === from.series || (c.what === 'x' && !own)))
  const wide = start + Math.max(...cells.map((c) => c.length))
  let out = table
  while (growsSeries && columns(out).length < wide) out = withSeries(out)
  while (out.categories.length < from.row + cells.length) out = withRow(out, numeric)
  const categories = [...out.categories]
  const series = out.series.map((s) => ({ ...s, values: [...s.values], x: s.x && [...s.x], sizes: s.sizes && [...s.sizes] }))
  const at = columns(out)
  for (const [r, line] of cells.entries()) {
    for (const [c, said] of line.entries()) {
      const [y, to, cell] = [from.row + r, at[start + c], said.trim()]
      if (!to) continue
      const s = series[to.series]
      if (y < 0) {
        if (to.what === 'value') s.name = cell
      } else if (to.what === 'x') (s.x && own ? s.x : categories)[y] = cell
      else {
        // As Excel copies them: 1,234.50, 45%, $12.
        const plain = Number(cell.replace(/[,\s$€£¥]/g, '').replace(/%$/, ''))
        if (!Number.isFinite(plain)) return null
        ;(to.what === 'size' ? s.sizes! : s.values)[y] = !cell ? null : cell.endsWith('%') ? plain / 100 : plain
      }
    }
  }
  return { ...out, categories, series }
}
