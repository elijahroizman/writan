import { layoutTables, type PdfFontInfo } from '@context-dot-dev/tablextract/pdf'
import type { PageLayout, TableHint } from './protocol'

export type HintedPage = Pick<PageLayout, 'width' | 'height' | 'fragments' | 'rules'>

/** Use PDFium's existing text and rules in Tablextract's bottom-up coordinates.
 * Leave text, typography, column widths and borders to the Word writer. */
export function tableHints({ width, height, fragments, rules }: HintedPage): TableHint[] {
  const hints: TableHint[] = []
  const fonts = new Map<string, PdfFontInfo>()
  const items = fragments.filter(f => !f.angle && !f.rtl && !f.invisible && f.spans.length).map(f => {
    const { font, bold, italic } = f.spans[0]
    const fontName = `${font ?? ''}:${bold}:${italic}`
    fonts.set(fontName, { name: font ?? '', bold, italic, black: false })
    return { text: f.spans.map(s => s.text).join(''), x: f.x, y: height - f.baseline, width: f.w, height: f.size, rotation: 0, fontName, hasEOL: false }
  })
  const horizontalRules = rules.filter(r => r.w > 2 * r.h).map(r => ({ x: r.x, y: height - r.y - r.h / 2, width: r.w }))
  const verticalRules = rules.filter(r => r.h > 2 * r.w).map(r => ({ x: r.x + r.w / 2, y: height - r.y - r.h, height: r.h }))
  const tables = layoutTables([{ pageNumber: 1, width, height, items, horizontalRules, verticalRules }], { fonts })
  for (const { grid, bbox, turned, kind } of tables) {
    if (turned || grid.nRows < 3) continue
    const rows = Array.from({ length: grid.nRows }, (): string[] => [])
    for (const cell of grid.cells) if (cell.text.trim()) rows[cell.row].push(cell.text)
    const keys = rows.map(row => row.length >= 2 ? row.join('').replace(/\s/g, '') : '')
    const hint = { bbox, drawn: kind === 'drawn', rows: keys.filter(Boolean), last: keys[keys.length - 1] }
    if (hint.rows.length >= 2) hints.push(hint)
  }
  return hints
}
