// How a table style has each cell of a table look, for the pictures of styles in the inspector and the dialog.
// The document's own tables are the engine's.

import type { CSSProperties } from 'react'
import type { TablePart, TablePartLook } from '../../engine/word/engine'
import { plainColor } from '../../lib/themeColors'

type Parts = Record<string, TablePartLook>
type Line = NonNullable<TablePartLook['borders']>[number]

/** The parts of a style, as the dialog lists them. */
export const PARTS: { id: string; label: string }[] = [
  { id: 'wholeTable', label: 'Whole table' },
  { id: 'firstRow', label: 'Header row' },
  { id: 'lastRow', label: 'Total row' },
  { id: 'firstCol', label: 'First column' },
  { id: 'lastCol', label: 'Last column' },
  { id: 'band1Horz', label: 'Odd rows' },
  { id: 'band2Horz', label: 'Even rows' },
  { id: 'band1Vert', label: 'Odd columns' },
  { id: 'band2Vert', label: 'Even columns' },
  { id: 'nwCell', label: 'Top left cell' },
  { id: 'neCell', label: 'Top right cell' },
  { id: 'swCell', label: 'Bottom left cell' },
  { id: 'seCell', label: 'Bottom right cell' },
]

/** What's on for a table when nothing says so, as in Word. */
export const USUAL: Record<TablePart, boolean> = { firstRow: true, lastRow: false, firstColumn: true, lastColumn: false, bandedRows: true, bandedColumns: false }

/** A cell's parts, from the least to the most specific, each with which of the cell's sides are its own: top, right, bottom, left. */
function partsOf(on: Record<TablePart, boolean>, r: number, c: number, rows: number, cols: number): [string, boolean[]][] {
  const [top, bottom] = [on.firstRow && r === 0, on.lastRow && r === rows - 1 && !(on.firstRow && r === 0)]
  const [left, right] = [on.firstColumn && c === 0, on.lastColumn && c === cols - 1 && !(on.firstColumn && c === 0)]
  const edge = [r === 0, c === cols - 1, r === rows - 1, c === 0]
  const out: [string, boolean[]][] = [['wholeTable', edge]]
  const [row, col] = [r - Number(on.firstRow), c - Number(on.firstColumn)]
  if (on.bandedColumns && col >= 0 && !right) out.push([col % 2 ? 'band2Vert' : 'band1Vert', [edge[0], true, edge[2], true]])
  if (on.bandedRows && row >= 0 && !bottom) out.push([row % 2 ? 'band2Horz' : 'band1Horz', [true, edge[1], true, edge[3]]])
  if (left || right) out.push([left ? 'firstCol' : 'lastCol', [edge[0], true, edge[2], true]])
  if (top || bottom) out.push([top ? 'firstRow' : 'lastRow', [true, edge[1], true, edge[3]]])
  if ((top || bottom) && (left || right)) out.push([`${top ? 'n' : 's'}${left ? 'w' : 'e'}Cell`, [true, true, true, true]])
  return out
}

const css = (l: Line | undefined) => {
  if (!l || l.line === 'none') return undefined
  const line = /^(dashed|dotted|double)$/.test(l.line) ? l.line : 'solid'
  return `${Math.max(line === 'double' ? 3 : 1, l.size / 8)}px ${line} #${l.color === 'auto' ? '000000' : plainColor(l.color)}`
}

/** How the cell in a row and column looks. */
export function cellStyle(parts: Parts, on: Record<TablePart, boolean>, r: number, c: number, rows: number, cols: number): CSSProperties {
  const look: TablePartLook = {}
  const lines: (Line | undefined)[] = []
  for (const [name, edges] of partsOf(on, r, c, rows, cols)) {
    const part = parts[name]
    if (!part) continue
    for (const [k, v] of Object.entries(part)) if (k !== 'borders' && v != null) Object.assign(look, { [k]: v })
    const side = (name: string) => part.borders?.find((b) => b.side === name)
    ;['top', 'right', 'bottom', 'left'].forEach((s, i) => (lines[i] = side(edges[i] ? s : i % 2 ? 'insideV' : 'insideH') ?? lines[i]))
  }
  return {
    background: look.fill ? `#${plainColor(look.fill)}` : undefined,
    borderTop: css(lines[0]),
    borderRight: css(lines[1]),
    borderBottom: css(lines[2]),
    borderLeft: css(lines[3]),
    color: `#${plainColor(look.color || '000000')}`,
    fontWeight: look.bold ? 600 : 400,
    fontStyle: look.italic ? 'italic' : undefined,
    fontFamily: look.font || undefined,
    textAlign: look.align ?? undefined,
    verticalAlign: ['top', 'middle', 'bottom'][look.valign ?? 0],
  }
}
