// A workbook (or CSV file) open in the engine: its sheets, each sheet's grid geometry, the
// selection, and drawing blocks of cells.

import { host, preloadFonts } from '../host'
import { OfficeEngineBase, openHeldEngine } from '../base'
import { inCurrentFormat } from '../import/client'
import { expectKind, loadEngine, timer, type Engines } from '../load'
import { loadOnDemand, loadOnDemandToOpen, sendOnDemandIfWanted, stopWaiting } from '../onDemand'
import { BASE_FONTS } from '../preload'
import type { AltText } from '../alt'
import type { FillLook, GradientLook } from '../looks'
import type { ThemeColors } from '../../lib/themeColors'
import type { PaintItem, PaintStyle } from '../paint'
import { cutWent, type SheetClipboard } from './clipboard'
import type { HeaderPart, PageFields, PageSetup } from './pages'
import { letterPatch, relook, type TextLook, type TextRun } from './runs'
import type { HeldText, ShapeOp, ShapesView, TextAct, Writing } from './shapes'
import type { SparkOp, SparkView } from './sparks'
import type { SliceOf, SliceOp, SlicerStyle, SlicerView } from './slicer'
import { IN_PIVOT, type PivotItem, type PivotMark, type PivotOp, type PivotRefusal, type PivotStyle, type PivotView } from './pivot'
import type { SheetsDoc } from '../wasm/office_sheets_wasm'

/** A clipped, single-span cell, or one escaped decoration or rich group. */
export type GridCell = [x: number, y: number, w: number, h: number, left: number, baseline: number, style: number, text: string]
export type GridNode = GridCell | string

export interface GridInfo {
  rows: number
  cols: number
  /** The rows and columns in use (cells, merges, charts), from the top left. */
  content: [number, number]
  defaultWidth: number
  defaultHeight: number
  /** Rows with no size in `heights` are hidden, not as high as usual. */
  restHidden?: boolean
  widths: [number, number][]
  heights: [number, number][]
  /** How many rows at the top and columns at the left are frozen. */
  frozen: [number, number]
  /** Column A is at the right. Positions still count from it: `Geometry.left` is where they're drawn. */
  rtl?: boolean
  /** The sheet's filters: its own and its tables'. */
  filters?: FilterView[]
  /** The total rows of the sheet's tables. */
  totals?: TotalRow[]
  /** The rows and columns someone has start a new page. */
  rowBreaks?: number[]
  colBreaks?: number[]
  /** Groups of rows and of columns, outer ones before those in them. */
  rowGroups?: Group[]
  colGroups?: Group[]
  /** The rows and the columns that sum groups up are before them, not after. */
  summaryAbove?: boolean
  summaryLeft?: boolean
}

/** Rows or columns that fold away together (`outline::Group` in Rust). */
export interface Group {
  level: number
  start: number
  end: number
  folded: boolean
}

/**
 * Cells to print: the first row and column, and the row and column after the last. From `filled` on,
 * the columns only have text that runs past the cells. `text` is the size of most of the sheet's
 * text, in points.
 */
export type PrintRange = [r0: number, c0: number, r1: number, c1: number, filled: number, text: number]

/** A filter: its header row and columns, each with a button, and the last row it goes through. */
export interface FilterView {
  row: number
  c0: number
  c1: number
  r1: number
  /** The columns with criteria. */
  active: number[]
  /** Columns whose button the file hides. */
  noButton?: number[]
  /** The column it was last sorted by, and whether from the last down. */
  sorted?: [number, boolean]
}

/** A table's total row: where it is, its columns, and the first of the rows it sums up (`tables::TotalRow` in Rust). */
export interface TotalRow {
  row: number
  c0: number
  c1: number
  first: number
}

/** A total row that shows at the bottom of the view while its place is further down. Its sizes are in pixels as
 * zoomed, from the top of the sheet. */
export interface HeldTotal extends TotalRow {
  /** Which of the sheet's it is. */
  index: number
  top: number
  height: number
  /** As high as it goes: under the first row it sums up. */
  highest: number
  /** The bottom of its own place. */
  end: number
}

/** A condition on a filtered column (`filter::Condition` in Rust). */
export interface FilterCondition {
  op: string
  value: string
  value2: string
}

/** What the filter menu shows for a column (`filter::FilterColumn` in Rust). */
export interface FilterColumn {
  header: string
  /** The values the other columns leave in, sorted. Blank cells have an empty label. */
  items: { label: string; on: boolean }[]
  condition: FilterCondition | null
  /** Filtered in a way Writan keeps but can't change, such as by color. */
  other: boolean
  active: boolean
  numeric: boolean
}

/** What the status bar says about the selected cells (`lines::Stats` in Rust). */
export interface SelectionStats {
  count: number
  numbers: number
  sum: string | null
  average: string | null
}

/** What sorting a selection would sort (`sort::SortPlan` in Rust). */
export interface SortPlan {
  range: string
  header: boolean
  columns: [number, string][]
}

/** The size of the grid's row and column headings, in pixels at any zoom. */
export const HEAD_W = 46
export const HEAD_H = 22
/** The least room frozen rows and columns leave for the rest, in pixels. */
const MIN_SCROLLED = 40

/** Sheet cache size limits so workbooks with many sheets stay bounded in memory. */
const MAX_GEOMETRY_SHEETS = 32
const MAX_CHART_SHEETS = 16
const MAX_PICTURE_SHEETS = 8
const MAX_RULE_SHEETS = 16
const MAX_PROTECTION_SHEETS = 32
const MAX_MARKS_SHEETS = 16
const MAX_SLICERS_SHEETS = 16

const EMPTY_CHARTS: ChartView[] = []

function setBounded<K, V>(map: Map<K, V>, key: K, value: V, max: number) {
  map.delete(key)
  if (map.size >= max) map.delete(map.keys().next().value!)
  map.set(key, value)
}

const EMPTY_U32 = new Uint32Array(0)
const EMPTY_F64 = new Float64Array(0)

/** Sparse pixel-coordinate axis matching Rust's `SparseAxis` in O(log k) time and O(k) memory. */
class SparseAxis {
  readonly count: number
  readonly defaultSize: number
  private readonly indices: Uint32Array
  private readonly sizes: Float64Array
  private readonly starts: Float64Array
  private readonly cumDeltas: Float64Array
  readonly total: number

  constructor(count: number, defaultSize: number, custom: readonly [number, number][]) {
    this.count = count
    this.defaultSize = defaultSize
    let sorted: readonly [number, number][] = custom
    if (custom.length > 0) {
      let ok = true
      let prev = -1
      for (let i = 0; i < custom.length; i++) {
        const [idx, size] = custom[i]
        if (idx <= prev || idx >= count || !Number.isFinite(size) || size < 0) {
          ok = false
          break
        }
        prev = idx
      }
      if (!ok) {
        const dedup = new Map<number, number>()
        for (let i = 0; i < custom.length; i++) {
          const [idx, size] = custom[i]
          if (idx >= 0 && idx < count && Number.isFinite(size) && size >= 0) dedup.set(idx, size)
        }
        sorted = [...dedup.entries()].sort((a, b) => a[0] - b[0])
      }
    }
    const k = sorted.length
    if (k === 0) {
      this.indices = EMPTY_U32
      this.sizes = EMPTY_F64
      this.starts = EMPTY_F64
      this.cumDeltas = EMPTY_F64
      this.total = count * defaultSize
      return
    }
    const indices = new Uint32Array(k)
    const sizes = new Float64Array(k)
    const starts = new Float64Array(k)
    const cumDeltas = new Float64Array(k)
    let cumDelta = 0
    for (let i = 0; i < k; i++) {
      const [idx, size] = sorted[i]
      indices[i] = idx
      sizes[i] = size
      starts[i] = idx * defaultSize + cumDelta
      cumDelta += size - defaultSize
      cumDeltas[i] = cumDelta
    }
    this.indices = indices
    this.sizes = sizes
    this.starts = starts
    this.cumDeltas = cumDeltas
    this.total = count * defaultSize + cumDelta
  }

  pos(index: number): number {
    const i = index <= 0 ? 0 : Math.min(index, this.count)
    const k = this.indices.length
    if (k === 0) return i * this.defaultSize
    // First j with indices[j] >= i.
    let lo = 0
    let hi = k
    while (lo < hi) {
      const mid = (lo + hi) >>> 1
      if (this.indices[mid] < i) lo = mid + 1
      else hi = mid
    }
    const delta = lo > 0 ? this.cumDeltas[lo - 1] : 0
    return i * this.defaultSize + delta
  }

  indexAt(v: number): number {
    if (this.count <= 0 || Number.isNaN(v) || v < 0) return 0
    if (!Number.isFinite(v)) return this.count - 1
    const k = this.indices.length
    if (k === 0) return this.stepInDefaultRun(0, 0, 0, this.count, v)
    // First j with starts[j] > v.
    let lo = 0
    let hi = k
    while (lo < hi) {
      const mid = (lo + hi) >>> 1
      if (this.starts[mid] <= v) lo = mid + 1
      else hi = mid
    }
    const j = lo
    if (j === 0) return this.stepInDefaultRun(0, 0, 0, this.indices[0], v)
    const prevIdx = this.indices[j - 1]
    const hiExcl = j < k ? this.indices[j] : this.count
    const nextIdx = prevIdx + 1
    if (nextIdx >= hiExcl) return prevIdx
    const afterPrev = this.starts[j - 1] + this.sizes[j - 1]
    if (afterPrev > v) return prevIdx
    return this.stepInDefaultRun(nextIdx, afterPrev, this.cumDeltas[j - 1], hiExcl, v)
  }

  /** The index itself if it shows, else the nearest that does going `dir`, or null if none does. */
  shown(index: number, dir: 1 | -1): number | null {
    if (index < 0 || index >= this.count) return null
    const at = this.pos(index)
    if (this.pos(index + 1) > at) return index
    if (dir < 0 && at <= 0) return null
    // Hidden ones have no size, so the one that shows starts or ends where they are.
    const next = this.indexAt(dir > 0 ? at : at - 1e-6)
    return this.pos(next + 1) > this.pos(next) ? next : null
  }

  private stepInDefaultRun(baseIdx: number, basePos: number, delta: number, hiExcl: number, v: number): number {
    if (this.defaultSize <= 0) return hiExcl - 1
    const maxOffset = hiExcl - 1 - baseIdx
    const raw = Math.floor((v - basePos) / this.defaultSize)
    const offset = raw <= 0 ? 0 : raw >= maxOffset ? maxOffset : raw
    let i = baseIdx + offset
    while (i + 1 < hiExcl && (i + 1) * this.defaultSize + delta <= v) i++
    while (i > baseIdx && i * this.defaultSize + delta > v) i--
    return i
  }
}

/** A sheet's column and row positions in pixels, from its grid. */
export class Geometry {
  private readonly colAxis: SparseAxis
  private readonly rowAxis: SparseAxis
  /** Whether any row is hidden, by hand or by a filter. */
  readonly hiddenRows: boolean
  constructor(readonly info: GridInfo) {
    this.hiddenRows = !!info.restHidden || info.heights.some((h) => h[1] === 0)
    this.colAxis = new SparseAxis(info.cols, info.defaultWidth, info.widths)
    this.rowAxis = new SparseAxis(info.rows, info.restHidden ? 0 : info.defaultHeight, info.heights)
  }
  get width() {
    return this.colAxis.total
  }
  get height() {
    return this.rowAxis.total
  }
  x(c: number) {
    return this.colAxis.pos(c)
  }
  get rtl() {
    return !!this.info.rtl
  }
  /** The left edge, as drawn, of what's `w` wide from `x` on. */
  left(x: number, w: number) {
    return this.info.rtl ? this.width - x - w : x
  }
  y(r: number) {
    return this.rowAxis.pos(r)
  }
  /** The column at an x, by binary search over sparse customized runs. */
  colAt(x: number) {
    return this.colAxis.indexAt(x)
  }
  rowAt(y: number) {
    return this.rowAxis.indexAt(y)
  }
  /** Row `r` if it shows, else the nearest one that does going `dir`, or null. */
  shownRow(r: number, dir: 1 | -1) {
    return this.rowAxis.shown(r, dir)
  }
  shownCol(c: number, dir: 1 | -1) {
    return this.colAxis.shown(c, dir)
  }
  /** The rows of `r0..r1` (the end excluded) that show. */
  rowsShown(r0: number, r1: number) {
    const out: number[] = []
    for (let r: number | null = r0; r !== null && r < r1; r++) {
      r = this.shownRow(r, 1)
      if (r === null || r >= r1) break
      out.push(r)
    }
    return out
  }
  /** Whether any of these rows or columns, or one right beside them, is hidden by hand: rows a filter
   * leaves out are the filter's. */
  hidesAny(rows: boolean, from: number, to: number) {
    if (rows && this.info.restHidden) {
      const [a, b] = [Math.max(0, from - 1), Math.min(this.info.rows - 1, to + 1)]
      if (this.info.heights.filter(([i]) => i >= a && i <= b).length <= b - a) return true
    }
    const filtered = (r: number) => this.info.filters?.some((f) => f.active.length > 0 && r > f.row && r <= f.r1)
    return (rows ? this.info.heights : this.info.widths).some(([i, size]) => size === 0 && i >= from - 1 && i <= to + 1 && !(rows && filtered(i)))
  }
  /** The filter with a cell in its header. */
  filterAt(row: number, col: number) {
    return this.info.filters?.find((f) => f.row === row && col >= f.c0 && col <= f.c1) ?? null
  }
  /** The rows and columns that stay put in a view of `w` by `h` pixels: the frozen ones, unless
   * they'd leave the rest no room to scroll in. */
  pinned(w: number, h: number, zoom: number, [rows, cols] = this.info.frozen): [number, number] {
    return [
      rows && this.y(rows) * zoom + HEAD_H + MIN_SCROLLED <= h ? rows : 0,
      cols && this.x(cols) * zoom + HEAD_W + MIN_SCROLLED <= w ? cols : 0,
    ]
  }
  /** The total rows that stay at the bottom of a view `h` pixels high, without its headings, that's scrolled to
   * `top` and `left` with some rows and columns frozen: those further down, of tables whose cells are in view. None
   * that would leave no room to scroll in. `keep` is a row that's held wherever the view is. */
  heldTotals({ top, left, w, h }: { top: number; left: number; w: number; h: number }, zoom: number, [pinR, pinC]: [number, number], keep: number | null = null): HeldTotal[] {
    const out: HeldTotal[] = []
    this.info.totals?.forEach((t, index) => {
      const size = this.totalSize(t, h, zoom, pinR, t.row === keep)
      if (!size) return
      const { height, highest, end } = size
      const seen = this.x(Math.min(t.c1 + 1, pinC)) > this.x(t.c0) || (this.x(t.c1 + 1) * zoom > left + this.x(pinC) * zoom && this.x(Math.max(t.c0, pinC)) * zoom < left + w)
      if (t.row !== keep && (!seen || end <= top + h + 0.5 || highest >= top + h)) return
      out.push({ ...t, index, height, highest, end, top: Math.min(end - height, Math.max(highest, top + h - height)) })
    })
    return out
  }
  /** How much of the bottom of a view its table's total row takes once this cell is there. */
  totalUnder(r: number, c: number, h: number, zoom: number, pinR: number) {
    const t = this.info.totals?.find((t) => c >= t.c0 && c <= t.c1 && r >= t.first && r < t.row)
    const size = t && this.totalSize(t, h, zoom, pinR)
    return size && this.y(r + 1) * zoom > size.highest ? size.height : 0
  }
  private totalSize(t: TotalRow, h: number, zoom: number, pinR: number, keep = false) {
    const first = this.shownRow(t.first, 1)
    const [top, end] = [this.y(t.row) * zoom, this.y(t.row + 1) * zoom]
    if (t.row < pinR || end === top || first === null || first >= t.row || this.x(t.c1 + 1) === this.x(t.c0)) return null
    if (!keep && this.y(pinR) * zoom + end - top + MIN_SCROLLED > h) return null
    return { height: end - top, highest: this.y(first + 1) * zoom, end }
  }
}

/** A link on a cell (`links::LinkView` in Rust). */
export interface CellLink {
  /** A web, email or file address, or `#` and a place in the workbook. */
  address: string
  tip?: string
  /** It's the cell's HYPERLINK formula, which is changed there. */
  formula?: boolean
}

export interface CellInfo {
  address: string
  input: string
  display: string
  numberFormat: string
  font: string | null
  size: number
  bold: boolean
  italic: boolean
  underline: boolean
  strike: boolean
  /** `#RRGGBB`, with the theme's name for one of its colors (`#8FAADC@accent1+40`), as the rest are. */
  color: string | null
  fill: string | null
  /** What it's filled with in place of a color: a pattern and its colors in front and behind, or a gradient. */
  pattern?: [preset: string, fore: string, back: string]
  gradient?: { stops: [at: number, hex: string][]; angle: number; from: GradientLook['from'] | null }
  align: string | null
  valign: string | null
  wrap: boolean
  shrink: boolean
  /** Whether it can't be changed on a protected sheet, and whether its formula doesn't show there. */
  locked: boolean
  hidden: boolean
  /** Its formula is one of those, so `input` is empty. */
  formulaHidden?: boolean
  diagonalUp: boolean
  diagonalDown: boolean
  /** The color of its borders, if it has any. */
  borderColor: string | null
  /** Their style, by Excel's name for it (`thin`, `double`…). */
  borderStyle: string | null
  merged: boolean
  /** The last row and column of the merged cells it's the first of. */
  reaches?: [number, number]
  /** The cell's data validation: the list it offers and its input message. */
  validation?: { list: string[] | null; promptTitle: string | null; prompt: string | null }
  /** The same rule as the inspector edits it. */
  validationRule?: ValidationSpec
  /** Where the cell links to. */
  link?: CellLink
  /** The table the cell is in. */
  table?: TableView
  /** It has a sparkline. */
  spark?: boolean
  /** Its formula wasn't worked out again: it shows the result stored in the file. */
  kept?: boolean
}

/** What a cell is filled with, for the controls that shapes' fills have too. */
export function cellFill({ fill, pattern, gradient }: Pick<CellInfo, 'fill' | 'pattern' | 'gradient'>): FillLook {
  if (pattern) return { kind: 'pattern', preset: pattern[0], fore: pattern[1], back: pattern[2] }
  if (gradient) return { kind: 'gradient', stops: gradient.stops, angle: gradient.angle, path: gradient.from ? 'rect' : undefined, from: gradient.from ?? 'center', turns: true }
  return fill ? { kind: 'color', hex: fill } : { kind: 'none' }
}

/** The change to a cell's format that fills it so. */
export function fillPatch(look: FillLook): Record<string, unknown> {
  if (look.kind === 'pattern') return { pattern: [look.preset, look.fore, look.back] }
  if (look.kind === 'gradient') return { gradient: { stops: look.stops, angle: look.angle, from: look.path ? look.from : null } }
  return { fill: look.kind === 'color' ? look.hex : '' }
}

/** A conditional formatting rule as the inspector edits it (`rules::RuleSpec` in Rust). */
export interface RuleSpec {
  /** The cells it applies to: `A2:A20 C2:C20`. */
  range: string
  /** The `cfRule` type: `cellIs`, `containsText`, `top10`, `colorScale`… */
  kind: string
  operator: string
  /** Values as typed (`10`, `Done`, `=B1`), or for `expression` the formula. */
  value1: string
  value2: string
  text: string
  rank: number
  percent: boolean
  bottom: boolean
  below: boolean
  /** `RRGGBB`. */
  fill: string | null
  color: string | null
  bold: boolean
  /** A color scale's colors, lowest first, or a data bar's one color. */
  colors: string[]
  /** For `iconSet`. */
  icons: Icons | null
}

/** A set of icons (`rules::Icons` in Rust), and from where each but the first shows. */
export interface Icons {
  /** Excel's name for it, which starts with how many it has: `3Arrows`. */
  set: string
  reverse: boolean
  /** Shows the icon without the value. */
  only: boolean
  from: { kind: string; value: string; over: boolean }[]
}

/** A table, by the name formulas call it. */
export interface TableView {
  name: string
  range: string
  alt: AltText
  /** Its style's name, or null. */
  style: string | null
  header: boolean
  total: boolean
  rowBands: boolean
  columnBands: boolean
  firstColumn: boolean
  lastColumn: boolean
}

/** What changes about a table (`table_edit::TablePatch` in Rust). An empty `style` is none. */
export type TablePatch = Partial<Pick<TableView, 'header' | 'total' | 'rowBands' | 'columnBands' | 'firstColumn' | 'lastColumn'> & { style: string }>

/** A name for a range or a formula (`names::Name` in Rust). */
export interface DefinedName {
  name: string
  /** The one sheet it's for, or null for the whole workbook. */
  sheet: number | null
  refers: string
}

/** A rule on a sheet: `id` finds it again; `editable` is false for kinds Writan can only delete. */
export interface RuleView extends RuleSpec {
  id: string
  editable: boolean
}

/** One comment, reply or note (`comments::PostView` in Rust). */
export interface CellPost {
  id: string
  author: string
  /** Empty for a note, which has no date. */
  date: string
  text: string
}

/** What's on a cell: a comment with its replies, or a note, the older kind that has none. */
export interface CellComment extends CellPost {
  row: number
  col: number
  /** The last row and column of the merged cells it's on, or its own. */
  end: [number, number]
  note: boolean
  resolved: boolean
  replies: CellPost[]
  /** How a note looks. */
  look?: NoteLook
}

/** How a note's box and text look (`comments::NoteView` in Rust). */
export interface NoteLook {
  /** The box shows also when the pointer isn't on its cell. */
  shown: boolean
  /** From its cell, the column and row of the box's first corner and how far in those it is, and of its last:
   * column, pixels, row, pixels, and the same again. */
  anchor: number[]
  /** A CSS color, or `none`. */
  fill: string
  /** The part with the picture behind the text, and whether that repeats instead of filling the box. */
  picture?: [string, boolean]
  /** What comes before the text: who wrote it, as Excel has it. */
  before?: string
  /** That and the text in parts that look different. None when they're as in every new note. */
  runs?: NoteRun[]
}

export interface NoteRun {
  text: string
  bold?: boolean
  italic?: boolean
  underline?: boolean
  strike?: boolean
  font?: string
  size?: number
  color?: string
}

/** What to do with a comment (`comments::CommentOp` in Rust). `on` is a comment's id, and `post` a reply's. */
export type CellCommentOp =
  | { do: 'add'; row: number; col: number; note: boolean; author: string; text: string }
  | { do: 'reply'; on: string; author: string; text: string }
  | { do: 'edit'; on: string; post?: string; text: string }
  | { do: 'resolve'; on: string; resolved: boolean }
  | { do: 'delete'; on: string; post?: string }
  | { do: 'show'; on: string; shown: boolean }
  | { do: 'showAll'; shown: boolean }
  | { do: 'place'; on: string; anchor: number[] }
  | { do: 'convert'; on: string }

/** Data validation as the inspector edits it (`rules::ValidationSpec` in Rust). */
export interface ValidationSpec {
  range: string
  /** `any`, `list`, `whole`, `decimal`, `date`, `textLength` or `custom`. */
  kind: string
  operator: string
  value1: string
  value2: string
  allowBlank: boolean
  dropdown: boolean
  promptTitle: string
  prompt: string
  /** Whether a value that doesn't fit is refused or warned about. */
  showError: boolean
  errorStyle: string
  errorTitle: string
  error: string
}

/** Why a cell's data validation refuses what was typed, and how firmly. */
export interface Refusal {
  style: 'stop' | 'warning' | 'information'
  title: string | null
  message: string | null
}

/** A picture, shape or control on a sheet: its box in grid pixels, and the part its image is in. */
export interface PictureView {
  /** What tells it from the others, or 0 for one that can't be changed. */
  id: number
  /** The name of a slicer or timeline, which can be used. */
  slicer?: string
  x: number
  y: number
  w: number
  h: number
  /** Empty for a shape or control, which has `html`. */
  media: string
  /** Whether it's over the charts, not under them. */
  front: boolean
  /** Whether it changes with the cells: a control's list. */
  live?: boolean
  crop?: [number, number, number, number]
  name?: string
  /** What a shape shows. None while the code that draws it is still loading. */
  html?: string
}

export type ChartKind = 'column' | 'bar' | 'line' | 'area' | 'pie' | 'doughnut' | 'scatter' | 'radar' | 'stock' | 'bubble' | 'surface' | 'other'
export type ChartGrouping = 'standard' | 'stacked' | 'percentStacked'
/** The look of a kind that has several: a radar chart's, a surface's or bubbles'. */
export type ChartVariant = 'plain' | 'markers' | 'filled' | 'wireframe' | 'contour' | 'wireContour' | 'shaded' | 'pieOfPie' | 'barOfPie'
export type LegendPosition = 'right' | 'bottom' | 'top' | 'left'

export interface Trendline {
  kind: 'linear' | 'exponential' | 'logarithmic' | 'polynomial' | 'power' | 'movingAverage'
  /** A polynomial's highest power, or how many points a moving average is of. */
  order?: number
  name?: string
  /** How far it goes on past the points, in categories or x values. */
  forward?: number
  backward?: number
  /** Where it has to cross x = 0. */
  intercept?: number
  equation: boolean
  rSquared: boolean
  color?: string
}

export interface ErrorBars {
  /** Along the x axis, in a scatter or bubble chart. */
  x: boolean
  amount: 'fixed' | 'percent' | 'deviation' | 'standardError' | 'custom'
  value: number
  sides: 'both' | 'plus' | 'minus'
  caps: boolean
  /** The cells with a custom amount. */
  plus?: string
  minus?: string
  color?: string
}

/** A line in a CSS color, where `none` draws nothing. */
export interface StrokeInk {
  ink?: string
  width?: number
  dash?: string
}

export interface TrendView extends Trendline {
  /** What the legend calls it. */
  called: string
  /** Across, in places along the categories or x values, and up. Empty when the values can't have such a line. */
  points: [number, number][]
  label?: string[]
  look: StrokeInk
  unlisted?: boolean
}

export interface ErrorView extends ErrorBars {
  /** How far from each value they start and end. */
  ends: ([number, number] | null)[]
  look: StrokeInk
}

export interface ChartSeries {
  name: string
  color: string | null
  /** How it's plotted, which in a combination chart isn't always as the chart is. */
  kind: ChartKind
  grouping: ChartGrouping
  /** On the second axes. */
  second: boolean
  values: (number | null)[]
  x: (number | null)[] | null
  /** How big its bubbles are. */
  sizes?: (number | null)[]
  trends?: TrendView[]
  errors?: ErrorView[]
  look?: SeriesInk
  /** Its cells are all hidden, so it isn't drawn. */
  hidden?: boolean
}

/** A chart as drawn: what it plots, worked out from the cells, and its box in grid pixels. */
export interface ChartView {
  kind: ChartKind
  grouping: ChartGrouping
  variant: ChartVariant
  title: string | null
  /** The category axis's title (a scatter chart's x axis). */
  catTitle: string | null
  /** The value axis's title (a scatter chart's y axis). */
  valTitle: string | null
  /** The second value axis's title. */
  secondTitle: string | null
  legend: LegendPosition | null
  /** Whether it plots a PivotTable, which a scatter chart can't. */
  pivot: boolean
  alt: AltText
  x: number
  y: number
  w: number
  h: number
  categories: string[]
  series: ChartSeries[]
  palette: string[]
  range: string | null
  /** The kinds it holds, with their axes. Without them, it's all of `kind`. */
  groups?: ChartGroup[]
  /** What an empty cell is in a line. */
  blanks?: 'gap' | 'zero' | 'span'
  /** The level over the categories: a name, and the first and last place it covers. */
  above?: [string, number, number][]
  dates?: ChartDates
  /** The categories of the groups on a second category axis (`axis` is its id), when they aren't the first one's. */
  ownCategories?: { axis: string; categories: string[]; dates?: ChartDates }[]
  /** The series the legend lists, in its order. Without it, all of them. */
  listed?: number[]
}

/** On a date axis: each category's place, how many places there are, and the labels at theirs. */
export interface ChartDates {
  at: (number | null)[]
  places: number
  labels: [number, string][]
}

export interface ChartGroup {
  kind: ChartKind
  grouping: ChartGrouping
  x: ChartAxis
  y: ChartAxis
  /** The space between columns, in percent of a column. */
  gap?: number
  overlap: number
  /** Whether values sit between the category axis's ticks, not on them. */
  between: boolean
  variant?: ChartVariant
  /** A line at each category between its highest and lowest values, or from the highest to the axis. */
  highLow?: StrokeInk
  drop?: StrokeInk
  /** Bars from its first series to its last. */
  upDown?: { gap: number; up?: string; down?: string; upLine: StrokeInk; downLine: StrokeInk }
  /** How big bubbles are, in percent, and whether their sizes are widths and those below 0 show. */
  scale?: number
  widths?: boolean
  negative?: boolean
  /** A surface's own colors, band by band, and how far it's turned and tilted, in degrees. */
  bands?: [number, string][]
  view?: [number, number]
  split?: SplitPie
  joins?: StrokeInk
}

/** A pie with some of its slices in a second pie or bar, in radii of the first one, whose middle is at 0, 0. */
export interface SplitPie {
  bar: boolean
  /** The slices in the second one. In the first they're one slice, which faces it. */
  second: number[]
  /** The second one's middle, and half its width and height. */
  x: number
  half: [number, number]
  /** The upper line between them. The lower one mirrors it. */
  line?: [[number, number], [number, number]]
}

export interface ChartAxis {
  /** Groups with the same one share its scale. */
  id: string
  categories: boolean
  min?: number
  max?: number
  unit?: number
  log?: number
  reversed: boolean
  hidden: boolean
  deleted?: boolean
  /** On the right or at the top. */
  far: boolean
  /** Its labels' number format, when that isn't General. */
  format?: string
}

/** How the file draws a series: CSS colors, where `none` draws nothing. */
export interface SeriesInk {
  group: number
  /** Which of the palette it takes when it has no color of its own. */
  index: number
  fill?: string
  line?: string
  width?: number
  dash?: string
  marker: boolean
  /** Its shape when it isn't a dot, and its size in points. */
  symbol?: string
  size?: number
  markerFill?: string
  smooth?: boolean
  /** The points with a fill of their own. */
  points?: [number, string][]
  /** The points with a label: what it says, and where the file puts it (`ctr`, `outEnd`…). */
  labels?: [number, string, string | null][]
  /** The label of the slice that stands for a pie's second one. */
  other?: [string, string | null]
}

/** What a link finds a chart by. */
export interface KnownChart {
  title: string | null
  /** Its own, which it keeps. Only some files have them. */
  id?: string
  /** Its number in the file's drawing. */
  number?: number
  /** The first cell each series plots. */
  cells: string
}

export interface SheetState {
  sheet: number
  anchor: [number, number]
  focus: [number, number]
  canUndo: boolean
  canRedo: boolean
  dirty: boolean
  csv: boolean
  /** The encoding a CSV file is read and saved in, and those it can be read in (empty when there's no choice). */
  encoding: string | null
  encodings: string[]
  /** The formulas in a circular reference, in sheet order. */
  circular: { sheet: number; row: number; col: number }[]
}

export interface RangeCellSnapshot {
  text: string
  bold?: boolean
  italic?: boolean
  color?: string
  fill?: string
  align?: string
}

export interface RangeSnapshot {
  sheet: string
  /** All that was asked for, even when `rows` is only the start of it. */
  range: string
  rows: RangeCellSnapshot[][]
  /** How many rows and columns `range` has, when `rows` doesn't have them all. */
  cut?: [number, number]
}

/** An id for a new chart, as Excel gives each. */
const newChartId = () => `{${crypto.randomUUID().toUpperCase()}}`

/** The order this computer writes dates in, for reading text such as 20/09/2026 as a date. */
function localDateOrder(): 'dmy' | 'mdy' | 'ymd' {
  const parts = new Intl.DateTimeFormat(undefined).formatToParts(new Date(2001, 1, 3)).map((p) => p.type)
  const first = parts.find((t) => t === 'day' || t === 'month' || t === 'year')
  return first === 'year' ? 'ymd' : first === 'day' ? 'dmy' : 'mdy'
}

/** Today, as a spreadsheet serial number (days since 30 December 1899, time as a fraction). */
function serialNow() {
  const d = new Date()
  return (d.getTime() - d.getTimezoneOffset() * 60_000) / 86_400_000 + 25569
}

/** What a protected sheet can still allow, by Excel's names in the file. */
export type SheetPart = 'selectLockedCells' | 'selectUnlockedCells' | 'formatCells' | 'formatColumns' | 'formatRows' | 'insertColumns' | 'insertRows' | 'insertHyperlinks' | 'deleteColumns' | 'deleteRows' | 'sort' | 'autoFilter' | 'pivotTables' | 'objects' | 'scenarios'
export interface Protection {
  password: boolean
  allows: SheetPart[]
}
/** Why a protected sheet refuses something. */
export const PROTECTED = 'This sheet is protected, and doesn’t allow that. You can unprotect it in the inspector, under Sheet.'
/** The commands that a protected sheet has to allow, with the part each goes by. Without one it allows none. */
const GUARDED: Record<string, SheetPart | null> = {
  format: 'formatCells', paintFormat: 'formatCells', setConditional: 'formatCells', deleteConditional: 'formatCells',
  columnWidth: 'formatColumns', fitColumns: 'formatColumns', rowHeight: 'formatRows', deleteVisibleRows: 'deleteRows',
  sort: 'sort', // (The engine looks at which cells move.)
  setFilter: 'autoFilter', clearFilter: 'autoFilter', reapplyFilter: 'autoFilter',
  comment: 'objects', addChart: 'objects', setChart: 'objects', moveChart: 'objects', deleteChart: 'objects',
  groupLines: null, foldGroup: null, showLevels: null, clearOutline: null, setSummary: null, merge: null,
  toggleFilter: null, createTable: null, setValidation: null, clearValidation: null,
}

/** The commands whose callers say why they didn't run, or needn't. */
const SAYS_WHY = new Set(['sort', 'toggleFilter', 'createTable', 'linkTyped', 'comment', 'setLink', 'setConditional', 'deleteConditional', 'setValidation', 'clearValidation', 'setFilter', 'clearFilter', 'reapplyFilter', 'hideLines'])
const WHOLE = { r0: 0, c0: 0, r1: 1_048_575, c1: 16_383 }

export class SheetsEngine extends OfficeEngineBase<SheetsDoc> {
  readonly kind = 'sheets'
  /** `veryHidden` ones are hidden so that Excel doesn't offer to show them. */
  sheets: { name: string; hidden: boolean; veryHidden?: boolean }[] = []
  state: SheetState = { sheet: 0, anchor: [0, 0], focus: [0, 0], canUndo: false, canRedo: false, dirty: false, csv: false, encoding: null, encodings: [], circular: [] }
  cell: CellInfo | null = null
  /** Only selecting cells and sheets works: every command that would change the workbook is ignored. */
  readOnly = false
  revision = 0
  gridRevision = 0
  numberFormatCount = 0
  mediaVersion = 0
  private geometry = new Map<number, { revision: number; g: Geometry }>()
  private chartCache = new Map<number, { revision: number; charts: ChartView[] }>()
  /** Pictures by sheet, and what they were placed and drawn for. */
  private pictureCache = new Map<number, { key: string; pictures: PictureView[] }>()
  private ruleCache = new Map<number, { revision: number; rules: RuleView[] }>()
  private protectionCache = new Map<number, { revision: number; protection: Protection | null }>()
  private deferredCopy: { sheet: number; range: { r0: number; c0: number; r1: number; c1: number }; text: string; editRevision: number } | null = null

  protected get drawRevision() {
    return this.revision
  }

  private constructor(doc: SheetsDoc, release: () => void, private readonly module: Engines['sheets']) {
    super(doc, release, 'x', {
      defaultMediaType: '',
      onLateMedia: () => {
        this.mediaVersion++
      },
      onFonts: () => {
        this.pictureCache.clear()
        this.refresh()
      },
    })
  }

  static open(bytes: Uint8Array | null, name: string): Promise<SheetsEngine> {
    return openHeldEngine<SheetsEngine>('sheets', async (release, track, trackDoc) => {
      const t = timer()
      const text = /\.(csv|tsv)$/i.test(name)
      if (!text || bytes?.length) expectKind(bytes, 'sheets')
      if (bytes && !text) bytes = await inCurrentFormat(bytes, 'sheets')
      const [engine] = await Promise.all([loadEngine('sheets'), preloadFonts(BASE_FONTS)])
      t('engine+fonts')
      const doc = trackDoc(new engine.SheetsDoc(bytes ?? new Uint8Array(), name, host, serialNow(), localDateOrder()))
      t('read')
      if (!engine.hasOnDemand() && doc.needsOnDemand()) {
        await loadOnDemandToOpen('sheets', engine)
        if (engine.hasOnDemand()) doc.drawAgain()
      }
      const e = track(new SheetsEngine(doc, release, engine))
      e.refresh()
      t('state')
      if (e.sheets[e.state.sheet]?.hidden) {
        const visible = e.sheets.findIndex((s) => !s.hidden)
        if (visible >= 0) e.run({ cmd: 'select', sheet: visible, anchor: [0, 0], focus: [0, 0] })
      }
      return e
    })
  }

  get selectionKey() {
    return JSON.stringify([this.state.sheet, this.range])
  }

  get commandsHere() {
    return !!this.module.hasOnDemand()
  }

  /** Loads the format painter's code. */
  loadCommands(): Promise<void> {
    return loadOnDemand('sheets', this.module)
  }

  /** Finishes evaluating any formula cells deferred while `office_sheets_on_demand.wasm` loaded, without bumping `editRevision`. */
  async ensureEvaluated() {
    if (!this.doc.hasDeferredEval()) return
    await this.loadCommands()
    if (this.disposed) throw new Error('The document closed.')
    if (!this.doc.hasDeferredEval()) return
    this.relay(() => {
      this.doc.drawAgain()
      this.refresh()
    })
  }

  /** Runs `fn` immediately when on-demand code is loaded, or once it finishes loading. */
  afterCommands(fn: () => void, onError?: () => void) {
    if (this.commandsHere) return fn()
    void this.loadCommands().then(
      () => {
        if (!this.disposed) fn()
      },
      onError ?? (() => {}),
    )
  }

  copyFormat() {
    return this.run<string | null>({ cmd: 'copyFormat', sheet: this.state.sheet, range: this.range })
  }

  paintFormat(look: string) {
    return this.run<boolean>({ cmd: 'paintFormat', sheet: this.state.sheet, range: this.range, look })
  }

  run<T = unknown>(cmd: Record<string, unknown> & { cmd: string }): T {
    const isU32 = (v: unknown): v is number => typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 0xffff_ffff
    // Selecting cells is always allowed (including in read-only history views), so skip
    // protection and PivotTable checks on every arrow key and click.
    if (
      cmd.cmd === 'select' &&
      isU32(cmd.sheet) &&
      Array.isArray(cmd.anchor) &&
      Array.isArray(cmd.focus) &&
      cmd.anchor.length === 2 &&
      cmd.focus.length === 2 &&
      isU32(cmd.anchor[0]) &&
      isU32(cmd.anchor[1]) &&
      isU32(cmd.focus[0]) &&
      isU32(cmd.focus[1])
    ) {
      this.doc.selectCell(cmd.sheet, cmd.anchor[0], cmd.anchor[1], cmd.focus[0], cmd.focus[1])
      this.refresh()
      return null as T
    }
    // A version in the history can be looked around, not changed.
    if (this.readOnly && cmd.cmd !== 'select') return null as T
    const kept = this.protectionRefuses(cmd)
    if (!kept && cmd.cmd === 'clear' && this.clearsPivots(cmd)) return null as T
    const refused = kept ?? this.pivotRefuses(cmd)
    if (refused) {
      if (!SAYS_WHY.has(cmd.cmd)) this.onRefused?.(refused)
      return { error: refused } as T
    }
    if (cmd.cmd === 'input' && isU32(cmd.sheet) && isU32(cmd.row) && isU32(cmd.col) && typeof cmd.text === 'string' && !/[\uD800-\uDFFF]/.test(cmd.text)) {
      this.doc.inputCell(cmd.sheet, cmd.row, cmd.col, cmd.text, cmd.inPlace === true)
      this.refresh()
      return null as T
    }
    if (cmd.cmd === 'addChart') cmd = { ...cmd, id: newChartId() }
    const out = JSON.parse(this.doc.command(JSON.stringify(cmd))) as T
    // Only the engine knows which cells filling goes to.
    if (out === 'locked') this.onRefused?.(PROTECTED)
    this.refresh()
    this.ran(cmd.cmd, out)
    return out
  }

  refresh() {
    if (this.disposed) return
    const nextRevision = this.doc.revision()
    const nextGridRevision = this.doc.gridRevision()
    const first = !this.sheets.length
    if (first || nextGridRevision !== this.gridRevision) {
      this.sheets = JSON.parse(this.doc.sheets())
    }
    if (first || nextRevision !== this.revision) {
      this.numberFormatCount = this.doc.numberFormatCount()
    }
    this.state = JSON.parse(this.doc.state())
    this.revision = nextRevision
    this.gridRevision = nextGridRevision
    const [r, c] = this.state.focus
    this.cell = JSON.parse(this.doc.cell(this.state.sheet, r, c))
    if (!this.module.hasOnDemand() && (this.module.onDemandWanted() || this.doc.hasDeferredEval())) this.wantShapes()
    this.notify(true)
  }

  geometryOf(sheet: number): Geometry {
    const hit = this.geometry.get(sheet)
    if (hit && hit.revision === this.gridRevision) return hit.g
    const g = new Geometry(JSON.parse(this.doc.grid(sheet)))
    setBounded(this.geometry, sheet, { revision: this.gridRevision, g }, MAX_GEOMETRY_SHEETS)
    // Its PivotTables' styles are drawn by code that loads on demand.
    if (!this.module.hasOnDemand() && this.module.onDemandWanted()) this.wantShapes()
    return g
  }

  /** The parts of a sheet to print, each from a page of its own. None when it's empty. */
  printRanges(sheet: number, measure: Pick<typeof host, 'width' | 'metrics'>): PrintRange[] {
    return JSON.parse(this.doc.printRanges(sheet, measure)) as PrintRange[]
  }

  /** How a sheet goes on paper. */
  pageSetup(sheet: number): PageSetup {
    return JSON.parse(this.doc.pageSetup(sheet)) as PageSetup
  }

  /** Lays out a page's header or footer, `width` pixels across. */
  headerItems(sheet: number, place: { of: 'usual' | 'first' | 'even'; footer: boolean }, fields: PageFields, width: number, measure: Pick<typeof host, 'width' | 'metrics'>) {
    const out = JSON.parse(this.doc.headerItems(sheet, JSON.stringify(place), JSON.stringify(fields), width, measure)) as { height: number; items: HeaderPart['items'] }
    this.takeStyles()
    return out
  }

  private themed?: ThemeColors
  /** The theme's colors to pick from. */
  get theme(): ThemeColors {
    return (this.themed ??= JSON.parse(this.doc.themeColors()) as ThemeColors)
  }

  /** The font of the workbook's normal text, and its size in points. */
  normalFont(): { name: string; size: number } {
    return JSON.parse(this.doc.normalFont()) as { name: string; size: number }
  }

  /** What's on each page of a sheet's comments, listed `width` by `height` pixels. */
  commentPages(sheet: number, width: number, height: number, measure: Pick<typeof host, 'width' | 'metrics'>): PaintItem[][] {
    const out = JSON.parse(this.doc.commentPages(sheet, width, height, measure)) as PaintItem[][]
    this.takeStyles()
    return out
  }

  /** The notes that always show, in the sheet's pixels. */
  shownNotes(sheet: number, measure: Pick<typeof host, 'width' | 'metrics'>): PaintItem[] {
    const out = JSON.parse(this.doc.shownNotes(sheet, measure)) as PaintItem[]
    this.takeStyles()
    return out
  }

  /** A style like `style`, in black. */
  blackStyle(style: number): number {
    const id = this.doc.blackStyle(style)
    this.takeStyles()
    return id
  }

  /** The style of the workbook's normal text, for the headings on paper. */
  normalStyle(): number {
    const id = this.doc.normalStyle()
    this.takeStyles()
    return id
  }

  /** A sheet's pictures, placed once per change. */
  picturesOf(sheet: number): PictureView[] {
    const keyOf = (live: boolean) => `${this.gridRevision}:${this.mediaVersion}:${live ? this.revision : ''}`
    const hit = this.pictureCache.get(sheet)
    if (hit && hit.key === keyOf(hit.pictures.some((p) => p.live))) return hit.pictures
    const pictures = JSON.parse(this.doc.pictures(sheet)) as PictureView[]
    const key = keyOf(pictures.some((p) => p.live))
    if (pictures.some((p) => !p.media)) {
      const shapes = JSON.parse(this.media.renderPinned((peek) => this.doc.shapesHtml(sheet, this.styles.prefix, peek))) as [number, string][]
      for (const [i, html] of shapes) if (html) pictures[i].html = html
      this.takeStyles()
      if (!this.module.hasOnDemand()) this.wantShapes()
    }
    setBounded(this.pictureCache, sheet, { key, pictures }, MAX_PICTURE_SHEETS)
    return pictures
  }

  /** Asks for the code that draws shapes once the cells show, which shouldn't wait for it to start. */
  private wantShapes() {
    const ask = () => {
      if (this.disposed) return
      // It can have come for another workbook since.
      if (this.module.hasOnDemand()) this.shapesReady()
      else sendOnDemandIfWanted('sheets', this.module, this.shapesReady)
    }
    if (typeof window.requestIdleCallback === 'function') window.requestIdleCallback(ask, { timeout: 500 })
    else window.setTimeout(ask, 100)
  }

  /** Draws the sheet again once the code for its shapes arrives (engine/onDemand.ts). */
  private readonly shapesReady = () => {
    if (this.disposed) return
    this.pictureCache.clear()
    this.chartCache.clear()
    this.ruleCache.clear()
    this.comments = { sheet: -1, revision: -1, list: [] }
    this.mediaVersion++
    this.relay(() => {
      this.doc.drawAgain()
      this.refresh()
    })
  }

  // ── PivotTables
  /** Hears why a command wasn't run, to say it. */
  onRefused: ((why: string) => void) | null = null
  private pivotHere: { key: string; view: PivotView | null } = { key: '', view: null }
  private marks = new Map<number, { revision: number; marks: PivotMark[] }>()

  /** Asks about the PivotTables. Null while the code that answers hasn't loaded (`loadCommands`). */
  private askPivots<T>(ask: { ask: string; [key: string]: unknown }): T | null {
    if (!this.module.hasOnDemand()) return null
    const out = this.doc.pivot(JSON.stringify(ask))
    return out ? (JSON.parse(out) as T) : null
  }

  /** Whether a range has some (1) or all (2) of a PivotTable's cells, or none (0). */
  pivotIn(sheet: number, { r0, c0, r1, c1 }: { r0: number; c0: number; r1: number; c1: number }) {
    return this.doc.pivotIn(sheet, r0, c0, r1, c1)
  }

  /** Whether what's in the workbook takes the on-demand code to read: PivotTables, slicers, sparklines, pictures or shapes. */
  usesOnDemand() {
    return this.hasPivots() || this.doc.hasSlicers() || this.doc.hasSparks() || this.doc.hasShapes()
  }

  hasPivots() {
    return this.sheets.some((_, i) => this.pivotIn(i, WHOLE) > 0)
  }

  /** Goes up with every change that can be one to a PivotTable, unlike typing in a cell. */
  private get pivotRevision() {
    return this.doc.gridRevision()
  }

  /** The PivotTable a cell is in, the active one unless it says. */
  pivotAt(sheet = this.state.sheet, [row, col] = this.state.focus): PivotView | null {
    const key = [this.pivotRevision, sheet, row, col, this.module.hasOnDemand()].join()
    if (this.pivotHere.key !== key) {
      const on = this.doc.pivotIn(sheet, row, col, row, col) > 0
      this.pivotHere = { key, view: on ? this.askPivots<PivotView>({ ask: 'at', sheet, row, col }) : null }
    }
    return this.pivotHere.view
  }

  /** The PivotTable called `name` on a sheet. */
  pivotNamed(sheet: number, name: string) {
    return this.askPivots<PivotView>({ ask: 'view', sheet, name })
  }

  /** A sheet's PivotTables: their names and ranges. */
  pivotsOf(sheet: number) {
    return this.askPivots<[name: string, range: string][]>({ ask: 'list', sheet }) ?? []
  }

  pivotItems(sheet: number, name: string, field: number) {
    return this.askPivots<PivotItem[]>({ ask: 'items', sheet, name, field }) ?? []
  }

  pivotStyles() {
    return this.askPivots<PivotStyle[]>({ ask: 'styles' }) ?? []
  }

  /** The buttons on a sheet's PivotTables, worked out once per change. */
  pivotMarks(sheet: number): PivotMark[] {
    const hit = this.marks.get(sheet)
    const revision = this.pivotRevision
    if (hit && hit.revision === revision) return hit.marks
    const any = this.pivotIn(sheet, WHOLE) > 0
    const marks = any ? this.askPivots<PivotMark[]>({ ask: 'marks', sheet }) : []
    if (marks) setBounded(this.marks, sheet, { revision, marks }, MAX_MARKS_SHEETS)
    return marks ?? []
  }

  private pivotDo<T>(ask: { ask: string; [key: string]: unknown }): T | PivotRefusal | null {
    if (this.readOnly) return null
    if (!this.module.hasOnDemand()) return { error: 'Check your connection and try again.' }
    if (this.protectionStops(ask)) return { error: PROTECTED }
    const out = this.askPivots<T | PivotRefusal>(ask)
    this.refresh()
    return out
  }

  /** Changes a PivotTable, or says why it can't. */
  changePivot(sheet: number, name: string, op: PivotOp, over = false) {
    return this.pivotDo<never>({ ask: 'change', sheet, name, op, over })
  }

  /** The list a range is in, or the range itself, as someone would type it. */
  pivotSource(source: string, sheet = this.state.sheet) {
    const out = this.askPivots<string | PivotRefusal>({ ask: 'source', sheet, source })
    return typeof out === 'string' ? out : source
  }

  /** Makes a PivotTable of a range, a table or a name, on a new sheet or at a cell. */
  createPivot(source: string, to: [sheet: number, row: number, col: number] | null, over = false, sheet = this.state.sheet) {
    return this.pivotDo<{ sheet: number; name: string }>({ ask: 'create', sheet, source, to, over })
  }

  /** Refreshes them all. Gives the names of those that can't be, each with why. */
  refreshPivots(over = false) {
    return this.pivotDo<{ left: [name: string, why: string][] }>({ ask: 'refreshAll', over })
  }

  /** Refreshes those that ask for it when their workbook opens. Changes nothing where the data is as it was. */
  async refreshOnOpen() {
    if (this.readOnly || !this.hasPivots()) return
    await this.loadCommands()
    if (!this.disposed) this.pivotDo({ ask: 'refreshAll', opening: true })
  }

  /** Lists what a cell of a PivotTable sums up on a new sheet. */
  pivotDetails(sheet: number, row: number, col: number) {
    return this.pivotDo<{ sheet: number }>({ ask: 'details', sheet, row, col })
  }

  /** Makes a chart of a PivotTable, which goes on plotting all of it. Its place among the sheet's. */
  chartPivot(sheet: number, name: string, kind: ChartKind, combine = false) {
    return this.pivotDo<{ chart: number }>({ ask: 'chart', sheet, name, kind, combine, id: newChartId() })
  }

  // ── Tables
  /** The styles tables can have: the workbook's own, then Excel's. */
  async tableStyles(): Promise<PivotStyle[]> {
    await this.loadCommands()
    return this.disposed ? [] : this.tableStylesNow()
  }

  /** The same, or none while the code that answers hasn't loaded. */
  tableStylesNow() {
    return this.askPivots<PivotStyle[]>({ ask: 'tables', table: 'styles' }) ?? []
  }

  /** Changes a table's style or which rows it has, once the code that does has loaded (`loadCommands`). Says why it can't, which is all it does when `trying`. */
  changeTable(sheet: number, name: string, patch: TablePatch, trying = false): string | null {
    return this.pivotDo<never>({ ask: 'tables', table: 'set', sheet, name, patch, trying })?.error ?? null
  }

  // ── Names
  /** The names someone gave ranges and formulas. */
  definedNames() {
    return JSON.parse(this.doc.definedNames()) as DefinedName[]
  }

  /** Makes a name, changes `was` to `to`, or deletes it, once the code that does has loaded (`loadCommands`). Says why it can't. */
  changeName(was: DefinedName | null, to: DefinedName | null): string | null {
    return this.pivotDo<never>({ ask: 'names', names: 'set', was, to, on: this.state.sheet })?.error ?? null
  }

  // ── Sparklines
  private askSparks<T>(ask: { spark: string; [key: string]: unknown }): T | null {
    return this.askPivots<T>({ ask: 'sparks', ...ask })
  }

  /** The group with a sparkline in the selected cells. Null while the code that answers hasn't loaded (`loadCommands`). */
  sparksAt() {
    return this.askSparks<SparkView>({ spark: 'at', sheet: this.state.sheet, range: this.range })
  }

  /** All of a sheet's groups of sparklines. */
  sparksOf(sheet: number) {
    return this.askSparks<SparkView[]>({ spark: 'list', sheet }) ?? []
  }

  /** Makes, changes or takes out sparklines, or says why it can't. */
  changeSparks(op: SparkOp, sheet = this.state.sheet) {
    return this.pivotDo<never>({ ask: 'sparks', sheet, ...op })
  }

  // ── Pictures and shapes
  private shapesHit: { key: string; view: ShapesView | null } | null = null

  /** The sheet's shapes with these numbers. Null while the code that answers hasn't loaded (`loadCommands`). */
  shapesView(ids: readonly number[], sheet = this.state.sheet): ShapesView | null {
    if (!ids.length || !this.module.hasOnDemand()) return null
    const key = `${sheet}:${this.gridRevision}:${ids.join()}`
    if (this.shapesHit?.key !== key) this.shapesHit = { key, view: this.askPivots<ShapesView>({ ask: 'shapes', shape: 'look', sheet, ids }) }
    return this.shapesHit.view
  }

  /** Changes a sheet's shapes, or says why it can't. A new one's number is its `id`. */
  changeShapes(op: ShapeOp, sheet = this.state.sheet) {
    return this.pivotDo<{ id?: number; ids?: number[] }>({ ask: 'shapes', sheet, ...op })
  }

  /** `gridRevision` after the last change made by writing in a shape. */
  wroteAt = -1

  /** Changes a shape's text from someone's place in it, and gives the place after. Null when it's gone. */
  writeInShape(sheet: number, held: HeldText, act: TextAct): Writing | null {
    const out = this.pivotDo<Writing>({ ask: 'shapes', shape: 'write', sheet, held, act })
    this.wroteAt = this.gridRevision
    return out && 'held' in out ? out : null
  }

  /** What dragging a shape's yellow handle to a place on the sheet would make of it. */
  adjustingShape(sheet: number, id: number, handle: number, x: number, y: number) {
    return this.askPivots<{ values: [string, number][]; path: string; handles: [number, number][] }>({ ask: 'shapes', shape: 'adjusting', sheet, id, handle, x, y })
  }

  /** The selected shapes for the clipboard, as PowerPoint's are. */
  copyShapes(sheet: number, ids: readonly number[]): string {
    return this.askPivots<string>({ ask: 'shapes', shape: 'copy', sheet, ids }) ?? '[]'
  }

  // ── Slicers and timelines
  private slicers = new Map<number, { revision: number; views: SlicerView[] }>()

  private askSlicers<T>(ask: { slicer: string; [key: string]: unknown }): T | null {
    return this.askPivots<T>({ ask: 'slicers', ...ask })
  }

  /** A sheet's slicers and timelines, worked out once per change. None while the code that answers hasn't loaded. */
  slicersOf(sheet: number): SlicerView[] {
    const hit = this.slicers.get(sheet)
    if (hit && hit.revision === this.revision) return hit.views
    const views = this.askSlicers<SlicerView[]>({ slicer: 'list', sheet })
    if (views) setBounded(this.slicers, sheet, { revision: this.revision, views }, MAX_SLICERS_SHEETS)
    return views ?? []
  }

  /** Uses or changes one, or says why it can't. */
  changeSlicer(sheet: number, name: string, op: SliceOp, over = false) {
    return this.pivotDo<never>({ ask: 'slicers', slicer: 'change', sheet, name, op, over })
  }

  /** The fields of a table or a PivotTable that can have a slicer, and whether each can have a timeline. */
  sliceable(of: SliceOf) {
    const out = this.askSlicers<[name: string, dates: boolean][] | PivotRefusal>({ slicer: 'fields', of })
    return Array.isArray(out) ? out : []
  }

  /** Adds a slicer for each field, or a timeline. */
  addSlicers(sheet: number, of: SliceOf, fields: string[], timeline = false) {
    return this.pivotDo<{ names: string[] }>({ ask: 'slicers', slicer: 'add', sheet, of, fields, timeline })
  }

  /** Scrolls one to a row of its buttons or a period, which nobody else sees and isn't saved. */
  scrollSlicer(name: string, to: number) {
    this.relay(() => {
      this.askSlicers({ slicer: 'scroll', name, to })
      this.refresh()
    })
  }

  slicerStyles(timeline: boolean) {
    return this.askSlicers<SlicerStyle[]>({ slicer: 'styles', timeline }) ?? []
  }

  /** Clearing all of a PivotTable takes it away, as in Excel, with the cells around it cleared too. */
  private clearsPivots(cmd: Record<string, unknown>) {
    const sheet = cmd.sheet as number
    const range = cmd.range as { r0: number; c0: number; r1: number; c1: number }
    if (this.pivotIn(sheet, range) !== 2 || !this.module.hasOnDemand()) return false
    this.doc.command('{"cmd":"beginGroup"}')
    for (const [name, at] of this.pivotsOf(sheet)) {
      const r = rangeOf(at)
      if (r && r.r0 >= range.r0 && r.r1 <= range.r1 && r.c0 >= range.c0 && r.c1 <= range.c1) this.askPivots({ ask: 'change', sheet, name, op: { do: 'delete' } })
    }
    this.doc.command(JSON.stringify(cmd))
    this.doc.command('{"cmd":"endGroup"}')
    this.refresh()
    return true
  }

  /** What a sheet lets people do, if it's protected. */
  protectionOf(sheet = this.state.sheet): Protection | null {
    const hit = this.protectionCache.get(sheet)
    if (hit && hit.revision === this.gridRevision) return hit.protection
    const out = this.doc.protection(sheet)
    const protection = out ? (JSON.parse(out) as Protection) : null
    setBounded(this.protectionCache, sheet, { revision: this.gridRevision, protection }, MAX_PROTECTION_SHEETS)
    return protection
  }

  /** Whether a protected sheet keeps any cell of a range from changing. */
  isLocked(sheet: number, r: { r0: number; c0: number; r1: number; c1: number }) {
    return this.doc.lockedIn(sheet, Math.min(r.r0, r.r1), Math.min(r.c0, r.c1), Math.max(r.r0, r.r1), Math.max(r.c0, r.c1))
  }

  /** Why a protected sheet doesn't take a command, or null. Microsoft says what each part is for:
   * https://support.microsoft.com/en-us/office/protect-a-worksheet-3179efdb-1285-4d49-a9c3-f4ca36276de6 */
  private protectionRefuses(cmd: Record<string, unknown> & { cmd: string }): string | null {
    const c = cmd as { cmd: string; sheet: number; row: number; col: number; rows: boolean; at: number; n: number; from: number; to: number; range: typeof WHOLE; target: typeof WHOLE }
    const p = typeof c.sheet === 'number' ? this.protectionOf(c.sheet) : null
    if (!p) return null
    const locked = (r: typeof WHOLE) => (this.isLocked(c.sheet, r) ? PROTECTED : null)
    const needs = (part: SheetPart | null) => (part && p.allows.includes(part) ? null : PROTECTED)
    const lines = (rows: boolean, from: number, to: number) => locked(rows ? { ...WHOLE, r0: from, r1: to } : { ...WHOLE, c0: from, c1: to })
    switch (c.cmd) {
      case 'input':
      case 'setRuns':
        return locked({ r0: c.row, c0: c.col, r1: c.row, c1: c.col })
      case 'clear':
      case 'cut':
        return locked(c.range)
      case 'setLink':
        return needs('insertHyperlinks') ?? locked(c.range)
      case 'linkTip':
      case 'linkTyped':
        return needs('insertHyperlinks') ?? locked({ r0: c.row, c0: c.col, r1: c.row, c1: c.col })
      case 'hideLines':
        return needs(c.rows ? 'formatRows' : 'formatColumns')
      case 'shiftRows':
        return c.n > 0 ? needs('insertRows') : (needs('deleteRows') ?? lines(true, c.at, c.at - c.n - 1))
      case 'shiftCols':
        return c.n > 0 ? needs('insertColumns') : (needs('deleteColumns') ?? lines(false, c.at, c.at - c.n - 1))
      case 'deleteVisibleRows':
        return needs('deleteRows') ?? lines(true, c.from, c.to)
      default:
        return c.cmd in GUARDED ? needs(GUARDED[c.cmd]) : null
    }
  }

  /** The same for what's asked of the on-demand code. */
  private protectionStops(ask: { ask: string; [key: string]: unknown }): boolean {
    const allows = (sheet: number, ...parts: SheetPart[]) => {
      const p = this.protectionOf(sheet)
      return !p || parts.some((part) => p.allows.includes(part))
    }
    const sheet = ask.sheet as number
    if (ask.ask === 'refreshAll') return !this.sheets.every((_, i) => allows(i, 'pivotTables') || !this.pivotIn(i, WHOLE))
    if (ask.ask === 'create') return !!ask.to && !allows((ask.to as number[])[0], 'pivotTables')
    if (ask.ask === 'names') return false
    if (ask.ask === 'sparks' || ask.ask === 'tables') return !allows(sheet)
    if (ask.ask === 'shapes') return !allows(sheet, 'objects')
    if (ask.ask === 'slicers') return !allows(sheet, ...(['pick', 'range'].includes((ask.op as SliceOp | undefined)?.do ?? '') ? (['pivotTables', 'autoFilter'] as const) : (['objects'] as const)))
    return !allows(sheet, 'pivotTables')
  }

  /** The cells whose content merging a range would drop: each one's row and column, and what it holds in full. None when it wouldn't merge them. */
  mergeDrops(sheet: number, range: typeof WHOLE): [number, number, string][] {
    const cmd = { cmd: 'merge', sheet, range }
    if (this.readOnly || this.protectionRefuses(cmd) || this.pivotRefuses(cmd)) return []
    return JSON.parse(this.doc.mergeDrops(sheet, range.r0, range.c0, range.r1, range.c1)) as [number, number, string][]
  }

  /** Why a command can't be run where a PivotTable is, or null. */
  private pivotRefuses(cmd: Record<string, unknown> & { cmd: string }): string | null {
    const sheet = cmd.sheet as number
    type R = { r0: number; c0: number; r1: number; c1: number }
    const touches = (r: R) => this.doc.pivotIn(sheet, Math.min(r.r0, r.r1), Math.min(r.c0, r.c1), Math.max(r.r0, r.r1), Math.max(r.c0, r.c1))
    const splits = (rows: boolean, at: number, n: number) => this.doc.splitsPivot(sheet, rows, at, n)
    switch (cmd.cmd) {
      case 'input': {
        const { row, col } = cmd as unknown as { row: number; col: number }
        return touches({ r0: row, c0: col, r1: row, c1: col }) ? IN_PIVOT : null
      }
      case 'clear':
        return touches(cmd.range as R) ? IN_PIVOT : null
      case 'cut':
      case 'merge':
      case 'sort':
      case 'toggleFilter':
      case 'createTable':
        return cmd.range && touches(cmd.range as R) ? IN_PIVOT : null
      case 'autofill':
        return touches(cmd.target as R) ? IN_PIVOT : null
      case 'shiftRows':
        return splits(true, cmd.at as number, cmd.n as number) ? IN_PIVOT : null
      case 'shiftCols':
        return splits(false, cmd.at as number, cmd.n as number) ? IN_PIVOT : null
      case 'deleteVisibleRows':
        return splits(true, cmd.from as number, (cmd.from as number) - (cmd.to as number) - 1) ? IN_PIVOT : null
      default:
        return null
    }
  }

  /** A sheet's pictures, shapes and controls as display lists, back to front, for a PDF or a picture of
   * the sheet, where they're drawn (`Geometry.left`). Waits for the code that draws them, and fails if
   * it can't be had, or with `anyway` leaves the shapes out. */
  async paintPictures(sheet: number, anyway = false): Promise<{ view: PictureView; item: PaintItem }[]> {
    const drawn = this.picturesOf(sheet).some((p) => !p.media)
    if (drawn || (!this.module.hasOnDemand() && this.pivotIn(sheet, WHOLE))) {
      await loadOnDemand('sheets', this.module).catch((err: unknown) => {
        if (drawn && !anyway) throw new Error('Something in this workbook couldn’t be drawn. Check your connection and try again.', { cause: err })
      })
      // Its cells can have been drawn before the style of the PivotTables in it was here.
      if (!this.disposed) this.doc.drawAgain()
    }
    if (this.disposed) throw new Error('The document closed.')
    const views = this.picturesOf(sheet)
    const shapes = new Map<number, PaintItem[]>()
    if (views.some((p) => !p.media)) {
      const painted = JSON.parse(this.doc.paintShapes(sheet)) as { shapes: [number, PaintItem[]][]; styles: PaintStyle[] }
      this.styles.add(painted.styles)
      for (const [i, items] of painted.shapes) shapes.set(i, items)
    }
    const g = this.geometryOf(sheet)
    return views.map((view, i) => {
      const { y, w, h, media, crop } = view
      const x = g.left(view.x, w)
      return { view, item: media ? { t: 'image', media, x, y, w, h, crop } : { t: 'group', x, y, w, h, items: shapes.get(i) ?? [] } }
    })
  }

  protected beforeDispose() {
    stopWaiting('sheets', this.shapesReady)
    this.geometry.clear()
    this.chartCache.clear()
    this.pictureCache.clear()
    this.ruleCache.clear()
    this.protectionCache.clear()
    this.marks.clear()
    this.slicers.clear()
    this.comments = { sheet: -1, revision: -1, list: [] }
    this.shapesHit = null
    this.pivotHere = { key: '', view: null }
    this.deferredCopy = null
  }

  private takeStyles() {
    const fresh = this.doc.takeNewStyles()
    if (fresh) this.styles.add(JSON.parse(fresh))
  }

  /** Why typing `text` into a cell would be refused by its data validation, `{ deferred: true }` if validation needs the on-demand evaluator first, or null. */
  validate(sheet: number, row: number, col: number, text: string, inPlace = false, runs?: TextRun[]): Refusal | { deferred: true } | null {
    const parts = runs?.some((r) => Object.keys(r.look).length)
    return JSON.parse(this.doc.validate(sheet, row, col, text, inPlace, parts)) as Refusal | { deferred: true } | null
  }

  /** A range as clipboard data. `moveId` marks a cut, which one paste moves. */
  copy(sheet: number, r: { r0: number; c0: number; r1: number; c1: number }, moveId?: string): SheetClipboard {
    const [text, spreadsheet] = this.doc.copyCells(sheet, r.r0, r.c0, r.r1, r.c1, moveId) as [string, string | null]
    if (this.doc.hasDeferredEval()) {
      this.deferredCopy = { sheet, range: { ...r }, text, editRevision: this.editRevision }
      this.wantShapes()
    } else {
      this.deferredCopy = null
    }
    return { text, spreadsheet }
  }

  /** Pastes over a range, the selected cells unless it says. `values` leaves formulas and formats behind. */
  paste(data: SheetClipboard, values = false, { r0, c0, r1, c1 } = this.range, sheet = this.state.sheet) {
    if (this.readOnly) return
    const target = { r0, c0, r1, c1 }
    if (values && this.deferredCopy && data.text === this.deferredCopy.text && this.deferredCopy.editRevision === this.editRevision) {
      const src = this.deferredCopy
      if (this.doc.hasDeferredEval()) {
        const editRevision = this.editRevision
        void this.ensureEvaluated().then(
          () => {
            if (this.disposed || this.editRevision !== editRevision) return
            this.pasteNow(this.copy(src.sheet, src.range), true, target, sheet)
          },
          () => {},
        )
        return
      }
      this.pasteNow(this.copy(src.sheet, src.range), true, target, sheet)
      return
    }
    this.pasteNow(data, values, target, sheet)
  }

  private pasteNow(data: SheetClipboard, values: boolean, { r0, c0, r1, c1 }: { r0: number; c0: number; r1: number; c1: number }, sheet: number) {
    const guarded = !!this.protectionOf(sheet)
    if (guarded || this.pivotIn(sheet, WHOLE)) {
      // As many cells as were copied, or as the text has lines and tabs.
      const copied = rangeOf(/"source":"([A-Z0-9:]+)"/.exec(data.spreadsheet ?? '')?.[1] ?? '')
      const lines = data.text.replace(/\r?\n$/, '').split('\n')
      const size = copied ? { rows: copied.r1 - copied.r0 + 1, cols: copied.c1 - copied.c0 + 1 } : { rows: lines.length, cols: lines.reduce((n, l) => Math.max(n, l.split('\t').length), 1) }
      const over = { r0, c0, r1: Math.max(r1, r0 + size.rows - 1), c1: Math.max(c1, c0 + size.cols - 1) }
      if (guarded && this.isLocked(sheet, over)) return this.onRefused?.(PROTECTED)
      if (this.pivotIn(sheet, over)) return this.onRefused?.(IN_PIVOT)
    }
    const went = this.doc.pasteCells(sheet, r0, c0, r1, c1, data.text, data.spreadsheet ?? undefined, values)
    this.refresh()
    if (went) cutWent(went)
  }

  /** The count, sum and average of the selected cells. */
  selectionStats(): SelectionStats {
    const { r0, c0, r1, c1 } = this.range
    return JSON.parse(this.doc.stats(this.state.sheet, r0, c0, r1, c1)) as SelectionStats
  }

  /** The cells showing `query`, on every sheet in reading order: a sheet, row and column for each. */
  find(query: string): Uint32Array {
    return this.doc.findCells(query)
  }

  /** Where Ctrl (⌘ on a Mac) and an arrow key go from a cell: the edge of the data that way. */
  edge(sheet: number, row: number, col: number, down: number, right: number): [number, number] {
    const [r, c] = this.doc.edge(sheet, row, col, down, right)
    return [r, c]
  }

  /** What the filter menu shows for a header cell. */
  filterColumn(sheet: number, row: number, col: number): FilterColumn | null {
    return JSON.parse(this.doc.filterColumn(sheet, row, col)) as FilterColumn | null
  }

  /** What sorting the selection would sort, or why it can't. */
  sortPlan(): SortPlan | { error: string } {
    const { r0, c0, r1, c1 } = this.range
    return JSON.parse(this.doc.sortPlan(this.state.sheet, r0, c0, r1, c1)) as SortPlan | { error: string }
  }

  /** A sheet's conditional formatting rules, highest priority first, read once per change. */
  rulesOf(sheet: number): RuleView[] {
    const hit = this.ruleCache.get(sheet)
    if (hit && hit.revision === this.revision) return hit.rules
    const rules = JSON.parse(this.doc.conditionalRules(sheet)) as RuleView[]
    if (!this.module.hasOnDemand() && this.module.onDemandWanted()) {
      this.wantShapes()
      return rules
    }
    setBounded(this.ruleCache, sheet, { revision: this.revision, rules }, MAX_RULE_SHEETS)
    return rules
  }

  /** Links the selected cells to `address`, or takes their links off (null). Says why it can't. */
  setLink(address: string | null, sheet = this.state.sheet, range = this.range): string | null {
    return this.run<{ error?: string } | null>({ cmd: 'setLink', sheet, range, address })?.error ?? null
  }

  /** Puts what a person typed in a cell. An address becomes a link, which undo takes off first. */
  type(sheet: number, row: number, col: number, text: string, inPlace?: boolean, runs?: TextRun[]) {
    // Its link goes too.
    if (!text) return this.run<void>({ cmd: 'clear', sheet, range: { r0: row, c0: col, r1: row, c1: col } })
    this.run(runs ? { cmd: 'setRuns', sheet, row, col, runs } : { cmd: 'input', sheet, row, col, text, inPlace })
    if (!text.startsWith('=') && /@|^\s*(https?:|mailto:|www\.)/i.test(text)) {
      if (this.module.hasOnDemand()) {
        this.run({ cmd: 'linkTyped', sheet, row, col })
      } else {
        void this.loadCommands()
          .then(() => {
            if (!this.disposed) this.run({ cmd: 'linkTyped', sheet, row, col })
          })
          .catch(() => {})
      }
    }
  }

  /** How a cell's text looks, and its parts if they look different. */
  cellText(sheet: number, row: number, col: number): { base: TextLook; text?: string; runs?: TextRun[] } {
    return JSON.parse(this.doc.cellText(sheet, row, col)) as { base: TextLook; text?: string; runs?: TextRun[] }
  }

  /** Changes how a part of a cell's text looks, everywhere it's in it, or says why it can't. */
  formatPart(sheet: number, r: { r0: number; c0: number; r1: number; c1: number }, part: string, patch: Record<string, unknown>): string | null {
    const change = letterPatch(patch)
    if (!change) return 'Part of a cell’s text can only have what letters have, such as bold or a color.'
    if (r.r0 !== r.r1 || r.c0 !== r.c1) return 'Give one cell to format part of its text.'
    const { base, text, runs } = this.cellText(sheet, r.r0, r.c0)
    if (this.state.csv || text === undefined) return 'Only text can have parts that look different, not a number or a formula.'
    let now = runs ?? [{ text, look: {} }]
    let at = part ? text.indexOf(part) : -1
    if (at < 0) return `The cell doesn’t have “${part}”. It says “${text}”.`
    for (; at >= 0; at = text.indexOf(part, at + part.length)) now = relook(now, at, at + part.length, base, change)
    this.run({ cmd: 'setRuns', sheet, row: r.r0, col: r.c0, runs: now })
    return null
  }

  linkAt(sheet: number, row: number, col: number): CellLink | null {
    return (JSON.parse(this.doc.cell(sheet, row, col)) as CellInfo).link ?? null
  }

  /** The last sheet asked for, as the engine only says what's new. */
  private comments: { sheet: number; revision: number; list: CellComment[] } = { sheet: -1, revision: -1, list: [] }

  /** A sheet's comments and notes, by row and column. */
  commentsOf(sheet: number): CellComment[] {
    const last = this.comments
    if (last.sheet === sheet && last.revision === this.revision) return last.list
    const fresh = this.doc.newComments(sheet)
    const list = fresh === undefined && last.sheet === sheet ? last.list : (JSON.parse(fresh ?? '[]') as CellComment[])
    if (!this.module.hasOnDemand() && this.module.onDemandWanted()) {
      this.wantShapes()
      return list
    }
    this.comments = { sheet, revision: this.revision, list }
    return list
  }

  /** Changes a comment, or says why it can't. */
  comment(sheet: number, op: CellCommentOp): string | null {
    // Excel's ids and times.
    const made = op.do === 'add' || op.do === 'reply' || op.do === 'convert' ? { id: `{${crypto.randomUUID().toUpperCase()}}`, date: new Date().toISOString().replace(/\dZ$/, '') } : {}
    return this.run<{ error?: string } | null>({ cmd: 'comment', sheet, op: { ...op, ...made } })?.error ?? null
  }

  /** A sheet's charts, worked out only when their own version changes. */
  chartsOf(sheet: number): ChartView[] {
    const rev = this.doc.chartsRevision(sheet)
    if (rev === 0) return EMPTY_CHARTS
    const hit = this.chartCache.get(sheet)
    if (hit && hit.revision === rev) return hit.charts
    const charts = JSON.parse(this.doc.charts(sheet)) as ChartView[]
    if (!this.module.hasOnDemand() && this.module.onDemandWanted()) {
      this.wantShapes()
      return charts
    }
    setBounded(this.chartCache, sheet, { revision: this.doc.chartsRevision(sheet), charts }, MAX_CHART_SHEETS)
    return charts
  }

  /** What links find each of a sheet's charts by, in the order of `chartsOf`. */
  knownCharts(sheet: number): KnownChart[] {
    return JSON.parse(this.doc.knownCharts(sheet)) as KnownChart[]
  }

  /** Evaluated display text and basic styling for `rangeA1` on `sheet`, for linked tables. */
  rangeSnapshot(sheet: number, rangeA1: string): RangeSnapshot | null {
    return JSON.parse(this.doc.rangeSnapshot(sheet, rangeA1)) as RangeSnapshot | null
  }

  /** The grid nodes in paint order, in grid pixels. */
  paint(sheet: number, r0: number, r1: number, c0: number, c1: number) {
    const nodes = this.doc.paintGrid(sheet, r0, r1, c0, c1, this.styles.prefix)
    this.takeStyles()
    return JSON.parse(nodes) as GridNode[]
  }

  /** The selection as a range (rows and columns from the top left). */
  get range() {
    const { anchor, focus } = this.state
    return { r0: Math.min(anchor[0], focus[0]), c0: Math.min(anchor[1], focus[1]), r1: Math.max(anchor[0], focus[0]), c1: Math.max(anchor[1], focus[1]) }
  }

  /** Where the selection is, for the others while shared (collab/session.ts): the sheet by
   * name, which stays put when sheets move, and the selection's ends as [row, column]. */
  presence(): string {
    const { sheet, anchor, focus } = this.state
    return JSON.stringify({ sheet: this.sheets[sheet]?.name ?? null, a: anchor, f: focus })
  }
}

/** `A1:B5` as rows and columns from 0. */
function rangeOf(a1: string) {
  const m = /^([A-Z]+)(\d+)(?::([A-Z]+)(\d+))?$/.exec(a1)
  if (!m) return null
  const col = (s: string) => [...s].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0) - 1
  return { r0: Number(m[2]) - 1, c0: col(m[1]), r1: Number(m[4] ?? m[2]) - 1, c1: col(m[3] ?? m[1]) }
}

export { columnName } from '../../lib/columnName'
