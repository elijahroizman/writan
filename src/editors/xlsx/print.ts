import { itemsHtml, type PaintItem } from '../../engine/paint'
import type { SheetsEngine } from '../../engine/sheets/engine'
import { layoutSheet, type PagePart, type SheetPage } from '../../engine/sheets/pages'
import { printHost } from '../../engine/host'
import { fileNameForTab, folderOf } from '../../lib/convert'
import { showDialog } from '../../lib/dialogs'
import { yieldToMain } from '../../lib/images/mediaClient'
import { commentPages, drawPages, OutOfDate, pageFields, pageFurniture, printedCharts, printedOver, settleFonts, upToDate } from '../../lib/pdf/sheetPages'
import { schedulePrintCleanup } from '../../lib/print'
import { letterPaper } from '../../lib/region'
import type { DocTab } from '../../state/workspace'

/** Draws the open sheet's pages into the print root at their true size, then opens the print panel. */
export async function printSheet(engine: SheetsEngine, tab: DocTab) {
  if (engine.disposed) return
  const { sheet } = engine.state
  const letter = await letterPaper()
  // Someone typing all the while would have it start over for good, so after a few times it goes on without a pause.
  let tries = 0
  const drawn = await engine.media.withPinnedAsync(() => upToDate(() => sheetHtml(engine, sheet, letter, fileNameForTab(tab), folderOf(tab), tries++ < 3)))
  // The tab closed meanwhile: its document is gone.
  if (engine.disposed) return
  if (!drawn) {
    void showDialog({ kind: 'info', title: 'Nothing to print', message: 'This sheet is empty.', buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
    return
  }
  const root = document.getElementById('print-root')!
  root.innerHTML = `<style>@page { size: ${drawn.width}pt ${drawn.height}pt; margin: 0; }</style>${drawn.pages.join('')}`
  await Promise.all(Array.from(root.querySelectorAll('img')).map((img) => img.decode().catch(() => {})))
  schedulePrintCleanup()
  window.print()
}

async function sheetHtml(engine: SheetsEngine, sheet: number, letter: boolean, file: string, folder: string, pause: boolean) {
  if (engine.disposed) return null
  const { revision } = engine
  let lastYield = performance.now()
  /** Leaves the window time to answer, and starts over when someone changed the workbook meanwhile. */
  const breathe = async () => {
    if (!pause) return
    if (performance.now() - lastYield > 10) {
      await yieldToMain()
      lastYield = performance.now()
    }
    if (!engine.disposed && engine.revision !== revision) throw new OutOfDate()
  }
  const setup = engine.pageSetup(sheet)
  if (
    !engine.commandsHere &&
    (engine.doc.hasShapes() ||
      engine.doc.hasSlicers() ||
      engine.doc.chartsRevision(sheet) !== 0 ||
      setup.blackAndWhite ||
      setup.comments !== 'none' ||
      [setup.texts.usual, setup.texts.first, setup.texts.even].some((pair) => pair?.some((t) => t.length > 0)))
  ) {
    await engine.loadCommands()
    if (engine.disposed) return null
  }
  const ranges = engine.printRanges(sheet, printHost)
  await settleFonts()
  if (engine.disposed || !ranges.length) return null
  const g = engine.geometryOf(sheet)
  const layout = layoutSheet(g, ranges, setup, letter)
  const { over, front } = printedOver(engine, sheet, setup, await engine.paintPictures(sheet))
  await settleFonts()
  // Printing cannot redraw after a metafile or TIFF is converted: wait for them.
  await engine.media.loadAll([...over, ...front])
  const charts = await printedCharts(engine, sheet, setup)
  if (engine.disposed) return null

  const html = (items: PaintItem[]) => itemsHtml(items, engine.styles, engine.media.url)
  const px = (pt: number) => (pt * 96) / 72
  const place = ({ scale, x, y, box: [x0, y0, x1, y1] }: PagePart, clip: boolean, content: string) => {
    const s = px(scale)
    const at = `left:${px(x)}px;top:${px(y)}px;width:${(x1 - x0) * s}px;height:${(y1 - y0) * s}px`
    return `<div class="sheet-print-part${clip ? ' clip' : ''}" style="${at}"><div class="sg-shape" style="transform:scale(${s})"><div class="sg-shape" style="left:${-x0}px;top:${-y0}px">${content}</div></div></div>`
  }
  const printed: { page: SheetPage | null; html: string }[] = []
  for await (const { page, parts } of drawPages(engine, sheet, setup, layout, { over, charts, front }, async (items) => items)) {
    const cells = parts.map(({ part, items, charts, front }) => {
      const drawings = charts.map(({ chart: c, svg }) => `<div style="left:${c.x}px;top:${c.y}px;width:${c.w}px;height:${c.h}px">${svg}</div>`)
      return place(part, true, html(items as PaintItem[]) + drawings.join('') + html(front as PaintItem[]))
    })
    printed.push({ page, html: cells.join('') })
    await breathe()
    if (engine.disposed) return null
  }
  if (!printed.length) return null
  printed.sort((a, b) => a.page!.index - b.page!.index)
  for (const part of commentPages(engine, sheet, setup, layout)) printed.push({ page: null, html: place(part, false, html(part.items)) })
  const [fields] = pageFields([{ setup, name: engine.sheets[sheet].name, count: printed.length }], file, folder)
  const furniture: ReturnType<typeof pageFurniture>[] = []
  for (const [nth, { page }] of printed.entries()) {
    furniture.push(pageFurniture(engine, sheet, setup, layout, page, nth, fields[nth]))
    await breathe()
    if (engine.disposed) return null
  }
  await settleFonts()
  await engine.media.loadAll(furniture.flat().flatMap((part) => part.items))
  if (engine.disposed) return null
  const pages = printed.map((p, nth) => {
    const rest = furniture[nth].map((part) => place(part, false, html(part.items))).join('')
    return `<div class="print-page sheet-print-page" style="width:${px(layout.width)}px;height:${Math.floor(px(layout.height))}px">${p.html}${rest}</div>`
  })
  return { width: layout.width, height: layout.height, pages }
}
