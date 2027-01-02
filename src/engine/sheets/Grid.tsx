// The spreadsheet grid: cells drawn by the engine a block at a time as the view scrolls, column
// letters and row numbers that stay in view, the selection, and typing into cells.

import { createElement, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { PeerBox, together } from '../../collab/cursors'
import { usePlaces } from '../../collab/state'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../../lib/editorFocus'
import { useFieldSpelling } from '../../lib/fieldSpelling'
import { isMac } from '../../lib/platform'
import { isPainting, paintSelection, usePainting } from '../painter'
import { useEngineSelector } from '../selector'
import { plainColor } from '../../lib/themeColors'
import { darkHtml, pageColor, useDarkPage } from '../pageColors'
import { preloadable } from '../../lib/preloadable'
import { usePictureDrops } from '../../lib/pictureDrops'
import type { PivotMark } from './pivot'
import { SLIDES_CLIPBOARD } from '../shapeClipboard'
import { lookCss, type TextLook, type TextRun } from './runs'
import type { ShapeWriting } from './ShapeText'
import { useShapeDrags, type ShapeDrags } from './shapeDrags'
import type { ShapePlace } from './shapes'
import type { SlicerActions } from './Slicers'
import type { ChartView, Geometry, GridCell, GridNode, HeldTotal, PictureView, SheetsEngine } from './engine'
import { columnName, HEAD_H, HEAD_W } from './engine'
import { Outline, outlineRoom } from './Outline'
import { EXCEL_LINK_CLIPBOARD, selectionToA1 } from '../../links/excelLinks'
import { copiedWith, rememberCopy, rememberCut, type SheetClipboard } from './clipboard'
import type { NoteDrag } from './SheetNotes'
import './grid.css'

const ChartSvgChunk = preloadable(() => import('./Chart').then((m) => ({ default: m.ChartSvg })))
const LazyChartSvg = memo(ChartSvgChunk)
const LazyShapeFrames = preloadable(() => import('./ShapeFrames').then((m) => ({ default: m.ShapeFrames })))
const LazyShapeText = preloadable(() => import('./ShapeText').then((m) => ({ default: m.ShapeText })))
const LazySlicerBox = preloadable(() => import('./Slicers').then((m) => ({ default: m.SlicerBox })))
const LazySheetNotes = preloadable(() => import('./SheetNotes').then((m) => ({ default: m.SheetNotes })))
const LazyRichText = preloadable(() => import('./RichText').then((m) => ({ default: m.RichText })))

export const preloadChartSvg = () => void ChartSvgChunk.preload()
export const preloadRichText = () => void LazyRichText.preload()

// A short vertical buffer limits layout work on jumps. Small scrolls can
// reuse overlapping rows. Keep the horizontal margin for spilling text.
const MARGIN_ROWS = 8
const MARGIN_COLS = 6
export const SHEETS_CLIPBOARD = 'application/x-writan-sheets'

interface Props {
  engine: SheetsEngine
  zoom: number
  active: boolean
  /** Editing a cell: what's typed so far, or null. Shared with the formula bar. */
  editing: string | null
  onEdit: (text: string | null) => void
  onCommit: (text: string, move: 'down' | 'right' | 'up' | 'left' | 'none') => void
  onContextMenu?: (x: number, y: number) => void
  /** Whether the cell being edited is on this sheet (a formula can point at another sheet's cells). */
  editingHere?: boolean
  /** The formula editor: whether a click on a cell now puts its reference into the formula. */
  canPoint?: () => boolean
  /**
   * Puts a reference into the formula: `replace` the one last put in, `extend` it from its first
   * cell (Shift-click), or `add` another after a comma (⌘-click). Returns the range's first cell.
   */
  onPoint?: (from: [number, number], to: [number, number], how?: 'replace' | 'extend' | 'add') => [number, number] | undefined
  /** The ranges the formula being typed refers to, drawn in their colors. */
  refBoxes?: { r0: number; c0: number; r1: number; c1: number; color: string }[]
  /** Hooks for the box typed into on the cell (suggestions, the caret). */
  editorHooks?: EditorHooks
  /** The text of the cell being edited, once its parts look different. */
  parts?: CellParts | null
  /** A ⌘-click (Ctrl on Windows) on a cell that isn't being pointed at for a formula. True when it opened something. */
  onOpenCell?: (row: number, col: number) => boolean
  /** The cell under the pointer (`null` when it's on none, or pressed), and where cells are in the window. */
  /** The rows and columns its pages end before of themselves. */
  ends?: { rows: number[]; cols: number[] } | null
  onHoverCell?: (cell: [number, number] | null, box?: (r0: number, c0: number, r1: number, c1: number) => { left: number; top: number; bottom: number }) => void
  /** Opens the filter menu for a header cell, under its button. Without it no buttons show. */
  onFilter?: (row: number, col: number, button: DOMRect) => void
  /** Opens the menu of a PivotTable's fields, under its button. Without it no buttons show. */
  onPivotMenu?: (mark: PivotMark, button: DOMRect) => void
  /** Folds an item of a PivotTable, or shows what's in it again. */
  onPivotFold?: (mark: PivotMark) => void
  /** A double-click on a cell of a PivotTable. True when it did something, so that the cell isn't edited. */
  onOpenPivot?: (row: number, col: number) => boolean
  /** The slicer or timeline that's selected, and what using one does. */
  selectedSlicer?: string | null
  slicerActions?: SlicerActions
  charts?: ChartView[]
  selectedChart?: number | null
  onSelectChart?: (index: number | null) => void
  onChartMenu?: (index: number, x: number, y: number) => void
  /** The selected pictures and shapes, by their numbers. Without `onSelectShapes` they can't be picked. */
  selectedShapes?: readonly number[]
  onSelectShapes?: (ids: number[]) => void
  onShapeMenu?: (x: number, y: number, ids: readonly number[]) => void
  onDeleteShapes?: () => void
  /** Changes how the selected shapes' text looks when a key press is for that, and says whether it was. */
  onStyleShapes?: (e: KeyboardEvent) => boolean
  /** The text box or shape being written in, and asking to write in one. */
  writing?: ShapeWriting | null
  onWrite?: (writing: ShapeWriting | null) => void
  onPasteShapes?: (shapes: string) => void
  /** Puts in pictures dropped at a point, in unzoomed grid pixels. Without it they open instead. */
  onDropPictures?: (files: Promise<File[]>, x: number, y: number) => void
  workbookSource?: { tabId: string; name: string; path: string | null }
}

/** Text being edited whose parts look different, and how those that say nothing look. `at` is what to select in it. */
export interface CellParts {
  runs: TextRun[]
  base: TextLook
  at: [number, number] | null
}

export interface EditorHooks {
  onFocus: (el: HTMLTextAreaElement | HTMLInputElement) => void
  onCaret: (el: HTMLTextAreaElement | HTMLInputElement) => void
  /** Keys the suggestions want first; true when handled. */
  onKeyDown: (e: React.KeyboardEvent) => boolean
  onParts?: (runs: TextRun[], at: [number, number]) => void
  /** What's selected in text whose parts look different. */
  onLetters?: (at: [number, number]) => void
  /** Bold, italic or underline from the keyboard, for what's selected. */
  onLook?: (key: 'bold' | 'italic' | 'underline') => void
  /** Undoes a change to it, or redoes one. */
  onHistory?: (back: boolean) => void
}

type Box = { x: number; y: number; w: number; h: number }
type CellRange = { r0: number; c0: number; r1: number; c1: number }

/** The part of the sheet that shows, never more than the window. Until the grid's styles apply the
 * scroller is as tall as the whole sheet, and drawing every row of a large one freezes the app.
 * WebKit holds loaded styles back while others load, such as those of an editor warming up. */
const viewSize = (el: HTMLElement) => ({ w: Math.min(el.clientWidth, window.innerWidth), h: Math.min(el.clientHeight, window.innerHeight) })

/** How far a sheet is scrolled from column A, which a right-to-left one counts down from 0. */
const scrolled = (el: HTMLElement) => Math.abs(el.scrollLeft)

/** A part of the grid: the cells that scroll, or the ones frozen above, left or both. */
type Part = '' | 'top' | 'left' | 'topleft'

type PaintedBlock = CellRange & { key: string; nodes: Map<string, Element> }

// Match cells by their clip origin so inserting a cell or scrolling a row
// doesn't rewrite its neighbours. Decorations match by their exact markup.
function patchGrid(el: HTMLElement, engine: SheetsEngine, paint: GridNode[], previous: PaintedBlock | null, dark: ReturnType<typeof useDarkPage>) {
  const old = previous?.nodes
  const wanted = new Set<string>()
  let overlaps = false
  const keys = paint.map((item, i) => {
    const key = typeof item === 'string' ? `html:${dark?.key ?? ''}:${item}` : `cell:${item[0]},${item[1]}`
    // Shared borders and hidden rows can produce coincident items.
    const id = wanted.has(key) ? `${key}:${i}` : key
    if (!overlaps && typeof item !== 'string' && old?.has(id)) overlaps = true
    wanted.add(id)
    return id
  })

  // Recycle outgoing clip boxes only within this update. The grid retains
  // exactly the nodes mounted in its current padded viewport.
  const spare: Element[] = []
  old?.forEach((node, key) => {
    if (wanted.has(key)) return
    const cell = key.startsWith('cell:')
    if (cell) spare.push(node)
    // On a jump with no overlap, patch the old cells in place in paint order.
    // Otherwise clear the gaps so the overlapping cells stay attached.
    if (overlaps || !cell) node.remove()
  })

  const nodes = new Map<string, Element>()
  let reused = 0
  let cursor = el.firstElementChild
  for (let i = 0; i < paint.length; i++) {
    const item = paint[i]
    const key = keys[i]
    let node = old?.get(key)
    if (typeof item !== 'string') {
      node = patchCell(engine, item, node ?? spare[reused++])
    } else if (!node) {
      // Only the engine's escaped markup passes through the HTML parser.
      const html = darkHtml(item, dark)
      if (cursor) cursor.insertAdjacentHTML('beforebegin', html)
      else el.insertAdjacentHTML('beforeend', html)
      nodes.set(key, cursor ? cursor.previousElementSibling! : el.lastElementChild!)
      continue
    }
    nodes.set(key, node)
    if (node === cursor) cursor = cursor.nextElementSibling
    else el.insertBefore(node, cursor)
  }
  if (!overlaps) for (let i = reused; i < spare.length; i++) spare[i].remove()
  return nodes
}

function patchCell(engine: SheetsEngine, cell: GridCell, node?: Element) {
  const [x, y, w, h, left, baseline, style, text] = cell
  if (!node) {
    node = document.createElement('div')
    node.className = 'gr clip'
    node.append(document.createElement('span'))
  }
  const span = node.firstElementChild!
  const box = `left:${x}px;top:${y}px;width:${w}px;height:${h}px`
  const top = Math.round(engine.styles.top(style, baseline) * 100) / 100
  const pos = `left:${left}px;top:${top}px`
  const cls = engine.styles.prefix + style
  if (node.getAttribute('style') !== box) node.setAttribute('style', box)
  if (span.className !== cls) span.className = cls
  if (span.getAttribute('style') !== pos) span.setAttribute('style', pos)
  if (span.firstChild) {
    if (span.firstChild.nodeValue !== text) span.firstChild.nodeValue = text
  } else span.textContent = text
  return node
}

type Dark = ReturnType<typeof useDarkPage>

/** Keeps a block of cells painted in `ref`: `view` says which rows and columns show (ends
 * excluded), and `end` the last ones the block may reach, and the first row if that's not the sheet's. */
function usePaintedCells(
  ref: React.RefObject<HTMLDivElement | null>,
  engine: SheetsEngine,
  sheet: number,
  dark: Dark,
  g: Geometry,
  end: { r: number; c: number; from?: number },
  view: (first: boolean) => CellRange,
) {
  const drawn = useRef<PaintedBlock | null>(null)
  // Draw again only when the viewport moves past what's drawn, or the sheet/revision changes.
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const block = drawn.current
    const v = view(block === null)
    const key = `${engine.styles.prefix}:${sheet}:${engine.revision}:${dark?.key ?? ''}`
    if (block && block.key === key && v.r0 >= block.r0 && v.r1 <= block.r1 && v.c0 >= block.c0 && v.c1 <= block.c1) return
    // Pad once around the viewport so small scrolls reuse the painted DOM block.
    let r0 = Math.max(0, v.r0 - MARGIN_ROWS)
    let r1 = Math.min(end.r, v.r1 + MARGIN_ROWS)
    if (g.hiddenRows) {
      // Hidden rows don't count towards the buffer.
      const pad = MARGIN_ROWS * g.info.defaultHeight
      r0 = Math.min(r0, g.rowAt(Math.max(0, g.y(v.r0) - pad)))
      r1 = Math.min(end.r, Math.max(r1, g.rowAt(g.y(v.r1) + pad)))
    }
    r0 = Math.max(r0, end.from ?? 0)
    const c0 = Math.max(0, v.c0 - MARGIN_COLS)
    const c1 = Math.min(end.c, v.c1 + MARGIN_COLS)
    const nodes = patchGrid(el, engine, engine.paint(sheet, r0, r1, c0, c1), block, dark)
    drawn.current = { key, nodes, r0, r1, c0, c1 }
  })
}

/** The cells of a part of the grid that stays put, in the same coordinates as the rest. */
function PinnedCells({ engine, sheet, g, z, dark, end, view }: { engine: SheetsEngine; sheet: number; g: Geometry; z: number; dark: Dark; end: { r: number; c: number; from?: number }; view: CellRange }) {
  const ref = useRef<HTMLDivElement>(null)
  usePaintedCells(ref, engine, sheet, dark, g, end, () => view)
  return <div className="sg-cells" ref={ref} style={{ width: g.width, height: g.height, transform: `scale(${z})` }} />
}

/** A shape's drawing where it's dragged to: moved, and stretched and turned from how it was drawn. */
function draggedTo(p: PictureView, to: ShapePlace, z: number, engine: SheetsEngine) {
  const was = engine.shapesView([p.id])?.shapes[0] ?? { ...p, rot: 0 }
  const [cx, cy] = [p.w / 2, p.h / 2]
  const rtl = engine.geometryOf(engine.state.sheet).rtl ? -1 : 1
  const dx = (to.x + to.w / 2 - was.x - was.w / 2) * rtl
  const dy = to.y + to.h / 2 - was.y - was.h / 2
  const [sx, sy] = [was.w ? to.w / was.w : 1, was.h ? to.h / was.h : 1]
  return `scale(${z}) translate(${cx + dx}px, ${cy + dy}px) rotate(${to.rot}deg) scale(${sx}, ${sy}) rotate(${-was.rot}deg) translate(${-cx}px, ${-cy}px)`
}

/** The pictures, shapes and controls over the charts, or the ones under them. */
const GridPictures = memo(function GridPictures({
  pictures,
  front,
  engine,
  z,
  dark,
  moving,
  onDown,
  onMenu,
}: {
  pictures: readonly PictureView[]
  front: boolean
  engine: SheetsEngine
  z: number
  dark: Dark
  /** Where the ones being dragged are. */
  moving: ShapeDrags['moving']
  onDown?: ShapeDrags['down']
  onMenu?: (e: React.MouseEvent, id: number) => void
}) {
  return (
    <>
      {pictures.map((p, i) => {
        if (p.front !== front || p.slicer) return null
        const on = p.id && onDown ? { onMouseDown: (e: React.MouseEvent) => onDown(e, p.id), onContextMenu: (e: React.MouseEvent) => onMenu?.(e, p.id) } : undefined
        const drag = moving?.find((m) => m.id === p.id)
        if (!p.media) {
          if (!p.html) return null
          return (
            <div
              key={`pic${i}`}
              className={`sg-shape ${front ? 'sg-front' : ''} ${on ? 'can' : ''}`}
              {...on}
              role="img"
              aria-label={p.name ?? 'Shape'}
              style={{ insetInlineStart: p.x * z, top: p.y * z, width: p.w, height: p.h, transform: drag ? draggedTo(p, drag, z, engine) : `scale(${z})` }}
              // The engine's escaped markup, as the cells are.
              dangerouslySetInnerHTML={{ __html: darkHtml(p.html, dark, 'ink') }}
            />
          )
        }
        const src = engine.media.url(p.media)
        const [l, t, r, b] = p.crop ?? [0, 0, 0, 0]
        const at = drag ?? { ...p, rot: 0 }
        const iw = at.w / Math.max(0.01, 1 - l - r)
        const ih = at.h / Math.max(0.01, 1 - t - b)
        return (
          <div key={`pic${i}`} className={`sg-picture ${front ? 'sg-front' : ''} ${on ? 'can' : ''}`} {...on} role="img" aria-label={p.name ?? 'Picture'} style={{ insetInlineStart: at.x * z, top: at.y * z, width: at.w * z, height: at.h * z, rotate: at.rot ? `${at.rot}deg` : undefined }}>
            {src && <img src={src} alt="" draggable={false} style={{ left: -l * iw * z, top: -t * ih * z, width: iw * z, height: ih * z }} />}
          </div>
        )
      })}
    </>
  )
})

const NONE: readonly number[] = []

export const Grid = memo(function Grid({
  engine,
  zoom,
  active,
  editing,
  onEdit,
  onCommit,
  onContextMenu,
  editingHere = true,
  canPoint,
  onPoint,
  refBoxes = [],
  editorHooks,
  parts,
  onFilter,
  onPivotMenu,
  onPivotFold,
  onOpenPivot,
  ends,
  onHoverCell,
  onOpenCell,
  selectedSlicer = null,
  slicerActions,
  charts = [],
  selectedChart = null,
  onSelectChart,
  onChartMenu,
  selectedShapes = NONE,
  onSelectShapes,
  onShapeMenu,
  onDeleteShapes,
  onStyleShapes,
  writing = null,
  onWrite,
  onPasteShapes,
  onDropPictures,
  workbookSource,
}: Props) {
  const scroller = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const keyboardCut = useRef<{ data?: SheetClipboard } | null>(null)
  /** Set by the shortcut for pasting values, for the paste event that follows it. */
  const pasteValues = useRef(false)
  const cellsRef = useRef<HTMLDivElement>(null)
  const [view, setView] = useState({ left: 0, top: 0, w: 800, h: 600 })
  const drag = useRef<
    | null
    // `on` is the cell that was pressed, which isn't where the selection starts with Shift. `held` is the total row
    // it began in, when that's held at the bottom: it stays held until the drag ends.
    | { kind: 'cells' | 'cols' | 'rows' | 'point'; from: [number, number]; on?: [number, number]; held?: number }
    | { kind: 'fill'; source: CellRange; startX: number; startY: number; moved: boolean; held?: number }
    | { kind: 'resizeCol' | 'resizeRow'; index: number; start: number; size: number; now?: number }
    | { kind: 'chart'; index: number; handle: string; x: number; y: number; box: Box }
  >(null)
  const [fillTarget, setFillTarget] = useState<CellRange | null>(null)
  const fillTargetRef = useRef<CellRange | null>(null)
  const [filling, setFilling] = useState(false)
  // A chart being moved or resized: its box so far, in grid pixels.
  const [chartDrag, setChartDrag] = useState<{ index: number; box: Box } | null>(null)
  const [noteDrag, setNoteDrag] = useState<NoteDrag>(null)
  const chartBox = useRef<Box | null>(null)
  const chartRefs = useRef<(HTMLDivElement | null)[]>([])
  const [resize, setResize] = useState<{ kind: 'col' | 'row'; index: number; size: number } | null>(null)

  // Subscribe synchronously via useSyncExternalStore so React batches grid and HUD updates
  // into a single commit instead of firing a second commit through useEffect -> setTick.
  useEngineSelector(
    engine,
    (e) => ({
      sheet: e.state.sheet,
      revision: e.revision,
      gridRevision: e.gridRevision,
      // Pictures and the shapes' code arrive later.
      mediaVersion: e.mediaVersion,
      anchor: e.state.anchor,
      focus: e.state.focus,
      validation: e.cell?.validation ?? null,
    }),
    null,
  )
  // Where everyone else is, while the workbook is shared.
  const places = usePlaces(engine)
  useEffect(() => {
    // Find puts in what's being typed, and goes on being typed in itself.
    const finding = document.activeElement?.closest('.find-bar')
    if (finding && !finding.closest('[inert]')) return
    if (active && editing === null && canAutoFocusEditor()) inputRef.current?.focus({ preventScroll: true })
  }, [active, editing, engine])

  const focusGridRef = useRef(() => {})
  focusGridRef.current = () => {
    if (selectedChart !== null) chartRefs.current[selectedChart]?.focus({ preventScroll: true })
    else if (editing === null) inputRef.current?.focus({ preventScroll: true })
  }
  useEffect(() => (active ? registerActiveEditorFocus(() => focusGridRef.current()) : undefined), [active])

  const st = engine.state
  const sheet = st.sheet
  const g = engine.geometryOf(sheet)
  const z = zoom

  useLayoutEffect(() => {
    const el = scroller.current!
    const measure = () => {
      const { w, h } = viewSize(el)
      if (w === 0 || h === 0) return
      const left = scrolled(el)
      const top = el.scrollTop
      setView((prev) => (prev.left === left && prev.top === top && prev.w === w && prev.h === h ? prev : { left, top, w, h }))
    }
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    let frame = 0
    const onScroll = () => {
      if (frame) return
      frame = requestAnimationFrame(() => {
        frame = 0
        measure()
      })
    }
    el.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      ro.disconnect()
      el.removeEventListener('scroll', onScroll)
      cancelAnimationFrame(frame)
    }
  }, [])

  const [outlineW, outlineH] = outlineRoom(g)
  // Frozen rows and columns stay put over the rest, which starts below and right of them.
  const [pinR, pinC] = g.pinned(view.w, view.h, z)
  const pinW = g.x(pinC) * z
  const pinH = g.y(pinR) * z

  // The visible cell bounds in view.
  const r0 = Math.max(0, g.rowAt((view.top + pinH) / z))
  const r1 = Math.min(g.info.rows, g.rowAt((view.top + view.h) / z))
  const c0 = Math.max(0, g.colAt((view.left + pinW) / z))
  const c1 = Math.min(g.info.cols, g.colAt((view.left + view.w) / z))
  // Total rows further down stay at the bottom, over their table's other rows. While a cell of one is typed in,
  // it stays where that began, so that its editor does too.
  const [fr, fc] = st.focus
  const viewH = view.h - HEAD_H
  const typedInHeld = useRef<boolean | null>(null)
  const inTotal = (t: HeldTotal, r: number, c: number) => r === t.row && c >= t.c0 && c <= t.c1
  const pressed = drag.current && 'held' in drag.current ? drag.current.held : undefined
  let totals = g.heldTotals({ top: view.top, left: view.left, w: view.w - HEAD_W, h: viewH }, z, [pinR, pinC], editing !== null && editingHere && typedInHeld.current ? fr : pressed)
  if (editing === null) typedInHeld.current = null
  else if (editingHere) {
    typedInHeld.current ??= totals.some((t) => inTotal(t, fr, fc))
    if (!typedInHeld.current) totals = totals.filter((t) => !inTotal(t, fr, fc))
  }
  const totalAt = (r: number, c: number) => totals.find((t) => inTotal(t, r, c))
  // Dark pages in dark mode: the cells are drawn again in their colors when they change.
  const dark = useDarkPage()
  usePaintedCells(cellsRef, engine, sheet, dark, g, { r: g.info.rows, c: g.info.cols }, (first) => {
    // On the initial commit, measure() above has queued a state update for the real scroller size;
    // use the live dimensions directly so wide windows paint once instead of twice.
    const live = first && scroller.current ? viewSize(scroller.current) : null
    if (!live?.w || !live.h) return { r0, r1, c0, c1 }
    return {
      r0,
      r1: Math.min(g.info.rows, g.rowAt((view.top + live.h) / z)),
      c0,
      c1: Math.min(g.info.cols, g.colAt((view.left + live.w) / z)),
    }
  })

  const range = engine.range
  // Everyone else's selection on this sheet; people on the same cells share an outline.
  const peerRanges = together(
    places.flatMap((place) => {
      const p = place.at as { sheet?: string; a?: [number, number]; f?: [number, number] } | null
      if (!p?.a || !p.f || p.sheet !== engine.sheets[sheet]?.name) return []
      const r = [Math.min(p.a[0], p.f[0]), Math.min(p.a[1], p.f[1]), Math.max(p.a[0], p.f[0]), Math.max(p.a[1], p.f[1])]
      return [{ place, key: r.join(), item: r }]
    }),
  )
  const selX = g.x(range.c0) * z
  const selY = g.y(range.r0) * z
  const selW = (g.x(range.c1 + 1) - g.x(range.c0)) * z
  const selH = (g.y(range.r1 + 1) - g.y(range.r0)) * z
  const curX = g.x(fc) * z
  const curY = g.y(fr) * z
  const [lastR, lastC] = engine.cell?.reaches ?? [fr, fc]
  const curW = (g.x(lastC + 1) - g.x(fc)) * z
  const curH = (g.y(lastR + 1) - g.y(fr)) * z

  /** Brings a cell into view, or with `only` just its row or its column. */
  const reveal = (r: number, c: number, only?: 'row' | 'col') => {
    const el = scroller.current!
    const x = g.x(c) * z
    const y = g.y(r) * z
    const w = (g.x(c + 1) - g.x(c)) * z
    const h = (g.y(r + 1) - g.y(r)) * z
    const sign = g.rtl ? -1 : 1
    if (c < pinC || only === 'row') {
      // A frozen column is always in view.
    } else if (x < scrolled(el) + pinW) el.scrollLeft = sign * (x - pinW)
    else if (x + w > scrolled(el) + el.clientWidth - HEAD_W) el.scrollLeft = sign * (x + w - el.clientWidth + HEAD_W)
    if (r < pinR || only === 'col') {
      // So is a frozen row.
    } else if (y < el.scrollTop + pinH) el.scrollTop = y - pinH
    else {
      const bottom = y + h + g.totalUnder(r, c, el.clientHeight - HEAD_H, z, pinR)
      if (bottom > el.scrollTop + el.clientHeight - HEAD_H) el.scrollTop = bottom - el.clientHeight + HEAD_H
    }
  }

  /** Going along a total row held at the bottom leaves it there. Coming to it from elsewhere goes to its place. */
  const staysHeld = (r: number, c: number, from: number) => r === from && !!totalAt(r, c)

  // Enter and Tab put in what was typed and move on, so the cell they go to comes into view. A click does that itself.
  const wasEditing = useRef<'held' | 'cells' | null>(null)
  const selected = useRef(false)
  useLayoutEffect(() => {
    if (wasEditing.current && editing === null && !selected.current && st.anchor[0] === fr && st.anchor[1] === fc) reveal(fr, fc, wasEditing.current === 'held' && totalAt(fr, fc) ? 'col' : undefined)
    wasEditing.current = editing === null ? null : typedInHeld.current ? 'held' : 'cells'
    selected.current = false
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editing])

  const select = (anchor: [number, number], focus: [number, number], scroll: boolean | 'row' | 'col' = true) => {
    if (editing !== null) onCommit(editing, 'none')
    const clamp = (p: [number, number]): [number, number] => [Math.max(0, Math.min(g.info.rows - 1, p[0])), Math.max(0, Math.min(g.info.cols - 1, p[1]))]
    engine.run({ cmd: 'select', sheet, anchor: clamp(anchor), focus: clamp(focus) })
    if (!scroll) return
    selected.current = true
    const to = clamp(focus)
    reveal(...to, scroll === true ? (staysHeld(...to, fr) ? 'col' : undefined) : scroll)
  }
  /** What to bring into view for a cell that was clicked: one in a held total row is. */
  const clicked = (at: [number, number]) => (totalAt(...at) ? 'col' : true)

  // ── Pointer
  /** The point under the pointer, in unzoomed grid pixels from column A and row 1. A drag `from` a cell that scrolls
   * goes on to the rows and columns scrolled out of view before it reaches the frozen ones. */
  const pointAt = (e: { clientX: number; clientY: number }, from?: [number, number]): [number, number] => {
    const r = cellsRef.current!.getBoundingClientRect()
    let x = g.rtl ? r.right - e.clientX : e.clientX - r.left
    let y = e.clientY - r.top
    if (pinR || pinC) {
      const sc = scroller.current!
      const box = sc.getBoundingClientRect()
      const vx = (g.rtl ? box.left + sc.clientLeft + sc.clientWidth - e.clientX : e.clientX - box.left) - HEAD_W
      const vy = e.clientY - box.top - HEAD_H
      if (pinC && vx < pinW) x = from && from[1] >= pinC && scrolled(sc) > 0 ? scrolled(sc) + pinW - 1 : vx
      if (pinR && vy < pinH) y = from && from[0] >= pinR && sc.scrollTop > 0 ? sc.scrollTop + pinH - 1 : vy
    }
    return [x / z, y / z]
  }
  usePictureDrops(
    () => scroller.current,
    (read, clientX, clientY) => {
      const [x, y] = pointAt({ clientX, clientY })
      onDropPictures?.(read(), Math.max(0, x), Math.max(0, y))
    },
    !!onDropPictures,
  )
  /** The same in the cells as they show, where a total row can be held over others. A drag that began in one stays in
   * it until it's above it, and one from elsewhere goes on to the rows under it. */
  const pointOn = (e: { clientX: number; clientY: number }, from?: [number, number]): [number, number] => {
    const [x, y] = pointAt(e, from)
    if (!totals.length) return [x, y]
    const sc = scroller.current!
    const vy = e.clientY - sc.getBoundingClientRect().top - HEAD_H + sc.scrollTop
    const c = g.colAt(x)
    const t = totals.find((t) => vy >= t.top && (from ? from[0] === t.row : vy < t.top + t.height && x >= 0 && c >= t.c0 && c <= t.c1))
    return t ? [x, Math.min(t.end - 1, t.end - t.height + vy - t.top) / z] : [x, y]
  }
  const cellAt = (e: { clientX: number; clientY: number }, from?: [number, number]): [number, number] => {
    const [x, y] = pointOn(e, from)
    return [g.rowAt(y), g.colAt(x)]
  }
  const hover = (e: React.MouseEvent) => {
    const on = e.target as Element
    if (e.buttons || !on.closest('.sg-body, .sg-pane') || on.closest('.sg-chart, .sg-note, .sg-dropdown, .sg-shape.can, .sg-picture.can, .sg-frame')) return onHoverCell?.(null)
    const [x, y] = pointOn(e)
    onHoverCell?.([g.rowAt(y), g.colAt(x)], (r0, c0, r1, c1) => {
      const width = (g.x(c1 + 1) - g.x(c0)) * z
      const start = (x - g.x(c0)) * z
      const top = e.clientY - (y - g.y(r0)) * z
      return { left: e.clientX - (g.rtl ? width - start : start), top, bottom: top + (g.y(r1 + 1) - g.y(r0)) * z }
    })
  }
  /** A right-click leaves the keyboard with the cells, so undo and typing work after its menu. */
  const keepKeys = (e: React.MouseEvent) => {
    if (e.button !== 2 || editing !== null) return
    e.preventDefault()
    inputRef.current?.focus({ preventScroll: true })
  }
  const deselect = () => {
    onSelectChart?.(null)
    if (writing) onWrite?.(null)
    if (selectedShapes.length) onSelectShapes?.([])
  }
  const onCellsDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return keepKeys(e)
    e.preventDefault()
    // Typing a formula: the click puts the cell's reference into it, and the editor keeps focus.
    // Shift-click stretches the reference to the cell, and ⌘-click (Ctrl on Windows) adds another, as in Excel.
    if (editing !== null && canPoint?.()) {
      const at = cellAt(e)
      const from = onPoint?.(at, at, e.shiftKey ? 'extend' : (isMac ? e.metaKey : e.ctrlKey) ? 'add' : 'replace') ?? at
      drag.current = { kind: 'point', from }
      return
    }
    deselect()
    slicerActions?.select(null)
    inputRef.current?.focus({ preventScroll: true })
    const at = cellAt(e)
    if (e.detail >= 2 && !isPainting(engine)) {
      select(at, at, clicked(at))
      if (!onOpenPivot?.(...at)) onEdit(engine.cell?.input ?? '')
      return
    }
    if ((isMac ? e.metaKey : e.ctrlKey) && !e.shiftKey && onOpenCell?.(...at)) return
    if (e.shiftKey) select(st.anchor, at, clicked(at))
    else select(at, at, clicked(at))
    drag.current = { kind: 'cells', from: e.shiftKey ? st.anchor : at, on: at, held: totalAt(...at)?.row }
  }
  const onColHeadDown = (e: React.MouseEvent, c: number) => {
    if (e.button !== 0) return keepKeys(e)
    e.preventDefault()
    inputRef.current?.focus({ preventScroll: true })
    const edge = (e.target as HTMLElement).dataset.edge
    if (edge) {
      const col = Number(edge)
      if (e.detail >= 2) {
        // The whole columns selected go together, if this is one of them.
        const all = range.r0 === 0 && range.r1 === g.info.rows - 1 && inSel(col, range.c0, range.c1)
        if (e.detail === 2) engine.run({ cmd: 'fitColumns', sheet, from: all ? range.c0 : col, to: all ? range.c1 : col })
        return
      }
      drag.current = { kind: 'resizeCol', index: col, start: e.clientX, size: g.x(col + 1) - g.x(col) }
      setResize({ kind: 'col', index: col, size: g.x(col + 1) - g.x(col) })
      return
    }
    // The active cell is the column's first, as in Excel, and the view stays where it is.
    select([g.info.rows - 1, e.shiftKey ? st.anchor[1] : c], [0, c], false)
    drag.current = { kind: 'cols', from: [0, e.shiftKey ? st.anchor[1] : c] }
  }
  const onRowHeadDown = (e: React.MouseEvent, r: number) => {
    if (e.button !== 0) return keepKeys(e)
    e.preventDefault()
    inputRef.current?.focus({ preventScroll: true })
    const edge = (e.target as HTMLElement).dataset.edge
    if (edge) {
      const row = Number(edge)
      drag.current = { kind: 'resizeRow', index: row, start: e.clientY, size: g.y(row + 1) - g.y(row) }
      setResize({ kind: 'row', index: row, size: g.y(row + 1) - g.y(row) })
      return
    }
    select([e.shiftKey ? st.anchor[0] : r, g.info.cols - 1], [r, 0], false)
    drag.current = { kind: 'rows', from: [e.shiftKey ? st.anchor[0] : r, 0], on: [r, 0], held: totals.find((t) => t.row === r)?.row }
  }
  const onFillHandleDown = (e: React.MouseEvent) => {
    if (e.button !== 0 || engine.readOnly) return
    e.preventDefault()
    e.stopPropagation()
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
    deselect()
    slicerActions?.select(null)
    inputRef.current?.focus({ preventScroll: true })
    const source = { ...engine.range }
    if (e.detail >= 2) {
      if (e.detail === 2) {
        const editRevision = engine.editRevision
        engine.afterCommands(() => {
          if (engine.editRevision === editRevision) engine.run({ cmd: 'autofillDoubleClick', sheet, source })
        })
      }
      return
    }
    drag.current = { kind: 'fill', source, startX: e.clientX, startY: e.clientY, moved: false, held: totalAt(source.r1, source.c1)?.row }
    fillTargetRef.current = null
    setFillTarget(null)
    setFilling(true)
  }
  const fillTargetAt = ([px, py]: [number, number], source: CellRange, curG: typeof g): CellRange | null => {
    const r = Math.max(0, Math.min(curG.info.rows - 1, curG.rowAt(py)))
    const c = Math.max(0, Math.min(curG.info.cols - 1, curG.colAt(px)))
    if (r >= source.r0 && r <= source.r1 && c >= source.c0 && c <= source.c1) return null
    const srcLeft = curG.x(source.c0)
    const srcRight = curG.x(source.c1 + 1)
    const srcTop = curG.y(source.r0)
    const srcBottom = curG.y(source.r1 + 1)
    const dx = px < srcLeft ? srcLeft - px : px > srcRight ? px - srcRight : 0
    const dy = py < srcTop ? srcTop - py : py > srcBottom ? py - srcBottom : 0
    if (dy >= dx) {
      if (r > source.r1) return { r0: source.r0, c0: source.c0, r1: r, c1: source.c1 }
      if (r < source.r0) return { r0: r, c0: source.c0, r1: source.r1, c1: source.c1 }
      return null
    }
    if (c > source.c1) return { r0: source.r0, c0: source.c0, r1: source.r1, c1: c }
    if (c < source.c0) return { r0: source.r0, c0: c, r1: source.r1, c1: source.c1 }
    return null
  }
  const dragCtx = { z, sheet, g, pinR, pinC, pinW, pinH, totals, pointAt, cellAt, clicked, select, onPoint }
  const dragCtxRef = useRef(dragCtx)
  dragCtxRef.current = dragCtx
  useEffect(() => {
    let raf = 0
    let lastCell: [number, number] | null = null
    let lastEvent: MouseEvent | null = null
    const sameRange = (a: CellRange | null, b: CellRange | null) =>
      a === b || (!!a && !!b && a.r0 === b.r0 && a.c0 === b.c0 && a.r1 === b.r1 && a.c1 === b.c1)
    const flushDrag = (fromUp = false) => {
      raf = 0
      const e = lastEvent
      const d = drag.current
      if (!e || !d) return
      const { z: curZ, g: curG, cellAt: curCellAt, select: curSelect, onPoint: curOnPoint, ...pin } = dragCtxRef.current
      if (d.kind === 'fill') {
        if (!d.moved) {
          if (Math.hypot(e.clientX - d.startX, e.clientY - d.startY) < 4) return
          d.moved = true
        }
        const total = pin.totals.find((t) => d.source.c1 >= t.c0 && d.source.c1 <= t.c1)
        let scrolled = false
        if (!fromUp) {
          const sc = scroller.current
          if (sc) {
            const sr = sc.getBoundingClientRect()
            const edge = 28
            let sy = 0
            let sx = 0
            // The view ends at a total row held at the bottom.
            const low = sr.bottom - edge - (total?.height ?? 0)
            if (d.held !== undefined) sy = 0
            else if (e.clientY > low) sy = Math.min(48, Math.max(6, (e.clientY - low) * 0.45))
            else if (d.source.r0 >= pin.pinR && e.clientY < sr.top + HEAD_H + pin.pinH + edge) sy = -Math.min(48, Math.max(6, (sr.top + HEAD_H + pin.pinH + edge - e.clientY) * 0.45))
            // From the side column A is at.
            const px = curG.rtl ? sr.right - e.clientX : e.clientX - sr.left
            if (px > sr.width - edge) sx = Math.min(48, Math.max(6, (px - (sr.width - edge)) * 0.45))
            else if (d.source.c0 >= pin.pinC && px < HEAD_W + pin.pinW + edge) sx = -Math.min(48, Math.max(6, (HEAD_W + pin.pinW + edge - px) * 0.45))
            if (sy !== 0) {
              const prev = sc.scrollTop
              sc.scrollTop = prev + sy
              if (sc.scrollTop !== prev) scrolled = true
            }
            if (sx !== 0) {
              const prev = sc.scrollLeft
              sc.scrollLeft = prev + (curG.rtl ? -sx : sx)
              if (sc.scrollLeft !== prev) scrolled = true
            }
          }
        }
        // From a held total row it only goes along it: the rows above it on the screen aren't the ones above it.
        const [px, py] = pin.pointAt(e, [d.source.r0, d.source.c0])
        const next = fillTargetAt([px, d.held === undefined ? py : curG.y(d.held)], d.source, curG)
        if (!sameRange(fillTargetRef.current, next)) {
          fillTargetRef.current = next
          setFillTarget(next)
        }
        if (scrolled && !fromUp) raf = requestAnimationFrame(() => flushDrag(false))
        return
      }
      if (d.kind === 'resizeCol' || d.kind === 'resizeRow') {
        const delta = ((d.kind === 'resizeCol' ? e.clientX : e.clientY) - d.start) / (d.kind === 'resizeCol' && curG.rtl ? -curZ : curZ)
        setResize({ kind: d.kind === 'resizeCol' ? 'col' : 'row', index: d.index, size: (d.now = Math.max(4, d.size + delta)) })
        return
      }
      if (d.kind === 'chart') {
        const [px, py] = pin.pointAt(e)
        const dx = px - d.x
        const dy = py - d.y
        const b = { ...d.box }
        if (d.handle === 'move') {
          b.x = Math.max(0, b.x + dx)
          b.y = Math.max(0, b.y + dy)
        } else {
          const [end, start] = curG.rtl ? ['w', 'e'] : ['e', 'w']
          if (d.handle.includes(end)) b.w = Math.max(40, b.w + dx)
          if (d.handle.includes('s')) b.h = Math.max(40, b.h + dy)
          if (d.handle.includes(start)) {
            const w = Math.max(40, b.w - dx)
            b.x = Math.max(0, b.x + b.w - w)
            b.w = w
          }
          if (d.handle.includes('n')) {
            const h = Math.max(40, b.h - dy)
            b.y = Math.max(0, b.y + b.h - h)
            b.h = h
          }
        }
        chartBox.current = b
        setChartDrag({ index: d.index, box: b })
        return
      }
      if (d.kind === 'point') {
        const at = curCellAt(e)
        if (lastCell && lastCell[0] === at[0] && lastCell[1] === at[1]) return
        lastCell = at
        curOnPoint?.(d.from, at)
        return
      }
      if (d.kind !== 'cells' && d.kind !== 'cols' && d.kind !== 'rows') return
      const at = curCellAt(e, d.on ?? d.from)
      if (lastCell && lastCell[0] === at[0] && lastCell[1] === at[1]) return
      lastCell = at
      if (d.kind === 'cells') curSelect(d.from, at, at[0] === d.held ? 'col' : pin.clicked(at))
      else if (d.kind === 'cols') curSelect([curG.info.rows - 1, d.from[1]], [0, at[1]], 'col')
      else curSelect([d.from[0], curG.info.cols - 1], [at[0], 0], !pin.totals.some((t) => t.row === at[0]) && 'row')
    }
    const move = (e: MouseEvent) => {
      if (!drag.current) return
      lastEvent = e
      if (!raf) raf = requestAnimationFrame(() => flushDrag(false))
    }
    const cancelFill = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || drag.current?.kind !== 'fill') return
      e.preventDefault()
      e.stopPropagation()
      if (raf) {
        cancelAnimationFrame(raf)
        raf = 0
      }
      drag.current = null
      lastEvent = null
      fillTargetRef.current = null
      setFillTarget(null)
      setFilling(false)
    }
    const up = () => {
      if (raf) {
        cancelAnimationFrame(raf)
        flushDrag(true)
      }
      lastCell = null
      lastEvent = null
      const d = drag.current
      drag.current = null
      const { sheet: curSheet } = dragCtxRef.current
      if (d?.kind === 'cells' || d?.kind === 'cols' || d?.kind === 'rows') paintSelection(engine)
      if (d?.kind === 'fill') {
        const target = fillTargetRef.current
        fillTargetRef.current = null
        setFillTarget(null)
        setFilling(false)
        if (target) {
          const editRevision = engine.editRevision
          engine.afterCommands(() => {
            if (engine.editRevision === editRevision) engine.run({ cmd: 'autofill', sheet: curSheet, source: d.source, target })
          })
        }
        inputRef.current?.focus({ preventScroll: true })
        return
      }
      if (d?.kind === 'chart') {
        const b = chartBox.current
        chartBox.current = null
        if (b && (b.x !== d.box.x || b.y !== d.box.y || b.w !== d.box.w || b.h !== d.box.h)) {
          engine.run({ cmd: 'moveChart', sheet: curSheet, index: d.index, x: Math.round(b.x), y: Math.round(b.y), w: Math.round(b.w), h: Math.round(b.h) })
        }
        setChartDrag(null)
        return
      }
      if (d && (d.kind === 'resizeCol' || d.kind === 'resizeRow')) {
        const px = Math.round(d.now ?? d.size)
        engine.run(d.kind === 'resizeCol' ? { cmd: 'columnWidth', sheet: curSheet, col: d.index, px } : { cmd: 'rowHeight', sheet: curSheet, row: d.index, px })
        setResize(null)
      }
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
    window.addEventListener('keydown', cancelFill, true)
    return () => {
      if (raf) cancelAnimationFrame(raf)
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
      window.removeEventListener('keydown', cancelFill, true)
    }
  }, [engine])

  // ── Keyboard (while not editing a cell)
  const endCutGesture = () => {
    keyboardCut.current = null
  }
  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing) return
    if (drag.current?.kind === 'fill') {
      e.preventDefault()
      e.stopPropagation()
      return
    }
    // Keys typed before the cell editor took focus still belong to it.
    if (editing !== null) {
      const move = e.key === 'Enter' ? (e.shiftKey ? 'up' : 'down') : e.key === 'Tab' ? (e.shiftKey ? 'left' : 'right') : null
      if (move) {
        e.preventDefault()
        onCommit(editing, move)
      } else if (e.key === 'Escape') {
        e.preventDefault()
        onEdit(null)
      }
      return
    }
    const mod = isMac ? e.metaKey : e.ctrlKey
    if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'x') {
      if (!e.repeat || !keyboardCut.current) keyboardCut.current = {}
    } else endCutGesture()
    pasteValues.current = mod && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'v'
    const [r, c] = st.focus
    const step = (dr: number, dc: number) => {
      if (mod) {
        const to = engine.edge(sheet, r, c, Math.sign(dr), Math.sign(dc))
        return e.shiftKey ? select(st.anchor, to) : select(to, to)
      }
      // Past hidden rows and columns.
      const next: [number, number] = [dr ? (g.shownRow(Math.max(0, Math.min(g.info.rows - 1, r + dr)), dr > 0 ? 1 : -1) ?? r) : r, dc ? (g.shownCol(Math.max(0, Math.min(g.info.cols - 1, c + dc)), dc > 0 ? 1 : -1) ?? c) : c]
      if (e.shiftKey) select(st.anchor, next)
      else select(next, next)
    }
    const page = Math.max(1, Math.floor((view.h - pinH - (totals.find((t) => c >= t.c0 && c <= t.c1)?.height ?? 0)) / z / g.info.defaultHeight) - 1)
    switch (e.key) {
      case 'ArrowUp':
        step(-1, 0)
        break
      case 'ArrowDown':
        if (e.altKey && !mod && onFilter && g.filterAt(r, c)) {
          const button = scroller.current?.querySelector(`[data-filter="${r},${c}"]`)
          if (button) onFilter(r, c, button.getBoundingClientRect())
          break
        }
        if (e.altKey && !mod && onPivotMenu) {
          const mark = pivotMarks.find((m) => !m.fold && m.row === r && m.col === c)
          const button = mark && scroller.current?.querySelector(`[data-pivot-mark="${r},${c}"]:not(.fold)`)
          if (button) {
            onPivotMenu(mark, button.getBoundingClientRect())
            break
          }
        }
        step(1, 0)
        break
      case 'ArrowLeft':
        step(0, g.rtl ? 1 : -1)
        break
      case 'ArrowRight':
        step(0, g.rtl ? -1 : 1)
        break
      case 'Enter':
        step(e.shiftKey ? -1 : 1, 0)
        break
      case 'Tab':
        step(0, e.shiftKey ? -1 : 1)
        break
      case 'PageDown':
        step(page, 0)
        break
      case 'PageUp':
        step(-page, 0)
        break
      case 'Home':
        select([mod ? 0 : r, 0], [mod ? 0 : r, 0])
        break
      case 'Delete':
      case 'Backspace':
        engine.run({ cmd: 'clear', sheet, range: engine.range, visible: true })
        break
      case 'F2':
        onEdit(engine.cell?.input ?? '')
        break
      default: {
        if (!mod || e.altKey) return
        const k = e.key.toLowerCase()
        if (k === 'z') engine.run({ cmd: e.shiftKey ? 'redo' : 'undo' })
        else if (k === 'y' && !isMac) engine.run({ cmd: 'redo' })
        else if (k === 'a') select([g.info.rows - 1, g.info.cols - 1], [0, 0], false)
        else if (k === 'b') engine.run({ cmd: 'format', sheet, range: engine.range, visible: true, patch: { bold: !engine.cell?.bold } })
        else if (k === 'i') engine.run({ cmd: 'format', sheet, range: engine.range, visible: true, patch: { italic: !engine.cell?.italic } })
        else if (k === 'u') engine.run({ cmd: 'format', sheet, range: engine.range, visible: true, patch: { underline: !engine.cell?.underline } })
        else return
      }
    }
    e.preventDefault()
    e.stopPropagation()
  }

  // Typing on a cell starts editing it with what was typed.
  // (A native listener: React's onBeforeInput comes from textInput, without an inputType.)
  const onBeforeInput = (ev: InputEvent) => {
    if (drag.current?.kind === 'fill') {
      ev.preventDefault()
      return
    }
    if (ev.inputType === 'historyUndo' || ev.inputType === 'historyRedo') {
      ev.preventDefault()
      engine.run({ cmd: ev.inputType === 'historyUndo' ? 'undo' : 'redo' })
      return
    }
    if (ev.inputType === 'insertText' && ev.data && !ev.isComposing) {
      ev.preventDefault()
      onEdit((editing ?? '') + ev.data)
    }
  }
  const beforeInput = useRef(onBeforeInput)
  beforeInput.current = onBeforeInput
  useEffect(() => {
    const el = inputRef.current!
    const f = (e: InputEvent) => beforeInput.current(e)
    el.addEventListener('beforeinput', f)
    return () => el.removeEventListener('beforeinput', f)
  }, [])

  const onCopy = (e: React.ClipboardEvent, cut: boolean) => {
    const rr = engine.range
    const gesture = cut ? keyboardCut.current : null
    const previous = gesture?.data
    const moveId = cut && !previous ? Array.from(crypto.getRandomValues(new Uint32Array(4))).join('-') : undefined
    const data = previous ?? engine.copy(sheet, rr, moveId)
    e.preventDefault()
    rememberCopy(engine, data)
    e.clipboardData.setData('text/plain', data.text)
    if (data.spreadsheet) e.clipboardData.setData(SHEETS_CLIPBOARD, data.spreadsheet)
    if (workbookSource && !cut) {
      const sheetName = engine.sheets[sheet]?.name
      if (sheetName) {
        e.clipboardData.setData(
          EXCEL_LINK_CLIPBOARD,
          JSON.stringify({
            workbookTabId: workbookSource.tabId,
            workbookName: workbookSource.name,
            workbookPath: workbookSource.path,
            sheet: sheetName,
            range: selectionToA1([rr.r0, rr.c0], [rr.r1, rr.c1]),
          }),
        )
      }
    }
    if (moveId) {
      // WebKit can send two cut events for one keypress. Both must write the pre-cut data.
      if (gesture) gesture.data = data
      rememberCut(engine, moveId)
      engine.run({ cmd: 'cut', sheet, range: rr, moveId })
    }
  }
  const onPaste = (e: React.ClipboardEvent) => {
    if (pasteShapes(e)) return
    const text = e.clipboardData.getData('text/plain')
    // Pasting without formatting gives the page only the text.
    const clipboard = e.clipboardData.getData(SHEETS_CLIPBOARD) || copiedWith(text)
    const values = pasteValues.current
    pasteValues.current = false
    if (!text && !clipboard) return
    e.preventDefault()
    engine.paste({ text, spreadsheet: clipboard || null }, values)
  }

  // ── Charts
  const onChartDown = (e: React.MouseEvent, index: number, handle: string) => {
    e.stopPropagation()
    if (e.button !== 0) return
    e.preventDefault()
    if (editing !== null) onCommit(editing, 'none')
    onSelectChart?.(index)
    chartRefs.current[index]?.focus({ preventScroll: true })
    const c = charts[index]
    // In grid pixels, since frozen and scrolled cells on screen can be far apart in the sheet.
    const [x, y] = pointAt(e)
    drag.current = { kind: 'chart', index, handle, x, y, box: { x: c.x, y: c.y, w: c.w, h: c.h } }
  }
  const onChartKey = (e: React.KeyboardEvent, index: number) => {
    const c = charts[index]
    const nudge = e.shiftKey ? 10 : 1
    const move = (dx: number, dy: number) => engine.run({ cmd: 'moveChart', sheet, index, x: Math.max(0, c.x + dx), y: Math.max(0, c.y + dy), w: c.w, h: c.h })
    const mod = isMac ? e.metaKey : e.ctrlKey
    if (e.key === 'Delete' || e.key === 'Backspace') {
      engine.run({ cmd: 'deleteChart', sheet, index })
      onSelectChart?.(null)
      inputRef.current?.focus({ preventScroll: true })
    } else if (e.key === 'Escape') {
      onSelectChart?.(null)
      inputRef.current?.focus({ preventScroll: true })
    } else if (e.key === 'ArrowLeft') move(g.rtl ? nudge : -nudge, 0)
    else if (e.key === 'ArrowRight') move(g.rtl ? -nudge : nudge, 0)
    else if (e.key === 'ArrowUp') move(0, -nudge)
    else if (e.key === 'ArrowDown') move(0, nudge)
    else if (mod && !e.altKey && e.key.toLowerCase() === 'z') engine.run({ cmd: e.shiftKey ? 'redo' : 'undo' })
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  // ── Pictures and shapes
  const shapeKeys = useRef<HTMLDivElement>(null)
  const onShapeKey = (e: React.KeyboardEvent) => {
    const nudge = e.shiftKey ? 10 : 1
    const move = (dx: number, dy: number) => {
      const shapes = engine.shapesView(selectedShapes)?.shapes
      if (shapes) engine.changeShapes({ shape: 'place', places: shapes.map((s) => ({ id: s.id, x: s.x + dx, y: s.y + dy, w: s.w, h: s.h })) })
    }
    const mod = isMac ? e.metaKey : e.ctrlKey
    if (e.key === 'Delete' || e.key === 'Backspace') onDeleteShapes?.()
    else if (e.key === 'Escape') {
      onSelectShapes?.([])
      inputRef.current?.focus({ preventScroll: true })
    } else if (e.key === 'ArrowLeft') move(g.rtl ? nudge : -nudge, 0)
    else if (e.key === 'ArrowRight') move(g.rtl ? -nudge : nudge, 0)
    else if (e.key === 'ArrowUp') move(0, -nudge)
    else if (e.key === 'ArrowDown') move(0, nudge)
    else if (mod && !e.altKey && e.key.toLowerCase() === 'z') engine.run({ cmd: e.shiftKey ? 'redo' : 'undo' })
    else if (selectedShapes.length === 1 && !mod && !e.altKey && (e.key === 'Enter' || e.key === 'F2' || e.key.length === 1) && writable(selectedShapes[0])) {
      // Typing takes the place of what it says, as on a slide.
      onWrite?.({ id: selectedShapes[0], at: null, typed: e.key.length === 1 ? e.key : undefined })
    } else if (!onStyleShapes?.(e.nativeEvent)) return
    e.preventDefault()
    e.stopPropagation()
  }
  const onCopyShapes = (e: React.ClipboardEvent, cut: boolean) => {
    const shapes = engine.copyShapes(sheet, selectedShapes)
    e.preventDefault()
    e.stopPropagation()
    if (shapes === '[]') return
    e.clipboardData.setData(SLIDES_CLIPBOARD, shapes)
    const text = engine.shapesView(selectedShapes)?.shapes.map((s) => s.text).filter(Boolean).join('\n')
    if (text) e.clipboardData.setData('text/plain', text)
    if (cut) onDeleteShapes?.()
  }
  const pasteShapes = (e: React.ClipboardEvent) => {
    const shapes = e.clipboardData.getData(SLIDES_CLIPBOARD)
    if (!shapes || !onPasteShapes) return false
    e.preventDefault()
    e.stopPropagation()
    onPasteShapes(shapes)
    return true
  }
  useEffect(() => {
    if (selectedShapes.length && !writing && active && canAutoFocusEditor()) shapeKeys.current?.focus({ preventScroll: true })
  }, [selectedShapes, active, writing])
  // Keep focus on the selected chart (after undo, or when picked from elsewhere).
  useEffect(() => {
    if (selectedChart !== null && active && canAutoFocusEditor()) chartRefs.current[selectedChart]?.focus({ preventScroll: true })
  }, [selectedChart, active])

  // ── Headers in view
  const cols: number[] = []
  for (let c = c0; c < c1; c++) if (g.x(c + 1) > g.x(c)) cols.push(c)
  const rows = g.hiddenRows ? g.rowsShown(r0, r1) : Array.from({ length: Math.max(0, r1 - r0) }, (_, i) => r0 + i)
  const inSel = (k: number, lo: number, hi: number) => k >= lo && k <= hi
  // Right-click on a header: keep a selection it is already part of, else select what it
  // stands for — all without revealing, so the menu opens where the click happened.
  const onCornerMenu = (e: React.MouseEvent) => {
    e.preventDefault()
    e.stopPropagation()
    if (!(range.r0 === 0 && range.r1 === g.info.rows - 1 && range.c0 === 0 && range.c1 === g.info.cols - 1)) select([g.info.rows - 1, g.info.cols - 1], [0, 0], false)
    onContextMenu?.(e.clientX, e.clientY)
  }
  const onColHeadMenu = (e: React.MouseEvent, c: number) => {
    e.preventDefault()
    e.stopPropagation()
    if (!(range.r0 === 0 && range.r1 === g.info.rows - 1 && inSel(c, range.c0, range.c1))) select([g.info.rows - 1, c], [0, c], false)
    onContextMenu?.(e.clientX, e.clientY)
  }
  const onRowHeadMenu = (e: React.MouseEvent, r: number) => {
    e.preventDefault()
    e.stopPropagation()
    if (!(range.c0 === 0 && range.c1 === g.info.cols - 1 && inSel(r, range.r0, range.r1))) select([r, g.info.cols - 1], [r, 0], false)
    onContextMenu?.(e.clientX, e.clientY)
  }

  const colHead = (c: number) => (
    <div key={c} className={`sg-colhead ${inSel(c, range.c0, range.c1) ? 'on' : ''} ${c > 0 && g.x(c) === g.x(c - 1) ? 'gap' : ''}`} style={{ insetInlineStart: g.x(c) * z, width: (g.x(c + 1) - g.x(c)) * z }} onMouseDown={(e) => onColHeadDown(e, c)} onContextMenu={(e) => onColHeadMenu(e, c)}>
      {columnName(c)}
      <span className="sg-edge" data-edge={c} />
    </div>
  )
  const filters = g.info.filters ?? []
  const filtered = (r: number) => filters.some((f) => f.active.length > 0 && r > f.row && r <= f.r1)
  const rowHead = (r: number) => (
    <div key={r} className={`sg-rowhead ${inSel(r, range.r0, range.r1) ? 'on' : ''} ${filters.length && filtered(r) ? 'filtered' : ''} ${g.hiddenRows && r > 0 && g.y(r) === g.y(r - 1) && !filtered(r - 1) ? 'gap' : ''}`} style={{ top: g.y(r) * z, height: (g.y(r + 1) - g.y(r)) * z }} onMouseDown={(e) => onRowHeadDown(e, r)} onContextMenu={(e) => onRowHeadMenu(e, r)}>
      {r + 1}
      <span className="sg-edge" data-edge={r} />
    </div>
  )

  // ── What's drawn over the cells
  // Every part of the grid has the same coordinates, so what crosses a frozen edge (a selection,
  // a chart) is drawn in each part it reaches, cut off there. What belongs to one cell (its
  // editor, its list, the fill handle) is drawn once and may reach past the part it's in.
  const partOf = (r: number, c: number): Part => `${r < pinR ? 'top' : ''}${c < pinC ? 'left' : ''}`
  const reaches = (b: { x: number; y: number }, part: Part) => (!part.includes('top') || b.y * z < pinH) && (!part.includes('left') || b.x * z < pinW)
  const pictures = engine.picturesOf(sheet)
  const drags = useShapeDrags({ engine, pictures, selected: selectedShapes, rtl: !!g.rtl, zoom: z, pointAt, onSelect: (ids) => {
    if (editing !== null) onCommit(editing, 'none')
    onSelectShapes?.(ids)
    shapeKeys.current?.focus({ preventScroll: true })
  } })
  const shapesNow = engine.shapesView(selectedShapes)
  const writable = (id: number) => ['shape', 'textBox'].includes(engine.shapesView([id])?.shapes[0]?.is ?? '')
  const shapeActs = useRef({ down: drags.down, menu: (_e: React.MouseEvent, _id: number) => {} })
  shapeActs.current = {
    down: (e, id, handle) => {
      // The second click of a double-click writes in it.
      if (e.detail === 2 && !handle && e.button === 0 && writable(id)) {
        e.preventDefault()
        e.stopPropagation()
        return onWrite?.({ id, at: pointAt(e) })
      }
      onWrite?.(null)
      drags.down(e, id, handle)
    },
    menu: (e, id) => {
      e.preventDefault()
      e.stopPropagation()
      const ids = selectedShapes.includes(id) ? selectedShapes : [id]
      if (ids !== selectedShapes) onSelectShapes?.([id])
      onShapeMenu?.(e.clientX, e.clientY, ids)
    },
  }
  const onShapeDown = useCallback<ShapeDrags['down']>((e, id, handle) => shapeActs.current.down(e, id, handle), [])
  const onShapeContext = useCallback((e: React.MouseEvent, id: number) => shapeActs.current.menu(e, id), [])
  const comments = engine.commentsOf(sheet)
  const notes = useMemo(() => comments.filter((c) => c.look?.shown), [comments])
  const noteOn = notes.find((c) => range.r0 >= c.row && range.r1 <= c.end[0] && range.c0 >= c.col && range.c1 <= c.end[1])?.id ?? null
  const picturesIn = (part: Part, front: boolean) =>
    pictures.some((p) => p.front === front && (!part || reaches(p, part))) && <GridPictures pictures={pictures} front={front} engine={engine} z={z} dark={dark} moving={drags.moving} onDown={onSelectShapes && onShapeDown} onMenu={onShapeContext} />
  const filterButtons = (view: CellRange) =>
    onFilter &&
    filters.map((f) => {
      const size = Math.min(17 * z, (g.y(f.row + 1) - g.y(f.row)) * z - 2)
      if (f.row < view.r0 || f.row >= view.r1 || size < 6) return null
      const shown: number[] = []
      for (let c = Math.max(f.c0, view.c0); c <= Math.min(f.c1, view.c1 - 1); c++) if (!f.noButton?.includes(c) && g.x(c + 1) > g.x(c)) shown.push(c)
      return shown.map((c) => {
        const on = f.active.includes(c)
        const sorted = f.sorted?.[0] === c ? (f.sorted[1] ? 'down' : 'up') : null
        return (
          <button
            key={`${f.row},${c}`}
            type="button"
            tabIndex={-1}
            className={`sg-filter ${on ? 'on' : ''}`}
            data-filter={`${f.row},${c}`}
            aria-label={`Filter column ${columnName(c)}${on ? ', filtered' : ''}${sorted ? `, sorted ${sorted === 'up' ? 'ascending' : 'descending'}` : ''}`}
            style={{ insetInlineStart: g.x(c + 1) * z - size - 1, top: g.y(f.row + 1) * z - size - 1, width: size, height: size }}
            onMouseDown={(e) => {
              e.preventDefault()
              e.stopPropagation()
            }}
            onClick={(e) => onFilter(f.row, c, e.currentTarget.getBoundingClientRect())}
          >
            <svg viewBox="0 0 12 12" aria-hidden="true">
              {on ? <path d="M1.5 2h9L7 6.3V10L5 8.8V6.3Z" /> : sorted ? <path d={sorted === 'up' ? 'M6 2l3.5 4H7v4H5V6H2.5Z' : 'M6 10l3.5-4H7V2H5v4H2.5Z'} /> : <path d="M2.5 4.5h7L6 8.5Z" />}
            </svg>
          </button>
        )
      })
    })
  const pivotMarks = onPivotMenu ? engine.pivotMarks(sheet) : []
  const pivotButtons = (view: CellRange) =>
    pivotMarks.map((m) => {
      if (m.row < view.r0 || m.row >= view.r1 || m.col < view.c0 || m.col >= view.c1 || g.x(m.col + 1) === g.x(m.col)) return null
      const h = (g.y(m.row + 1) - g.y(m.row)) * z
      const size = Math.min((m.fold ? 13 : 17) * z, h - 2)
      if (size < 6) return null
      const name = m.fold ? (m.fold[2] ? 'Expand' : 'Collapse') : `Sort and filter ${m.table}${m.active ? ', filtered' : ''}`
      return (
        <button
          key={`pivot${m.fold ? 'fold' : ''}${m.row},${m.col}`}
          type="button"
          tabIndex={-1}
          className={`sg-filter ${m.active ? 'on' : ''} ${m.fold ? 'fold' : ''}`}
          data-pivot-mark={`${m.row},${m.col}`}
          aria-label={name}
          title={name}
          style={{ insetInlineStart: m.fold ? (g.x(m.col) + 3) * z : g.x(m.col + 1) * z - size - 1, top: g.y(m.row) * z + (h - size) / 2, width: size, height: size }}
          onMouseDown={(e) => {
            e.preventDefault()
            e.stopPropagation()
          }}
          onDoubleClick={(e) => e.stopPropagation()}
          onClick={(e) => (m.fold ? onPivotFold?.(m) : onPivotMenu?.(m, e.currentTarget.getBoundingClientRect()))}
        >
          <svg viewBox="0 0 12 12" aria-hidden="true">
            {m.fold ? <path d={m.fold[2] ? 'M5.3 2.5h1.4v2.8h2.8v1.4H6.7v2.8H5.3V6.7H2.5V5.3h2.8Z' : 'M2.5 5.3h7v1.4h-7Z'} /> : m.active ? <path d="M1.5 2h9L7 6.3V10L5 8.8V6.3Z" /> : <path d="M2.5 4.5h7L6 8.5Z" />}
          </svg>
        </button>
      )
    })
  /** The selections, which show in every part of the grid that has some of their cells. */
  const picked = (
    <>
      <div className="sg-sel" style={{ insetInlineStart: selX, top: selY, width: selW, height: selH }} />
      <div className="sg-cur" style={{ insetInlineStart: curX, top: curY, width: curW, height: curH }} />
      {fillTarget && (
        <div
          className="sg-fill-preview"
          data-fill-preview=""
          style={{
            insetInlineStart: g.x(fillTarget.c0) * z,
            top: g.y(fillTarget.r0) * z,
            width: (g.x(fillTarget.c1 + 1) - g.x(fillTarget.c0)) * z,
            height: (g.y(fillTarget.r1 + 1) - g.y(fillTarget.r0)) * z,
          }}
        />
      )}
      {peerRanges.map(({ peers, moves, item: [pr0, pc0, pr1, pc1] }) => (
        <PeerBox
          key={peers[0].client}
          peers={peers}
          moves={moves}
          below={pr0 === 0}
          style={{ insetInlineStart: g.x(pc0) * z, top: g.y(pr0) * z, width: (g.x(pc1 + 1) - g.x(pc0)) * z, height: (g.y(pr1 + 1) - g.y(pr0)) * z }}
        />
      ))}
      {refBoxes.map((b, i) => (
        <div
          key={`ref${i}`}
          className="sg-ref"
          style={{
            insetInlineStart: g.x(b.c0) * z,
            top: g.y(b.r0) * z,
            width: (g.x(b.c1 + 1) - g.x(b.c0)) * z,
            height: (g.y(b.r1 + 1) - g.y(b.r0)) * z,
            '--ref': b.color,
          } as React.CSSProperties}
        />
      ))}
    </>
  )
  const marks = (part: Part, view: CellRange) => (
    <>
      {filters.length > 0 && filterButtons(view)}
      {pivotMarks.length > 0 && pivotButtons(view)}
      {ends?.rows.map((r) => r >= view.r0 && r <= view.r1 && <div key={`page${r}`} className="sg-break own" style={{ insetInlineStart: 0, top: g.y(r) * z - 1, width: g.width * z, borderTopWidth: 1 }} />)}
      {ends?.cols.map((c) => c >= view.c0 && c <= view.c1 && <div key={`page-${c}`} className="sg-break own" style={{ insetInlineStart: g.x(c) * z - 1, top: 0, height: g.height * z, borderInlineStartWidth: 1 }} />)}
      {g.info.rowBreaks?.map((r) => r >= view.r0 && r <= view.r1 && <div key={`row${r}`} className="sg-break" style={{ insetInlineStart: 0, top: g.y(r) * z - 1, width: g.width * z, borderTopWidth: 1.5 }} />)}
      {g.info.colBreaks?.map((c) => c >= view.c0 && c <= view.c1 && <div key={`col${c}`} className="sg-break" style={{ insetInlineStart: g.x(c) * z - 1, top: 0, height: g.height * z, borderInlineStartWidth: 1.5 }} />)}
      {picked}
      {picturesIn(part, false)}
      {charts.map((c, i) => {
        const box = chartDrag?.index === i ? chartDrag.box : c
        if (!reaches(box, part)) return null
        const on = selectedChart === i
        return (
          <div
            key={i}
            // The copy over the cells that scroll is the one that takes focus.
            ref={part ? undefined : (el) => {
              chartRefs.current[i] = el
            }}
            aria-hidden={part ? true : undefined}
            className={`sg-chart ${on ? 'on' : ''}`}
            tabIndex={-1}
            role="img"
            aria-label={c.title ? `Chart: ${c.title}` : 'Chart'}
            style={{ insetInlineStart: box.x * z, top: box.y * z, width: box.w * z, height: box.h * z }}
            onMouseDown={(e) => onChartDown(e, i, 'move')}
            onKeyDown={(e) => onChartKey(e, i)}
            onContextMenu={(e) => {
              e.preventDefault()
              e.stopPropagation()
              onSelectChart?.(i)
              onChartMenu?.(i, e.clientX, e.clientY)
            }}
          >
            <div className="sg-chart-scale" style={{ width: box.w, height: box.h, transform: `scale(${z})` }}>
              <LazyChartSvg chart={c} width={box.w} height={box.h} dark={dark} />
            </div>
            {on &&
              ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'].map((h) => (
                <span key={h} className={`sg-handle ${h}`} onMouseDown={(e) => onChartDown(e, i, h)} />
              ))}
          </div>
        )
      })}
      {picturesIn(part, true)}
      {selectedShapes.length > 0 && !writing && <LazyShapeFrames engine={engine} sheet={sheet} drags={drags} view={shapesNow} z={z} pointAt={pointAt} />}
      {writing && !part && <LazyShapeText key={writing.id} engine={engine} sheet={sheet} writing={writing} z={z} pointAt={pointAt} onEnd={() => {
        onWrite?.(null)
        shapeKeys.current?.focus({ preventScroll: true })
      }} />}
      {slicerActions &&
        pictures.map(
          (p) =>
            p.slicer &&
            p.html !== undefined &&
            reaches(p, part) && (
              <LazySlicerBox key={p.slicer} engine={engine} sheet={sheet} picture={p} html={darkHtml(p.html, dark, 'ink')} z={z} rtl={!!g.rtl} selected={selectedSlicer === p.slicer} copy={!!part} actions={slicerActions} />
            ),
        )}
      {notes.length > 0 && (
        <LazySheetNotes
          engine={engine}
          notes={notes}
          mediaVersion={engine.mediaVersion}
          g={g}
          z={z}
          active={noteOn}
          drag={noteDrag}
          reaches={(b) => reaches(b, part) && (!!part || (b.y < g.y(view.r1) && b.y + b.h > g.y(view.r0)))}
          onDrag={setNoteDrag}
          onPick={(c) => select([c.row, c.col], [c.row, c.col], false)}
          onMenu={(x, y) => onContextMenu?.(x, y)}
        />
      )}
      {resize && (
        <div
          className="sg-resize-guide"
          style={resize.kind === 'col' ? { insetInlineStart: (g.x(resize.index) + resize.size) * z, top: 0, width: 1, height: '100%' } : { top: (g.y(resize.index) + resize.size) * z, insetInlineStart: 0, height: 1, width: '100%' }}
        />
      )}
    </>
  )
  // In a held total row they go up from the cell, as there's no room under it. Another one's leave it uncovered.
  const cellTools = (part: Part, total?: HeldTotal) => {
    const has = (r: number, c: number) => partOf(r, c) === part && totalAt(r, c) === total
    const covered = (r: number, c: number) => !total && totals.some((t) => c >= t.c0 && c <= t.c1 && g.y(r + 1) * z > t.top && g.y(r) * z < t.top + t.height)
    const under: React.CSSProperties = total ? { insetInlineStart: curX, bottom: g.height * z - curY + 4 } : { insetInlineStart: curX, top: curY + curH + 4 }
    const idle = editing === null && !covered(fr, fc)
    return (
    <>
      {has(range.r1, range.c1) && !covered(range.r1, range.c1) && editing === null && !engine.readOnly && selectedChart === null && !selectedShapes.length && (
        <div
          className="sg-fill-handle"
          data-fill-handle=""
          aria-label="Fill handle"
          style={{ insetInlineStart: selX + selW, top: selY + selH }}
          onMouseEnter={() => {
            if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
          }}
          onMouseDown={onFillHandleDown}
        />
      )}
      {has(fr, fc) && (
        <>
          {idle && engine.cell?.kept && !engine.cell.validation?.prompt && (
            <div className="sg-prompt sg-kept" role="tooltip" style={under}>
              <span>Not recalculated. Writan can’t work out this formula or one it depends on, so it shows the value saved in the file.</span>
            </div>
          )}
          {idle && engine.cell?.validation?.prompt && (
            <div className="sg-prompt" role="tooltip" style={under}>
              {engine.cell.validation.promptTitle && <strong>{engine.cell.validation.promptTitle}</strong>}
              <span>{engine.cell.validation.prompt}</span>
            </div>
          )}
          {idle && engine.cell?.validation?.list && (
            <ValidationList
              key={engine.cell.address}
              items={engine.cell.validation.list}
              style={{ insetInlineStart: curX + curW + 1, top: curY }}
              height={curH}
              cellWidth={curW}
              onPick={(v) => {
                onCommit(v, 'none')
                inputRef.current?.focus({ preventScroll: true })
              }}
              onClose={() => inputRef.current?.focus({ preventScroll: true })}
            />
          )}
          {editing !== null &&
            editingHere &&
            createElement(parts ? PartsEditor : CellEditor, {
              hooks: editorHooks,
              value: editing,
              parts: parts!,
              family: (font) => engine.doc.cssFamily(font),
              px: (points) => Math.max(parts ? 6 : 11, points * (96 / 72) * z),
              // By side, as which way its text goes is its own.
              style: { [g.rtl ? 'right' : 'left']: curX, ...(total ? { bottom: g.height * z - curY - curH } : { top: curY }), minWidth: curW, minHeight: curH },
              size: engine.cell?.size ?? 11,
              onChange: onEdit,
              onCommit: (move) => onCommit(editing, move),
              onCancel: () => onEdit(null),
            })}
        </>
      )}
    </>
    )
  }
  const pane = (part: Exclude<Part, ''>, width: number, height: number, view: CellRange) => (
    <div className={`sg-pane ${part}`} data-page-colors={dark ? '' : undefined} style={{ width, height }} onMouseDown={onCellsDown}>
      <div className="sg-pane-clip">
        <PinnedCells engine={engine} sheet={sheet} g={g} z={z} dark={dark} end={{ r: part.includes('top') ? pinR : g.info.rows, c: part.includes('left') ? pinC : g.info.cols }} view={view} />
        {marks(part, view)}
      </div>
      {!(g.info.totals && part === 'left') && cellTools(part)}
    </div>
  )

  // A total row held at the bottom covers only its table's columns, so what's beside the table still shows. The
  // wrapper reaches from as high as the row goes to its own place, and the row sticks to the bottom inside it.
  const firstCol = g.shownCol(pinC ? 0 : c0, 1)
  const held = totals.map((t) => {
    const piece = (from: number, to: number, left: boolean) => {
      const [width, typing] = [(g.x(to) - g.x(from)) * z, typedInHeld.current && inTotal(t, fr, fc)]
      // The last column in view counts too, however much of it shows.
      const seen = { c0: Math.max(from, left ? 0 : c0), c1: Math.min(to, left ? to : c1 + 1) }
      if (width <= 0 || (seen.c0 >= seen.c1 && !typing)) return null
      const all = { insetInlineStart: -g.x(from) * z, top: -g.y(t.row) * z, width: g.width * z, height: g.height * z }
      const x = g.x(from) * z + HEAD_W
      return (
        <div className={`sg-pane total ${left ? 'left' : ''} ${left && to === pinC ? 'edge' : ''}`} data-page-colors={dark ? '' : undefined} style={{ width, height: t.height, marginInlineStart: x, insetInlineStart: left ? x : undefined }} onMouseDown={onCellsDown}>
          <div className="sg-pane-clip">
            <div className="sg-over" style={all}>
              <PinnedCells engine={engine} sheet={sheet} g={g} z={z} dark={dark} end={{ r: t.row + 1, c: left ? pinC : g.info.cols, from: t.row }} view={{ r0: t.row, r1: t.row + 1, c0: seen.c0, c1: Math.max(seen.c0, seen.c1) }} />
              {picked}
            </div>
          </div>
          <div className="sg-over" style={all}>{cellTools(left ? 'left' : '', t)}</div>
        </div>
      )
    }
    return (
      <div key={t.index} className={`sg-held${filling ? ' filling' : ''}`} style={{ top: HEAD_H + t.highest, height: t.end - t.highest }}>
        {t.c1 >= pinC && piece(Math.max(t.c0, pinC), t.c1 + 1, false)}
        {t.c0 < pinC && piece(t.c0, Math.min(t.c1 + 1, pinC), true)}
        {firstCol !== null && firstCol >= t.c0 && firstCol <= t.c1 && (
          <div className="sg-rowheads" style={{ height: t.height }}>
            <div className="sg-over" style={{ insetInlineStart: 0, top: -g.y(t.row) * z }}>{rowHead(t.row)}</div>
          </div>
        )}
      </div>
    )
  })
  // The scrollbar would take the clicks on it.
  const barAbove = Math.round(Math.max(0, ...totals.map((t) => view.top + viewH - t.top).filter((n, i) => n <= totals[i].height + 0.5))) || undefined
  // With a total row to hold, they're over that too.
  const tools = cellTools('')

  return (
    <>
    <Outline engine={engine} sheet={sheet} g={g} z={z} pinned={[pinR, pinC]} scroller={scroller} view={{ r0, r1, c0, c1 }} />
    <div className={`sg-scroller ${usePainting(engine, !engine.readOnly)}`} dir={g.rtl ? 'rtl' : 'ltr'} data-bar-above={barAbove} style={outlineW || outlineH ? { insetInlineStart: outlineW, top: outlineH } : undefined} ref={scroller} onMouseMove={onHoverCell && hover} onMouseLeave={() => onHoverCell?.(null)} onScroll={() => onHoverCell?.(null)} onContextMenu={(e) => {
      // The cell being typed in keeps the web view's menu, with its spelling corrections.
      if ((e.target as Element).closest('.sg-editor')) return
      e.preventDefault()
      const at = cellAt(e)
      if (!(inSel(at[0], range.r0, range.r1) && inSel(at[1], range.c0, range.c1))) select(at, at, clicked(at))
      onContextMenu?.(e.clientX, e.clientY)
    }}>
      <div className={`sg-space${pinR || pinC || g.info.totals ? ' frozen' : ''}`} style={{ width: g.width * z + HEAD_W, height: g.height * z + HEAD_H }}>
        <div className="sg-corner" onMouseDown={(e) => {
          if (e.button !== 0) return keepKeys(e)
          e.preventDefault()
          select([g.info.rows - 1, g.info.cols - 1], [0, 0], false)
        }} onContextMenu={onCornerMenu} />
        <div className="sg-colheads" style={{ width: g.width * z }}>{cols.map(colHead)}</div>
        <div className="sg-rowheads" style={{ height: g.height * z }}>{rows.map(rowHead)}</div>
        <div className={`sg-body${filling ? ' filling' : ''}`} data-page-colors={dark ? '' : undefined} style={{ width: g.width * z, height: g.height * z }} onMouseDown={onCellsDown}>
          <div className="sg-cells" ref={cellsRef} style={{ width: g.width, height: g.height, transform: `scale(${z})` }} />
          {marks('', { r0, r1, c0, c1 })}
          {!g.info.totals && tools}
        </div>
        {(pinR > 0 || pinC > 0) && (
          <div className={`sg-pins${filling ? ' filling' : ''}`}>
            {pinR > 0 && pane('top', g.width * z, pinH, { r0: 0, r1: pinR, c0, c1 })}
            {pinC > 0 && pane('left', pinW, g.height * z, { r0, r1, c0: 0, c1: pinC })}
            {pinR > 0 && pinC > 0 && pane('topleft', pinW, pinH, { r0: 0, r1: pinR, c0: 0, c1: pinC })}
            {pinC > 0 && <div className="sg-colheads" style={{ width: pinW }}>{Array.from({ length: pinC }, (_, c) => g.x(c + 1) > g.x(c) && colHead(c))}</div>}
            {pinR > 0 && <div className="sg-rowheads" style={{ height: pinH }}>{Array.from({ length: pinR }, (_, r) => g.y(r + 1) > g.y(r) && rowHead(r))}</div>}
          </div>
        )}
        {held}
        {g.info.totals && <div className="sg-over tools" data-page-colors={dark ? '' : undefined} style={{ width: g.width * z, height: g.height * z }}>{tools}</div>}
        {g.info.totals && pinC > 0 && (
          <div className="sg-pins">
            <div className="sg-over" data-page-colors={dark ? '' : undefined} style={{ width: pinW, height: g.height * z }}>{cellTools('left')}</div>
          </div>
        )}
        {/* Has the keyboard while a picture or shape is selected. */}
        <div ref={shapeKeys} className="sg-shape-keys" tabIndex={-1} role="group" aria-label={selectedShapes.length ? pictures.filter((p) => selectedShapes.includes(p.id)).map((p) => p.name ?? 'Shape').join(', ') : undefined} aria-hidden={!selectedShapes.length} onKeyDown={onShapeKey} onCopy={(e) => onCopyShapes(e, false)} onCut={(e) => onCopyShapes(e, true)} onPaste={(e) => void pasteShapes(e)} />
        <textarea
          ref={inputRef}
          className="sg-input"
          data-engine-input=""
          aria-label="Cells"
          // With a cell that stays put it's in view too, so a key typed there doesn't scroll the grid to it.
          style={{ insetInlineStart: curX + HEAD_W + (fc < pinC ? view.left : 0), top: (totalAt(fr, fc)?.top ?? curY + (fr < pinR ? view.top : 0)) + HEAD_H }}
          onKeyDown={onKeyDown}
          onKeyUp={endCutGesture}
          onBlur={endCutGesture}
          onCompositionEnd={(e) => {
            const v = e.data
            ;(e.target as HTMLTextAreaElement).value = ''
            if (v) onEdit(v)
          }}
          onCopy={(e) => onCopy(e, false)}
          onCut={(e) => onCopy(e, true)}
          onPaste={onPaste}
        />
      </div>
    </div>
    </>
  )
})

interface CellEditorProps {
  value: string
  style: React.CSSProperties
  /** The cell's font size in points, and what points are on the screen. */
  size: number
  px: (points: number) => number
  family: (font: string) => string
  hooks?: EditorHooks
  onChange: (v: string) => void
  onCommit: (move: 'down' | 'right' | 'up' | 'left' | 'none') => void
  onCancel: () => void
}

export const LOOK_KEYS: Record<string, 'bold' | 'italic' | 'underline' | undefined> = { b: 'bold', i: 'italic', u: 'underline' }

/** Enter and Tab commit and move, and Escape cancels. True for Enter with a key that makes it a new line. */
function editorKey(e: React.KeyboardEvent, { hooks, onCommit, onCancel }: Pick<CellEditorProps, 'hooks' | 'onCommit' | 'onCancel'>): boolean {
  // Enter and Escape are the input method's while it's open.
  if (e.nativeEvent.isComposing || e.keyCode === 229) return false
  if (e.key === 'Enter' && (e.altKey || (isMac ? false : e.ctrlKey))) return true
  if (e.key === 'Enter' || e.key === 'Tab') onCommit(e.key === 'Tab' ? (e.shiftKey ? 'left' : 'right') : e.shiftKey ? 'up' : 'down')
  else if (e.key === 'Escape') onCancel()
  else {
    const look = (isMac ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey && LOOK_KEYS[e.key.toLowerCase()]
    if (!look) return false
    hooks?.onLook?.(look)
  }
  e.preventDefault()
  return false
}

/** The box typed into on a cell whose text has parts that look different. */
function PartsEditor({ parts, style, px, family, hooks, onCommit, onCancel }: CellEditorProps & { parts: CellParts }) {
  const css = (look: TextLook) => ({
    ...lookCss(look, look.size ? `${px(look.size) * (look.vert ? 0.7 : 1)}px` : undefined, look.color && pageColor(plainColor(look.color), 'ink')),
    fontFamily: look.font && family(look.font),
  })
  return (
    <LazyRichText
      className="sg-editor"
      dir="auto"
      data-engine-input=""
      aria-label="Cell text"
      style={{ ...style, ...css(parts.base) }}
      spellCheck={false}
      runs={parts.runs}
      at={parts.at}
      css={css}
      onMouseDown={(e) => e.stopPropagation()}
      onChange={(runs, at) => hooks?.onParts?.(runs, at)}
      onSelect={(_, at) => hooks?.onLetters?.(at)}
      onKeyDown={(e, insert) => {
        const key = e.key.toLowerCase()
        if ((isMac ? e.metaKey : e.ctrlKey) && !e.altKey && (key === 'z' || key === 'y')) {
          e.preventDefault()
          hooks?.onHistory?.(key === 'z' && !e.shiftKey)
        } else if (editorKey(e, { hooks, onCommit, onCancel })) {
          e.preventDefault()
          insert('\n')
        }
        e.stopPropagation()
        return true
      }}
    />
  )
}

/** The box typed into on the cell itself. */
function CellEditor({ value, style, size, px, hooks, onChange, onCommit, onCancel }: CellEditorProps) {
  const ref = useRef<HTMLTextAreaElement>(null)
  // A formula isn't prose.
  const prose = !value.trimStart().startsWith('=')
  const nativeSpelling = useFieldSpelling(ref, () => !ref.current?.value.trimStart().startsWith('='), value)
  // Focused before the next key arrives, so a fast typist's second letter lands here.
  useLayoutEffect(() => {
    const el = ref.current!
    el.focus({ preventScroll: true })
    el.setSelectionRange(el.value.length, el.value.length)
    hooks?.onFocus(el)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  return (
    <textarea
      ref={ref}
      className="sg-editor"
      dir="auto"
      data-engine-input=""
      value={value}
      style={{ ...style, fontSize: px(size) }}
      spellCheck={nativeSpelling && prose}
      onMouseDown={(e) => e.stopPropagation()}
      onFocus={(e) => hooks?.onFocus(e.currentTarget)}
      onSelect={(e) => hooks?.onCaret(e.currentTarget)}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (hooks?.onKeyDown(e)) {
          e.stopPropagation()
          return
        }
        if (!editorKey(e, { hooks, onCommit, onCancel })) e.stopPropagation()
      }}
    />
  )
}

/** The drop-down arrow beside a cell whose data validation is a list, and the list it opens. */
function ValidationList({
  items,
  style,
  height,
  cellWidth,
  onPick,
  onClose,
}: {
  items: string[]
  style: React.CSSProperties
  height: number
  cellWidth: number
  onPick: (v: string) => void
  onClose: () => void
}) {
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const away = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', away)
    return () => document.removeEventListener('mousedown', away)
  }, [open])
  return (
    <div
      ref={box}
      className="sg-dropdown"
      style={style}
      onMouseDown={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || !open) return
        e.preventDefault()
        e.stopPropagation()
        setOpen(false)
        onClose()
      }}
    >
      <button type="button" className="sg-dropdown-button" aria-label="Choose a value" aria-expanded={open} style={{ height }} onClick={() => setOpen(!open)}>
        ▾
      </button>
      {open && (
        <ul className="sg-dropdown-list" role="listbox" style={{ insetInlineStart: -cellWidth - 1, minWidth: Math.max(120, cellWidth + 19) }}>
          {items.map((v, i) => (
            <li
              key={i}
              role="option"
              aria-selected={false}
              onClick={() => {
                setOpen(false)
                onPick(v)
              }}
            >
              {v}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
