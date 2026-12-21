// A workbook (or CSV file) open in the engine: its sheets, each sheet's grid geometry, the
// selection, and drawing blocks of cells.

import { host, preloadFonts } from '../host'
import { OfficeEngineBase, openHeldEngine } from '../base'
import { expectKind, loadEngine, timer } from '../load'
import { BASE_FONTS } from '../preload'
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
  widths: [number, number][]
  heights: [number, number][]
  frozen: [number, number]
}

/** A sheet's column and row positions in pixels, from its grid. */
export class Geometry {
  readonly colX: Float64Array
  readonly rowY: Float64Array
  constructor(readonly info: GridInfo) {
    const w = new Map(info.widths)
    const h = new Map(info.heights)
    this.colX = new Float64Array(info.cols + 1)
    for (let c = 0, x = 0; c <= info.cols; c++) {
      this.colX[c] = x
      x += w.get(c) ?? info.defaultWidth
    }
    this.rowY = new Float64Array(info.rows + 1)
    for (let r = 0, y = 0; r <= info.rows; r++) {
      this.rowY[r] = y
      y += h.get(r) ?? info.defaultHeight
    }
  }
  get width() {
    return this.colX[this.info.cols]
  }
  get height() {
    return this.rowY[this.info.rows]
  }
  x(c: number) {
    return this.colX[Math.min(c, this.info.cols)]
  }
  y(r: number) {
    return this.rowY[Math.min(r, this.info.rows)]
  }
  /** The column at an x, by binary search. */
  colAt(x: number) {
    return search(this.colX, x)
  }
  rowAt(y: number) {
    return search(this.rowY, y)
  }
}

function search(a: Float64Array, v: number) {
  let lo = 0
  let hi = a.length - 2
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1
    if (a[mid] <= v) lo = mid
    else hi = mid - 1
  }
  return Math.max(0, lo)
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
  color: string | null
  fill: string | null
  align: string | null
  valign: string | null
  wrap: boolean
  merged: boolean
  /** The cell's data validation: the list it offers and its input message. */
  validation?: { list: string[] | null; promptTitle: string | null; prompt: string | null }
  /** The same rule as the inspector edits it. */
  validationRule?: ValidationSpec
  /** The table the cell is in. */
  table?: { name: string; range: string }
  /** Its formula wasn't worked out again: it shows the result stored in the file. */
  kept?: boolean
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
}

/** A rule on a sheet: `id` finds it again; `editable` is false for kinds Writan can only delete. */
export interface RuleView extends RuleSpec {
  id: string
  editable: boolean
}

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

/** A picture on a sheet: its box in grid pixels and the part its image is in. */
export interface PictureView {
  x: number
  y: number
  w: number
  h: number
  media: string
  crop?: [number, number, number, number]
  name?: string
}

export type ChartKind = 'column' | 'bar' | 'line' | 'area' | 'pie' | 'doughnut' | 'scatter' | 'other'
export type ChartGrouping = 'standard' | 'stacked' | 'percentStacked'
export type LegendPosition = 'right' | 'bottom' | 'top' | 'left'

/** A chart as drawn: what it plots, worked out from the cells, and its box in grid pixels. */
export interface ChartView {
  kind: ChartKind
  grouping: ChartGrouping
  title: string | null
  /** The category axis's title (a scatter chart's x axis). */
  catTitle: string | null
  /** The value axis's title (a scatter chart's y axis). */
  valTitle: string | null
  legend: LegendPosition | null
  x: number
  y: number
  w: number
  h: number
  categories: string[]
  series: { name: string; color: string | null; values: (number | null)[]; x: (number | null)[] | null }[]
  palette: string[]
  range: string | null
}

export interface SheetState {
  sheet: number
  anchor: [number, number]
  focus: [number, number]
  canUndo: boolean
  canRedo: boolean
  dirty: boolean
  csv: boolean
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
  range: string
  rows: RangeCellSnapshot[][]
}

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

export class SheetsEngine extends OfficeEngineBase<SheetsDoc> {
  sheets: { name: string; hidden: boolean }[] = []
  state: SheetState = { sheet: 0, anchor: [0, 0], focus: [0, 0], canUndo: false, canRedo: false, dirty: false, csv: false, circular: [] }
  cell: CellInfo | null = null
  /** Only selecting cells and sheets works: every command that would change the workbook is ignored. */
  readOnly = false
  revision = 0
  gridRevision = 0
  mediaVersion = 0
  private geometry = new Map<number, { revision: number; g: Geometry }>()
  private chartCache = new Map<number, { revision: number; charts: ChartView[] }>()
  private pictureCache = new Map<number, { revision: number; pictures: PictureView[] }>()
  private ruleCache = new Map<number, { revision: number; rules: RuleView[] }>()

  private constructor(doc: SheetsDoc, release: () => void) {
    super(doc, release, 'x', {
      defaultMediaType: '',
      onLateMedia: () => {
        this.mediaVersion++
      },
      onFonts: () => this.refresh(),
    })
  }

  static open(bytes: Uint8Array | null, name: string): Promise<SheetsEngine> {
    return openHeldEngine<SheetsEngine>('sheets', async (release, track, trackDoc) => {
      const t = timer()
      if (!/\.(csv|tsv)$/i.test(name) || bytes?.length) expectKind(bytes, 'sheets')
      const [engine] = await Promise.all([loadEngine('sheets'), preloadFonts(BASE_FONTS)])
      t('engine+fonts')
      const doc = trackDoc(new engine.SheetsDoc(bytes ?? new Uint8Array(), name, host, serialNow(), localDateOrder()))
      t('read')
      const e = track(new SheetsEngine(doc, release))
      e.refresh()
      t('state')
      if (e.sheets[e.state.sheet]?.hidden) {
        const visible = e.sheets.findIndex((s) => !s.hidden)
        if (visible >= 0) e.run({ cmd: 'select', sheet: visible, anchor: [0, 0], focus: [0, 0] })
      }
      return e
    })
  }

  run<T = unknown>(cmd: Record<string, unknown> & { cmd: string }): T {
    // A version in the history can be looked around, not changed.
    if (this.readOnly && cmd.cmd !== 'select') return null as T
    const isU32 = (v: unknown): v is number => typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 0xffff_ffff
    if (cmd.cmd === 'input' && isU32(cmd.sheet) && isU32(cmd.row) && isU32(cmd.col) && typeof cmd.text === 'string' && !/[\uD800-\uDFFF]/.test(cmd.text)) {
      this.doc.inputCell(cmd.sheet, cmd.row, cmd.col, cmd.text)
      this.refresh()
      return null as T
    }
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
    const out = JSON.parse(this.doc.command(JSON.stringify(cmd))) as T
    this.refresh()
    return out
  }

  refresh() {
    if (this.disposed) return
    const nextRevision = this.doc.revision()
    if (!this.sheets.length || nextRevision !== this.revision) {
      this.sheets = JSON.parse(this.doc.sheets())
    }
    this.state = JSON.parse(this.doc.state())
    this.revision = nextRevision
    this.gridRevision = this.doc.gridRevision()
    const [r, c] = this.state.focus
    this.cell = JSON.parse(this.doc.cell(this.state.sheet, r, c))
    this.notify(true)
  }

  geometryOf(sheet: number): Geometry {
    const hit = this.geometry.get(sheet)
    if (hit && hit.revision === this.gridRevision) return hit.g
    const g = new Geometry(JSON.parse(this.doc.grid(sheet)))
    this.geometry.set(sheet, { revision: this.gridRevision, g })
    return g
  }

  /** A sheet's pictures, placed once per change. */
  picturesOf(sheet: number): PictureView[] {
    const hit = this.pictureCache.get(sheet)
    if (hit && hit.revision === this.revision) return hit.pictures
    const pictures = JSON.parse(this.doc.pictures(sheet)) as PictureView[]
    this.pictureCache.set(sheet, { revision: this.revision, pictures })
    return pictures
  }

  /** Why typing `text` into a cell would be refused by its data validation, or null. */
  validate(sheet: number, row: number, col: number, text: string): Refusal | null {
    return JSON.parse(this.doc.validate(sheet, row, col, text)) as Refusal | null
  }

  /** A sheet's conditional formatting rules, highest priority first, read once per change. */
  rulesOf(sheet: number): RuleView[] {
    const hit = this.ruleCache.get(sheet)
    if (hit && hit.revision === this.revision) return hit.rules
    const rules = JSON.parse(this.doc.conditionalRules(sheet)) as RuleView[]
    this.ruleCache.set(sheet, { revision: this.revision, rules })
    return rules
  }

  /** A sheet's charts, worked out once per change. */
  chartsOf(sheet: number): ChartView[] {
    const hit = this.chartCache.get(sheet)
    if (hit && hit.revision === this.revision) return hit.charts
    const charts = JSON.parse(this.doc.charts(sheet)) as ChartView[]
    this.chartCache.set(sheet, { revision: this.revision, charts })
    return charts
  }

  /** Evaluated display text and basic styling for `rangeA1` on `sheet`, for linked tables. */
  rangeSnapshot(sheet: number, rangeA1: string): RangeSnapshot | null {
    return JSON.parse(this.doc.rangeSnapshot(sheet, rangeA1)) as RangeSnapshot | null
  }

  /** The grid nodes in paint order, in grid pixels. */
  paint(sheet: number, r0: number, r1: number, c0: number, c1: number) {
    const nodes = this.doc.paintGrid(sheet, r0, r1, c0, c1, this.styles.prefix)
    const newStyles = this.doc.takeNewStyles()
    if (newStyles) this.styles.add(JSON.parse(newStyles))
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

/** A column's letters: 0 is A, 26 is AA. */
export function columnName(c: number) {
  let s = ''
  for (let n = c + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s
  return s
}
