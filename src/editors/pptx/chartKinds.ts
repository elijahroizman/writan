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
  const rows = Math.max(1, ...chart.series.map((s) => s.values.length))
  const at = Array.from({ length: rows }, (_, i) => i)
  return {
    kind: chart.kind ?? undefined,
    grouping: chart.grouping,
    categories: at.map((i) => chart.series[0]?.categories[i] ?? ''),
    series: chart.series.map((s) => ({ name: s.name, values: at.map((i) => s.values[i] ?? null) })),
  }
}

/** A name for a new series or row that none has. */
export function freshName(start: string, taken: readonly string[]) {
  let n = taken.length + 1
  while (taken.includes(`${start} ${n}`)) n++
  return `${start} ${n}`
}

/**
 * `table` with cells copied from a spreadsheet put in from a row and column on (-1 for the names above, and for
 * the categories). It grows to fit. Null when a value isn't a number.
 */
export function pasted(table: ChartTable, row: number, column: number, text: string): ChartTable | null {
  const cells = text.replace(/\r\n?/g, '\n').replace(/\n$/, '').split('\n').map((line) => line.split('\t'))
  const categories = [...table.categories]
  const series = table.series.map((s) => ({ name: s.name, values: [...s.values] }))
  const wide = column + Math.max(...cells.map((c) => c.length))
  const tall = row + cells.length
  while (series.length < wide) series.push({ name: freshName('Series', series.map((s) => s.name)), values: categories.map(() => null) })
  while (categories.length < tall) {
    categories.push(table.kind === 'scatter' ? '' : freshName('Category', categories))
    for (const s of series) s.values.push(null)
  }
  for (const [r, line] of cells.entries()) {
    for (const [c, said] of line.entries()) {
      const [y, x, cell] = [row + r, column + c, said.trim()]
      if (x < 0) {
        if (y >= 0) categories[y] = cell
      } else if (y < 0) series[x].name = cell
      else if (!cell) series[x].values[y] = null
      else {
        // As Excel copies them: 1,234.50, 45%, $12.
        const plain = Number(cell.replace(/[,\s$€£¥]/g, '').replace(/%$/, ''))
        if (!Number.isFinite(plain)) return null
        series[x].values[y] = cell.endsWith('%') ? plain / 100 : plain
      }
    }
  }
  return { ...table, categories, series }
}
