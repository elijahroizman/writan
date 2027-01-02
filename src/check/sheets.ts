// The layout check for a workbook: numbers stored as text, which sums and sorting skip,
// formulas that refer to a cell that's gone (#REF!), charts on top of filled cells, and conditional
// formatting rules that are one rule in pieces. The engine finds them.

import { columnName, type SheetsEngine } from '../engine/sheets/engine'
import { describe } from '../engine/sheets/ruleWords'
import type { Problem } from './types'

/** Cells of each kind listed per sheet, at most. */
const LIMIT = 50

/** A rule's cells, in short when they're many ranges. */
function onCells(range: string) {
  const all = range.split(' ')
  return all.length > 4 ? `${all.slice(0, 3).join(', ')} and ${all.length - 3} more` : all.join(', ')
}

/** Needs the code that loads on demand (`loadCommands`). Without it, what that code finds isn't listed. */

export function checkSheets(e: SheetsEngine): Problem[] {
  const problems: Problem[] = []
  e.sheets.forEach((sheet, s) => {
    if (sheet.hidden) return
    const found = JSON.parse(e.doc.checkCells(s, LIMIT)) as { numbers: [number, number, string][]; broken: [number, number, string][] }
    const where = (row: number, col: number) => `${/^[A-Za-z_][\w.]*$/.test(sheet.name) ? sheet.name : `'${sheet.name.replace(/'/g, "''")}'`}!${columnName(col)}${row + 1}`
    for (const [row, col, text] of found.numbers) {
      problems.push({
        id: `number-as-text:${s + 1}:${columnName(col)}${row + 1}`,
        kind: 'number-as-text',
        where: where(row, col),
        text: `${text.trim()} is stored as text, so sums and sorting skip it.`,
        fix: 'Make it a number',
        place: { sheet: s, row, col },
        apply: () => {
          const cell = JSON.parse(e.doc.cell(s, row, col)) as { numberFormat?: string }
          // A cell formatted as text keeps what's typed as text.
          if (cell.numberFormat === '@') e.run({ cmd: 'format', sheet: s, range: { r0: row, c0: col, r1: row, c1: col }, patch: { numberFormat: 'General' } })
          e.run({ cmd: 'input', sheet: s, row, col, text: text.trim() })
        },
      })
    }
    for (const [row, col, formula] of found.broken) {
      problems.push({
        id: `broken-reference:${s + 1}:${columnName(col)}${row + 1}`,
        kind: 'broken-reference',
        where: where(row, col),
        text: `${formula} refers to a cell that was deleted, so it shows #REF!. Point it at the cell it should use.`,
        place: { sheet: s, row, col },
      })
    }
    for (const { index, cells, row, col, x } of JSON.parse(e.doc.coveringCharts(s)) as { index: number; cells: string; row: number; col: number; x: number }[]) {
      const chart = e.chartsOf(s)[index]
      const free = x > chart.x
      problems.push({
        id: `covered-cells:${s + 1}:${index + 1}`,
        kind: 'covered-cells',
        where: where(row, col),
        text: `${chart.title ? `The chart “${chart.title}”` : `Chart ${index + 1}`} covers ${cells}, which ${cells.includes(':') ? 'have' : 'has'} something in ${cells.includes(':') ? 'them' : 'it'}.`,
        fix: free ? 'Move it beside them' : undefined,
        place: { sheet: s, row, col },
        apply: free ? () => e.run({ cmd: 'moveChart', sheet: s, index, x, y: chart.y, w: chart.w, h: chart.h }) : undefined,
      })
    }
    const split = JSON.parse(e.doc.splitRules(s, LIMIT)) as { id: string; pieces: number; range: string; row: number; col: number }[]
    for (const { id, pieces, range, row, col } of split) {
      const rule = e.rulesOf(s).find((r) => r.id === id)
      if (!rule) continue
      const name = describe(rule).replace(/“/g, '‘').replace(/”/g, '’')
      problems.push({
        id: `split-rule:${s + 1}:${id}`,
        kind: 'split-rule',
        where: where(row, col),
        text: `Conditional formatting “${name}” is split into ${pieces} rules. One on ${onCells(range)} does the same.`,
        fix: 'Join',
        place: { sheet: s, row, col },
        apply: () => e.run({ cmd: 'joinRule', sheet: s, id }),
      })
    }
  })
  return problems
}
