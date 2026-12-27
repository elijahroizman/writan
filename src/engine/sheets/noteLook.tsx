// A note's text as it's formatted, and where its box goes on the sheet.

import type { CSSProperties } from 'react'
import type { CellComment, Geometry, NoteRun } from './engine'

export interface NoteBox {
  x: number
  y: number
  w: number
  h: number
}

/** The parts of a note's text that look different, with who wrote it before it when `named`. */
export function noteRuns(c: CellComment, named: boolean): NoteRun[] {
  const before = c.look?.before ?? ''
  const runs = c.look?.runs ?? [{ text: before, bold: true }, { text: c.text }]
  let skip = named ? 0 : before.length
  return runs.flatMap((r) => {
    const text = r.text.slice(skip)
    skip = Math.max(0, skip - r.text.length)
    return text ? [{ ...r, text }] : []
  })
}

function runStyle(r: NoteRun): CSSProperties {
  return {
    fontFamily: r.font ? `"${r.font}", sans-serif` : undefined,
    fontSize: r.size ? (r.size * 96) / 72 : undefined,
    lineHeight: r.size ? 1.25 : undefined,
    color: r.color,
    fontWeight: r.bold ? 700 : undefined,
    fontStyle: r.italic ? 'italic' : undefined,
    textDecoration: r.underline || r.strike ? `${r.underline ? 'underline ' : ''}${r.strike ? 'line-through' : ''}` : undefined,
  }
}

export function NoteText({ note, named = false }: { note: CellComment; named?: boolean }) {
  return noteRuns(note, named).map((r, i) => (
    <span key={i} style={runStyle(r)}>
      {r.text}
    </span>
  ))
}

/** A file can say anything there, and CSS can fetch. */
export const noteFill = (c: CellComment) => {
  const fill = c.look?.fill ?? ''
  return fill === 'none' ? 'transparent' : /^#?\w+$/.test(fill) ? fill : '#ffffe1'
}

/** Where a note's box is, in grid pixels. */
export function noteBox(g: Geometry, c: CellComment): NoteBox {
  const [a, b, d, e, f, h, i, j] = c.look?.anchor ?? [1, 15, 0, 2, 3, 15, 4, 1]
  const edge = (at: (n: number) => number, last: number, n: number, off: number) => {
    const k = Math.max(0, Math.min(last, n))
    return at(k) + Math.min(off, at(k + 1) - at(k))
  }
  const col = (n: number, off: number) => edge((k) => g.x(k), g.info.cols - 1, c.col + n, off)
  const row = (n: number, off: number) => edge((k) => g.y(k), g.info.rows - 1, c.row + n, off)
  const [x, y] = [col(a, b), row(d, e)]
  return { x, y, w: Math.max(20, col(f, h) - x), h: Math.max(14, row(i, j) - y) }
}

/** The anchor a note's box has when it's at `box`. */
export function noteAnchor(g: Geometry, c: CellComment, { x, y, w, h }: NoteBox): number[] {
  const at = (px: number, py: number) => {
    const [col, row] = [g.colAt(px), g.rowAt(py)]
    return [col - c.col, Math.max(0, Math.round(px - g.x(col))), row - c.row, Math.max(0, Math.round(py - g.y(row)))]
  }
  return [...at(x, y), ...at(x + w, y + h)]
}
