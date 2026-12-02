// A workbook (or CSV file) open in the engine: its sheets, each sheet's grid geometry, the
// selection, and drawing blocks of cells.

import { host, onFontsChanged, preloadFonts } from '../host'
import { expectKind, holdEngine, loadEngine, timer } from '../load'
import type { PaintItem, PaintStyle } from '../paint'
import { itemsHtml, MediaCache, StyleSheet } from '../paint'
import { BASE_FONTS } from '../preload'
import type { SheetsDoc } from '../wasm/office_wasm'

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

let sheets = 0

/** Today, as a spreadsheet serial number (days since 30 December 1899, time as a fraction). */
function serialNow() {
  const d = new Date()
  return (d.getTime() - d.getTimezoneOffset() * 60_000) / 86_400_000 + 25569
}

export class SheetsEngine {
  /** Set while the document is shared (collab/session.ts): hears about every change, to send it. */
  collab: { changed(): void } | null = null
  readonly doc: SheetsDoc
  readonly styles: StyleSheet
  readonly media: MediaCache
  sheets: { name: string; hidden: boolean }[] = []
  state: SheetState = { sheet: 0, anchor: [0, 0], focus: [0, 0], canUndo: false, canRedo: false, dirty: false, csv: false, circular: [] }
  cell: CellInfo | null = null
  /** Only selecting cells and sheets works: every command that would change the workbook is ignored. */
  readOnly = false
  revision = 0
  gridRevision = 0
  tick = 0
  private geometry = new Map<number, { revision: number; g: Geometry }>()
  private chartCache = new Map<number, { revision: number; charts: ChartView[] }>()
  private pictureCache = new Map<number, { revision: number; pictures: PictureView[] }>()
  private listeners = new Set<() => void>()
  private stopFonts: () => void
  private disposed = false

  private release: () => void

  private constructor(doc: SheetsDoc, release: () => void) {
    this.doc = doc
    this.release = release
    this.styles = new StyleSheet(`x${++sheets}s`)
    this.media = new MediaCache(
      (id) => {
        const bytes = this.doc.media(id)
        return bytes ? { bytes, type: this.doc.mediaType(id) ?? '' } : null
      },
      // A converted picture arrived: draw the grid again.
      () => {
        if (this.disposed) return
        this.tick++
        for (const f of this.listeners) f()
      },
    )
    this.stopFonts = onFontsChanged(() => {
      if (this.disposed) return
      this.styles.remeasure()
      this.doc.fontsChanged()
      this.refresh()
    })
  }

  static async open(bytes: Uint8Array | null, name: string): Promise<SheetsEngine> {
    const release = holdEngine()
    let e: SheetsEngine | undefined
    try {
      const t = timer()
      const engine = await loadEngine()
      t('engine')
      if (!/\.(csv|tsv)$/i.test(name) || bytes?.length) expectKind(bytes, 'sheets')
      await preloadFonts(BASE_FONTS)
      t('fonts')
      const doc = new engine.SheetsDoc(bytes ?? new Uint8Array(), name, host, serialNow())
      t('read')
      e = new SheetsEngine(doc, release)
      e.refresh()
      t('state')
      if (e.sheets[e.state.sheet]?.hidden) {
        const visible = e.sheets.findIndex((s) => !s.hidden)
        if (visible >= 0) e.run({ cmd: 'select', sheet: visible, anchor: [0, 0], focus: [0, 0] })
      }
      return e
    } catch (err) {
      // A wrapper that failed its first layout still listens for fonts; dispose releases it.
      try {
        e?.dispose()
      } finally {
        release()
      }
      throw err
    }
  }

  subscribe = (f: () => void) => {
    this.listeners.add(f)
    return () => {
      this.listeners.delete(f)
    }
  }

  getTick = () => this.tick

  run<T = unknown>(cmd: Record<string, unknown> & { cmd: string }): T {
    // A version in the history can be looked around, not changed.
    if (this.readOnly && cmd.cmd !== 'select') return null as T
    // A phone's new chart is as wide as the screen and 0.6 as tall (the engine's shape): narrower,
    // when that would be taller than the grid shows, as in landscape.
    if (cmd.cmd === 'addChart' && typeof cmd.width === 'number' && this.chartRoom) cmd = { ...cmd, width: Math.min(cmd.width, this.chartRoom / 0.6) }
    const out = JSON.parse(this.doc.command(JSON.stringify(cmd))) as T
    this.refresh()
    return out
  }

  refresh() {
    if (this.disposed) return
    this.sheets = JSON.parse(this.doc.sheets())
    this.state = JSON.parse(this.doc.state())
    this.revision = this.doc.revision()
    this.gridRevision = this.doc.gridRevision()
    const [r, c] = this.state.focus
    this.cell = JSON.parse(this.doc.cell(this.state.sheet, r, c))
    this.tick++
    for (const f of this.listeners) f()
    this.collab?.changed()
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

  /**
   * A block of cells drawn as HTML, in grid pixels. `inset` (a phone or tablet) keeps every
   * cell's text a fixed 4 pixels in from its gridlines, by the width the screen draws it at.
   */
  paint(sheet: number, r0: number, r1: number, c0: number, c1: number, inset = false) {
    const p = JSON.parse(this.doc.paint(sheet, r0, r1, c0, c1)) as { items: PaintItem[]; styles: PaintStyle[] }
    this.styles.add(p.styles)
    if (inset) insetCells(p.items, this.styles)
    return itemsHtml(p.items, this.styles, this.media.url)
  }

  /**
   * The phone's room for a new chart under the cells, in the sheet's pixels: the grid's height
   * in view, less its letters, the home indicator and the handles' reach (Grid.tsx sets it).
   * A new chart is made no taller, so it shows whole with its legend and handles.
   */
  chartRoom: number | null = null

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

  save(): Uint8Array {
    return this.doc.save()
  }

  dispose() {
    this.disposed = true
    this.stopFonts()
    this.styles.dispose()
    this.media.dispose()
    this.listeners.clear()
    try {
      this.doc.free()
    } finally {
      this.release()
    }
  }
}

/** The gap a phone keeps between a cell's text and its gridlines, in the sheet's pixels. */
const CELL_INSET = 4
/** Where the engine puts text in a cell: 3 pixels in from the side it's aligned to. */
const ENGINE_INSET = 3
let measureCtx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null = null

/**
 * Moves each cell's text to sit 4 pixels in from its gridlines, by the width the screen will draw
 * it at. The engine places it 3 pixels in by a width measured at one size and scaled, and a
 * screen that rounds each letter's advance (Linux's) draws small text a few pixels wider: a
 * right-aligned number then ran into its gridline, under the selected cell's outline.
 * Only a cell's own text, one piece per line, moves: rich text in several runs keeps its places.
 */
function insetCells(items: PaintItem[], styles: StyleSheet) {
  if (!measureCtx) {
    const canvas = typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(1, 1) : document.createElement('canvas')
    measureCtx = canvas.getContext('2d') as CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null
    if (!measureCtx) return
  }
  const ctx = measureCtx
  for (const g of items) {
    if (g.t !== 'group' || !g.clip) continue
    const texts = g.items.filter((it): it is Extract<PaintItem, { t: 'text' }> => it.t === 'text')
    if (!texts.length || texts.some((t) => t.ws) || new Set(texts.map((t) => t.y)).size !== texts.length) continue
    for (const t of texts) {
      const font = styles.style(t.s)?.style.font
      if (!font) continue
      ctx.font = font
      const drawn = ctx.measureText(t.text).width
      const before = t.x
      const after = g.w - t.x - t.w
      if (Math.abs(after - ENGINE_INSET) < 0.05 && before > ENGINE_INSET + 0.05) t.x = Math.max(CELL_INSET, g.w - CELL_INSET - drawn)
      else if (Math.abs(before - after) < 0.05) t.x = (g.w - drawn) / 2
      else if (before >= ENGINE_INSET - 0.05) t.x = before + CELL_INSET - ENGINE_INSET
    }
  }
}

/** A column's letters: 0 is A, 26 is AA. */
export function columnName(c: number) {
  let s = ''
  for (let n = c + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s
  return s
}
