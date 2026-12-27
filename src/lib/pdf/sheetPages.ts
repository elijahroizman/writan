// A sheet's pages drawn as display lists, for a PDF and for the printer.

import type { PaintItem, PaintStyle } from '../../engine/paint'
import type { ChartView, SheetsEngine } from '../../engine/sheets/engine'
import { cellParts, commentPart, headerParts, headingPart, type CellPart, type PageFields, type PagePart, type PageSetup, type SheetLayout, type SheetPage } from '../../engine/sheets/pages'
import { fontsSettled, printHost } from '../../engine/host'
import { pictureOf } from '../../engine/media'
import { hasInk, itemsOnPage, overlapsBox, type PdfPaintItem } from './bounds'

/** Cells drawn at once, so a big sheet leaves the window time to answer. */
const PAINT_CELLS = 20_000

/** What's drawn so far is out of date, such as when a font arrived: start over. */
export class OutOfDate extends Error {}

export async function settleFonts() {
  if (await fontsSettled()) throw new OutOfDate()
}

/** Runs `draw`, again whenever what it drew is out of date. */
export async function upToDate<T>(draw: () => Promise<T>): Promise<T> {
  for (;;) {
    try {
      return await draw()
    } catch (err) {
      if (!(err instanceof OutOfDate)) throw err
    }
  }
}

/** What's on a sheet over its cells: pictures under the charts, the charts, and pictures over them. */
export interface Overlay<C extends { chart: ChartView }> {
  over: PdfPaintItem[]
  charts: C[]
  front: PdfPaintItem[]
}

export interface DrawnPart<C> {
  part: CellPart
  items: PdfPaintItem[]
  charts: C[]
  front: PdfPaintItem[]
}

const COLOR = /#([0-9a-f]{6})\b|rgba?\(([^)]+)\)/gi

/** Colors in CSS or SVG as the grays they look like. */
export const grays = (css: string) =>
  css.replace(COLOR, (_, hex: string | undefined, rgb: string | undefined) => {
    const [r, g, b, alpha] = hex ? [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16)) : rgb!.split(/[\s,/]+/).filter(Boolean).map(Number)
    const level = Math.round(0.299 * r + 0.587 * g + 0.114 * b)
    return alpha === undefined ? `#${level.toString(16).padStart(2, '0').repeat(3)}` : `rgba(${level},${level},${level},${alpha})`
  })

/** Items for printing in black and white: text and lines in black, and the rest in gray. Cells (`plain`) lose their fills. */
export function blackAndWhite(engine: SheetsEngine, items: PaintItem[], plain: boolean): PaintItem[] {
  const styles = new Map<number, number>()
  const black = (s: number) => styles.get(s) ?? styles.set(s, engine.blackStyle(s)).get(s)!
  const media = (id: string) => (pictureOf(id).recolor ? id : `recolor:gray|${id}`)
  const one = (item: PaintItem): PaintItem[] => {
    switch (item.t) {
      case 'text':
        return [{ ...item, s: black(item.s) }]
      case 'line':
        return [{ ...item, color: '#000000' }]
      case 'rect':
        return plain ? [] : [{ ...item, fill: item.fill && grays(item.fill) }]
      case 'path':
        return [{ ...item, fill: item.fill && grays(item.fill), stroke: item.stroke && grays(item.stroke) }]
      case 'image':
        return [{ ...item, media: media(item.media) }]
      case 'tile':
        return plain ? [] : [{ ...item, media: media(item.media) }]
      case 'group':
        return [{ ...item, items: item.items.flatMap(one) }]
    }
  }
  return items.flatMap(one)
}

/** What's over a sheet's cells as its page setup has it printed: its pictures and shapes, from what's `drawn`, and
 * the notes that always show. */
export function printedOver(engine: SheetsEngine, sheet: number, setup: PageSetup, drawn: { item: PaintItem; view: { front: boolean } }[]): { over: PaintItem[]; front: PaintItem[] } {
  const some = (front: boolean) => {
    const items = setup.draft ? [] : drawn.filter((p) => p.view.front === front).map((p) => p.item)
    if (front && setup.comments === 'onSheet') items.push(...engine.shownNotes(sheet, printHost))
    return setup.blackAndWhite ? blackAndWhite(engine, items, false) : items
  }
  return { over: some(false), front: some(true) }
}

/** A sheet's charts as its page setup has them printed. */
export async function printedCharts(engine: SheetsEngine, sheet: number, setup: PageSetup) {
  if (setup.draft) return []
  const g = engine.geometryOf(sheet)
  const drawn = await chartSvgs(engine.chartsOf(sheet).map((c): ChartView => ({ ...c, x: g.left(c.x, c.w) })))
  return setup.blackAndWhite ? drawn.map(({ chart, svg }) => ({ chart, svg: grays(svg) })) : drawn
}

/** The list of a sheet's comments that prints after its pages. */
export function commentPages(engine: SheetsEngine, sheet: number, setup: PageSetup, layout: SheetLayout): (PagePart & { items: PaintItem[] })[] {
  if (setup.comments !== 'atEnd') return []
  const part = commentPart(setup, layout)
  return engine.commentPages(sheet, part.box[2], part.box[3], printHost).map((items) => ({ ...part, items: setup.blackAndWhite ? blackAndWhite(engine, items, false) : items }))
}

/** Draws the pages of a sheet that have something on them. They come in the order they're drawn in:
 * `page.index` says where each one goes. `prepare` gets each block of cells once. */
export async function* drawPages<C extends { chart: ChartView }>(
  engine: SheetsEngine,
  sheet: number,
  setup: PageSetup,
  layout: SheetLayout,
  { over, charts, front }: Overlay<C>,
  prepare: (items: PaintItem[]) => Promise<PdfPaintItem[]>,
  signal?: AbortSignal,
): AsyncGenerator<{ page: SheetPage; parts: DrawnPart<C>[] }> {
  const g = engine.geometryOf(sheet)
  const { pages } = layout
  // Text can run onto a page from any cell of its rows.
  const cols = pages.reduce((n, p) => Math.max(n, p.col.end), g.info.content[1])
  const paint = async (r0: number, r1: number) => {
    signal?.throwIfAborted()
    const raw = JSON.parse(engine.doc.paint(sheet, r0, r1, 0, cols, setup.gridlines, setup.errors)) as { items: PaintItem[]; styles: PaintStyle[] }
    engine.styles.add(raw.styles)
    await settleFonts()
    return [...(await prepare(setup.blackAndWhite ? blackAndWhite(engine, raw.items, true) : raw.items)), ...over]
  }
  let titles: PdfPaintItem[] | null = null
  for (let i = 0, next: number; i < pages.length; i = next) {
    const first = pages[i].row.first
    next = i + 1
    while (next < pages.length && pages[next].row.first >= first && (pages[next].row === pages[i].row || (pages[next].row.end - first) * cols <= PAINT_CELLS)) next++
    // A print area after another can end higher up.
    const cells = await paint(first, pages.slice(i, next).reduce((n, p) => Math.max(n, p.row.end), 0))
    for (const page of pages.slice(i, next)) {
      const parts: DrawnPart<C>[] = []
      for (const part of cellParts(g, setup, layout, page)) {
        if (part.row === page.titleRow) titles ??= await paint(part.row.first, part.row.end)
        const drawn = {
          part,
          items: itemsOnPage(part.row === page.titleRow ? titles! : cells, part.box, engine.styles),
          charts: charts.filter(({ chart: c }) => overlapsBox([c.x, c.y, c.x + c.w, c.y + c.h], part.box)),
          front: itemsOnPage(front, part.box, engine.styles),
        }
        // The first are the page's own cells.
        if (!parts.length && !drawn.charts.length && !hasInk(drawn.items, part.box) && !hasInk(drawn.front, part.box)) break
        parts.push(drawn)
      }
      if (parts.length) yield { page, parts }
    }
  }
}

/** Charts as SVG documents. */
export async function chartSvgs(charts: ChartView[]): Promise<{ chart: ChartView; svg: string }[]> {
  if (!charts.length) return []
  const [{ createElement }, { renderToStaticMarkup }, { ChartSvg }] = await Promise.all([import('react'), import('react-dom/server'), import('../../engine/sheets/Chart')])
  return charts.flatMap((chart) => {
    const markup = renderToStaticMarkup(createElement(ChartSvg, { chart, width: chart.w, height: chart.h }))
    const [start, end] = [markup.indexOf('<svg'), markup.lastIndexOf('</svg>')]
    if (start < 0 || end <= start) return []
    return [{ chart, svg: markup.slice(start, end + 6).replace('<svg', '<svg xmlns="http://www.w3.org/2000/svg"') }]
  })
}

/** Page numbers for the pages of several sheets, `count` of each, and what
 * else their headers can say. */
export function pageFields(sheets: { setup: PageSetup; name: string; count: number }[], file: string, folder: string): PageFields[][] {
  const now = new Date()
  const pages = sheets.reduce((n, s) => n + s.count, 0)
  const all = { pages, file, path: folder, date: now.toLocaleDateString(), time: now.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) }
  let page = 1
  return sheets.map(({ setup, name, count }) => {
    page = setup.firstPage ?? page
    return Array.from({ length: count }, () => ({ ...all, page: page++, sheet: name }))
  })
}

/** The headings, header and footer of the sheet's `nth` page that prints. One without cells has no headings. */
export function pageFurniture(engine: SheetsEngine, sheet: number, setup: PageSetup, layout: SheetLayout, page: SheetPage | null, nth: number, fields: PageFields): (PagePart & { items: PaintItem[] })[] {
  const parts: (PagePart & { items: PaintItem[] })[] = headerParts(setup, layout, nth, fields, (place, f, width) => engine.headerItems(sheet, place, f, width, printHost))
  if (setup.headings && page) {
    const style = engine.normalStyle()
    const { font } = engine.styles.style(style)!.style
    const part = headingPart(engine.geometryOf(sheet), setup, layout, page, style, (text) => printHost.width(font, text))
    if (part) parts.push(part)
  }
  return setup.blackAndWhite ? parts.map((part) => ({ ...part, items: blackAndWhite(engine, part.items, false) })) : parts
}
