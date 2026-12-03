// The spreadsheet grid: cells drawn by the engine a block at a time as the view scrolls, column
// letters and row numbers that stay in view, the selection, and typing into cells.

import { GripHorizontal } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { PeerBox, together } from '../../collab/cursors'
import { usePlaces } from '../../collab/session'
import { isMac, isMobile } from '../../lib/platform'
import { ChartSvg } from './Chart'
import type { ChartView, SheetsEngine } from './engine'
import { columnName } from './engine'
import { EXCEL_LINK_CLIPBOARD, selectionToA1 } from '../../links/excelLinks'
import './grid.css'

const HEAD_W = 46
const HEAD_H = 22
/** Rows and columns drawn beyond the view on each side. */
const MARGIN_ROWS = 20
const MARGIN_COLS = 6
const SHEETS_CLIPBOARD = 'application/x-writan-sheets'
/** A phone's strip at the grid's foot that the home indicator covers, in screen pixels. */
const CHART_FOOT = 28
/** How far a chart's handles and the margin around them reach past its box, in screen pixels. */
const CHART_REACH = 14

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
  charts?: ChartView[]
  selectedChart?: number | null
  /** Source cell bounds of the selected chart, shown as a subtle dashed outline on mobile. */
  chartSourceRange?: { r0: number; c0: number; r1: number; c1: number } | null
  onSelectChart?: (index: number | null) => void
  onChartMenu?: (index: number, x: number, y: number) => void
  workbookSource?: { tabId: string; name: string; path: string | null }
  /**
   * A phone or tablet: the screen's y above which the grid can be seen while a cell is edited (the
   * top of the bar docked above the keyboard). The edited cell is kept above it.
   */
  visibleBottom?: number | null
  /** Active Find query and matches on this sheet, to highlight matched substrings inside cells. */
  findHighlight?: { query: string; matches: { row: number; col: number }[]; current: { row: number; col: number } | null } | null
}

export interface EditorHooks {
  onFocus: (el: HTMLTextAreaElement | HTMLInputElement) => void
  onCaret: (el: HTMLTextAreaElement | HTMLInputElement) => void
  /** Keys the suggestions want first; true when handled. */
  onKeyDown: (e: React.KeyboardEvent) => boolean
}

type Box = { x: number; y: number; w: number; h: number }
type ClipboardData = { text: string; spreadsheet: string | null }

export function Grid({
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
  charts = [],
  selectedChart = null,
  chartSourceRange = null,
  onSelectChart,
  onChartMenu,
  workbookSource,
  visibleBottom = null,
  findHighlight = null,
}: Props) {
  const scroller = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  // The hidden field that takes typing for the selected cell. On a phone or tablet, focusing it
  // brings the keyboard up, so there a tap only selects: a double tap or the formula bar edits.
  const focusInput = () => {
    if (!isMobile) inputRef.current?.focus({ preventScroll: true })
  }
  const keyboardCut = useRef<{ data?: ClipboardData } | null>(null)
  const cellsRef = useRef<HTMLDivElement>(null)
  const [view, setView] = useState({ left: 0, top: 0, w: 800, h: 600, bottomInset: 0 })
  const [, setTick] = useState(0)
  const drawn = useRef<{ key: string } | null>(null)
  const drag = useRef<
    | null
    | { kind: 'cells' | 'cols' | 'rows' | 'point'; from: [number, number] }
    | { kind: 'resizeCol' | 'resizeRow'; index: number; start: number; size: number }
    | { kind: 'chart'; index: number; handle: string; x: number; y: number; box: Box }
  >(null)
  // A chart being moved or resized: its box so far, in grid pixels.
  const [chartDrag, setChartDrag] = useState<{ index: number; box: Box } | null>(null)
  const chartBox = useRef<Box | null>(null)
  const chartRefs = useRef<(HTMLDivElement | null)[]>([])
  const [resize, setResize] = useState<{ kind: 'col' | 'row'; index: number; size: number } | null>(null)
  const [draggingRange, setDraggingRange] = useState(false)

  useEffect(() => engine.subscribe(() => setTick((t) => t + 1)), [engine])
  // Where everyone else is, while the workbook is shared.
  const places = usePlaces(engine)
  useEffect(() => {
    if (active && editing === null) focusInput()
  }, [active, editing, engine])

  const st = engine.state
  const sheet = st.sheet
  const g = engine.geometryOf(sheet)
  const z = zoom

  useLayoutEffect(() => {
    const el = scroller.current!
    const measure = () => {
      if (el.clientWidth === 0 || el.clientHeight === 0) return
      const bottomInset = isMobile ? Math.max(0, window.innerHeight - el.getBoundingClientRect().bottom) : 0
      setView({ left: el.scrollLeft, top: el.scrollTop, w: el.clientWidth, h: el.clientHeight, bottomInset })
    }
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    let frame = 0
    const onScroll = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(measure)
    }
    el.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      ro.disconnect()
      el.removeEventListener('scroll', onScroll)
      cancelAnimationFrame(frame)
    }
  }, [])

  // A phone's room for a new chart (engine.ts): the cells in view, less the letters, the home
  // indicator's strip and the reach of the handles above and below. Count clearance already
  // outside the scrollport toward the chart's bottom margin.
  const chartFoot = Math.max(0, CHART_FOOT - view.bottomInset)
  if (isMobile) engine.chartRoom = Math.max(120, (view.h - HEAD_H - chartFoot - 2 * CHART_REACH) / z)

  // The visible cell bounds in view.
  const r0 = Math.max(0, g.rowAt(view.top / z))
  const r1 = Math.min(g.info.rows, g.rowAt((view.top + view.h) / z))
  const c0 = Math.max(0, g.colAt(view.left / z))
  const c1 = Math.min(g.info.cols, g.colAt((view.left + view.w) / z))
  // Draw again only when the viewport moves past what's drawn, or the sheet/revision/find changes.
  useLayoutEffect(() => {
    const el = cellsRef.current
    if (!el) return
    const findKey = findHighlight
      ? `${findHighlight.query}|${findHighlight.matches.length}|${findHighlight.current?.row ?? -1}:${findHighlight.current?.col ?? -1}`
      : ''
    const key = `${sheet}:${engine.revision}:${findKey}`
    const block = drawn.current as (null | { key: string; r0: number; r1: number; c0: number; c1: number })
    const inside = block && block.key === key && r0 >= block.r0 && r1 <= block.r1 && c0 >= block.c0 && c1 <= block.c1
    if (inside) return
    // Pad once around the viewport so small scrolls reuse the painted DOM block.
    const br0 = Math.max(0, r0 - MARGIN_ROWS)
    const br1 = Math.min(g.info.rows, r1 + MARGIN_ROWS)
    const bc0 = Math.max(0, c0 - MARGIN_COLS)
    const bc1 = Math.min(g.info.cols, c1 + MARGIN_COLS)
    el.innerHTML = engine.paint(sheet, br0, br1, bc0, bc1, isMobile)
    if (findHighlight && findHighlight.matches.length) highlightGridMatches(el, g, findHighlight)
    drawn.current = { key, r0: br0, r1: br1, c0: bc0, c1: bc1 } as never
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
  const [fr, fc] = st.focus
  const curX = g.x(fc) * z
  const curY = g.y(fr) * z
  const curW = (g.x(fc + 1) - g.x(fc)) * z
  const curH = (g.y(fr + 1) - g.y(fr)) * z

  /** How much of the grid's foot is hidden on a phone: keyboard + docked bar, bottom sheet, visible bottom pill, or home indicator. */
  const hiddenBelow = () => {
    const el = scroller.current
    if (!el || !isMobile) return 0
    const box = el.getBoundingClientRect()
    let foot = box.bottom
    if (visibleBottom !== null && editing !== null) {
      foot = Math.min(foot, visibleBottom)
    } else {
      for (const sel of ['.workbench > .pane.left', '.workbench > .pane.right']) {
        const r = document.querySelector<HTMLElement>(sel)?.getBoundingClientRect()
        if (r && r.height && r.top > box.top + box.height * 0.2 && r.width > window.innerWidth * 0.6) foot = Math.min(foot, r.top)
      }
      const pill = document.querySelector<HTMLElement>('.m-pill')
      if (pill && !pill.closest('.m-shell[data-pill-hidden]')) {
        const pr = pill.getBoundingClientRect()
        const op = parseFloat(getComputedStyle(pill.closest('.m-pill-wrap') ?? pill).opacity)
        if (pr.height && op > 0.1 && pr.top > window.innerHeight / 2) foot = Math.min(foot, pr.top - 8)
      }
      const home = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--m-home-inset')) || 0
      foot = Math.min(foot, window.innerHeight - home - 4)
    }
    return Math.max(0, Math.min(el.clientHeight - HEAD_H - 8, box.bottom - foot))
  }
  /** Keeps the focused cell in view. */
  const reveal = (r: number, c: number) => {
    const el = scroller.current!
    const x = g.x(c) * z
    const y = g.y(r) * z
    const w = (g.x(c + 1) - g.x(c)) * z
    const h = (g.y(r + 1) - g.y(r)) * z
    // While editing on a phone, room under the cell for the formula's hint above the keyboard,
    // when the screen has it.
    const hidden = hiddenBelow()
    const extra = hidden && editing !== null ? Math.min(80, Math.max(12, (el.clientHeight - hidden - HEAD_H) / 3)) : 0
    const seen = el.clientHeight - hidden - extra
    if (x < el.scrollLeft) el.scrollLeft = x
    else if (x + w > el.scrollLeft + el.clientWidth - HEAD_W) el.scrollLeft = x + w - el.clientWidth + HEAD_W
    if (y < el.scrollTop) el.scrollTop = y
    else if (y + h > el.scrollTop + seen - HEAD_H) el.scrollTop = y + h - seen + HEAD_H
  }
  // On a phone, the cell being edited stays above the keyboard as it comes up, and as Return moves on.
  const editingCell = isMobile && editing !== null && editingHere ? `${sheet}:${fr}:${fc}` : null
  useEffect(() => {
    if (editingCell) reveal(fr, fc)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editingCell, visibleBottom])

  const select = (anchor: [number, number], focus: [number, number], scroll = true) => {
    if (editing !== null) onCommit(editing, 'none')
    const clamp = (p: [number, number]): [number, number] => [Math.max(0, Math.min(g.info.rows - 1, p[0])), Math.max(0, Math.min(g.info.cols - 1, p[1]))]
    engine.run({ cmd: 'select', sheet, anchor: clamp(anchor), focus: clamp(focus) })
    if (scroll) reveal(...clamp(focus))
  }

  // ── Pointer
  const cellAt = (e: { clientX: number; clientY: number }): [number, number] => {
    const r = cellsRef.current!.getBoundingClientRect()
    return [g.rowAt((e.clientY - r.top) / z), g.colAt((e.clientX - r.left) / z)]
  }
  const onCellsDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    // Typing a formula: the click puts the cell's reference into it, and the editor keeps focus.
    // Shift-click stretches the reference to the cell, and ⌘-click (Ctrl on Windows) adds another, as in Excel.
    if (editing !== null && canPoint?.()) {
      const at = cellAt(e)
      const from = onPoint?.(at, at, e.shiftKey ? 'extend' : (isMac ? e.metaKey : e.ctrlKey) ? 'add' : 'replace') ?? at
      drag.current = { kind: 'point', from }
      return
    }
    onSelectChart?.(null)
    focusInput()
    const at = cellAt(e)
    // A second tap on the selected cell edits it, as in Numbers (a phone has no double click to rely on).
    // While the keyboard is up, a tap on another cell puts what was typed in and edits that one.
    const again = isMobile && !e.shiftKey && ((st.anchor[0] === at[0] && st.anchor[1] === at[1] && st.focus[0] === at[0] && st.focus[1] === at[1]) || editing !== null)
    if (e.detail >= 2 || again) {
      select(at, at)
      onEdit(engine.cell?.input ?? '')
      return
    }
    if (e.shiftKey) select(st.anchor, at)
    else select(at, at)
    drag.current = { kind: 'cells', from: e.shiftKey ? st.anchor : at }
  }
  const onColHeadDown = (e: React.MouseEvent, c: number) => {
    if (e.button !== 0) return
    e.preventDefault()
    focusInput()
    const edge = (e.target as HTMLElement).dataset.edge
    if (edge) {
      const col = Number(edge)
      drag.current = { kind: 'resizeCol', index: col, start: e.clientX, size: g.x(col + 1) - g.x(col) }
      setResize({ kind: 'col', index: col, size: g.x(col + 1) - g.x(col) })
      return
    }
    // A phone keeps the column's first cell as the one shown, and the view where it is.
    if (isMobile) select([g.info.rows - 1, c], [0, c], false)
    else select([0, e.shiftKey ? st.anchor[1] : c], [g.info.rows - 1, c])
    drag.current = { kind: 'cols', from: [0, c] }
  }
  const onRowHeadDown = (e: React.MouseEvent, r: number) => {
    if (e.button !== 0) return
    e.preventDefault()
    focusInput()
    const edge = (e.target as HTMLElement).dataset.edge
    if (edge) {
      const row = Number(edge)
      drag.current = { kind: 'resizeRow', index: row, start: e.clientY, size: g.y(row + 1) - g.y(row) }
      setResize({ kind: 'row', index: row, size: g.y(row + 1) - g.y(row) })
      return
    }
    if (isMobile) select([r, g.info.cols - 1], [r, 0], false)
    else select([e.shiftKey ? st.anchor[0] : r, 0], [r, g.info.cols - 1])
    drag.current = { kind: 'rows', from: [r, 0] }
  }
  const dragCtxRef = useRef<{ z: number; sheet: number; g: typeof g; cellAt: typeof cellAt; select: typeof select; onPoint: typeof onPoint }>({
    z,
    sheet,
    g,
    cellAt,
    select,
    onPoint,
  })
  dragCtxRef.current = { z, sheet, g, cellAt, select, onPoint }
  useEffect(() => {
    let raf = 0
    let lastCell: [number, number] | null = null
    let lastEvent: MouseEvent | null = null
    const flushDrag = () => {
      raf = 0
      const e = lastEvent
      const d = drag.current
      if (!e || !d) return
      const { z: curZ, g: curG, cellAt: curCellAt, select: curSelect, onPoint: curOnPoint } = dragCtxRef.current
      if (d.kind === 'resizeCol' || d.kind === 'resizeRow') {
        const delta = ((d.kind === 'resizeCol' ? e.clientX : e.clientY) - d.start) / curZ
        setResize({ kind: d.kind === 'resizeCol' ? 'col' : 'row', index: d.index, size: Math.max(4, d.size + delta) })
        return
      }
      if (d.kind === 'chart') {
        const dx = (e.clientX - d.x) / curZ
        const dy = (e.clientY - d.y) / curZ
        const b = { ...d.box }
        if (d.handle === 'move') {
          b.x = Math.max(0, b.x + dx)
          b.y = Math.max(0, b.y + dy)
        } else {
          if (d.handle.includes('e')) b.w = Math.max(40, b.w + dx)
          if (d.handle.includes('s')) b.h = Math.max(40, b.h + dy)
          if (d.handle.includes('w')) {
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
      const at = curCellAt(e)
      if (lastCell && lastCell[0] === at[0] && lastCell[1] === at[1]) return
      lastCell = at
      if (d.kind === 'cells') curSelect(d.from, at)
      else if (d.kind === 'cols') curSelect([0, d.from[1]], [curG.info.rows - 1, at[1]])
      else curSelect([d.from[0], 0], [at[0], curG.info.cols - 1])
    }
    const move = (e: MouseEvent) => {
      if (!drag.current) return
      lastEvent = e
      if (!raf) raf = requestAnimationFrame(flushDrag)
    }
    const up = () => {
      if (raf) {
        cancelAnimationFrame(raf)
        flushDrag()
      }
      lastCell = null
      lastEvent = null
      const d = drag.current
      drag.current = null
      const { sheet: curSheet } = dragCtxRef.current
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
        setResize((r) => {
          if (r) engine.run(r.kind === 'col' ? { cmd: 'columnWidth', sheet: curSheet, col: r.index, px: Math.round(r.size) } : { cmd: 'rowHeight', sheet: curSheet, row: r.index, px: Math.round(r.size) })
          return null
        })
      }
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
    // A finger moving a chart sends no mouse events.
    if (isMobile) {
      window.addEventListener('pointermove', move)
      window.addEventListener('pointerup', up)
      window.addEventListener('pointercancel', up)
    }
    return () => {
      if (raf) cancelAnimationFrame(raf)
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
    }
  }, [engine])

  // ── Touch: a finger selects a range by dragging the selection's corner handles, by dragging
  // from the selected cell, or along the column letters or row numbers. Elsewhere it scrolls.
  const touch = useRef<null | {
    id: number
    kind: 'cells' | 'cols' | 'rows'
    /** The fixed corner of the range (for headers, the column or row the finger started on). */
    from: [number, number]
    x: number
    y: number
    offset?: { x: number; y: number }
    moved: boolean
    last: { clientX: number; clientY: number }
  }>(null)
  const autoScroll = useRef(0)
  const touchCtx = useRef({ cellAt, select, g, hiddenBelow })
  touchCtx.current = { cellAt, select, g, hiddenBelow }
  /** Selects from the drag's fixed corner to the cell under the finger. */
  const touchSelect = () => {
    const t = touch.current
    if (!t) return
    const { cellAt: at0, select: sel, g: geo } = touchCtx.current
    const at = t.offset ? at0({ clientX: t.last.clientX + t.offset.x, clientY: t.last.clientY + t.offset.y }) : at0(t.last)
    if (t.kind === 'cells') sel(t.from, at, false)
    else if (t.kind === 'cols') sel([geo.info.rows - 1, t.from[1]], [0, at[1]], false)
    else sel([t.from[0], geo.info.cols - 1], [at[0], 0], false)
  }
  /** Scrolls while the finger is near an edge of the grid, so a range can run past the screen. */
  const stepAutoScroll = () => {
    autoScroll.current = 0
    const t = touch.current
    const el = scroller.current
    if (!t || !t.moved || !el) return
    const r = el.getBoundingClientRect()
    const foot = touchCtx.current.hiddenBelow()
    const zone = 36
    const pull = (d: number) => (d < zone ? Math.ceil(((zone - Math.max(0, d)) / zone) * 14) : 0)
    const dx = t.kind === 'rows' ? 0 : pull(r.right - t.last.clientX) - pull(t.last.clientX - (r.left + HEAD_W))
    const dy = t.kind === 'cols' ? 0 : pull(r.bottom - foot - t.last.clientY) - pull(t.last.clientY - (r.top + HEAD_H))
    if (!dx && !dy) return
    const left = el.scrollLeft
    const top = el.scrollTop
    el.scrollLeft += dx
    el.scrollTop += dy
    if (el.scrollLeft !== left || el.scrollTop !== top) {
      touchSelect()
      autoScroll.current = requestAnimationFrame(stepAutoScroll)
    }
  }
  useEffect(() => () => cancelAnimationFrame(autoScroll.current), [])
  const onTouchDown = (e: React.PointerEvent, kind: 'cells' | 'cols' | 'rows', from: [number, number], offset?: { x: number; y: number }) => {
    if (!isMobile || e.pointerType === 'mouse' || touch.current || editing !== null) return
    touch.current = { id: e.pointerId, kind, from, offset, x: e.clientX, y: e.clientY, moved: false, last: { clientX: e.clientX, clientY: e.clientY } }
  }
  const onTouchMove = (e: PointerEvent) => {
    const t = touch.current
    if (!t || t.id !== e.pointerId) return
    t.last = { clientX: e.clientX, clientY: e.clientY }
    if (!t.moved) {
      if (Math.hypot(e.clientX - t.x, e.clientY - t.y) < 6) return
      t.moved = true
      setDraggingRange(true)
      onSelectChart?.(null)
    }
    touchSelect()
    if (!autoScroll.current) autoScroll.current = requestAnimationFrame(stepAutoScroll)
  }
  const onTouchUp = (e: PointerEvent) => {
    if (touch.current?.id !== e.pointerId) return
    touch.current = null
    setDraggingRange(false)
    cancelAnimationFrame(autoScroll.current)
    autoScroll.current = 0
  }
  // On the window: the header a drag started on can scroll out of view and go.
  const touchMoves = useRef({ onTouchMove, onTouchUp })
  touchMoves.current = { onTouchMove, onTouchUp }
  useEffect(() => {
    if (!isMobile) return
    const move = (e: PointerEvent) => touchMoves.current.onTouchMove(e)
    const up = (e: PointerEvent) => touchMoves.current.onTouchUp(e)
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
    return () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
    }
  }, [])
  const touchHandlers = (kind: 'cells' | 'cols' | 'rows', from: () => [number, number]) =>
    isMobile ? { onPointerDown: (e: React.PointerEvent) => onTouchDown(e, kind, from()) } : {}

  const onRangeHandleDown = (e: React.PointerEvent) => {
    const el = scroller.current
    if (!el || e.pointerType === 'mouse' || touch.current) return
    const view = el.getBoundingClientRect()
    const x0 = view.left + HEAD_W + selX - el.scrollLeft
    const y0 = view.top + HEAD_H + selY - el.scrollTop
    const x1 = x0 + selW
    const y1 = y0 + selH
    const topLeftVisible = x0 >= view.left + HEAD_W && y0 >= view.top + HEAD_H
    const bottomRightVisible = x1 >= view.left + HEAD_W && y1 >= view.top + HEAD_H
    const d0 = Math.hypot(e.clientX - x0, e.clientY - y0)
    const d1 = Math.hypot(e.clientX - x1, e.clientY - y1)
    const start = topLeftVisible && (!bottomRightVisible || d0 <= d1)
    // Start from just inside the handle's cell, even if the finger landed beside the dot.
    onTouchDown(e, 'cells', start ? [range.r1, range.c1] : [range.r0, range.c0], {
      x: (start ? x0 + 1 : x1 - 1) - e.clientX,
      y: (start ? y0 + 1 : y1 - 1) - e.clientY,
    })
  }

  // ── Keyboard (while not editing a cell)
  const endCutGesture = () => {
    keyboardCut.current = null
  }
  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing) return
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
    const [r, c] = st.focus
    const step = (dr: number, dc: number) => {
      // ⌘-arrow goes to the edge of the sheet's used cells, roughly as Excel does.
      if (mod) {
        const nr = dr ? (dr > 0 ? g.info.content[0] - 1 : 0) : r
        const nc = dc ? (dc > 0 ? g.info.content[1] - 1 : 0) : c
        return e.shiftKey ? select(st.anchor, [Math.max(nr, 0), Math.max(nc, 0)]) : select([Math.max(nr, 0), Math.max(nc, 0)], [Math.max(nr, 0), Math.max(nc, 0)])
      }
      const next: [number, number] = [r + dr, c + dc]
      if (e.shiftKey) select(st.anchor, next)
      else select(next, next)
    }
    switch (e.key) {
      case 'ArrowUp':
        step(-1, 0)
        break
      case 'ArrowDown':
        step(1, 0)
        break
      case 'ArrowLeft':
        step(0, -1)
        break
      case 'ArrowRight':
        step(0, 1)
        break
      case 'Enter':
        step(e.shiftKey ? -1 : 1, 0)
        break
      case 'Tab':
        step(0, e.shiftKey ? -1 : 1)
        break
      case 'PageDown':
        step(Math.max(1, Math.floor(view.h / z / g.info.defaultHeight) - 1), 0)
        break
      case 'PageUp':
        step(-Math.max(1, Math.floor(view.h / z / g.info.defaultHeight) - 1), 0)
        break
      case 'Home':
        select([mod ? 0 : r, 0], [mod ? 0 : r, 0])
        break
      case 'Delete':
      case 'Backspace':
        engine.run({ cmd: 'clear', sheet, range: engine.range })
        break
      case 'F2':
        onEdit(engine.cell?.input ?? '')
        break
      default: {
        if (!mod || e.altKey) return
        const k = e.key.toLowerCase()
        if (k === 'z') engine.run({ cmd: e.shiftKey ? 'redo' : 'undo' })
        else if (k === 'y' && !isMac) engine.run({ cmd: 'redo' })
        else if (k === 'a') select([0, 0], [g.info.rows - 1, g.info.cols - 1])
        else if (k === 'b') engine.run({ cmd: 'format', sheet, range: engine.range, patch: { bold: !engine.cell?.bold } })
        else if (k === 'i') engine.run({ cmd: 'format', sheet, range: engine.range, patch: { italic: !engine.cell?.italic } })
        else if (k === 'u') engine.run({ cmd: 'format', sheet, range: engine.range, patch: { underline: !engine.cell?.underline } })
        else return
      }
    }
    e.preventDefault()
    e.stopPropagation()
  }

  // Typing on a cell starts editing it with what was typed.
  // (A native listener: React's onBeforeInput comes from textInput, without an inputType.)
  const onBeforeInput = (ev: InputEvent) => {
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
    let data = previous
    if (!data) {
      const { text, clipboard } = JSON.parse(engine.doc.copy(sheet, rr.r0, rr.c0, rr.r1, rr.c1, moveId)) as { text: string; clipboard: unknown }
      data = { text, spreadsheet: clipboard ? JSON.stringify(clipboard) : null }
    }
    e.preventDefault()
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
      engine.run({ cmd: 'cut', sheet, range: rr, moveId })
    }
  }
  const onPaste = (e: React.ClipboardEvent) => {
    const text = e.clipboardData.getData('text/plain')
    const clipboard = e.clipboardData.getData(SHEETS_CLIPBOARD)
    if (!text && !clipboard) return
    e.preventDefault()
    engine.run({ cmd: 'paste', sheet, range: engine.range, text, clipboard: clipboard || null })
  }

  // ── Charts
  const onChartDown = (e: React.MouseEvent, index: number, handle: string) => {
    if (e.button !== 0) return
    e.stopPropagation()
    e.preventDefault()
    if (editing !== null) onCommit(editing, 'none')
    onSelectChart?.(index)
    chartRefs.current[index]?.focus({ preventScroll: true })
    const c = charts[index]
    drag.current = { kind: 'chart', index, handle, x: e.clientX, y: e.clientY, box: { x: c.x, y: c.y, w: c.w, h: c.h } }
  }
  const onChartKey = (e: React.KeyboardEvent, index: number) => {
    const c = charts[index]
    const nudge = e.shiftKey ? 10 : 1
    const move = (dx: number, dy: number) => engine.run({ cmd: 'moveChart', sheet, index, x: Math.max(0, c.x + dx), y: Math.max(0, c.y + dy), w: c.w, h: c.h })
    const mod = isMac ? e.metaKey : e.ctrlKey
    if (e.key === 'Delete' || e.key === 'Backspace') {
      engine.run({ cmd: 'deleteChart', sheet, index })
      onSelectChart?.(null)
      focusInput()
    } else if (e.key === 'Escape') {
      onSelectChart?.(null)
      focusInput()
    } else if (e.key === 'ArrowLeft') move(-nudge, 0)
    else if (e.key === 'ArrowRight') move(nudge, 0)
    else if (e.key === 'ArrowUp') move(0, -nudge)
    else if (e.key === 'ArrowDown') move(0, nudge)
    else if (mod && !e.altKey && e.key.toLowerCase() === 'z') engine.run({ cmd: e.shiftKey ? 'redo' : 'undo' })
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  // A phone shows a chart just inserted whole, handles included, clear of the home indicator, the
  // floating tools at the foot and a sheet over the grid; or its top, when it's taller than that.
  // After the editor's own scroll to it (SheetEditor's, a frame after inserting it). A chart
  // picked by a tap stays where it is, as in Numbers.
  const chartCount = useRef(charts.length)
  const newChart = useRef<number | null>(null)
  useEffect(() => {
    if (charts.length > chartCount.current) newChart.current = charts.length - 1
    chartCount.current = charts.length
    if (!isMobile || selectedChart === null || selectedChart !== newChart.current) return
    newChart.current = null
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        const el = scroller.current
        const c = engine.chartsOf(engine.state.sheet)[selectedChart]
        if (!el || !c) return
        const box = el.getBoundingClientRect()
        let foot = box.bottom - chartFoot
        for (const sel of ['.m-pill-wrap', '.workbench > .pane.right']) {
          const r = document.querySelector(sel)?.getBoundingClientRect()
          // Only what lies across the grid's foot: a bottom sheet or the tools there, not a side panel or the top row.
          if (r && r.height && r.top > box.top + box.height / 2 && r.left < box.left + box.width / 2 && r.right > box.left + box.width / 2) foot = Math.min(foot, r.top)
        }
        const seenH = foot - box.top - HEAD_H
        const seenW = el.clientWidth - HEAD_W
        const top = c.y * z - CHART_REACH
        const bottom = (c.y + c.h) * z + CHART_REACH
        const left = c.x * z - CHART_REACH
        const right = (c.x + c.w) * z + CHART_REACH
        let y = el.scrollTop
        if (bottom - y > seenH) y = bottom - seenH
        if (top < y) y = top
        let x = el.scrollLeft
        if (right - x > seenW) x = right - seenW
        if (left < x) x = left
        if (Math.abs(y - el.scrollTop) > 1 || Math.abs(x - el.scrollLeft) > 1) el.scrollTo({ left: Math.max(0, x), top: Math.max(0, y), behavior: 'smooth' })
      })
    })
    return () => cancelAnimationFrame(frame)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedChart, charts.length, engine])

  // Keep focus on the selected chart (after undo, or when picked from elsewhere).
  useEffect(() => {
    if (selectedChart !== null && active) chartRefs.current[selectedChart]?.focus({ preventScroll: true })
  }, [selectedChart, active])

  // ── Headers in view
  const cols: number[] = []
  for (let c = c0; c < c1; c++) cols.push(c)
  const rows: number[] = []
  // rowAt clamps to the last row's index. Include its header once the whole row is in view.
  const rowEnd = isMobile && view.top + view.h >= HEAD_H + g.height * z ? g.info.rows : r1
  for (let r = r0; r < rowEnd; r++) rows.push(r)
  // A phone shows one selection at a time: while a chart is selected, the cells' isn't drawn.
  const chartPicked = isMobile && selectedChart !== null
  const inSel = (k: number, lo: number, hi: number) => k >= lo && k <= hi
  const headOn = (k: number, lo: number, hi: number) => !chartPicked && inSel(k, lo, hi)
  // A phone's handles at the selection's corners, as in Numbers, for dragging out a range.
  const handles = isMobile && editing === null && selectedChart === null && !findHighlight
  // Right-click on a header: keep a selection it is already part of, else select what it
  // stands for — all without revealing, so the menu opens where the click happened.
  const onCornerMenu = (e: React.MouseEvent) => {
    e.preventDefault()
    e.stopPropagation()
    if (!(range.r0 === 0 && range.r1 === g.info.rows - 1 && range.c0 === 0 && range.c1 === g.info.cols - 1)) select([0, 0], [g.info.rows - 1, g.info.cols - 1], false)
    onContextMenu?.(e.clientX, e.clientY)
  }
  const onColHeadMenu = (e: React.MouseEvent, c: number) => {
    e.preventDefault()
    e.stopPropagation()
    if (!(range.r0 === 0 && range.r1 === g.info.rows - 1 && inSel(c, range.c0, range.c1))) select([0, c], [g.info.rows - 1, c], false)
    onContextMenu?.(e.clientX, e.clientY)
  }
  const onRowHeadMenu = (e: React.MouseEvent, r: number) => {
    e.preventDefault()
    e.stopPropagation()
    if (!(range.c0 === 0 && range.c1 === g.info.cols - 1 && inSel(r, range.r0, range.r1))) select([r, 0], [r, g.info.cols - 1], false)
    onContextMenu?.(e.clientX, e.clientY)
  }

  return (
    <div className="sg-scroller" ref={scroller} onContextMenu={(e) => {
      e.preventDefault()
      const at = cellAt(e)
      if (!(inSel(at[0], range.r0, range.r1) && inSel(at[1], range.c0, range.c1))) select(at, at)
      onContextMenu?.(e.clientX, e.clientY)
    }}>
      <div className="sg-space" style={{ width: g.width * z + HEAD_W, height: g.height * z + HEAD_H }}>
        <div className="sg-corner" onMouseDown={(e) => {
          if (e.button !== 0) return
          e.preventDefault()
          select([0, 0], [g.info.rows - 1, g.info.cols - 1])
        }} onContextMenu={onCornerMenu} />
        <div className="sg-colheads" style={{ width: g.width * z }}>
          {cols.map((c) => (
            <div key={c} className={`sg-colhead ${headOn(c, range.c0, range.c1) ? 'on' : ''}`} style={{ left: g.x(c) * z, width: (g.x(c + 1) - g.x(c)) * z }} onMouseDown={(e) => onColHeadDown(e, c)} onContextMenu={(e) => onColHeadMenu(e, c)} {...touchHandlers('cols', () => [0, c])}>
              {columnName(c)}
              <span className="sg-edge" data-edge={c} />
            </div>
          ))}
        </div>
        <div className="sg-rowheads" style={{ height: g.height * z }}>
          {rows.map((r) => (
            <div key={r} className={`sg-rowhead ${headOn(r, range.r0, range.r1) ? 'on' : ''}`} style={{ top: g.y(r) * z, height: (g.y(r + 1) - g.y(r)) * z }} onMouseDown={(e) => onRowHeadDown(e, r)} onContextMenu={(e) => onRowHeadMenu(e, r)} {...touchHandlers('rows', () => [r, 0])}>
              {r + 1}
              <span className="sg-edge" data-edge={r} />
            </div>
          ))}
        </div>
        <div className="sg-body" style={{ width: g.width * z, height: g.height * z }} onMouseDown={onCellsDown}>
          <div className="sg-cells" ref={cellsRef} style={{ width: g.width, height: g.height, transform: `scale(${z})` }} />
          {/* A phone draws the outlines on the gridlines, never over a cell's text, and only one selection at a time: a selected chart's. */}
          {/* One cell on a phone is outlined, not tinted, so its own fill shows, as in Numbers; a range is tinted. */}
          {!chartPicked && <div className={`sg-sel${isMobile && selX === curX && selY === curY && selW === curW && selH === curH ? ' one' : ''}`} style={isMobile ? { left: selX - 0.5, top: selY - 0.5, width: selW + 1, height: selH + 1 } : { left: selX, top: selY, width: selW, height: selH }} />}
          {!chartPicked && <div className="sg-cur" style={isMobile ? { left: curX - 1, top: curY - 1, width: curW + 2, height: curH + 2, margin: 0 } : { left: curX, top: curY, width: curW, height: curH }} />}
          {/* A finger dragging from the selected cell selects from it, rather than scrolling. A tap goes through to the cell. */}
          {handles && <div className="sg-grab" style={{ left: curX, top: curY, width: curW, height: curH }} {...touchHandlers('cells', () => [fr, fc])} />}
          {peerRanges.map(({ peers, moves, item: [pr0, pc0, pr1, pc1] }) => (
            <PeerBox
              key={peers[0].client}
              peers={peers}
              moves={moves}
              below={pr0 === 0}
              style={{ left: g.x(pc0) * z, top: g.y(pr0) * z, width: (g.x(pc1 + 1) - g.x(pc0)) * z, height: (g.y(pr1 + 1) - g.y(pr0)) * z }}
            />
          ))}
          {refBoxes.map((b, i) => (
            <div
              key={`ref${i}`}
              className="sg-ref"
              style={{
                left: g.x(b.c0) * z,
                top: g.y(b.r0) * z,
                width: (g.x(b.c1 + 1) - g.x(b.c0)) * z,
                height: (g.y(b.r1 + 1) - g.y(b.r0)) * z,
                '--ref': b.color,
              } as React.CSSProperties}
            />
          ))}
          {engine.picturesOf(sheet).map((p, i) => {
            const src = engine.media.url(p.media)
            const [l, t, r, b] = p.crop ?? [0, 0, 0, 0]
            const iw = p.w / Math.max(0.01, 1 - l - r)
            const ih = p.h / Math.max(0.01, 1 - t - b)
            return (
              <div key={`pic${i}`} className="sg-picture" role="img" aria-label={p.name ?? 'Picture'} style={{ left: p.x * z, top: p.y * z, width: p.w * z, height: p.h * z }}>
                {src && <img src={src} alt="" draggable={false} style={{ left: -l * iw * z, top: -t * ih * z, width: iw * z, height: ih * z }} />}
              </div>
            )
          })}
          {editing === null && engine.cell?.validation?.prompt && (
            <div className="sg-prompt" role="tooltip" style={{ left: curX, top: curY + curH + 4 }}>
              {engine.cell.validation.promptTitle && <strong>{engine.cell.validation.promptTitle}</strong>}
              <span>{engine.cell.validation.prompt}</span>
            </div>
          )}
          {editing === null && engine.cell?.validation?.list && (
            <ValidationList
              key={engine.cell.address}
              items={engine.cell.validation.list}
              style={{ left: curX + curW + 1, top: curY }}
              height={curH}
              cellWidth={curW}
              onPick={(v) => {
                onCommit(v, 'none')
                focusInput()
              }}
              onClose={focusInput}
            />
          )}
          {/* Subtle dashed outline on the selected chart's source cells on mobile. */}
          {chartPicked && chartSourceRange && (
            <div
              className="sg-chart-source"
              style={{
                left: g.x(chartSourceRange.c0) * z,
                top: g.y(chartSourceRange.r0) * z,
                width: (g.x(chartSourceRange.c1 + 1) - g.x(chartSourceRange.c0)) * z,
                height: (g.y(chartSourceRange.r1 + 1) - g.y(chartSourceRange.r0)) * z,
              }}
            />
          )}
          {charts.map((c, i) => {
            const box = chartDrag?.index === i ? chartDrag.box : c
            const on = selectedChart === i
            return (
              <div
                key={i}
                ref={(el) => {
                  chartRefs.current[i] = el
                }}
                className={`sg-chart ${on ? 'on' : ''}`}
                tabIndex={-1}
                role="img"
                aria-label={c.title ? `Chart: ${c.title}` : 'Chart'}
                style={{ left: box.x * z, top: box.y * z, width: box.w * z, height: box.h * z }}
                onMouseDown={(e) => onChartDown(e, i, 'move')}
                // A finger moves a selected chart; on one that isn't, it scrolls and a tap selects.
                onPointerDown={isMobile ? (e) => on && e.pointerType !== 'mouse' && onChartDown(e, i, 'move') : undefined}
                onKeyDown={(e) => onChartKey(e, i)}
                onContextMenu={(e) => {
                  e.preventDefault()
                  e.stopPropagation()
                  onSelectChart?.(i)
                  onChartMenu?.(i, e.clientX, e.clientY)
                }}
              >
                <div className="sg-chart-scale" style={{ width: box.w, height: box.h, transform: `scale(${z})` }}>
                  <ChartSvg chart={c} width={box.w} height={box.h} labelSize={isMobile && box.w >= 300 && box.h >= 160 ? 12 : undefined} />
                </div>
                {on &&
                  !isMobile &&
                  ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'].map((h) => (
                    <span key={h} className={`sg-handle ${h}`} onMouseDown={(e) => onChartDown(e, i, h)} />
                  ))}
              </div>
            )
          })}
          {resize && (
            <div
              className="sg-resize-guide"
              style={resize.kind === 'col' ? { left: (g.x(resize.index) + resize.size) * z, top: 0, width: 1, height: '100%' } : { top: (g.y(resize.index) + resize.size) * z, left: 0, height: 1, width: '100%' }}
            />
          )}
          {editing !== null && editingHere && isMobile && (
            // A phone types into the bar above the keyboard; the cell shows what's typed.
            <div className="sg-editor sg-editor-preview" style={{ left: curX, top: curY, minWidth: curW, minHeight: curH, fontSize: Math.max(11, (engine.cell?.size ?? 11) * (96 / 72) * z) }}>
              {editing}
            </div>
          )}
          {editing !== null && editingHere && !isMobile && (
            <CellEditor
              hooks={editorHooks}
              value={editing}
              style={{ left: curX, top: curY, minWidth: curW, minHeight: curH, fontSize: Math.max(11, (engine.cell?.size ?? 11) * (96 / 72) * z) }}
              onChange={onEdit}
              onCommit={(move) => onCommit(editing, move)}
              onCancel={() => onEdit(null)}
            />
          )}
        </div>
        {chartPicked && selectedChart !== null && charts[selectedChart] && (() => {
          const i = selectedChart
          const box = chartDrag?.index === i ? chartDrag.box : charts[i]
          const over = box.x * z >= view.left && box.y * z >= view.top
          // A chart's corner at the letters or numbers keeps its handles inside the grid, clear of them.
          const inset = (edge: number) => (edge >= 0 && edge < 8 ? 8 - edge : 0)
          return (
            <div
              className={over ? 'sg-chart-handles over' : 'sg-chart-handles'}
              style={{ left: HEAD_W + box.x * z, top: HEAD_H + box.y * z, width: box.w * z, height: box.h * z, '--in-l': `${inset(box.x * z - view.left)}px`, '--in-t': `${inset(box.y * z - view.top)}px` } as React.CSSProperties}
            >
              <span
                className="sg-chart-move"
                role="button"
                aria-label="Move chart"
                onMouseDown={(e) => onChartDown(e, i, 'move')}
                onPointerDown={(e) => e.pointerType !== 'mouse' && onChartDown(e, i, 'move')}
              >
                <GripHorizontal size={14} strokeWidth={2.4} aria-hidden="true" />
              </span>
              {(['nw', 'ne', 'se', 'sw'] as const).map((h) => (
                <span
                  key={h}
                  className={`sg-handle ${h}`}
                  onMouseDown={(e) => onChartDown(e, i, h)}
                  onPointerDown={(e) => e.pointerType !== 'mouse' && onChartDown(e, i, h)}
                />
              ))}
            </div>
          )
        })()}
        {handles && (
          <>
            {/* Over the letters and numbers while its corner is in view, as at A1, where they'd cover half of it. */}
            <span className={selX >= view.left && selY >= view.top ? 'sg-knob over' : 'sg-knob'} style={{ left: HEAD_W + selX, top: HEAD_H + selY }} onMouseDown={onCellsDown} onPointerDown={onRangeHandleDown} />
            <span className="sg-knob" style={{ left: HEAD_W + selX + selW, top: HEAD_H + selY + selH }} onMouseDown={onCellsDown} onPointerDown={onRangeHandleDown} />
            {draggingRange && (range.r1 > range.r0 || range.c1 > range.c0) && (
              <div
                className="sg-drag-badge"
                style={{
                  left: Math.max(HEAD_W + 8, HEAD_W + selX + selW / 2),
                  top: Math.max(HEAD_H + 6, HEAD_H + selY - 30),
                }}
              >
                {`${columnName(range.c0)}${range.r0 + 1}:${columnName(range.c1)}${range.r1 + 1} · ${range.r1 - range.r0 + 1}×${range.c1 - range.c0 + 1}`}
              </div>
            )}
          </>
        )}
        <textarea
          ref={inputRef}
          className="sg-input"
          data-engine-input=""
          aria-label="Cells"
          style={{ left: curX + HEAD_W, top: curY + HEAD_H }}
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
  )
}

/** Wraps case-insensitive occurrences of `query` inside matched painted cells with `<mark>`. */
function highlightGridMatches(
  container: HTMLElement,
  geo: ReturnType<SheetsEngine['geometryOf']>,
  hl: { query: string; matches: { row: number; col: number }[]; current: { row: number; col: number } | null },
) {
  const q = hl.query.toLowerCase()
  if (!q) return
  const map = new Map<string, boolean>()
  for (const m of hl.matches) {
    const isCur = !!hl.current && hl.current.row === m.row && hl.current.col === m.col
    const key = `${m.row}:${m.col}`
    map.set(key, map.get(key) || isCur)
  }
  const spans = container.querySelectorAll<HTMLSpanElement>('span')
  for (const span of spans) {
    const text = span.textContent
    if (!text) continue
    const lower = text.toLowerCase()
    if (!lower.includes(q)) continue
    const group = span.closest<HTMLElement>('.gr')
    const left = parseFloat((group ?? span).style.left)
    const top = parseFloat((group ?? span).style.top)
    if (Number.isNaN(left) || Number.isNaN(top)) continue
    const row = geo.rowAt(top + 1)
    const col = geo.colAt(left + 1)
    const isCur = map.get(`${row}:${col}`)
    if (isCur === undefined) continue
    const frag = document.createDocumentFragment()
    let pos = 0
    let idx = lower.indexOf(q, pos)
    while (idx !== -1) {
      if (idx > pos) frag.append(text.slice(pos, idx))
      const mark = document.createElement('mark')
      mark.className = isCur ? 'sg-find-hit current' : 'sg-find-hit'
      mark.textContent = text.slice(idx, idx + q.length)
      frag.append(mark)
      pos = idx + q.length
      idx = lower.indexOf(q, pos)
    }
    if (pos < text.length) frag.append(text.slice(pos))
    span.textContent = ''
    span.append(frag)
  }
}

/** The box typed into on the cell itself. Enter and Tab commit and move; Escape cancels. */
function CellEditor({
  value,
  style,
  hooks,
  onChange,
  onCommit,
  onCancel,
}: {
  value: string
  style: React.CSSProperties
  hooks?: EditorHooks
  onChange: (v: string) => void
  onCommit: (move: 'down' | 'right' | 'up' | 'left' | 'none') => void
  onCancel: () => void
}) {
  const ref = useRef<HTMLTextAreaElement>(null)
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
      data-engine-input=""
      value={value}
      style={style}
      spellCheck={false}
      onMouseDown={(e) => e.stopPropagation()}
      onFocus={(e) => hooks?.onFocus(e.currentTarget)}
      onSelect={(e) => hooks?.onCaret(e.currentTarget)}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (hooks?.onKeyDown(e)) {
          e.stopPropagation()
          return
        }
        if (e.key === 'Enter' && (e.altKey || (isMac ? false : e.ctrlKey))) return
        if (e.key === 'Enter') {
          e.preventDefault()
          onCommit(e.shiftKey ? 'up' : 'down')
        } else if (e.key === 'Tab') {
          e.preventDefault()
          onCommit(e.shiftKey ? 'left' : 'right')
        } else if (e.key === 'Escape') {
          e.preventDefault()
          onCancel()
        }
        e.stopPropagation()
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
        <ul className="sg-dropdown-list" role="listbox" style={{ left: -cellWidth - 1, minWidth: Math.max(120, cellWidth + 19) }}>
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
