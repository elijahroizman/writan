// Where a sheet's pages start and end and what's where on them, from its page setup: for printing
// it and for PDFs, which come out the same.

import { columnName } from '../../lib/columnName'
import type { PaintItem } from '../paint'
import type { Geometry, PrintRange } from './engine'

/** A picture in a header or footer, its size in points. */
export interface HeaderPicture {
  media: string
  width: number
  height: number
}

/** What prints for a formula's error. */
export type ErrorsAs = 'shown' | 'blank' | 'dashes' | 'notAvailable'
/** Where comments print: nowhere, on pages after the sheet's, or for notes that always show, where they are. */
export type CommentsAs = 'none' | 'atEnd' | 'onSheet'

/** How a sheet goes on paper (`page_setup::PageSetup` in Rust). Lengths are in points. */
export interface PageSetup {
  /** Whether the sheet says what size its pages are drawn at. */
  own: boolean
  /** The paper's number in Excel's list, or null when it has none. */
  paperCode: number | null
  /** The paper's width and height, upright, or null for the usual paper here. */
  paper: [number, number] | null
  landscape: boolean
  /** In percent. */
  scale: number
  /** The most pages across and down to shrink to fit on, each 0 for as many as it takes. */
  fit: [number, number] | null
  overThenDown: boolean
  firstPage: number | null
  /** Left, right, top, bottom, and from the paper's edge to the header and to the footer. */
  margins: [number, number, number, number, number, number]
  /** Across, and down. */
  centered: [boolean, boolean]
  gridlines: boolean
  headings: boolean
  blackAndWhite: boolean
  /** Without pictures and charts. */
  draft: boolean
  errors: ErrorsAs
  comments: CommentsAs
  /** The sheet shows where its pages end of themselves. */
  showBreaks: boolean
  /** The rows and columns repeated on each page, the end excluded. */
  titleRows: [number, number] | null
  titleCols: [number, number] | null
  rowBreaks: number[]
  colBreaks: number[]
  /** The cells to print, as someone types them, or empty for all there are. */
  area: string
  /** How large it prints, in percent, for one that's fitted to pages. Only `asPrinted` says. */
  percent?: number
  texts: {
    /** Each a header and a footer. */
    usual: [string, string]
    first: [string, string] | null
    even: [string, string] | null
    /** The first page's and even pages' as the file has them, on or not. */
    kept: [[string, string], [string, string]]
    /** The pictures in them, by the place each is in: `LH` for the usual header's left, `CFEVEN` for the middle of even pages' footer. */
    pictures: Record<string, HeaderPicture>
    ownSize: boolean
    ownMargins: boolean
  }
}

/** A change to a sheet's page setup (`page_setup::PagePatch` in Rust): what's in it changes. */
export interface PagePatch {
  paper?: number
  landscape?: boolean
  scale?: number
  fit?: [number, number]
  overThenDown?: boolean
  /** 0 to go on from the sheet before. */
  firstPage?: number
  /** In inches. */
  margins?: Partial<Record<'left' | 'right' | 'top' | 'bottom' | 'header' | 'footer', number>>
  centerAcross?: boolean
  centerDown?: boolean
  gridlines?: boolean
  headings?: boolean
  blackAndWhite?: boolean
  draft?: boolean
  errors?: ErrorsAs
  comments?: CommentsAs
  showBreaks?: boolean
  /** As someone types them: `A1:F40, H1:H9`, `1:2`, `A:B`. Empty for none. */
  area?: string
  titleRows?: string
  titleCols?: string
  /** Rows and columns to start a page with, or not to any more. */
  rowBreaks?: [number, boolean][]
  colBreaks?: [number, boolean][]
  /** Takes out every break someone made first. */
  noBreaks?: boolean
  /** By their names in the file (`oddHeader`), in Excel's codes. */
  texts?: Record<string, string>
  /** Pictures in them, by their places, or null for none. */
  pictures?: Record<string, HeaderPicture | null>
  differentFirst?: boolean
  differentEven?: boolean
}

/** The rows or columns `first..end` on one page, and the pixels of the sheet it shows of them. */
export interface Band {
  first: number
  end: number
  from: number
  to: number
}

export interface SheetPage {
  /** Its place among the sheet's pages. */
  index: number
  col: Band
  row: Band
  /** The columns and rows repeated beside and above those. */
  titleCol: Band | null
  titleRow: Band | null
}

/** Paper with some of a sheet's cells on each page. */
export interface SheetLayout {
  /** The paper as it's turned, in points. */
  width: number
  height: number
  /** From the sheet's pixels to points. */
  scale: number
  /** How wide the row numbers beside the cells are and how tall the column letters above them, in pixels. */
  headings: [number, number]
  /** How many pages its widest print area takes across. */
  across: number
  pages: SheetPage[]
}

/** Part of a page: the cells of `col` and `row`, or a header, a footer or the headings. */
export interface PagePart {
  scale: number
  /** Where its top left is on the paper, in points. */
  x: number
  y: number
  /** What it shows, as `[x0, y0, x1, y1]` in its own pixels: for cells, where the sheet draws them. */
  box: [number, number, number, number]
}
export interface CellPart extends PagePart {
  col: Band
  row: Band
}

const PX_TO_PT = 72 / 96
const LETTER: [number, number] = [612, 792]
const A4: [number, number] = [595.276, 841.89]
/** The least room margins leave on a page. */
const MIN_CONTENT = 36
/** The smallest most of a sheet's text gets, in points, to fit its columns across a page. */
const MIN_TEXT = 4.5
/** Past this many pages, a sheet with cells far to the right shrinks to one page across after all:
 * the second is for one that says what size it is. */
const MAX_SPLIT_PAGES = 10_000
const MAX_PAGES = 50_000
/** How far Excel shrinks a sheet to fit, in percent. */
const MIN_FIT = 10
/** The size of printed column letters, and of row numbers of `digits` digits. */
const HEADING_H = 20
const headingWidth = (digits: number) => 12 + 7.5 * Math.max(2, digits)

/** Cuts rows or columns into pages `max` pixels long, between two of them unless one is longer than
 * a page, and where someone put a break. Pages after `title` have it at their start too. */
function pageBands(pos: (i: number) => number, first: number, end: number, max: number, breaks: ReadonlySet<number>, title: Band | null): Band[] {
  const bands: Band[] = []
  const limit = pos(end)
  let from = pos(first)
  while (from < limit - 0.5) {
    while (first + 1 < end && pos(first + 1) <= from) first++
    const room = title && first >= title.end ? max - (title.to - title.from) : max
    let last = first
    // A little over, so rounding can't push the last one off the page.
    while (last < end && pos(last + 1) - from <= room + 1e-6 && (last === first || !breaks.has(last))) last++
    const to = pos(last) > from ? pos(last) : Math.min(limit, from + room)
    bands.push({ first, end: Math.max(last, first + 1), from, to })
    from = to
  }
  return bands
}

const NO_BREAKS: ReadonlySet<number> = new Set()

/** Works out a sheet's pages. `letter` says whether the usual paper is US Letter, for a sheet that names none. */
export function layoutSheet(g: Geometry, ranges: PrintRange[], setup: PageSetup, letter: boolean): SheetLayout {
  const paper = setup.paper ?? (letter ? LETTER : A4)
  const [left, right, top, bottom] = setup.margins
  const x = (c: number) => g.x(c)
  const y = (r: number) => g.y(r)
  const lastRow = ranges.reduce((n, r) => Math.max(n, r[2]), 1)
  const headW = setup.headings ? headingWidth(String(lastRow).length) : 0
  const headH = setup.headings ? HEADING_H : 0
  const band = (span: [number, number] | null, pos: (i: number) => number): Band | null => {
    const b = span && { first: span[0], end: span[1], from: pos(span[0]), to: pos(span[1]) }
    return b && b.to > b.from ? b : null
  }
  const titles = { col: band(setup.titleCols, x), row: band(setup.titleRows, y) }
  const rowBreaks = new Set(setup.rowBreaks)
  const colBreaks = new Set(setup.colBreaks)
  /** The room for cells on paper turned this way, in points. */
  const content = (landscape: boolean) => {
    const [w, h] = landscape ? [paper[1], paper[0]] : paper
    return { w, h, cw: Math.max(MIN_CONTENT, w - left - right), ch: Math.max(MIN_CONTENT, h - top - bottom) }
  }
  type Room = ReturnType<typeof content>
  // Titles that take most of a page would leave none for the rest.
  const title = (b: Band | null, max: number) => (b && b.to - b.from <= max * 0.75 ? b : null)
  /** The size of the headings, which leave some of a page for its cells however small it is. */
  const heading = (length: number, scale: number, head: number) => Math.min(head, (length / scale) * 0.75)
  const beside = (length: number, scale: number, head: number) => length / scale - heading(length, scale, head)
  const across = (room: Room, scale: number, r: PrintRange, end = r[3]) => {
    const max = beside(room.cw, scale, headW)
    return pageBands(x, r[1], end, max, setup.fit?.[0] ? NO_BREAKS : colBreaks, title(titles.col, max))
  }
  const down = (room: Room, scale: number, r: PrintRange) => {
    const max = beside(room.ch, scale, headH)
    return pageBands(y, r[0], r[2], max, setup.fit?.[1] ? NO_BREAKS : rowBreaks, title(titles.row, max))
  }

  /** The scale the columns of `r` before `end` fit across one page at. */
  const fitAcross = (room: Room, r: PrintRange, end = r[3]) => {
    const taken = headW + (titles.col && r[1] >= titles.col.end ? size(titles.col) : 0)
    // A hair under, so rounding can't push the last column off the page.
    return Math.min(PX_TO_PT, (room.cw / Math.max(1, x(end) - x(r[1]) + taken)) * (1 - 1e-9))
  }

  /** The scale for a sheet that doesn't say, on `room`: all of a range fits across one page if it
   * can, or else the cells do, and text running past them goes on over the next page. */
  const readable = (room: Room, r: PrintRange) => {
    const [, , , , filled, text] = r
    const smallest = PX_TO_PT * Math.min(1, MIN_TEXT / text)
    const whole = fitAcross(room, r)
    if (whole >= smallest) return whole
    let scale = fitAcross(room, r, filled)
    if (scale < smallest) {
      // As large as fits on no more pages than the smallest does.
      scale = smallest
      const fewest = across(room, scale, r, filled).length
      for (let larger = scale; larger <= PX_TO_PT && across(room, larger, r, filled).length <= fewest; larger += PX_TO_PT / 20) scale = larger
    }
    return across(room, scale, r).length * down(room, scale, r).length <= MAX_SPLIT_PAGES ? scale : whole
  }

  let room = content(setup.landscape)
  let scaleOf: (r: PrintRange) => number
  if (setup.own && setup.fit) {
    const [wide, tall] = setup.fit
    const fits = (percent: number) =>
      ranges.every((r) => {
        const scale = (PX_TO_PT * percent) / 100
        return (!wide || across(room, scale, r).length <= wide) && (!tall || down(room, scale, r).length <= tall)
      })
    // The largest whole percent that does.
    let [low, high] = [MIN_FIT, 100]
    if (fits(high)) low = high
    while (high - low > 1) {
      const mid = (low + high) >> 1
      if (fits(mid)) low = mid
      else high = mid
    }
    scaleOf = () => (PX_TO_PT * low) / 100
  } else if (setup.own) {
    scaleOf = () => (PX_TO_PT * setup.scale) / 100
  } else {
    // Upright, as in Excel, unless it's too wide for that.
    const upright = content(false)
    room = ranges.every((r) => readable(upright, r) === PX_TO_PT && across(upright, PX_TO_PT, r).length <= 1) ? upright : content(true)
    const scale = ranges.reduce((least, r) => Math.min(least, readable(room, r)), PX_TO_PT)
    scaleOf = () => scale
  }

  const pages: SheetPage[] = []
  let widest = 0
  let scale = ranges.length ? scaleOf(ranges[0]) : PX_TO_PT
  if (setup.own && ranges.reduce((n, r) => n + across(room, scale, r).length * down(room, scale, r).length, 0) > MAX_PAGES) {
    colBreaks.clear()
    scale = ranges.reduce((least, r) => Math.min(least, fitAcross(room, r)), scale)
  }
  for (const r of ranges) {
    const cols = across(room, scale, r)
    const rows = down(room, scale, r)
    widest = Math.max(widest, cols.length)
    const titleCol = title(titles.col, beside(room.cw, scale, headW))
    const titleRow = title(titles.row, beside(room.ch, scale, headH))
    const start = pages.length
    for (const [i, row] of rows.entries()) {
      for (const [k, col] of cols.entries()) {
        pages.push({
          index: start + (setup.overThenDown ? i * cols.length + k : k * rows.length + i),
          col,
          row,
          titleCol: titleCol && col.first >= titleCol.end ? titleCol : null,
          titleRow: titleRow && row.first >= titleRow.end ? titleRow : null,
        })
      }
    }
  }
  return { width: room.w, height: room.h, scale, headings: [heading(room.cw, scale, headW), heading(room.ch, scale, headH)], across: widest, pages }
}

/** The parts of a page with cells on them, its own first, then what's repeated on it. */
export function cellParts(g: Geometry, setup: PageSetup, layout: SheetLayout, page: SheetPage): CellPart[] {
  const { scale } = layout
  const [headW, headH] = layout.headings
  const { x, y } = origin(g, setup, layout, page)
  const part = (col: Band, row: Band, px: number, py: number): CellPart => {
    const w = col.to - col.from
    const from = g.left(col.from, w)
    // Counted from column A's side of the paper, which can be the right.
    const at = x + px * scale
    return { scale, x: g.rtl ? layout.width - at - w * scale : at, y: y + py * scale, box: [from, row.from, from + w, row.to], col, row }
  }
  const { col, row, titleCol, titleRow } = page
  const [cx, cy] = [headW + size(titleCol), headH + size(titleRow)]
  const parts = [part(col, row, cx, cy)]
  if (titleRow) parts.push(part(col, titleRow, cx, headH))
  if (titleCol) parts.push(part(titleCol, row, headW, cy))
  if (titleRow && titleCol) parts.push(part(titleCol, titleRow, headW, headH))
  return parts
}

/** `setup` as it prints: a sheet that doesn't say on which paper and how large has what's worked out for it. */
export function asPrinted(g: Geometry, ranges: PrintRange[], setup: PageSetup, letter: boolean): PageSetup {
  const layout = layoutSheet(g, ranges, setup, letter)
  // Down, so that what fits across a page still does.
  const percent = Math.floor((layout.scale / PX_TO_PT) * 100 + 1e-6)
  if (setup.own) return { ...setup, percent }
  return { ...setup, paperCode: letter ? 1 : 9, landscape: layout.width > layout.height, scale: percent, fit: percent < 100 && layout.across <= 1 ? [1, 0] : null, percent }
}

/** What to change in a sheet that prints as `printed`, for `patch` to change only what it says. */
export function fullPatch(printed: PageSetup, patch: PagePatch): PagePatch {
  const sizes = patch.paper !== undefined || patch.landscape !== undefined || patch.scale !== undefined || patch.fit !== undefined
  // A break doesn't count in a direction that's fitted to pages, so putting one in there ends that.
  const [across, down] = [patch.colBreaks, patch.rowBreaks].map((list) => list?.some(([, on]) => on))
  const unfit = !patch.fit && !!printed.fit && ((across && printed.fit[0] > 0) || (down && printed.fit[1] > 0))
  if (printed.own ? !unfit : !sizes && !unfit && !across) return patch
  const now: PagePatch = printed.own ? {} : { paper: printed.paperCode!, landscape: printed.landscape }
  if (unfit) now.scale = Math.min(100, Math.max(10, printed.percent ?? 100))
  else if (!printed.own && patch.scale === undefined) Object.assign(now, printed.fit ? { fit: printed.fit } : { scale: Math.max(10, printed.scale) })
  return { ...now, ...patch }
}

/** Repeated rows or columns as someone types them: `1:2`, `A:A`. */
export const lineText = (span: [number, number] | null, rows: boolean) =>
  span ? (rows ? `${span[0] + 1}:${span[1]}` : `${columnName(span[0])}:${columnName(span[1] - 1)}`) : ''

const size = (b: Band | null) => (b ? b.to - b.from : 0)

/** Where a page's cells and headings start, from column A's side of the paper and its top, in points. */
function origin(g: Geometry, setup: PageSetup, layout: SheetLayout, { col, row, titleCol, titleRow }: SheetPage) {
  const [left, right, top, bottom] = setup.margins
  const spare = (room: number, used: number, centered: boolean) => (centered ? Math.max(0, (room - used * layout.scale) / 2) : 0)
  return {
    x: (g.rtl ? right : left) + spare(layout.width - left - right, layout.headings[0] + size(titleCol) + size(col), setup.centered[0]),
    y: top + spare(layout.height - top - bottom, layout.headings[1] + size(titleRow) + size(row), setup.centered[1]),
  }
}

const HEADING_LINE = '#7f7f7f'

/** The column letters above a page's cells and the row numbers beside them, in text style `style`,
 * whose text `measure` gives the width of. */
export function headingPart(g: Geometry, setup: PageSetup, layout: SheetLayout, page: SheetPage, style: number, measure: (text: string) => number): (PagePart & { items: PaintItem[] }) | null {
  const [headW, headH] = layout.headings
  if (!headW) return null
  const { x, y } = origin(g, setup, layout, page)
  const cols = [page.titleCol, page.col].filter((b) => b !== null)
  const rows = [page.titleRow, page.row].filter((b) => b !== null)
  const w = headW + cols.reduce((n, b) => n + size(b), 0)
  const h = headH + rows.reduce((n, b) => n + size(b), 0)
  const items: PaintItem[] = []
  const cell = (at: number, top: number, cw: number, ch: number, text: string) => {
    const left = g.rtl ? w - at - cw : at
    const line = (x1: number, y1: number, x2: number, y2: number) => items.push({ t: 'line', x1, y1, x2, y2, w: 1, color: HEADING_LINE })
    line(left, top, left + cw, top)
    line(left, top + ch, left + cw, top + ch)
    line(left, top, left, top + ch)
    line(left + cw, top, left + cw, top + ch)
    const tw = measure(text)
    // One cut short by the page's end, or by a low row, has no room for its name.
    if (text && tw <= cw && ch >= 10) items.push({ t: 'text', x: left + (cw - tw) / 2, y: top + ch / 2 + 4.5, w: tw, s: style, text })
  }
  cell(0, 0, headW, headH, '')
  const along = (bands: Band[], start: number, pos: (i: number) => number, put: (at: number, length: number, i: number) => void) => {
    for (const b of bands) {
      for (let i = b.first; i < b.end; i++) {
        const [from, to] = [Math.max(b.from, pos(i)), Math.min(b.to, pos(i + 1))]
        if (to > from) put(start + from - b.from, to - from, i)
      }
      start += size(b)
    }
  }
  along(cols, headW, (c) => g.x(c), (at, length, c) => cell(at, 0, length, headH, columnName(c)))
  along(rows, headH, (r) => g.y(r), (at, length, r) => cell(0, at, headW, length, String(r + 1)))
  return { scale: layout.scale, x: g.rtl ? layout.width - x - w * layout.scale : x, y, box: [0, 0, w, h], items }
}

/** What a header or footer can say about its page. */
export interface PageFields {
  page: number
  pages: number
  date: string
  time: string
  file: string
  path: string
  sheet: string
}

export interface HeaderPart extends PagePart {
  items: PaintItem[]
}

/** The header and footer of a page, which is the sheet's `nth` (from 0). `draw` lays one out, so many pixels across. */
export function headerParts(
  setup: PageSetup,
  layout: SheetLayout,
  nth: number,
  fields: PageFields,
  draw: (place: { of: 'usual' | 'first' | 'even'; footer: boolean }, fields: PageFields, width: number) => { height: number; items: PaintItem[] },
): HeaderPart[] {
  const { texts, margins } = setup
  const of = nth === 0 && texts.first ? 'first' : fields.page % 2 === 0 && texts.even ? 'even' : 'usual'
  const pair = texts[of] ?? texts.usual
  const scale = texts.ownSize ? PX_TO_PT : layout.scale
  const [left, right] = texts.ownMargins ? [0.7 * 72, 0.7 * 72] : margins
  const width = Math.max(MIN_CONTENT, layout.width - left - right) / scale
  const parts: HeaderPart[] = []
  for (const footer of [false, true]) {
    if (!pair[footer ? 1 : 0]) continue
    const { height, items } = draw({ of, footer }, fields, width)
    if (!items.length) continue
    const y = footer ? layout.height - margins[5] - height * scale : margins[4]
    // Text can lean out of its line, and a picture be larger than its place.
    parts.push({ scale, x: left, y, box: [0, 0, width, height], items })
  }
  return parts
}

/** The rows and columns pages of a sheet end before of themselves, not where someone put a break. */
export function ownBreaks(layout: SheetLayout, setup: PageSetup, g: Geometry): { rows: number[]; cols: number[] } {
  const ends = (bands: Iterable<Band>, own: number[], count: number) => {
    const at = new Set<number>()
    for (const b of bands) if (b.end < count) at.add(b.end)
    for (const b of own) at.delete(b)
    return [...at].sort((a, b) => a - b)
  }
  return {
    rows: ends(layout.pages.map((p) => p.row), setup.rowBreaks, g.info.rows),
    cols: ends(layout.pages.map((p) => p.col), setup.colBreaks, g.info.cols),
  }
}

/** Where the list of a sheet's comments goes on a page, in its own pixels. */
export function commentPart(setup: PageSetup, layout: SheetLayout): PagePart {
  const [left, right, top, bottom] = setup.margins
  const size = (length: number, taken: number) => Math.max(MIN_CONTENT, length - taken) / PX_TO_PT
  return { scale: PX_TO_PT, x: left, y: top, box: [0, 0, size(layout.width, left + right), size(layout.height, top + bottom)] }
}
