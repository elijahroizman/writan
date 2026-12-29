// Which chart on a sheet a link in Word or PowerPoint is to, now that it may have been renamed, moved or
// changed, and others added or deleted. Showing another chart as if it were the linked one is worse than
// not updating, so there's none when it isn't clear.

/** What a link remembers of its chart. Those older Writans made have only its place and title. */
export interface LinkedChart {
  /** The chart's place among the sheet's. */
  chartIndex?: number
  chartTitle?: string
  chartId?: string
  chartNumber?: number
  chartCells?: string
}

/** What a chart is known by (see `ChartView`). */
export interface KnownChart {
  title: string | null
  id?: string
  number?: number
  cells: string
}

export const rememberChart = (chart: KnownChart, chartIndex: number): LinkedChart => ({
  chartIndex,
  chartTitle: chart.title || undefined,
  chartId: chart.id,
  chartNumber: chart.number,
  chartCells: chart.cells,
})

/** The linked chart's place among `charts`, or null. */
export function findLinkedChart(charts: readonly KnownChart[], link: LinkedChart): number | null {
  const only = (places: number[]) => (places.length === 1 ? places[0] : null)
  const places = (is: (c: KnownChart) => boolean) => charts.flatMap((c, i) => (is(c) ? [i] : []))
  if (link.chartCells === undefined) {
    const at = link.chartIndex ?? 0
    if (link.chartTitle ? charts[at]?.title === link.chartTitle : charts[at]) return at
    return link.chartTitle ? only(places((c) => c.title === link.chartTitle)) : null
  }
  const own = link.chartId ? places((c) => c.id === link.chartId) : []
  if (own.length === 1) return own[0]
  // One with another id is another chart. Apps other than Excel can leave the ids out when they save.
  const could = (c: KnownChart) => !link.chartId || (own.length ? c.id === link.chartId : !c.id)
  // Without an id, two of the other three say it's the same one. A new chart can get a deleted one's number.
  const numbered = (c: KnownChart) => !!link.chartNumber && c.number === link.chartNumber
  const alike = (c: KnownChart) => [numbered(c), !!link.chartTitle && c.title === link.chartTitle, !!c.cells && c.cells === link.chartCells].filter(Boolean).length > 1
  const found = places((c) => could(c) && alike(c))
  return only(found.filter((i) => numbered(charts[i]))) ?? only(found)
}
