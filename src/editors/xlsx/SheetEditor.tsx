import { replayLog } from '../../lib/replay'
import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  AlignVerticalJustifyCenter,
  AlignVerticalJustifyEnd,
  AlignVerticalJustifyStart,
  ArrowDownAZ,
  ArrowDownZA,
  ArrowUpDown,
  Funnel,
  Grid2x2,
  RotateCw,
  Sheet,
  Shrink,
  Table2,
  ListTree,
  Snowflake,
  ClipboardPaste,
  Copy,
  Crop,
  Eye,
  Image as ImageIcon,
  Shapes as ShapesIcon,
  Type,
  EyeOff,
  Scissors,
  ArrowDownToLine,
  ArrowLeftToLine,
  ArrowRightToLine,
  ArrowUpToLine,
  Activity,
  Bold,
  ChartColumn,
  ExternalLink,
  Italic,
  Link,
  Lock,
  LockOpen,
  Merge,
  MessageSquarePlus,
  MessageSquareText,
  Minus,
  Pencil,
  Plus,
  StickyNote,
  Strikethrough,
  Subscript,
  Superscript,
  Tag,
  Trash2,
  Underline,
  Unlink,
  WrapText,
  History,
  RefreshCw,
  TableProperties,
  FunnelX,
  Settings2,
  ListPlus,
  ListMinus,
  Group as GroupIcon,
  Ungroup,
} from 'lucide-react'
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { EditorProps } from '../../App'
import { CanvasBar, FindBar, stepZoom, UndoRedoButtons, Workbench, ZoomControls, PageColorsButton } from '../../components/Workbench'
import { CropOverlay, type Rect } from '../../components/CropOverlay'
import { finishAltText } from '../AltText'
import { loadImage } from '../pptx/loadImage'
import { Act, ActGrid, BlockRow, ColorDots, Count, FormatPainter, InsertBlock, painterActions, TabbedBlocks, TEXT_COLORS, Tools } from '../blocks'
import { CheckSection } from '../../check/CheckSection'
import type { MenuEntry } from '../../components/ui'
import { Button, CenterState, Checkbox, ColorField, IconButton, NumberField, PopoverMenu, Section, SelectField, Switch, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { CellComment, SelectionStats, SortPlan } from '../../engine/sheets/engine'
import { forgetCopy, readClipboard } from '../../engine/sheets/clipboard'
import { cellFill, columnName, fillPatch, PROTECTED, SheetsEngine } from '../../engine/sheets/engine'
import { formatCode } from '../../engine/sheets/formatCode'
import type { FillLook } from '../../engine/looks'
import type { ThemeColors } from '../../lib/themeColors'
import { a1, callAt, canPointAt, nameAt, quoteSheet, REF_COLORS, refsIn } from '../../engine/sheets/formula'
import type { PageSetup } from '../../engine/sheets/pages'
import { changePage } from '../../engine/sheets/setPage'
import type { SheetFunction } from '../../engine/sheets/functions'
import type { CellParts, EditorHooks } from '../../engine/sheets/Grid'
import { letterPatch, lookAt, relook, retyped, sameLook, textOf, type TextLook, type TextRun } from '../../engine/sheets/runs'
import { SLIDES_CLIPBOARD } from '../../engine/shapeClipboard'
import { Grid, LOOK_KEYS, preloadChartSvg, preloadRichText, SHEETS_CLIPBOARD } from '../../engine/sheets/Grid'
import type { ShapeOp, ShapeView } from '../../engine/sheets/shapes'
import type { ShapeWriting } from '../../engine/sheets/ShapeText'
import type { ShapeChoice } from '../shapes/shapes'
import { showDialog } from '../../lib/dialogs'
import { useFieldSpelling } from '../../lib/fieldSpelling'
import { usePinchZoom } from '../../lib/pinch'
import { addressFor } from '../../lib/linkAddress'
import { missingPicture, pasteFailed } from '../../lib/pastePicture'
import { confirmDialog, dirname, isMac, pickImages } from '../../lib/platform'
import type { PeekBox } from '../comments'
import type { CommentActions, DraftComment } from './CommentsPanel'
import { FONTS } from './fonts'
import { LinkSection } from './LinkPanel'
import { openCellLink } from './links'
import type { PageEnds, SetPage } from './PageSetup'
import { NUMBER_FORMATS } from './numberFormats'
import type { PivotActions, PivotDialog } from './PivotPanel'
import type { SortFilterActions } from './SortFilter'
import { collabHooks, registerEditor, useWorkspace } from '../../state/workspace'
import { documentFailed, documentReady } from '../../lib/analytics/documents'
import { registerOpenWorkbook, updateOpenWorkbookMeta } from '../../links/excelLinks'
import './sheets.css'
import { showPartHistory } from '../../state/partHistory'
import { useShared } from '../../collab/useShared'
import { PeerDots } from '../../collab/cursors'
import { keyLabel } from '../../lib/keys'
import { pressedShortcut, shortcutLabel, withKeys } from '../../state/shortcuts'
import { keepTyped, useCollab, usePlaces } from '../../collab/state'
import type { SliceOf, SliceOp } from '../../engine/sheets/slicer'
import type { SparkOp } from '../../engine/sheets/sparks'
import type { SlicerActions } from '../../engine/sheets/Slicers'
import { IN_PIVOT, type PivotMark, type PivotOp, type PivotRefusal, type PivotView } from '../../engine/sheets/pivot'
import { preloadable } from '../../lib/preloadable'
import type { ChartType } from '../../engine/sheets/chartParts'
import { kindsFor, needsOf } from './chartKinds'

const ChartPanel = preloadable(() => import('./ChartPanel'))
const SparkPanel = preloadable(() => import('./SparkPanel'))
const ShapePanel = preloadable(() => import('./ShapePanel'))
const SparkDialog = preloadable(() => import('./SparkDialog'))
const PivotPanel = preloadable(() => import('./PivotPanel'))
const PivotDialogs = preloadable(() => import('./PivotDialogs'))
const PivotFilter = preloadable(() => import('./PivotFilter'))
const SlicerPanel = preloadable(() => import('./SlicerPanel'))
const NamesDialog = preloadable(() => import('./NamesDialog'))
const ProtectDialog = preloadable(() => import('./ProtectDialog'))
const SlicerDialog = preloadable(() => import('./SlicerDialog'))
const FormulaHelp = preloadable(() => import('./FormulaHelp').then((m) => ({ default: m.FormulaHelp })))
const HeaderDialog = preloadable(() => import('./PageSetup').then((m) => ({ default: m.HeaderDialog })))
const PageEndsWatch = preloadable(() => import('./PageSetup').then((m) => ({ default: m.PageEndsWatch })))
const LazyPageFields = preloadable(() => import('./PageSetup').then((m) => ({ default: m.PageFields })))
const LazyTableStyle = preloadable(() => import('./RulesPanel').then((m) => ({ default: m.TableStyle })))
const LazyTableOptions = preloadable(() => import('./RulesPanel').then((m) => ({ default: m.TableOptions })))
const LazyTableAltText = preloadable(() => import('./RulesPanel').then((m) => ({ default: m.TableAltText })))
const LazyConditionalRules = preloadable(() => import('./RulesPanel').then((m) => ({ default: m.ConditionalRules })))
const LazyValidationRule = preloadable(() => import('./RulesPanel').then((m) => ({ default: m.ValidationRule })))
const FilterMenu = preloadable(() => import('./SortFilter').then((m) => ({ default: m.FilterMenu })))
const SortDialog = preloadable(() => import('./SortFilter').then((m) => ({ default: m.SortDialog })))
const LazyCommentsSection = preloadable(() => import('./CommentsPanel').then((m) => ({ default: m.CommentsSection })))
const LazyCellPeekCard = preloadable(() => import('./CommentsPanel').then((m) => ({ default: m.CellPeekCard })))
const LazyFillFields = preloadable(() => import('../shapes/LookFields').then((m) => ({ default: m.FillFields })))
const SheetShapeMenu = preloadable(async () => {
  const [{ ShapeMenu }, { LINES, SHAPE_GROUPS }] = await Promise.all([import('../shapes/ShapeMenu'), import('../shapes/shapes')])
  const groups = [LINES, ...SHAPE_GROUPS]
  return {
    default: function LazySheetShapeMenu(props: Omit<React.ComponentProps<typeof ShapeMenu>, 'groups'>) {
      return <ShapeMenu {...props} groups={groups} />
    },
  }
})

type FunctionsModule = typeof import('../../engine/sheets/functions')
let functionsModule: FunctionsModule | null = null
let functionsPromise: Promise<FunctionsModule> | null = null
const loadFunctions = () => (functionsPromise ??= import('../../engine/sheets/functions').then((m) => (functionsModule = m)))

const commentCovers = (c: CellComment, row: number, col: number) => row >= c.row && row <= c.end[0] && col >= c.col && col <= c.end[1]
function commentAt(engine: SheetsEngine): CellComment | undefined {
  const { sheet, focus: [row, col] } = engine.state
  return engine.commentsOf(sheet).find((c) => commentCovers(c, row, col))
}

function useCellPeek(engine: SheetsEngine) {
  const [peek, setPeek] = useState<{ id: string; at: PeekBox } | null>(null)
  const over = useRef<string | null>(null)
  const timer = useRef(0)
  const showing = useRef(false)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  const hover = useCallback(
    (cell: [number, number] | null, box?: (r0: number, c0: number, r1: number, c1: number) => PeekBox) => {
      const c = cell && engine.commentsOf(engine.state.sheet).find((c) => commentCovers(c, cell[0], cell[1]))
      if ((c?.id ?? null) === over.current) return
      over.current = c?.id ?? null
      window.clearTimeout(timer.current)
      if (!c || !box || c.look?.shown) return setPeek(null)
      const at = box(c.row, c.col, ...c.end)
      timer.current = window.setTimeout(() => setPeek({ id: c.id, at }), showing.current ? 0 : 350)
    },
    [engine],
  )
  showing.current = !!peek
  const { sheet } = engine.state
  const thread = peek ? engine.commentsOf(sheet).find((c) => c.id === peek.id) : undefined
  const cell = thread && [thread.row, thread.col, ...thread.end].join()
  const was = useRef(cell)
  useEffect(() => {
    if (was.current && was.current !== cell) hover(null)
    was.current = cell
  }, [hover, cell])
  useEffect(() => hover(null), [hover, sheet, engine.gridRevision])
  return { hover, card: peek && thread ? <LazyCellPeekCard thread={thread} at={peek.at} /> : null }
}

interface DraftStep {
  text: string
  runs?: TextRun[]
  at: [number, number]
  /** When it was typed: letters soon after one another are one step. None for a change to how it looks. */
  typed?: number
}

/** A cell being typed in: what's typed so far, and what the cell said before. */
interface Draft {
  text: string
  original: string
  sheet: number
  row: number
  col: number
  /** Its own text is being changed, not typed over. */
  inPlace: boolean
  /** How the cell's text looks, and its parts once they look different. */
  base: TextLook
  runs?: TextRun[]
  /** Some of it looks different than it did in the cell. */
  restyled?: boolean
  /** What undo and redo go back to while it's typed in. */
  steps: DraftStep[]
  undone: DraftStep[]
  /** Someone deleted the cell. */
  gone?: boolean
}

const isChanged = (d: Draft) => d.text !== d.original || !!d.restyled

/** Whether one change to a text left some of it. With neither end left, or one new letter, it was all replaced. */
const keepsAnEnd = (was: string, now: string) => now !== '' && ((now.length > 1 && was[0] === now[0]) || was.at(-1) === now.at(-1))

const NO_MATCHES = new Uint32Array(0)
const NO_SHAPES: readonly number[] = []
const LAYER_MENU = [
  { how: 'front', label: 'Bring to front' },
  { how: 'back', label: 'Send to back' },
] as const
const ZOOM_STEPS = [0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2]

export default function SheetEditor({ tab, active }: EditorProps) {
  const [engine, setEngine] = useState<SheetsEngine | null>(null)
  const [error, setError] = useState<string | null>(null)
  useShared(tab.id, engine)
  const name = useRef('')
  name.current = tab.path ?? `${tab.title}.${tab.kind}`
  useEffect(() => {
    let live = true
    let opened: SheetsEngine | null = null
    setEngine(null)
    setError(null)
    SheetsEngine.open(tab.bytes, name.current)
      .then((e) => {
        if (!live) return e.dispose()
        opened = e
        e.doc.recoveryStart()
        replayLog(e, tab)
        if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) Object.assign(window, { __sheets: e })
        useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
        setEngine(e)
        // A copy of what someone else shares has it from them. The others hear of it only once this
        // one takes part.
        if (useCollab.getState()[tab.id]?.role !== 'guest') void collabHooks.caughtUp(tab.id).then(() => (live ? e.refreshOnOpen() : undefined)).catch(() => {})
        documentReady(tab.id)
      })
      .catch((e) => {
        if (!live) return
        documentFailed(tab.id, 'parse')
        setError(String(e?.message ?? e))
      })
    return () => {
      live = false
      if (opened) {
        const w = window as unknown as Record<string, unknown>
        if (w.__sheets === opened) delete w.__sheets
        forgetCopy(opened)
        opened.dispose()
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab.loadId, tab.kind])
  if (error) {
    return (
      <CenterState title="Couldn’t open this spreadsheet">
        <p className="muted">{error}</p>
      </CenterState>
    )
  }
  if (!engine) return <CenterState spinner />
  return <Book tab={tab} active={active} engine={engine} />
}

function Book({ tab, active, engine }: EditorProps & { engine: SheetsEngine }) {
  // Parent shell subscribes ONLY to sheet switches and content revisions, NOT cell caret/selection
  // ticks — moving across cells with arrow keys skips reconciling Book, Workbench, sidebar, and bars.
  const { sheet } = useEngineSelector(
    engine,
    (e) => ({ sheet: e.state.sheet, revision: e.revision }),
    { sheet: 0, revision: 0 },
  )
  const markDirty = useWorkspace((s) => s.markDirty)
  const [editing, setEditing] = useState<string | null>(null)
  const draft = useRef<Draft | null>(null)
  /** The cell being typed in, once parts of its text look different. */
  const [parts, setParts] = useState<CellParts | null>(null)
  /** What's selected in it, and how the start of that looks. */
  const letters = useRef<[number, number] | null>(null)
  const lettersAre = useRef<TextLook | null>(null)
  /** The cell they're in, when they were selected in the formula bar. */
  const lettersOf = useRef('')
  const cellNow = () => [engine.state.sheet, ...engine.state.focus].join()
  const [letterLook, setLetterLook] = useState<TextLook | null>(null)
  const [zoom, setZoom] = useState(1)
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null)
  const [filterMenu, setFilterMenu] = useState<{ row: number; col: number; anchor: { x: number; y: number } } | null>(null)
  const [headers, setHeaders] = useState<PageSetup | null>(null)
  const [sortPlan, setSortPlan] = useState<{ plan: SortPlan; col: number; sheet: number; range: { r0: number; c0: number; r1: number; c1: number } } | null>(null)
  const [renamingSheet, setRenamingSheet] = useState<number | null>(null)
  const restoreSheetFocus = useRef<number | null>(null)
  const [findOpen, setFindOpen] = useState<false | 'find' | 'replace'>(false)
  // Three numbers for each match (`engine.find`), as one letter can match most of a big workbook.
  // Not state, which React can hold on to after it changes.
  const matches = useRef<Uint32Array>(NO_MATCHES)
  const [matchCount, setMatchCount] = useState(0)
  const [matchIndex, setMatchIndex] = useState(0)
  const zoomRef = useRef(zoom)
  zoomRef.current = zoom

  useEffect(() => {
    let revision = engine.editRevision
    let dirty = engine.state.dirty
    return engine.subscribe(() => {
      // Someone else's rows, columns or sheets moved the cell being typed in, or what it refers to.
      const d = draft.current
      if (!d && letters.current && lettersOf.current !== cellNow()) noteLetters(null)
      const moved = d && engine.doc.typingMoved(d.text, d.original)
      if (d && moved) {
        const { at, text, original } = JSON.parse(moved) as { at: [number, number, number] | null; text: string; original: string }
        // Both, so one that's only looked at still counts as that.
        d.original = original
        if (at) [d.sheet, d.row, d.col] = at
        else d.gone = true
        if (text !== d.text) {
          const caret = editorEl.current?.selectionStart ?? d.text.length
          pointer.current = null
          pendingCaret.current = Math.max(0, caret + text.length - d.text.length)
          d.text = text
          setEditing(text)
        }
      }
      if (engine.editRevision !== revision || engine.state.dirty !== dirty) {
        revision = engine.editRevision
        dirty = engine.state.dirty
        markDirty(tab.id, dirty || !!(draft.current && isChanged(draft.current)))
      }
    })
  }, [engine, markDirty, tab.id])

  useEffect(() => registerOpenWorkbook({ tabId: tab.id, name: tab.title, path: tab.path, engine }), [tab.id, engine])
  useEffect(() => {
    updateOpenWorkbookMeta(tab.id, tab.title, tab.path)
  }, [tab.id, tab.title, tab.path])
  // Links to files beside the workbook go on naming the same ones when their cells are copied elsewhere.
  useEffect(() => engine.doc.setFolder(tab.path && !tab.path.startsWith('browser:') ? dirname(tab.path) : undefined), [engine, tab.path])

  // A formula that comes to depend on itself gets a warning, as in Excel: once when the file
  // opens with one, and again whenever an edit makes a new one.
  const circularSeen = useRef<Set<string> | null>(null)
  useEffect(() => {
    const check = () => {
      const now = new Set(engine.state.circular.map((c) => `${c.sheet}:${c.row}:${c.col}`))
      const fresh = engine.state.circular.find((c) => !circularSeen.current?.has(`${c.sheet}:${c.row}:${c.col}`))
      circularSeen.current = now
      if (fresh) {
        void showDialog({
          kind: 'warning',
          title: 'Circular reference',
          message: `A formula refers to its own cell, directly or through other formulas (${circularName(engine, fresh)}), so it can’t be worked out. It shows 0 until you change or remove it.`,
          buttons: [{ label: 'OK', value: 'ok', primary: true }],
          cancelValue: 'ok',
        })
      }
    }
    check()
    return engine.subscribe(check)
  }, [engine])

  // ── Typing a formula: suggestions, hints, and clicking cells to put their references in.
  const editorEl = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null)
  const formulaInput = useRef<HTMLInputElement>(null)
  const [caret, setCaret] = useState(0)
  /** The reference last put in by clicking a cell, and its first cell: the next click replaces it. */
  const pointer = useRef<{ start: number; end: number; anchor: [number, number]; sheet: number } | null>(null)
  const pendingCaret = useRef<number | null>(null)
  const [pick, setPick] = useState({ index: 0, moved: false })
  const [dismissed, setDismissed] = useState<number | null>(null)

  /** Whether the cell to type in is locked. Says so, before anything is typed that couldn't go in. */
  const keepsLocked = () => {
    const { sheet, focus: [r, c] } = engine.state
    const locked = engine.isLocked(sheet, { r0: r, c0: c, r1: r, c1: c })
    if (locked) engine.onRefused?.(PROTECTED)
    return locked
  }

  /** What the person typed (or null to stop editing). */
  const edit = (text: string | null) => {
    if (text !== null && !draft.current && keepsLocked()) return
    pointer.current = null
    pendingCaret.current = null
    setDismissed(null)
    const el = editorEl.current
    if (text !== null && el) setCaret(el.selectionStart ?? text.length)
    // Typed in the formula bar, or in a cell whose text looks the same all through.
    const d = draft.current
    if (d?.runs && text !== null) {
      d.runs = text && !text.startsWith('=') ? retyped(d.runs, text) : undefined
      showParts(d, null)
    }
    setDraft(text)
  }

  const noteLetters = (at: [number, number] | null) => {
    const d = draft.current
    letters.current = at && at[1] > at[0] && !engine.state.csv && !(d?.text ?? engine.cell?.input ?? '').startsWith('=') ? at : null
    if (letters.current) preloadRichText()
    let look: TextLook | null = null
    if (letters.current) {
      // In the formula bar before anything is typed, they're the cell's own.
      const { base, runs } = d ?? engine.cellText(engine.state.sheet, ...engine.state.focus)
      look = runs ? lookAt(runs, ...letters.current) : base
      if (!Object.keys(look).length) look = base
    }
    lettersAre.current = look
    lettersOf.current = cellNow()
    setLetterLook((was) => (was && look && sameLook(was, look) ? was : look))
  }
  const showParts = (d: Draft, at: [number, number] | null) => setParts(d.runs ? { runs: d.runs, base: d.base, at } : null)

  /** Changes how the letters selected in the cell being typed in look. False when none are. */
  const formatLetters = (patch: Record<string, unknown>): boolean => {
    const at = letters.current
    const change = letterPatch(patch)
    if (!at || !change) return false
    if (!draft.current) {
      if (keepsLocked()) return true
      setDraft(engine.cell?.input ?? '')
    }
    const d = draft.current!
    // Undoing the first one leaves it open as it is, with the rest to redo.
    d.runs ??= [{ text: d.text, look: {} }]
    d.steps.push({ text: d.text, runs: d.runs, at })
    d.undone = []
    d.runs = relook(d.runs, ...at, d.base, change)
    d.restyled = true
    showParts(d, at)
    noteLetters(at)
    markDirty(tab.id, true)
    return true
  }
  const onParts = (runs: TextRun[], at: [number, number]) => {
    const d = draft.current
    if (!d) return
    const text = textOf(runs)
    const last = d.steps.at(-1)
    if (text !== d.text) {
      const now = Date.now()
      if (last?.typed && now - last.typed < 1000) last.typed = now
      else d.steps.push({ text: d.text, runs: d.runs, at: letters.current ?? at, typed: now })
      d.undone = []
    }
    // A formula is typed in the plain box, which helps with it.
    d.runs = text.startsWith('=') ? undefined : runs
    showParts(d, null)
    setDraft(text)
  }
  const stepDraft = (back: boolean) => {
    const d = draft.current
    const [from, to] = d ? (back ? [d.steps, d.undone] : [d.undone, d.steps]) : []
    const step = from?.pop()
    if (!d || !step) return
    to!.push({ text: d.text, runs: d.runs, at: letters.current ?? step.at })
    d.runs = step.runs
    showParts(d, step.at)
    setDraft(step.text)
    noteLetters(step.at)
  }

  /** Stops following the cell being typed in, whose text goes in or is dropped now. */
  const endDraft = () => {
    draft.current = null
    setParts(null)
    noteLetters(null)
    engine.doc.typingEnded()
  }

  /** What's typed goes in the workbook now. When someone deleted its cell it can't, so it's kept to copy. */
  const keepIfGone = (d: Draft): boolean => {
    if (!d.gone) return false
    if (d.text !== d.original && d.text) keepTyped(tab.id, d.text)
    return true
  }

  const setDraft = (text: string | null) => {
    // Stopping on another sheet (clicked to while pointing) goes back to the cell being edited.
    const d0 = draft.current
    if (text === null && d0 && !d0.gone && d0.sheet !== engine.state.sheet) engine.run({ cmd: 'select', sheet: d0.sheet, anchor: [d0.row, d0.col], focus: [d0.row, d0.col] })
    if (text === null) endDraft()
    else if (draft.current) {
      draft.current.inPlace &&= keepsAnEnd(draft.current.text, text)
      draft.current.text = text
    }
    else {
      const { sheet, focus: [row, col] } = engine.state
      const original = engine.cell?.input ?? ''
      const inPlace = text === original || (document.activeElement === formulaInput.current && keepsAnEnd(original, text))
      const { base, runs } = engine.cellText(sheet, row, col)
      const d: Draft = { text, original, sheet, row, col, inPlace, base, runs: inPlace && runs ? retyped(runs, text) : undefined, steps: [], undone: [] }
      draft.current = d
      const bar = formulaInput.current
      const at = (document.activeElement === bar && bar?.selectionStart) || text.length
      if (d.runs) showParts(d, [at, at])
      engine.doc.typingStarted(sheet, row, col)
    }
    setEditing(text)
    markDirty(tab.id, engine.state.dirty || !!(draft.current && isChanged(draft.current)))
  }

  /** Whether the cell's validation stops what's being typed in it (or still needs on-demand evaluation). */
  const refuses = () => {
    const d = draft.current
    if (!d || !isChanged(d)) return false
    const check = engine.validate(d.sheet, d.row, d.col, d.text, d.inPlace, d.runs)
    return !!check && ('deferred' in check || check.style === 'stop')
  }
  const flushDraft = () => {
    const d = draft.current
    if (!d) return
    if (keepIfGone(d) || !isChanged(d)) {
      endDraft()
      setEditing(null)
      return
    }
    // With no chance to ask, a value the cell's validation stops is dropped rather than put in.
    // While validation needs on-demand evaluation, keep the draft alive so save and recovery preserve it.
    const check = engine.validate(d.sheet, d.row, d.col, d.text, d.inPlace, d.runs)
    if (check && 'deferred' in check) {
      const editRevision = engine.editRevision
      void engine
        .loadCommands()
        .then(() => engine.ensureEvaluated())
        .then(
          () => {
            if (engine.disposed || engine.editRevision !== editRevision || draft.current !== d) return
            flushDraft()
          },
          () => {},
        )
      return
    }
    endDraft()
    setEditing(null)
    if (check?.style === 'stop') return
    engine.type(d.sheet, d.row, d.col, d.text, d.inPlace, d.runs)
  }

  /** Before saving: puts in what's being typed, or leaves it in its cell when that doesn't allow it. */
  const finishDraft = () => {
    if (!refuses()) flushDraft()
  }

  const run = useCallback(
    <T = unknown,>(cmd: Record<string, unknown> & { cmd: string }) => {
      flushDraft()
      return engine.run<T>(cmd)
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [engine],
  )
  const format = useCallback(
    (patch: Record<string, unknown>) => {
      if (!actionsRef.current.formatLetters(patch)) run({ cmd: 'format', sheet: engine.state.sheet, range: engine.range, visible: true, patch })
    },
    [engine, run],
  )

  /** Puts what was typed into the focused cell, then moves as Enter or Tab asks. */
  const commit = (text: string, move: 'down' | 'right' | 'up' | 'left' | 'none') => {
    const d = draft.current
    const [r, c] = d ? [d.row, d.col] : engine.state.focus
    const targetSheet = d?.sheet ?? engine.state.sheet
    if (d && text !== d.original && !d.gone && engine.pivotIn(targetSheet, { r0: r, c0: c, r1: r, c1: c })) {
      endDraft()
      setEditing(null)
      pointer.current = null
      return renameInPivot(targetSheet, r, c, text)
    }
    if (d && text === d.original && !d.restyled) {
      endDraft()
      setEditing(null)
      pointer.current = null
      const g = engine.geometryOf(targetSheet)
      const next: [number, number] =
        move === 'down' ? [g.shownRow(r + 1, 1) ?? r, c] : move === 'up' ? [g.shownRow(r - 1, -1) ?? r, c] : move === 'right' ? [r, g.shownCol(c + 1, 1) ?? c] : move === 'left' ? [r, g.shownCol(c - 1, -1) ?? c] : [r, c]
      engine.run({ cmd: 'select', sheet: targetSheet, anchor: next, focus: next })
      return
    }
    if (d && keepIfGone({ ...d, text })) {
      endDraft()
      setEditing(null)
      pointer.current = null
      return
    }
    const refusal = engine.validate(targetSheet, r, c, text, d?.inPlace, d?.runs)
    if (refusal && 'deferred' in refusal) {
      // Keep the draft alive while on-demand evaluation loads so save and recovery preserve the edit.
      if (d) d.text = text
      setEditing(text)
      const editRevision = engine.editRevision
      const pendingDraft = draft.current
      void engine
        .loadCommands()
        .then(() => engine.ensureEvaluated())
        .then(
          () => {
            if (engine.disposed || engine.editRevision !== editRevision || draft.current !== pendingDraft) return
            const nextCheck = engine.validate(targetSheet, r, c, text, d?.inPlace, d?.runs)
            if (nextCheck && 'deferred' in nextCheck) {
              void showDialog({ kind: 'error', title: 'Can’t check this value', message: 'Check your internet connection and try again.', buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
              return
            }
            commit(text, move)
          },
          () => void showDialog({ kind: 'error', title: 'Can’t check this value', message: 'Check your internet connection and try again.', buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' }),
        )
      return
    }
    endDraft()
    setEditing(null)
    pointer.current = null
    // On to the next cell that shows, past hidden rows and columns.
    const g = engine.geometryOf(targetSheet)
    const next: [number, number] =
      move === 'down' ? [g.shownRow(r + 1, 1) ?? r, c] : move === 'up' ? [g.shownRow(r - 1, -1) ?? r, c] : move === 'right' ? [r, g.shownCol(c + 1, 1) ?? c] : move === 'left' ? [r, g.shownCol(c - 1, -1) ?? c] : [r, c]
    const put = () => {
      engine.type(targetSheet, r, c, text, d?.inPlace, d?.runs)
      // Back on the cell's sheet, if a reference took the view to another.
      engine.run({ cmd: 'select', sheet: targetSheet, anchor: next, focus: next })
    }
    if (!refusal) return put()
    // As Excel does: Stop refuses the value, Warning asks, Information tells and takes it.
    const message = refusal.message ?? 'This value doesn’t match the data validation rules for this cell.'
    const title = refusal.title ?? (refusal.style === 'stop' ? 'Value not allowed' : 'Check this value')
    if (refusal.style === 'stop') {
      void showDialog({ kind: 'error', title, message, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
    } else if (refusal.style === 'warning') {
      void showDialog({ kind: 'warning', title, message: `${message}\n\nContinue?`, buttons: [{ label: 'No', value: 'no' }, { label: 'Yes', value: 'yes', primary: true }], cancelValue: 'no' }).then((v) => {
        if (v === 'yes') put()
      })
    } else {
      void showDialog({ kind: 'info', title, message, buttons: [{ label: 'Cancel', value: 'cancel' }, { label: 'OK', value: 'ok', primary: true }], cancelValue: 'cancel' }).then((v) => {
        if (v === 'ok') put()
      })
    }
  }

  // ── PivotTables
  const [pivotDialog, setPivotDialog] = useState<{ dialog: PivotDialog; view: PivotView | null; source: string; place: string } | null>(null)
  const [pivotMenu, setPivotMenu] = useState<{ mark: PivotMark; anchor: { x: number; y: number } } | null>(null)
  const say = (title: string, message: string) => void showDialog({ kind: 'info', title, message, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
  /** Runs what the engine can refuse, asking first when it would write over cells. */
  const askPivot = async <T,>(title: string, run: (over: boolean) => T | PivotRefusal | null): Promise<T | null> => {
    try {
      await engine.loadCommands()
    } catch {
      say(title, 'Check your internet connection and try again.')
      return null
    }
    if (engine.disposed) return null
    flushDraft()
    let out = run(false)
    if (out && typeof out === 'object' && 'error' in out && out.over) {
      const answer = await showDialog({ kind: 'warning', title: 'Replace these cells?', message: 'The PivotTable needs cells that have something in them.', buttons: [{ label: 'Cancel', value: 'no' }, { label: 'Replace', value: 'yes', primary: true }], cancelValue: 'no' })
      if (answer !== 'yes' || engine.disposed) return null
      out = run(true)
    }
    if (out && typeof out === 'object' && 'error' in out) {
      say(title, out.error)
      return null
    }
    return out as T | null
  }
  const pivots: PivotActions = {
    change: (view, ...ops) =>
      void askPivot('Can’t change the PivotTable', (over) => {
        if (ops.length === 1) return engine.changePivot(view.sheet, view.name, ops[0], over)
        const before = engine.editRevision
        engine.run({ cmd: 'beginGroup' })
        let out: PivotRefusal | null = null
        for (const op of ops) if (!out) out = engine.changePivot(view.sheet, view.name, op, over)
        engine.run({ cmd: 'endGroup' })
        // Some of it alone isn't what anyone asked for. With none of it done, undo would take back something else.
        if (out && engine.editRevision !== before) engine.run({ cmd: 'undo' })
        return out
      }),
    refreshAll: () =>
      void askPivot<{ left: [string, string][] }>('Can’t refresh', (over) => engine.refreshPivots(over)).then((done) => {
        if (done?.left.length) say('Some PivotTables weren’t refreshed', done.left.map(([name, why]) => `${name}: ${why}`).join('\n'))
      }),
    slicers: () => actionsRef.current.openSlicers(),
    open: (dialog) => {
      flushDraft()
      const { r0, c0, r1, c1 } = engine.range
      const at = `${quoteSheet(engine.sheets[engine.state.sheet]?.name ?? '')}!`
      const source = engine.cell?.table?.name ?? `${at}${a1([r0, c0], [r1, c1])}`
      void engine.loadCommands().then(
        () => {
          if (engine.disposed) return
          // The place one's in now, for moving it.
          const view = engine.pivotAt()
          setPivotDialog({ dialog, view, source: dialog.kind === 'create' ? engine.pivotSource(source) : source, place: `${at}${view?.range.split(':')[0] ?? a1([r0, c0], [r0, c0])}` })
        },
        () => say('Can’t open that', 'Check your internet connection and try again.'),
      )
    },
  }
  /** A cell typed as `Sheet1!G3`, or null after saying that it isn't one. */
  const pivotCell = (text: string): [number, number, number] | null => {
    const [sheet, r0, c0] = engine.doc.findPlace(engine.state.sheet, text)
    if (sheet === undefined) say('Can’t put it there', `${text} isn’t a cell in this workbook.`)
    return sheet === undefined ? null : [sheet, r0, c0]
  }
  /** What's typed over a label renames what it's for. The rest of a PivotTable is worked out. */
  const renameInPivot = (sheet: number, row: number, col: number, text: string) => {
    const view = engine.pivotAt(sheet, [row, col])
    const here = view?.here
    const ops: PivotOp[] =
      here?.kind === 'item' ? [{ do: 'renameItem', field: here.field, item: here.item, name: text }]
      : here?.kind === 'name' ? [{ do: 'setValue', value: here.value, patch: { name: text } }]
      : here?.kind === 'field' && here.field! >= 0 && view?.options.form !== 'compact' ? [{ do: 'setField', field: here.field, patch: { name: text } }]
      : []
    if (view && ops.length && text.trim()) pivots.change(view, ...ops)
    else say('Can’t change this cell', IN_PIVOT)
  }
  const openPivotMenu = (mark: PivotMark, button: DOMRect) => {
    flushDraft()
    setPivotMenu({ mark, anchor: { x: button.left, y: button.bottom + 4 } })
  }
  const foldPivot = (mark: PivotMark) => {
    const view = mark.fold && engine.pivotNamed(engine.state.sheet, mark.table)
    if (view) pivots.change(view, { do: 'fold', field: mark.fold![0], item: mark.fold![1], folded: !mark.fold![2] })
  }
  /** Lists what a value sums up on a sheet of its own. */
  const pivotDetails = (sheet: number, row: number, col: number) => void askPivot('Can’t show details', () => engine.pivotDetails(sheet, row, col))
  /** A double-click on a PivotTable's value shows what's in it, and on an item folds it. True when it did something. */
  const openInPivot = (row: number, col: number) => {
    const sheet = engine.state.sheet
    if (!engine.pivotIn(sheet, { r0: row, c0: col, r1: row, c1: col })) return false
    const view = engine.pivotAt(sheet, [row, col])
    const here = view?.here
    if (here?.kind === 'value') pivotDetails(sheet, row, col)
    else if (view && here?.folded !== undefined) pivots.change(view, { do: 'fold', field: here.field, item: here.item, folded: !here.folded })
    else return false
    return true
  }
  /** Sorts by what's selected: a field by its names, or the items a value is for by that value. */
  const sortPivot = (view: PivotView, down: boolean) => {
    const here = view.here
    const field = here?.of ? here.of[0] : here?.field
    if (field === undefined || field < 0 || here?.kind === 'name') say('Can’t sort by this cell', 'Select one of the PivotTable’s labels or values.')
    else pivots.change(view, here?.of ? { do: 'sort', field, down, by: here.value, at: here.of[1] } : { do: 'sort', field, down })
  }
  /** The items of one field in the selected cells, to group. */
  const pivotPicked = (view: PivotView) => {
    const { r0, c0, r1, c1 } = engine.range
    const picked = new Set<number>()
    if (view.here?.kind !== 'item' || (r1 - r0 + 1) * (c1 - c0 + 1) > 2000) return []
    for (let r = r0; r <= r1; r++) {
      for (let c = c0; c <= c1; c++) {
        const here = engine.pivotAt(view.sheet, [r, c])?.here
        if (here?.kind === 'item' && here.field === view.here.field) picked.add(here.item!)
      }
    }
    return [...picked]
  }
  const pivotItems = (): MenuEntry[] => {
    const view = engine.pivotAt()
    if (!view || view.locked) return []
    const { kind, field, item, value, folded } = view.here ?? { kind: 'none' as const }
    const f = field !== undefined && field >= 0 ? view.fields[field] : null
    const picked = pivotPicked(view)
    const change = (...ops: PivotOp[]) => pivots.change(view, ...ops)
    const { focus: [row, col] } = engine.state
    const items: MenuEntry[] = [{ label: 'Refresh PivotTable', icon: <RefreshCw size={14} />, disabled: !view.live, onSelect: () => change({ do: 'refresh' }) }]
    if (kind === 'value') items.push({ label: 'Show details', icon: <TableProperties size={14} />, onSelect: () => pivotDetails(view.sheet, row, col) })
    if (value !== undefined) items.push({ label: 'Value settings…', icon: <Settings2 size={14} />, onSelect: () => pivots.open({ kind: 'value', value }) })
    if (f) items.push({ label: 'Field settings…', icon: <Settings2 size={14} />, onSelect: () => pivots.open({ kind: 'field', field: field! }) })
    if (folded !== undefined) {
      items.push(
        { label: folded ? 'Expand' : 'Collapse', icon: folded ? <ListPlus size={14} /> : <ListMinus size={14} />, onSelect: () => change({ do: 'fold', field, item, folded: !folded }) },
        { label: folded ? 'Expand all' : 'Collapse all', onSelect: () => change({ do: 'fold', field, item: null, folded: !folded }) },
      )
    }
    if (kind === 'item' && f) {
      const shown = engine.pivotItems(view.sheet, view.name, field!).filter((i) => i.on)
      const at = shown.findIndex((i) => i.item === item)
      const [before, after] = [shown[at - 1], shown[at + 1]]
      const across = f.area === 'columns'
      items.push(
        { label: across ? 'Move left' : 'Move up', separatorBefore: true, disabled: at < 1, onSelect: () => change({ do: 'moveItem', field, item, to: before.item }) },
        { label: across ? 'Move right' : 'Move down', disabled: at < 0 || !after, onSelect: () => change({ do: 'moveItem', field, item, to: after.item }) },
      )
    }
    if (picked.length > 1) items.push({ label: 'Group these items', icon: <GroupIcon size={14} />, onSelect: () => change({ do: 'group', field, by: { of: 'items', items: picked } }) })
    else if (f && kind === 'item' && (f.numeric || f.dates || (f.groups && f.groups.of !== 'items'))) items.push({ label: 'Group…', icon: <GroupIcon size={14} />, onSelect: () => pivots.open({ kind: 'group', field: field! }) })
    if (f?.groups) items.push({ label: 'Ungroup', icon: <Ungroup size={14} />, onSelect: () => change({ do: 'ungroup', field, items: f.groups?.of === 'items' ? picked : null }) })
    return items
  }
  useEffect(() => {
    engine.onRefused = (why) => say('Can’t do that here', why)
    return () => {
      engine.onRefused = null
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine])

  useLayoutEffect(() => {
    const p = pendingCaret.current
    const el = editorEl.current
    if (p === null || !el || !el.isConnected) return
    pendingCaret.current = null
    el.focus({ preventScroll: true })
    el.setSelectionRange(p, p)
    setCaret(p)
  }, [editing])

  const [fns, setFns] = useState<FunctionsModule | null>(() => functionsModule)
  const isFormula = editing !== null && editing.startsWith('=')
  useEffect(() => {
    if (!isFormula || fns) return
    let live = true
    void loadFunctions().then((m) => {
      if (live) setFns(m)
    })
    return () => {
      live = false
    }
  }, [isFormula, fns])

  const token = editing !== null ? nameAt(editing, caret) : null
  const suggestions = useMemo((): SheetFunction[] => {
    if (editing === null || !editing.startsWith('=') || !fns) return []
    if (editing === '=' && caret === 1) {
      if (dismissed === 1) return []
      const common = fns.COMMON.map((n) => fns.functionByName.get(n)!).filter(Boolean)
      return [...common, ...fns.FUNCTIONS.filter((f) => !fns.COMMON.includes(f.name)).sort((a, b) => a.name.localeCompare(b.name))]
    }
    if (!token || dismissed === token.start) return []
    const q = token.text.toUpperCase()
    return fns.FUNCTIONS.filter((f) => f.name.startsWith(q)).sort((a, b) => a.name.length - b.name.length || a.name.localeCompare(b.name))
  }, [editing, caret, token?.start, token?.text, dismissed, fns])
  useEffect(() => setPick({ index: 0, moved: false }), [token?.text, editing === '='])
  const call = editing !== null && suggestions.length === 0 ? callAt(editing, caret) : null
  const callFn = call && fns ? fns.functionByName.get(call.name) : undefined

  /** Puts a function's name and its bracket where its name was being typed. */
  const acceptFunction = (fn: SheetFunction) => {
    const text = draft.current?.text ?? editing ?? ''
    const start = token?.start ?? caret
    const tail = text.slice(caret)
    const insert = fn.args.length ? `${fn.name}(` : `${fn.name}()`
    pointer.current = null
    pendingCaret.current = start + insert.length
    setDraft(text.slice(0, start) + insert + tail)
  }

  const assistKey = (e: React.KeyboardEvent): boolean => {
    if (!suggestions.length) return false
    const n = suggestions.length
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      setPick((p) => ({ index: (p.index + (e.key === 'ArrowDown' ? 1 : n - 1)) % n, moved: true }))
      return true
    }
    if ((e.key === 'Tab' && !e.shiftKey) || (e.key === 'Enter' && pick.moved)) {
      e.preventDefault()
      acceptFunction(suggestions[Math.min(pick.index, n - 1)])
      return true
    }
    if (e.key === 'Escape') {
      e.preventDefault()
      setDismissed(token?.start ?? 1)
      return true
    }
    return false
  }

  const editorHooks: EditorHooks = {
    onFocus: (el) => {
      editorEl.current = el
      setCaret(el.selectionStart ?? el.value.length)
    },
    onCaret: (el) => {
      const c = el.selectionStart ?? 0
      if (pointer.current && pendingCaret.current === null && c !== pointer.current.end) pointer.current = null
      setCaret(c)
      noteLetters([c, el.selectionEnd ?? c])
    },
    onKeyDown: assistKey,
    onParts,
    onLetters: noteLetters,
    onLook: (key) => void formatLetters({ [key]: !lettersAre.current?.[key] }),
    onHistory: stepDraft,
  }

  const canPoint = () => {
    const d = draft.current
    const el = editorEl.current
    if (!d || !el || !el.isConnected || !d.text.startsWith('=')) return false
    if (pointer.current) return true
    return canPointAt(d.text, el.selectionStart ?? d.text.length)
  }

  const onPoint = (from: [number, number], to: [number, number], how: 'replace' | 'extend' | 'add' = 'replace'): [number, number] | undefined => {
    const d = draft.current
    const el = editorEl.current
    if (!d || !el) return
    const here = engine.state.sheet
    const last = pointer.current
    if (how === 'extend' && last?.sheet === here) from = last.anchor
    let ref = a1(from, to)
    if (here !== d.sheet) ref = `${quoteSheet(engine.sheets[here]?.name ?? '')}!${ref}`
    let text = d.text
    let start: number
    let at: number
    if (how === 'add' && last) {
      text = `${text.slice(0, last.end)},${text.slice(last.end)}`
      start = at = last.end + 1
    } else {
      at = last ? last.end : (el.selectionStart ?? text.length)
      start = last ? last.start : at
    }
    pointer.current = { start, end: start + ref.length, anchor: from, sheet: here }
    const next = text.slice(0, start) + ref + text.slice(at)
    // Moving within the same cell doesn't change editing, so its caret effect won't run.
    if (next === d.text) return from
    pendingCaret.current = start + ref.length
    setDraft(next)
    return from
  }

  const refBoxes = useMemo(() => {
    if (editing === null || !editing.startsWith('=')) return []
    const here = engine.sheets[sheet]?.name.toLowerCase()
    const home = draft.current?.sheet ?? sheet
    return refsIn(editing)
      .map((r, i) => ({ ...r, color: REF_COLORS[i % REF_COLORS.length] }))
      .filter((r) => (r.sheet ? r.sheet.toLowerCase() === here : home === sheet))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editing, sheet])

  /** Opens another sheet. While a formula is being typed, it stays open to point at that sheet's cells. */
  const openSheet = (i: number) => {
    if (draft.current && canPoint()) {
      engine.run({ cmd: 'select', sheet: i, anchor: [0, 0], focus: [0, 0] })
      // The cell's own editor is on its sheet; the formula bar carries on here.
      const el = formulaInput.current
      if (el) {
        const at = pointer.current?.end ?? editorEl.current?.selectionStart ?? draft.current.text.length
        editorEl.current = el
        requestAnimationFrame(() => {
          el.focus({ preventScroll: true })
          el.setSelectionRange(at, at)
          setCaret(at)
        })
      }
      return
    }
    run({ cmd: 'select', sheet: i, anchor: [0, 0], focus: [0, 0] })
  }

  // ── Charts
  const charts = engine.chartsOf(sheet)
  const [chartSel, setChartSel] = useState<number | null>(null)
  const [chartNote, setChartNote] = useState<string | null>(null)
  useEffect(() => setChartSel(null), [sheet])
  useEffect(() => {
    if (chartSel !== null && chartSel >= charts.length) setChartSel(null)
  }, [chartSel, charts.length])
  const chart = chartSel !== null ? (charts[chartSel] ?? null) : null
  const setChart = (patch: Record<string, unknown>) => chartSel !== null && run<boolean>({ cmd: 'setChart', sheet, index: chartSel, patch })
  const insertChart = (type: ChartType) => {
    const [kind, combine] = type === 'combo' ? (['column', true] as const) : ([type, false] as const)
    // One of a PivotTable goes on plotting all of it.
    const pivot = engine.pivotAt()
    if (pivot && !pivot.locked) {
      setChartNote(null)
      void askPivot('Can’t make a chart', () => engine.chartPivot(pivot.sheet, pivot.name, kind, combine)).then((made) => made && setChartSel(made.chart))
      return
    }
    const targetSheet = engine.state.sheet
    const targetRange = engine.range
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const index = run<number | null>({ cmd: 'addChart', sheet: targetSheet, range: targetRange, kind, combine })
        if (index === null) setChartNote(needsOf(type))
        else {
          setChartNote(null)
          setChartSel(index)
        }
      },
      () => say('Can’t make a chart', 'Check your internet connection and try again.'),
    )
  }
  const chartTypeMenu = (x: number, y: number) => {
    preloadChartSvg()
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
    const items: MenuEntry[] = kindsFor(!!engine.pivotAt()).map((k) => ({ label: `${k.label} chart`, icon: k.icon, onSelect: () => insertChart(k.kind) }))
    setMenu({ x, y, items: [...items, { label: 'Sparklines…', icon: <Activity size={14} />, separatorBefore: true, onSelect: openSparks }] })
  }
  const chartMenu = (index: number, x: number, y: number) =>
    setMenu({
      x,
      y,
      items: [{ label: 'Delete chart', icon: <Trash2 size={14} />, danger: true, onSelect: () => (run({ cmd: 'deleteChart', sheet, index }), setChartSel(null), focusCells()) }],
    })

  // ── Pictures and shapes
  const [shapeSel, setShapeSel] = useState<readonly number[]>(NO_SHAPES)
  useEffect(() => setShapeSel(NO_SHAPES), [sheet])
  const picked = useMemo(() => {
    if (!shapeSel.length) return NO_SHAPES
    const there = new Set(engine.picturesOf(sheet).map((p) => p.id))
    return shapeSel.every((id) => there.has(id)) ? shapeSel : shapeSel.filter((id) => there.has(id))
  }, [shapeSel, sheet, engine, engine.gridRevision])
  const [, setShapesReady] = useState(false)
  const [writing, setWriting] = useState<ShapeWriting | null>(null)
  useEffect(() => setWriting(null), [sheet])
  useEffect(() => {
    if (writing && !picked.includes(writing.id)) setWriting(null)
  }, [picked, writing])
  useEffect(() => {
    if (picked.length) void engine.loadCommands().then(() => setShapesReady(true), cantLoad)
  }, [engine, picked.length > 0])
  const shapes = picked.length ? engine.shapesView(picked) : null
  const cantLoad = () => say('Can’t change shapes', 'Check your internet connection and try again.')
  const selectShapes = (ids: readonly number[]) => {
    flushDraft()
    setShapeSel(ids.length ? ids : NO_SHAPES)
    if (ids.length) {
      setChartSel(null)
      setSlicerSel(null)
    }
  }
  /** Back to the cells, whose controls the inspector then has. */
  const pickCells = () => {
    setChartSel(null)
    setShapeSel(NO_SHAPES)
    setSlicerSel(null)
  }
  const changeShapes = (op: ShapeOp, sheet = engine.state.sheet) => {
    const out = engine.changeShapes(op, sheet)
    if (out && 'error' in out) say('Can’t change it', out.error)
    // The ones a paste, a group or taking one apart leaves are what's selected then.
    if (out && 'ids' in out && out.ids?.length) selectShapes(out.ids)
    return (out && 'id' in out && out.id) || null
  }
  /** Where a new shape goes: at the selected cell. */
  const cellCorner = () => {
    const g = engine.geometryOf(engine.state.sheet)
    return { x: g.x(engine.range.c0), y: g.y(engine.range.r0) }
  }
  const insertShape = (shape: ShapeChoice | null, square = false) => {
    flushDraft()
    const size = shape ? (square ? { w: 96, h: 96 } : { w: 144, h: 96 }) : { w: 192, h: 80 }
    void engine.loadCommands().then(() => {
      const id = changeShapes({ shape: 'new', preset: shape?.preset, ends: shape?.ends, ...cellCorner(), ...size, ...(shape?.preset === 'line' && { h: 0 }) })
      if (id === null) return
      selectShapes([id])
      if (!shape) setWriting({ id, at: null })
    }, cantLoad)
  }
  const pasteShapes = (shapes: string) => {
    flushDraft()
    void engine.loadCommands().then(() => {
      const at = cellCorner()
      // Pasted where it was copied, it goes a little beside that.
      changeShapes({ shape: 'paste', shapes, x: at.x + (picked.length ? 16 : 0), y: at.y + (picked.length ? 16 : 0) })
    }, cantLoad)
  }
  /** Copies the selected ones beside themselves. */
  const duplicateShapes = (ids = picked) => {
    const now = engine.shapesView(ids)?.shapes
    if (!now) return
    const [x, y] = [Math.min(...now.map((s) => s.x)), Math.min(...now.map((s) => s.y))]
    changeShapes({ shape: 'paste', shapes: engine.copyShapes(engine.state.sheet, ids), x: x + 16, y: y + 16 })
  }
  const groupShapes = (how: 'group' | 'ungroup', ids = picked) => void changeShapes({ shape: how, ids: [...ids] })
  /** While shapes are selected, shortcuts for text are for theirs, and not for the cells under them. */
  const onShapes = () => picked.length > 0
  const styleShapes = (key: 'bold' | 'italic' | 'underline') => {
    const written = shapes?.shapes.filter((s) => s.textLook) ?? []
    if (written.length) changeShapes({ shape: 'text', ids: written.map((s) => s.id), patch: { [key]: !written[0].textLook![key] } })
    return onShapes()
  }
  const deleteShapes = (ids = picked) => {
    changeShapes({ shape: 'delete', ids: [...ids] })
    setShapeSel(NO_SHAPES)
    focusCells()
  }
  /** A picture's bytes for the workbook, and the id that says which it is. No bigger than a page shows it. */
  const addPicture = async (file: File) => {
    const { bytes, type, width, height } = await loadImage(file, { width: 1600, height: 1600 })
    return engine.disposed ? null : { media: engine.doc.addSheetPicture(type, bytes), width, height }
  }
  /** Puts pictures at a point or the selected cell, as big as they are unless that's bigger than what shows. */
  const insertPictures = async (files: readonly File[] | Promise<File[]>, at?: { x: number; y: number }) => {
    flushDraft()
    // They go where they were put in, though someone goes elsewhere while they're read.
    const { name } = engine.sheets[engine.state.sheet]
    const { r0, c0 } = engine.range
    await engine.loadCommands()
    const ids: number[] = []
    for (const file of await files) {
      const added = await addPicture(file)
      const sheet = engine.sheets.findIndex((s) => s.name === name)
      if (!added || sheet < 0) return
      const g = engine.geometryOf(sheet)
      const view = gridRef.current
      const k = Math.min(1, ((view?.clientWidth ?? 800) * 0.8) / zoom / added.width, ((view?.clientHeight ?? 600) * 0.8) / zoom / added.height)
      const by = ids.length * 16
      const id = changeShapes({ shape: 'picture', media: added.media, name: file.name.replace(/\.\w+$/, ''), x: (at?.x ?? g.x(c0)) + by, y: (at?.y ?? g.y(r0)) + by, w: added.width * k, h: added.height * k }, sheet)
      if (id !== null) ids.push(id)
    }
    if (ids.length && engine.sheets[engine.state.sheet]?.name === name) selectShapes(ids)
  }
  const cantInsert = () => say('Can’t insert that picture', 'It couldn’t be read. Check your internet connection, or try another file.')
  const pickPictures = () => void pickImages({ multiple: true }).then((files) => (files.length ? insertPictures(files) : undefined)).catch(cantInsert)
  const pickFill = async () => {
    const [file] = await pickImages({ multiple: false })
    return file ? ((await addPicture(file))?.media ?? null) : null
  }
  const insertPicturesRef = useRef(insertPictures)
  insertPicturesRef.current = insertPictures
  useEffect(() => {
    if (!active || engine.state.csv) return
    const onPaste = (e: ClipboardEvent) => {
      const on = e.target as HTMLElement | null
      if (on && !on.closest('.sheet-grid') && on !== document.body) return
      // Cells copied from a spreadsheet can come with a picture of themselves.
      if (e.clipboardData?.getData('text/plain') || e.clipboardData?.getData(SLIDES_CLIPBOARD) || engine.readOnly) return
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith('image/'))
      const missing = files.length ? null : missingPicture(e.clipboardData, SHEETS_CLIPBOARD)
      if (!files.length && !missing) return
      e.preventDefault()
      e.stopImmediatePropagation()
      if (!missing) return void insertPicturesRef.current(files).catch(cantInsert)
      void missing.then((file) => (file && !engine.disposed ? insertPicturesRef.current([file]) : undefined)).catch(pasteFailed)
    }
    window.addEventListener('paste', onPaste, true)
    return () => window.removeEventListener('paste', onPaste, true)
  }, [active, engine])
  const [newShape, setNewShape] = useState<{ x: number; y: number } | null>(null)
  const [crop, setCrop] = useState<{ shape: ShapeView; src: string; frame: Rect; image: Rect } | null>(null)
  const startCrop = (shape = shapes?.shapes.length === 1 ? shapes.shapes[0] : null) => {
    // Its frame in the part its corner is in: a frozen one, or the cells that scroll.
    const g = engine.geometryOf(sheet)
    const [scroller, find] = [gridRef.current?.querySelector('.sg-scroller'), (at: string) => gridRef.current?.querySelector(`${at} .sg-frame`)]
    const [rows, cols] = scroller ? g.pinned(scroller.clientWidth, scroller.clientHeight, zoom) : [0, 0]
    const part = `${shape && shape.y < g.y(rows) ? 'top' : ''}${shape && shape.x < g.x(cols) ? 'left' : ''}`
    const at = find(part ? `.sg-pane.${part}` : '.sg-body >')?.getBoundingClientRect()
    const src = shape?.media && engine.media.url(shape.media)
    if (!shape || !at || !src) return
    const frame = { x: at.left, y: at.top, width: shape.w * zoom, height: shape.h * zoom }
    const [l, t, r, b] = shape.crop
    const width = frame.width / Math.max(0.01, 1 - l - r)
    const height = frame.height / Math.max(0.01, 1 - t - b)
    setCrop({ shape, src, frame, image: { x: frame.x - l * width, y: frame.y - t * height, width, height } })
  }
  const endCrop = (frame?: Rect, image?: Rect) => {
    setCrop(null)
    if (!crop || !frame || !image) return
    const { shape, frame: start } = crop
    const share = (n: number, of: number) => Math.max(0, n / of)
    const sides: ShapeView['crop'] = [share(frame.x - image.x, image.width), share(frame.y - image.y, image.height), share(image.x + image.width - frame.x - frame.width, image.width), share(image.y + image.height - frame.y - frame.height, image.height)]
    if (sides.every((v, i) => Math.abs(v - shape.crop[i]) < 1e-4)) return
    const right = engine.geometryOf(sheet).rtl ? start.x + start.width - frame.x - frame.width : frame.x - start.x
    changeShapes({ shape: 'crop', crop: sides, to: { id: shape.id, x: shape.x + right / zoom, y: shape.y + (frame.y - start.y) / zoom, w: frame.width / zoom, h: frame.height / zoom } })
  }
  const shapeMenu = (x: number, y: number, ids: readonly number[]) => {
    const view = engine.shapesView(ids)
    const one = view?.shapes.length === 1 ? view.shapes[0] : null
    setMenu({
      x,
      y,
      items: [
        { label: 'Duplicate', icon: <Copy size={14} />, onSelect: () => duplicateShapes(ids) },
        ...(ids.length > 1 ? [{ label: 'Group', icon: <GroupIcon size={14} />, onSelect: () => groupShapes('group', ids) }] : []),
        ...(view?.shapes.some((s) => s.is === 'group') ? [{ label: 'Ungroup', icon: <Ungroup size={14} />, onSelect: () => groupShapes('ungroup', ids) }] : []),
        ...LAYER_MENU.map(({ how, label }) => ({ label, disabled: !view?.restack.includes(how), separatorBefore: how === 'front', onSelect: () => void changeShapes({ shape: 'restack', ids: [...ids], how }) })),
        ...(one?.media ? [{ label: 'Crop', icon: <Crop size={14} />, separatorBefore: true, onSelect: () => startCrop(one) }] : []),
        { label: 'Delete', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => deleteShapes(ids) },
      ],
    })
  }

  // ── Sparklines
  const [sparkDialog, setSparkDialog] = useState<{ data: string; to: string } | null>(null)
  /** Changes sparklines, or gives why it can't. */
  const changeSparks = (op: SparkOp) => {
    flushDraft()
    const out = engine.changeSparks(op)
    return out && 'error' in out ? out.error : null
  }
  /** Asks what new ones show: the selected cells, a row each, in the cells beside them. */
  const openSparks = () => {
    flushDraft()
    const { r0, c0, r1, c1 } = engine.range
    const name = (r: number, c: number) => `${columnName(c)}${r + 1}`
    const one = r0 === r1 && c0 === c1
    const [data, to] = one ? ['', name(r0, c0)] : [`${name(r0, c0)}:${name(r1, c1)}`, r0 === r1 ? name(r0, c1 + 1) : `${name(r0, c1 + 1)}:${name(r1, c1 + 1)}`]
    void engine.loadCommands().then(
      () => !engine.disposed && setSparkDialog({ data, to }),
      () => say('Can’t open that', 'Check your internet connection and try again.'),
    )
  }

  // ── Slicers and timelines
  const [slicerSel, setSlicerSel] = useState<string | null>(null)
  const [slicerDialog, setSlicerDialog] = useState<{ of: SliceOf; name: string; fields: [name: string, dates: boolean][] } | null>(null)
  useEffect(() => setSlicerSel(null), [sheet])
  const slicer = slicerSel === null ? null : (engine.slicersOf(sheet).find((v) => v.name === slicerSel) ?? null)
  const changeSlicer = (name: string, op: SliceOp) => {
    void askPivot('Can’t change it', (over) => engine.changeSlicer(engine.state.sheet, name, op, over))
    if (op.do === 'remove') {
      setSlicerSel(null)
      focusCells()
    }
  }
  const slicers: SlicerActions = {
    select: (name) => {
      flushDraft()
      setSlicerSel(name)
      if (name !== null) {
        setChartSel(null)
        setShapeSel(NO_SHAPES)
      }
      else if (slicerSel !== null) focusCells()
    },
    change: changeSlicer,
    menu: (name, x, y) => {
      const view = engine.slicersOf(engine.state.sheet).find((v) => v.name === name)
      if (!view) return
      setMenu({
        x,
        y,
        items: [
          { label: 'Clear filter', icon: <FunnelX size={14} />, disabled: !view.filtered || !!view.locked, onSelect: () => changeSlicer(name, view.timeline ? { do: 'range', from: null, to: null } : { do: 'pick', keys: null }) },
          { label: view.timeline ? 'Delete timeline' : 'Delete slicer', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => changeSlicer(name, { do: 'remove' }) },
        ],
      })
    },
  }
  const openSlicers = () => {
    flushDraft()
    const pivot = engine.pivotAt()
    const table = engine.cell?.table?.name
    const of: SliceOf | null = pivot ? { on: pivot.sheet, pivot: pivot.name } : table ? { table } : null
    if (!of) return
    void engine.loadCommands().then(
      () => !engine.disposed && setSlicerDialog({ of, name: pivot?.name ?? table!, fields: engine.sliceable(of) }),
      () => say('Can’t open that', 'Check your internet connection and try again.'),
    )
  }

  // A trackpad pinch (or ctrl-wheel) scales the grid while the fingers move, then zooms to it.
  const gridRef = useRef<HTMLDivElement>(null)
  usePinchZoom(gridRef, {
    getZoom: () => zoomRef.current,
    setZoom,
    target: () => gridRef.current?.querySelector<HTMLElement>('.sg-space') ?? null,
    min: ZOOM_STEPS[0],
    max: ZOOM_STEPS[ZOOM_STEPS.length - 1],
  })

  const zoomStep = (dir: 'in' | 'out' | 'fit' | 'reset') => {
    if (dir === 'fit' || dir === 'reset') return setZoom(1)
    const next = stepZoom(ZOOM_STEPS, zoomRef.current, dir)
    if (next) setZoom(next)
  }

  // ── Find across every sheet.
  const query = useRef('')
  const runFind = (q: string, from = 0) => {
    query.current = q
    const i = findMatches(q, from)
    if (matches.current.length) goToMatch(i)
  }
  /** Lists the cells showing `q`, here and in the engine, with what's being typed in one put in
   * first, and makes the one at `from` or the last current. Without a query, both lists are emptied. */
  const findMatches = (q: string, from: number) => {
    if (q.trim()) flushDraft()
    matches.current = engine.find(q.trim() ? q : '')
    const count = matches.current.length / 3
    const i = Math.min(from, Math.max(0, count - 1))
    setMatchCount(count)
    setMatchIndex(i)
    return i
  }
  const goToMatch = (i: number) => {
    const [sheet, row, col] = matches.current.subarray(i * 3)
    goTo({ sheet, row, col })
  }
  // The matches go when Find closes. Its box keeps the query, so they're looked for again when it
  // opens, before it shows, in the workbook as it is by then.
  const finding = !!findOpen
  useLayoutEffect(() => {
    if (finding) findMatches(query.current, matchIndex)
    else {
      matches.current = engine.find('')
      setMatchCount(0)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [finding, engine])
  const goTo = (m: { sheet: number; row: number; col: number }) => run({ cmd: 'select', sheet: m.sheet, anchor: [m.row, m.col], focus: [m.row, m.col] })
  // What a crash left half typed is open again as it was, for the person to enter or drop.
  useEffect(() => {
    if (!tab.openEntry) return
    const [sheet, row, col, text, runs, restyled] = JSON.parse(tab.openEntry) as [number, number, number, string, TextRun[]?, boolean?]
    useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tab.id ? { ...t, openEntry: undefined } : t)) }))
    goTo({ sheet, row, col })
    edit(text)
    const d = draft.current
    if (d && runs) {
      Object.assign(d, { runs, restyled })
      showParts(d, [text.length, text.length])
    }
    // It can also come once the workbook is open: a shared one has to get its changes first.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, tab.openEntry])
  const stepFind = (d: number) => {
    if (!matchCount) return
    const i = (matchIndex + d + matchCount) % matchCount
    setMatchIndex(i)
    goToMatch(i)
  }

  const ensureEvaluated = () => engine.ensureEvaluated()

  useEffect(
    () =>
      registerEditor(tab.id, {
        prepareSave: () => {
          finishDraft()
          finishAltText()
        },
        commitPending: async () => {
          finishAltText()
          await ensureEvaluated()
          const d = draft.current
          if (d && isChanged(d)) {
            const check = engine.validate(d.sheet, d.row, d.col, d.text, d.inPlace, d.runs)
            if (check && 'deferred' in check) {
              await engine.loadCommands()
              if (!engine.disposed) await ensureEvaluated()
            }
            if (!engine.disposed) finishDraft()
          }
          await ensureEvaluated()
        },
        getRevision: () => engine.editRevision,
        getBytes: async () => {
          finishDraft()
          await ensureEvaluated()
          return engine.save()
        },
        exportCsv: () => (engine.doc.hasDeferredEval() ? undefined : engine.doc.exportCsv()),
        exportMarkdown: () => (engine.doc.hasDeferredEval() ? undefined : engine.doc.exportMarkdown()),
        exportSheetPdf: async (name, folder, signal) => {
          await ensureEvaluated()
          const revision = engine.revision
          const exporter = await import('../../lib/pdf/exporter')
          if (engine.disposed || engine.revision !== revision) throw new Error('The workbook changed during PDF export. Try again.')
          return exporter.exportLiveSheetPdf(engine, name, folder, signal)
        },
        print: async () => {
          finishDraft()
          await ensureEvaluated()
          const { printSheet } = await import('./print')
          await printSheet(engine, useWorkspace.getState().tabs.find((t) => t.id === tab.id) ?? tab)
          setPaged(true)
        },
        preview: async () => (await import('../../lib/previews/draw')).sheetPreview(engine),
        busy: () => draft.current !== null,
        committedBytes: async () => {
          await ensureEvaluated()
          return engine.save()
        },
        openEntry: () => {
          const d = draft.current
          return d && isChanged(d) ? JSON.stringify([d.sheet, d.row, d.col, d.text, d.runs, d.restyled]) : null
        },
        refuses,
        markSaved: () => {
          engine.run({ cmd: 'markSaved' })
          engine.doc.recoveryStart()
          markDirty(tab.id, false)
        },
        takeRecoveryDelta: () => {
          const delta = engine.doc.recoveryTake()
          return delta === undefined ? null : delta
        },
        resetRecoveryJournal: () => {
          engine.doc.recoveryStart()
        },
        find: () => setFindOpen('find'),
        replace: () => setFindOpen('replace'),
        zoom: (dir) => zoomStep(dir),
        actions: {
          ...painterActions(() => (draft.current ? null : engine)),
          'text.bold': () => actionsRef.current.toggleLook('bold'),
          'text.italic': () => actionsRef.current.toggleLook('italic'),
          'xlsx.comment': () => void (actionsRef.current.onShapes() || actionsRef.current.comments.add(false)),
          'xlsx.link': () => void (actionsRef.current.onShapes() || actionsRef.current.askLink()),
          'xlsx.sparklines': () => void actionsRef.current.openSparks(),
          'xlsx.note': () => void (actionsRef.current.onShapes() || actionsRef.current.comments.add(true)),
          'text.underline': () => actionsRef.current.toggleLook('underline'),
        },
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tab.id, engine, markDirty],
  )

  const toggleLook = (key: 'bold' | 'italic' | 'underline') => {
    if (styleShapes(key)) return
    const patch = { [key]: !(lettersAre.current ?? engine.cell)?.[key] }
    if (!formatLetters(patch) && !draft.current) engine.run({ cmd: 'format', sheet: engine.state.sheet, range: engine.range, visible: true, patch })
  }

  const finishSheetRename = (index: number, name?: string) => {
    setRenamingSheet(null)
    if (name?.trim() && name !== engine.sheets[index]?.name) {
      run({ cmd: 'renameSheet', sheet: index, name })
    }
  }

  /** An item to show each hidden sheet, but not those Excel doesn't offer to show either. */
  const hiddenSheets = (): MenuEntry[] =>
    engine.sheets.flatMap((s, i) => (s.hidden && !s.veryHidden ? [{ label: `Show “${s.name}”`, icon: <Eye size={14} />, onSelect: () => run({ cmd: 'hideSheet', sheet: i, hide: false }) }] : []))
  const hiddenMenu = (x: number, y: number) => setMenu({ x, y, items: hiddenSheets() })

  const sheetMenu = (index: number, x: number, y: number) =>
    setMenu({
      x,
      y,
      items: [
        { label: 'Rename…', onSelect: () => setRenamingSheet(index) },
        ...(index > 0 ? [{ label: 'Move up', onSelect: () => run({ cmd: 'moveSheet', from: index, to: index - 1 }) }] : []),
        ...(index < engine.sheets.length - 1 ? [{ label: 'Move down', onSelect: () => run({ cmd: 'moveSheet', from: index, to: index + 1 }) }] : []),
        { label: 'Hide sheet', icon: <EyeOff size={14} />, separatorBefore: true, disabled: engine.sheets.filter((s) => !s.hidden).length <= 1, onSelect: () => run({ cmd: 'hideSheet', sheet: index, hide: true }) },
        ...hiddenSheets(),
        { label: 'Delete sheet', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, disabled: engine.sheets.filter((s) => !s.hidden).length <= 1, onSelect: () => run({ cmd: 'deleteSheet', sheet: index }) },
      ],
    })

  // ── Sort and filter
  /** Runs a command that can refuse, and says why if it does. */
  const tell = (title: string, cmd: Record<string, unknown> & { cmd: string }) => {
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const out = run<{ error?: string } | null>(cmd)
        if (out?.error) void showDialog({ kind: 'info', title, message: out.error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
      },
      () => say(title, 'Check your internet connection and try again.'),
    )
  }
  const focusCells = () => gridRef.current?.querySelector<HTMLElement>('.sg-input')?.focus({ preventScroll: true })
  const sortFilter: SortFilterActions = {
    sort: (keys, { header, row, sheet: targetSheet, range: targetRange } = {}) => {
      const on = targetSheet ?? engine.state.sheet
      const pivot = row === undefined && targetSheet === undefined && engine.pivotAt()
      if (pivot) return sortPivot(pivot, keys[0].desc)
      const { r0, r1, c0, c1 } = targetRange ?? engine.range
      const inside = keys.every((k) => k.col >= c0 && k.col <= c1)
      const range = row !== undefined ? { r0: row, c0: keys[0].col, r1: row, c1: keys[0].col } : inside ? { r0, c0, r1, c1 } : { r0, c0: keys[0].col, r1, c1: keys[0].col }
      tell('Can’t sort these cells', { cmd: 'sort', sheet: on, range, keys, header: header ?? null })
    },
    openSort: () => {
      flushDraft()
      const targetSheet = engine.state.sheet
      const targetRange = { ...engine.range }
      const anchorCol = engine.state.anchor[1]
      const editRevision = engine.editRevision
      engine.afterCommands(
        () => {
          if (engine.editRevision !== editRevision) return
          const plan = JSON.parse(engine.doc.sortPlan(targetSheet, targetRange.r0, targetRange.c0, targetRange.r1, targetRange.c1)) as SortPlan | { error: string }
          if ('error' in plan) void showDialog({ kind: 'info', title: 'Can’t sort these cells', message: plan.error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
          else setSortPlan({ plan, col: anchorCol, sheet: targetSheet, range: targetRange })
        },
        () => say('Can’t sort these cells', 'Check your internet connection and try again.'),
      )
    },
    toggleFilter: () => tell('Can’t filter these cells', { cmd: 'toggleFilter', sheet: engine.state.sheet, range: engine.range }),
    clearFilter: (row, col) => tell('Can’t clear the filter', { cmd: 'clearFilter', sheet: engine.state.sheet, row, col }),
    reapplyFilter: (row, col) => tell('Can’t filter again', { cmd: 'reapplyFilter', sheet: engine.state.sheet, row, col }),
    setFilter: (row, col, off, condition) => tell('Can’t filter this column', { cmd: 'setFilter', sheet: engine.state.sheet, row, col, off, condition }),
  }
  const openFilter = (row: number, col: number, button: DOMRect) => {
    flushDraft()
    const anchor = { x: button.left, y: button.bottom + 4 }
    const targetSheet = engine.state.sheet
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision === editRevision && engine.state.sheet === targetSheet) setFilterMenu({ row, col, anchor })
      },
      () => say('Can’t filter this column', 'Check your internet connection and try again.'),
    )
  }

  // ── Comments
  const [draftComment, setDraftComment] = useState<DraftComment | null>(null)
  /** The note someone asked to edit, new each time. */
  const [noteAsked, setNoteAsked] = useState<{ id: string } | null>(null)
  const rightOpen = useWorkspace((s) => s.rightOpen.xlsx)
  const comments: CommentActions = {
    add: (note) => {
      flushDraft()
      const { sheet, focus: [row, col], csv } = engine.state
      if (csv) return
      // They're written in the inspector, which shows what's on the cell already too.
      if (!rightOpen) useWorkspace.getState().toggleRight('xlsx', tab.id)
      pickCells()
      const there = commentAt(engine)
      if (there) return setNoteAsked(there.note ? { id: there.id } : null)
      if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
      engine.doc.draftStarted(sheet, row, col)
      setDraftComment({ note })
    },
    run: (op) => {
      const targetSheet = engine.state.sheet
      const editRevision = engine.editRevision
      engine.afterCommands(
        () => {
          if (engine.editRevision !== editRevision) return
          const error = engine.comment(targetSheet, op)
          if (error) void showDialog({ kind: 'info', title: 'Can’t change the comment', message: error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
        },
        () => say('Can’t change the comment', 'Check your internet connection and try again.'),
      )
    },
    post: (text, author) => {
      const note = !!draftComment?.note
      engine.afterCommands(
        () => {
          const [on, row, col] = engine.doc.draftCell()
          comments.cancel()
          if (on === undefined) return keepTyped(tab.id, text)
          const error = engine.comment(on, { do: 'add', row, col, note, author, text })
          if (error) void showDialog({ kind: 'info', title: 'Can’t add the comment', message: error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
        },
        () => {
          comments.cancel()
          keepTyped(tab.id, text)
          say('Can’t add the comment', 'Check your internet connection and try again.')
        },
      )
    },
    cancel: () => {
      engine.doc.draftEnded()
      setDraftComment(null)
      focusCells()
    },
  }
  const commentItems = (): MenuEntry[] => {
    const on = commentAt(engine)
    if (!on) {
      return [
        { label: 'Add comment', icon: <MessageSquarePlus size={14} />, shortcut: shortcutLabel('xlsx.comment'), separatorBefore: true, onSelect: () => comments.add(false) },
        { label: 'Add note', icon: <StickyNote size={14} />, shortcut: shortcutLabel('xlsx.note'), onSelect: () => comments.add(true) },
      ]
    }
    return [
      { label: on.note ? 'Edit note' : 'Show comment', icon: on.note ? <Pencil size={14} /> : <MessageSquareText size={14} />, separatorBefore: true, onSelect: () => comments.add(on.note) },
      ...(on.look
        ? [
            { label: on.look.shown ? 'Hide note' : 'Always show note', icon: on.look.shown ? <EyeOff size={14} /> : <Eye size={14} />, onSelect: () => comments.run({ do: 'show', on: on.id, shown: !on.look?.shown }) },
            { label: 'Convert to comment', icon: <MessageSquareText size={14} />, onSelect: () => comments.run({ do: 'convert', on: on.id }) },
          ]
        : []),
      { label: on.note ? 'Delete note' : 'Delete comment', icon: <Trash2 size={14} />, onSelect: () => comments.run({ do: 'delete', on: on.id }) },
    ]
  }
  const peek = useCellPeek(engine)

  // ── Links
  const [linkAsked, setLinkAsked] = useState(0)
  const openLink = (address: string) => void openCellLink(engine, address, useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.path ?? null)
  const askLink = () => {
    flushDraft()
    if (engine.state.csv) return
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
    if (!rightOpen) useWorkspace.getState().toggleRight('xlsx', tab.id)
    pickCells()
    setLinkAsked((n) => n + 1)
  }
  const cancelLink = () => {
    setLinkAsked(0)
    focusCells()
  }
  const setLink = (typed: string | null) => {
    flushDraft()
    const targetSheet = engine.state.sheet
    const targetRange = engine.range
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const address = typed && addressFor(typed, engine)
        const error = typed && !address ? 'Writan opens web pages, email addresses, places in the workbook and files it can edit.' : engine.setLink(address || null, targetSheet, targetRange)
        if (error) void showDialog({ kind: 'info', title: 'Can’t link to that', message: error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
        else focusCells()
      },
      () => say('Can’t link to that', 'Check your internet connection and try again.'),
    )
  }
  const linkItems = (): MenuEntry[] => {
    const link = engine.cell?.link
    if (!link) return [{ label: 'Add link', icon: <Link size={14} />, separatorBefore: true, shortcut: shortcutLabel('xlsx.link'), onSelect: askLink }]
    return [
      { label: 'Open link', icon: <ExternalLink size={14} />, separatorBefore: true, onSelect: () => openLink(link.address) },
      ...(link.formula ? [] : [{ label: 'Edit link', icon: <Pencil size={14} />, shortcut: shortcutLabel('xlsx.link'), onSelect: askLink }, { label: 'Remove link', icon: <Unlink size={14} />, onSelect: () => setLink(null) }]),
    ]
  }
  /** Says where the link under the pointer goes, before anyone opens it. */
  const linkUnder = useRef('')
  const hoverCell = useCallback(
    (cell: [number, number] | null, box?: Parameters<typeof peek.hover>[1]) => {
      peek.hover(cell, box)
      const at = cell ? `${engine.state.sheet}:${cell.join()}:${engine.revision}` : ''
      if (at === linkUnder.current) return
      linkUnder.current = at
      const link = cell && engine.linkAt(engine.state.sheet, cell[0], cell[1])
      const el = gridRef.current
      if (!el) return
      if (link) el.title = `${link.tip ? `${link.tip}\n` : ''}${link.address}\n${isMac ? '⌘-click' : 'Ctrl+click'} to open`
      else el.removeAttribute('title')
    },
    [engine, peek.hover],
  )

  /** Freezes the first `rows` rows and `cols` columns, or says why that wouldn't work. */
  const freeze = (rows: number, cols: number) => {
    const sheet = engine.state.sheet
    const box = gridRef.current?.querySelector('.sg-scroller')
    const [r, c] = box ? engine.geometryOf(sheet).pinned(box.clientWidth, box.clientHeight, zoomRef.current, [rows, cols]) : [rows, cols]
    if (r === rows && c === cols) return void run({ cmd: 'freeze', sheet, rows, cols })
    const many = r !== rows ? `Rows 1 to ${rows}` : `Columns A to ${columnName(cols - 1)}`
    void showDialog({
      kind: 'info',
      title: 'Too much to freeze',
      message: `${many} don’t fit in the window with room to scroll the rest. Pick a cell nearer the top left of the sheet, zoom out, or make the window bigger.`,
      buttons: [{ label: 'OK', value: 'ok', primary: true }],
      cancelValue: 'ok',
    })
  }
  /** As Excel does it: what's above and left of the selected cell. */
  const freezeItem = (): MenuEntry => {
    const { r0, c0 } = engine.range
    return { label: r0 || c0 ? `Freeze panes at ${columnName(c0)}${r0 + 1}` : 'Freeze panes', disabled: !r0 && !c0, onSelect: () => freeze(r0, c0) }
  }
  const isFrozen = () => engine.geometryOf(engine.state.sheet).info.frozen.some(Boolean)
  const freezeMenu = (x: number, y: number) =>
    setMenu({
      x,
      y,
      items: [
        freezeItem(),
        { label: 'Freeze top row', onSelect: () => freeze(1, 0) },
        { label: 'Freeze first column', onSelect: () => freeze(0, 1) },
        { label: 'Unfreeze panes', separatorBefore: true, disabled: !isFrozen(), onSelect: () => freeze(0, 0) },
      ],
    })

  // ── Page setup
  // As in Excel, where pages end shows once someone has printed or changed something about them.
  const [paged, setPaged] = useState(false)
  const [pageEnds, setPageEnds] = useState<PageEnds | null>(null)
  const setPage: SetPage = (patch) => {
    flushDraft()
    setPaged(true)
    return changePage(engine, engine.state.sheet, patch)
  }
  const breaksMenu = (x: number, y: number) => {
    const targetSheet = engine.state.sheet
    const { r0, c0 } = engine.range
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const { rowBreaks, colBreaks, showBreaks } = engine.pageSetup(targetSheet)
        const shown = paged && showBreaks
        const row = rowBreaks.includes(r0)
        const col = colBreaks.includes(c0)
        setMenu({
          x,
          y,
          items: [
            { label: row ? `Remove the break above row ${r0 + 1}` : `Break above row ${r0 + 1}`, disabled: !r0, onSelect: () => setPage({ rowBreaks: [[r0, !row]] }) },
            { label: col ? `Remove the break left of column ${columnName(c0)}` : `Break left of column ${columnName(c0)}`, disabled: !c0, onSelect: () => setPage({ colBreaks: [[c0, !col]] }) },
            { label: 'Remove all page breaks', separatorBefore: true, disabled: !rowBreaks.length && !colBreaks.length, onSelect: () => setPage({ noBreaks: true }) },
            { label: shown ? 'Hide where pages end' : 'Show where pages end', onSelect: () => (showBreaks === shown ? setPage({ showBreaks: !shown }) : setPaged(true)) },
          ],
        })
      },
      () => say('Can’t change page breaks', 'Check your internet connection and try again.'),
    )
  }

  /** Copies or cuts the selection from a menu, through the grid's own handler. */
  const copyCells = (how: 'copy' | 'cut') => {
    flushDraft()
    const input = gridRef.current?.querySelector<HTMLTextAreaElement>('.sg-input')
    if (!input) return
    input.focus({ preventScroll: true })
    // The browser copies only with something selected in the field.
    input.value = ' '
    input.select()
    document.execCommand(how)
    input.value = ''
  }
  const pasteCells = async (values: boolean) => {
    flushDraft()
    // Reading can wait on the person's permission, and they can move on meanwhile.
    const { range, state: { sheet }, revision } = engine
    const data = await readClipboard()
    if (engine.disposed) return
    if (data === 'unreadable') {
      void showDialog({ kind: 'info', title: 'Can’t read the clipboard', message: `Paste with ${keyLabel(values ? 'Mod+Shift+V' : 'Mod+V')} instead.`, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
      return
    }
    // An edit since may have moved those cells, or their sheet.
    if (data && engine.revision === revision) engine.paste(data, values, range, sheet)
    focusCells()
  }

  /** Merges the selected cells or unmerges them, asking first when merging drops what some of them have. */
  const mergeCells = async () => {
    flushDraft()
    let agreed = ''
    for (;;) {
      const { range, state: { sheet } } = engine
      const drops = engine.mergeDrops(sheet, range)
      // Someone else can have merged or emptied them meanwhile, and merging again would unmerge them.
      if (agreed && !drops.length) return
      const asks = drops.length ? JSON.stringify([sheet, range, drops]) : ''
      if (asks === agreed) return run({ cmd: 'merge', sheet, range })
      const what = drops.length === 1 ? `what’s in ${a1([drops[0][0], drops[0][1]], [drops[0][0], drops[0][1]])}` : `what’s in the ${drops.length} other cells that aren’t empty`
      if (!(await confirmDialog(`Only the top-left cell keeps its content. Merging deletes ${what}.`, { title: 'Merge these cells?', okLabel: 'Merge' })) || engine.disposed) return
      // What someone else puts in them meanwhile is asked about too.
      agreed = asks
    }
  }

  /** Putting rows or columns in a group, and taking them out of theirs. */
  const groupItems = (rows: boolean, from: number, to: number): MenuEntry[] => {
    const sheet = engine.state.sheet
    const { info } = engine.geometryOf(sheet)
    const what = rows ? 'rows' : 'columns'
    const name = (i: number) => (rows ? String(i + 1) : columnName(i))
    const which = from === to ? `${rows ? 'row' : 'column'} ${name(from)}` : `${what} ${name(from)} to ${name(to)}`
    const inOne = (rows ? info.rowGroups : info.colGroups)?.some((x) => x.start <= to && x.end >= from)
    const every = from === 0 && to === (rows ? info.rows : info.cols) - 1
    return [
      { label: `Group ${which}`, icon: <ListTree size={14} />, disabled: every, onSelect: () => tell(`Can’t group these ${what}`, { cmd: 'groupLines', sheet, rows, from, to, group: true }) },
      { label: `Ungroup ${which}`, disabled: !inOne, onSelect: () => engine.afterCommands(() => run({ cmd: 'groupLines', sheet, rows, from, to, group: false })) },
    ]
  }
  const groupMenu = (x: number, y: number) => {
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
    const { r0, c0, r1, c1 } = engine.range
    const [group, ungroup] = groupItems(false, c0, c1)
    const sheet = engine.state.sheet
    const { summaryAbove, summaryLeft, rowGroups, colGroups } = engine.geometryOf(sheet).info
    setMenu({
      x,
      y,
      items: [
        ...groupItems(true, r0, r1),
        { ...group, separatorBefore: true },
        ungroup,
        { label: 'Clear outline', separatorBefore: true, disabled: !rowGroups && !colGroups, onSelect: () => engine.afterCommands(() => run({ cmd: 'clearOutline', sheet })) },
        { label: summaryAbove ? 'Put total rows below' : 'Put total rows above', separatorBefore: true, onSelect: () => engine.afterCommands(() => run({ cmd: 'setSummary', sheet, rows: true, first: !summaryAbove })) },
        { label: summaryLeft ? 'Put total columns on the right' : 'Put total columns on the left', onSelect: () => engine.afterCommands(() => run({ cmd: 'setSummary', sheet, rows: false, first: !summaryLeft })) },
      ],
    })
  }

  /** Hiding and showing the rows or columns whose headings are selected. */
  const lineItems = (): MenuEntry[] => {
    const { r0, c0, r1, c1 } = engine.range
    const sheet = engine.state.sheet
    const g = engine.geometryOf(sheet)
    if (engine.state.csv) return []
    const [allRows, allCols] = [r0 === 0 && r1 === g.info.rows - 1, c0 === 0 && c1 === g.info.cols - 1]
    const items = (rows: boolean, from: number, to: number): MenuEntry[] => {
      const what = rows ? 'rows' : 'columns'
      return [
        { label: `Hide ${what}`, icon: <EyeOff size={14} />, disabled: rows ? allRows : allCols, onSelect: () => tell(`Can’t hide these ${what}`, { cmd: 'hideLines', sheet, rows, from, to, hide: true }) },
        { label: `Show hidden ${what}`, icon: <Eye size={14} />, disabled: !g.hidesAny(rows, from, to), onSelect: () => tell(`Can’t show these ${what}`, { cmd: 'hideLines', sheet, rows, from, to, hide: false }) },
        ...groupItems(rows, from, to),
      ]
    }
    return [...(allCols ? items(true, r0, r1) : []), ...(allRows ? items(false, c0, c1) : [])]
  }

  const cellMenu = (x: number, y: number) => {
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
    const range = engine.range
    const sheet = engine.state.sheet
    const cell = engine.cell
    const pivot = pivotItems()
    setMenu({
      x,
      y,
      items: [
        ...pivot,
        { label: 'Cut', icon: <Scissors size={14} />, shortcut: keyLabel('Mod+X'), separatorBefore: pivot.length > 0, onSelect: () => copyCells('cut') },
        { label: 'Copy', icon: <Copy size={14} />, shortcut: keyLabel('Mod+C'), onSelect: () => copyCells('copy') },
        { label: 'Paste', icon: <ClipboardPaste size={14} />, shortcut: keyLabel('Mod+V'), onSelect: () => void pasteCells(false) },
        { label: 'Paste values', icon: <ClipboardPaste size={14} />, shortcut: keyLabel('Mod+Shift+V'), onSelect: () => void pasteCells(true) },
        { label: 'Insert row above', icon: <ArrowUpToLine size={14} />, separatorBefore: true, onSelect: () => run({ cmd: 'shiftRows', sheet, at: range.r0, n: 1 }) },
        { label: 'Insert column left', icon: <ArrowLeftToLine size={14} />, onSelect: () => run({ cmd: 'shiftCols', sheet, at: range.c0, n: 1 }) },
        { label: 'Delete rows', icon: <Minus size={14} />, separatorBefore: true, onSelect: () => run({ cmd: 'deleteVisibleRows', sheet, from: range.r0, to: range.r1 }) },
        { label: 'Delete columns', icon: <Minus size={14} />, onSelect: () => run({ cmd: 'shiftCols', sheet, at: range.c0, n: -(range.c1 - range.c0 + 1) }) },
        ...lineItems(),
        { label: cell?.merged ? 'Unmerge' : 'Merge cells', icon: <Merge size={14} />, separatorBefore: true, onSelect: () => void mergeCells() },
        ...(engine.state.csv ? [] : [isFrozen() ? { label: 'Unfreeze panes', icon: <Snowflake size={14} />, onSelect: () => freeze(0, 0) } : { ...freezeItem(), icon: <Snowflake size={14} /> }]),
        ...(engine.state.csv ? [] : [{ label: 'Insert chart…', icon: <ChartColumn size={14} />, separatorBefore: true, onSelect: () => setTimeout(() => chartTypeMenu(x, y)) }]),
        ...(engine.state.csv ? [] : [...commentItems(), ...linkItems()]),
        {
          label: 'History',
          icon: <History size={14} />,
          separatorBefore: true,
          onSelect: () => {
            const name = engine.sheets[sheet]?.name
            if (name) showPartHistory(tab.id, { kind: 'range', sheet: name, ...range })
          },
        },
        { label: 'Clear', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => run({ cmd: 'clear', sheet, range, visible: true }) },
      ],
    })
  }

  // Keep stable callback identities for memoized child panes and Grid.
  const actionsRef = useRef({
    edit,
    commit,
    cellMenu,
    mergeCells,
    canPoint,
    onPoint,
    editorHooks,
    chartMenu,
    chartTypeMenu,
    freezeMenu,
    setPage,
    breaksMenu,
    groupMenu,
    sortFilter,
    openFilter,
    openSheet,
    sheetMenu,
    hiddenMenu,
    finishSheetRename,
    assistKey,
    zoomStep,
    formatLetters,
    toggleLook,
    setChart,
    openSparks,
    changeSparks,
    selectShapes,
    shapeMenu,
    deleteShapes,
    onShapes,
    styleShapes,
    pickPictures,
    pasteShapes,
    insertShape,
    cantLoad,
    comments,
    openLink,
    askLink,
    cancelLink,
    setLink,
    pivots,
    openPivotMenu,
    foldPivot,
    openInPivot,
    slicers,
    openSlicers,
  })
  actionsRef.current = {
    edit,
    commit,
    cellMenu,
    mergeCells,
    canPoint,
    onPoint,
    editorHooks,
    chartMenu,
    chartTypeMenu,
    freezeMenu,
    setPage,
    breaksMenu,
    groupMenu,
    sortFilter,
    openFilter,
    openSheet,
    sheetMenu,
    hiddenMenu,
    finishSheetRename,
    assistKey,
    zoomStep,
    formatLetters,
    toggleLook,
    setChart,
    openSparks,
    changeSparks,
    selectShapes,
    shapeMenu,
    deleteShapes,
    onShapes,
    styleShapes,
    pickPictures,
    pasteShapes,
    insertShape,
    cantLoad,
    comments,
    openLink,
    askLink,
    cancelLink,
    setLink,
    pivots,
    openPivotMenu,
    foldPivot,
    openInPivot,
    slicers,
    openSlicers,
  }
  const stableGrid = useMemo(
    () => ({
      onEdit: (text: string | null) => actionsRef.current.edit(text),
      onCommit: (text: string, move: 'down' | 'right' | 'up' | 'left' | 'none') => actionsRef.current.commit(text, move),
      onContextMenu: (x: number, y: number) => actionsRef.current.cellMenu(x, y),
      canPoint: () => actionsRef.current.canPoint(),
      onPoint: (from: [number, number], to: [number, number], how?: 'replace' | 'extend' | 'add') => actionsRef.current.onPoint(from, to, how),
      editorHooks: {
        onFocus: (el: HTMLTextAreaElement | HTMLInputElement) => actionsRef.current.editorHooks.onFocus(el),
        onCaret: (el: HTMLTextAreaElement | HTMLInputElement) => actionsRef.current.editorHooks.onCaret(el),
        onKeyDown: (e: React.KeyboardEvent) => actionsRef.current.editorHooks.onKeyDown(e),
        onParts: (runs, at) => actionsRef.current.editorHooks.onParts?.(runs, at),
        onLetters: (at) => actionsRef.current.editorHooks.onLetters?.(at),
        onLook: (key) => actionsRef.current.editorHooks.onLook?.(key),
        onHistory: (back) => actionsRef.current.editorHooks.onHistory?.(back),
      } satisfies EditorHooks,
      onChartMenu: (index: number, x: number, y: number) => actionsRef.current.chartMenu(index, x, y),
      onFilter: (row: number, col: number, button: DOMRect) => actionsRef.current.openFilter(row, col, button),
      onSelectChart: (index: number | null) => {
        setChartSel(index)
        if (index !== null) {
          setSlicerSel(null)
          setShapeSel(NO_SHAPES)
        }
      },
      onSelectShapes: (ids: readonly number[]) => actionsRef.current.selectShapes(ids),
      onShapeMenu: (x: number, y: number, ids: readonly number[]) => actionsRef.current.shapeMenu(x, y, ids),
      onDeleteShapes: () => actionsRef.current.deleteShapes(),
      onStyleShapes: (e: KeyboardEvent) => {
        const key = (['bold', 'italic', 'underline'] as const).find((k) => pressedShortcut(e, `text.${k}`))
        return !!key && actionsRef.current.styleShapes(key)
      },
      onPasteShapes: (shapes: string) => actionsRef.current.pasteShapes(shapes),
      onDropPictures: (files: Promise<File[]>, x: number, y: number) => void insertPicturesRef.current(files, { x, y }).catch(cantInsert),
      onPivotMenu: (mark: PivotMark, button: DOMRect) => actionsRef.current.openPivotMenu(mark, button),
      onPivotFold: (mark: PivotMark) => actionsRef.current.foldPivot(mark),
      onOpenPivot: (row: number, col: number) => actionsRef.current.openInPivot(row, col),
    }),
    [],
  )
  const stableSidebar = useMemo(
    () => ({
      onOpenSheet: (i: number) => actionsRef.current.openSheet(i),
      onSheetMenu: (i: number, x: number, y: number) => actionsRef.current.sheetMenu(i, x, y),
      onHiddenMenu: (x: number, y: number) => actionsRef.current.hiddenMenu(x, y),
      onFinishRename: (i: number, name?: string) => actionsRef.current.finishSheetRename(i, name),
      onStartRename: (i: number) => setRenamingSheet(i),
      onAddSheet: () => run({ cmd: 'addSheet' }),
    }),
    [run],
  )
  const stableFormula = useMemo(
    () => ({
      onFocus: (el: HTMLInputElement) => actionsRef.current.editorHooks.onFocus(el),
      onCaret: (el: HTMLInputElement) => actionsRef.current.editorHooks.onCaret(el),
      onEdit: (text: string | null) => actionsRef.current.edit(text),
      onCommit: (text: string, move: 'down' | 'right' | 'up' | 'left' | 'none') => actionsRef.current.commit(text, move),
      assistKey: (e: React.KeyboardEvent) => actionsRef.current.assistKey(e),
    }),
    [],
  )
  const stableInspector = useMemo(
    () => ({
      onFormat: format,
      onRun: run,
      onOpenChartTypeMenu: (x: number, y: number) => actionsRef.current.chartTypeMenu(x, y),
      onOpenFreezeMenu: (x: number, y: number) => actionsRef.current.freezeMenu(x, y),
      setPage: ((patch) => actionsRef.current.setPage(patch)) satisfies SetPage,
      onGroupMenu: (x: number, y: number) => actionsRef.current.groupMenu(x, y),
      onBreaksMenu: (x: number, y: number) => actionsRef.current.breaksMenu(x, y),
      onHeaders: () => {
        const targetSheet = engine.state.sheet
        const editRevision = engine.editRevision
        engine.afterCommands(
          () => {
            if (engine.editRevision === editRevision && engine.state.sheet === targetSheet) setHeaders(engine.pageSetup(targetSheet))
          },
          () => say('Can’t open headers and footers', 'Check your internet connection and try again.'),
        )
      },
      onMerge: () => void actionsRef.current.mergeCells(),
      onOpenBordersMenu: (x: number, y: number) => {
        const { diagonalUp, diagonalDown, borderColor, borderStyle } = engine.cell ?? {}
        // New ones go with those the cell has. Black is what they are anyway.
        const add = (patch: Record<string, unknown>) => format({ ...patch, borderStyle, borderColor: borderColor === '#000000' ? null : borderColor })
        setMenu({
          x,
          y,
          items: [
            { label: 'All borders', onSelect: () => add({ borders: 'all' }) },
            { label: 'Outside borders', onSelect: () => add({ borders: 'outside' }) },
            { label: 'Bottom border', onSelect: () => add({ borders: 'bottom' }) },
            { label: diagonalUp ? 'Remove diagonal up' : 'Diagonal up', onSelect: () => add({ diagonalUp: !diagonalUp }) },
            { label: diagonalDown ? 'Remove diagonal down' : 'Diagonal down', onSelect: () => add({ diagonalDown: !diagonalDown }) },
            { label: 'No borders', onSelect: () => format({ borders: 'none' }) },
          ],
        })
      },
      onChartChange: (patch: Record<string, unknown>) => actionsRef.current.setChart(patch),
      onAskLink: () => actionsRef.current.askLink(),
      onCancelLink: () => actionsRef.current.cancelLink(),
      onPickPictures: () => actionsRef.current.pickPictures(),
      onOpenShapeMenu: (x: number, y: number) => void engine.loadCommands().then(() => setNewShape({ x, y }), () => actionsRef.current.cantLoad()),
      onTextBox: () => actionsRef.current.insertShape(null),
      onSparks: (op: SparkOp) => actionsRef.current.changeSparks(op),
      sortFilter: {
        sort: (keys, how) => actionsRef.current.sortFilter.sort(keys, how),
        openSort: () => actionsRef.current.sortFilter.openSort(),
        toggleFilter: () => actionsRef.current.sortFilter.toggleFilter(),
        clearFilter: (row, col) => actionsRef.current.sortFilter.clearFilter(row, col),
        reapplyFilter: (row, col) => actionsRef.current.sortFilter.reapplyFilter(row, col),
        setFilter: (row, col, off, condition) => actionsRef.current.sortFilter.setFilter(row, col, off, condition),
      } satisfies SortFilterActions,
    }),
    [engine, format, run],
  )
  const stableSlicers = useMemo(
    (): SlicerActions => ({
      select: (name) => actionsRef.current.slicers.select(name),
      change: (name, op) => actionsRef.current.slicers.change(name, op),
      menu: (name, x, y) => actionsRef.current.slicers.menu(name, x, y),
    }),
    [],
  )
  const stablePivots = useMemo(
    (): PivotActions => ({
      change: (view, ...ops) => actionsRef.current.pivots.change(view, ...ops),
      refreshAll: () => actionsRef.current.pivots.refreshAll(),
      open: (dialog) => actionsRef.current.pivots.open(dialog),
      slicers: () => actionsRef.current.openSlicers(),
    }),
    [],
  )
  const stableComments = useMemo(
    (): CommentActions => ({
      add: (note) => actionsRef.current.comments.add(note),
      run: (op) => actionsRef.current.comments.run(op),
      post: (text, author) => actionsRef.current.comments.post(text, author),
      cancel: () => actionsRef.current.comments.cancel(),
    }),
    [],
  )
  const stableLinks = useMemo(
    () => ({
      open: (link: { address: string }) => actionsRef.current.openLink(link.address),
      set: (typed: string | null) => actionsRef.current.setLink(typed),
      openCell: (row: number, col: number) => {
        const link = engine.linkAt(engine.state.sheet, row, col)
        if (link) actionsRef.current.openLink(link.address)
        return !!link
      },
    }),
    [engine],
  )
  const stableZoomStep = useCallback((dir: 'in' | 'out' | 'fit' | 'reset') => actionsRef.current.zoomStep(dir), [])
  const workbookSource = useMemo(() => ({ tabId: tab.id, name: tab.title, path: tab.path }), [tab.id, tab.title, tab.path])

  const left = (
    <SheetSidebar
      engine={engine}
      renamingSheet={renamingSheet}
      restoreSheetFocus={restoreSheetFocus}
      onOpenSheet={stableSidebar.onOpenSheet}
      onSheetMenu={stableSidebar.onSheetMenu}
      onHiddenMenu={stableSidebar.onHiddenMenu}
      onFinishRename={stableSidebar.onFinishRename}
      onStartRename={stableSidebar.onStartRename}
      onAddSheet={stableSidebar.onAddSheet}
    />
  )

  const object = chart ? (
    <ChartPanel
      key={`${sheet}-${chartSel}`}
      chart={chart}
      onChange={stableInspector.onChartChange}
      onDelete={() => {
        run({ cmd: 'deleteChart', sheet, index: chartSel! })
        setChartSel(null)
      }}
    />
  ) : shapes ? (
    <ShapePanel key={picked.join()} view={shapes} theme={engine.theme} onChange={changeShapes} onCrop={() => startCrop()} onDelete={() => deleteShapes()} onDuplicate={() => duplicateShapes()} onGroup={groupShapes} draw={(w, h) => engine.doc.shapeOutlines(w, h) ?? '{}'} pickPicture={pickFill} />
  ) : slicer ? (
    <SlicerPanel key={slicer.name} engine={engine} view={slicer} onChange={(op) => changeSlicer(slicer.name, op)} />
  ) : null

  return (
    <Workbench
      tab={tab}
      left={left}
      leftFooter={<SheetFooterCount engine={engine} />}
      right={
        // A button leaves the keyboard with the cells when they have it, so typing and undo go on there.
        <div className="sheet-blocks" onMouseDown={object ? undefined : keepKeysInCells}>
          <SheetInspector
            object={object}
            engine={engine}
            path={tab.path}
            chartNote={chartNote}
            onPickPictures={stableInspector.onPickPictures}
            onOpenShapeMenu={stableInspector.onOpenShapeMenu}
            onTextBox={stableInspector.onTextBox}
            onSparks={stableInspector.onSparks}
            onFormat={stableInspector.onFormat}
            onRun={stableInspector.onRun}
            onOpenChartTypeMenu={stableInspector.onOpenChartTypeMenu}
            onOpenFreezeMenu={stableInspector.onOpenFreezeMenu}
            setPage={stableInspector.setPage}
            onBreaksMenu={stableInspector.onBreaksMenu}
            onGroupMenu={stableInspector.onGroupMenu}
            onHeaders={stableInspector.onHeaders}
            sortFilter={stableInspector.sortFilter}
            pivots={stablePivots}
            onMerge={stableInspector.onMerge}
            onOpenBordersMenu={stableInspector.onOpenBordersMenu}
            letterLook={letterLook}
            draftComment={draftComment}
            noteAsked={noteAsked}
            comments={stableComments}
            linkAsked={linkAsked}
            onAskLink={stableInspector.onAskLink}
            onCancelLink={stableInspector.onCancelLink}
            links={stableLinks}
          />
        </div>
      }
    >
      <div className="sheet-stage">
        <SheetFormulaBar
          engine={engine}
          editing={editing}
          formulaInput={formulaInput}
          onFocus={stableFormula.onFocus}
          onCaret={stableFormula.onCaret}
          onEdit={stableFormula.onEdit}
          onCommit={stableFormula.onCommit}
          onLook={stableGrid.editorHooks.onLook}
          assistKey={stableFormula.assistKey}
        />
        <div className="sheet-grid" ref={gridRef} onFocus={() => !draft.current && letters.current && noteLetters(null)}>
          <Grid
            engine={engine}
            zoom={zoom}
            active={active}
            editing={editing}
            onEdit={stableGrid.onEdit}
            onCommit={stableGrid.onCommit}
            onContextMenu={stableGrid.onContextMenu}
            editingHere={!draft.current || draft.current.sheet === sheet}
            canPoint={stableGrid.canPoint}
            onPoint={stableGrid.onPoint}
            refBoxes={refBoxes}
            editorHooks={stableGrid.editorHooks}
            parts={parts}
            charts={charts}
            selectedChart={chartSel}
            onSelectChart={stableGrid.onSelectChart}
            onChartMenu={stableGrid.onChartMenu}
            selectedShapes={picked}
            onSelectShapes={stableGrid.onSelectShapes}
            onShapeMenu={stableGrid.onShapeMenu}
            onDeleteShapes={stableGrid.onDeleteShapes}
            onStyleShapes={stableGrid.onStyleShapes}
            writing={writing}
            onWrite={setWriting}
            onPasteShapes={engine.state.csv ? undefined : stableGrid.onPasteShapes}
            onDropPictures={engine.state.csv ? undefined : stableGrid.onDropPictures}
            selectedSlicer={slicerSel}
            slicerActions={stableSlicers}
            onFilter={stableGrid.onFilter}
            onPivotMenu={stableGrid.onPivotMenu}
            onPivotFold={stableGrid.onPivotFold}
            onOpenPivot={stableGrid.onOpenPivot}
            onHoverCell={hoverCell}
            ends={paged && pageEnds?.sheet === sheet ? pageEnds : null}
            onOpenCell={stableLinks.openCell}
            workbookSource={workbookSource}
          />
        </div>
      </div>
      <FindBar
        open={!!findOpen}
        replacing={findOpen === 'replace'}
        onClose={() => setFindOpen(false)}
        onQuery={(q) => runFind(q)}
        onNext={() => stepFind(1)}
        onPrev={() => stepFind(-1)}
        onReplace={(by) => {
          const [on, r, c] = matches.current.subarray(matchIndex * 3)
          if (matchIndex < matchCount && engine.isLocked(on, { r0: r, c0: c, r1: r, c1: c })) return engine.onRefused?.(PROTECTED)
          run({ cmd: 'replaceMatch', index: matchIndex, text: by })
          runFind(query.current, matchIndex)
        }}
        onReplaceAll={(by) => {
          run({ cmd: 'replaceAll', text: by })
          runFind(query.current)
        }}
        count={matchCount}
        current={matchIndex}
        placeholder="Find in cells"
      />
      <SheetCanvasBar engine={engine} zoom={zoom} onRun={run} onZoomStep={stableZoomStep} />
      {filterMenu && (
        <FilterMenu
          key={`${filterMenu.row},${filterMenu.col}`}
          engine={engine}
          row={filterMenu.row}
          col={filterMenu.col}
          anchor={filterMenu.anchor}
          actions={stableInspector.sortFilter}
          onClose={() => {
            setFilterMenu(null)
            focusCells()
          }}
        />
      )}
      {pivotMenu && (
        <PivotFilter
          engine={engine}
          mark={pivotMenu.mark}
          anchor={pivotMenu.anchor}
          actions={stablePivots}
          onClose={() => {
            setPivotMenu(null)
            focusCells()
          }}
        />
      )}
      {slicerDialog && (
        <SlicerDialog
          {...slicerDialog}
          onInsert={(fields, timeline) =>
            void askPivot(timeline ? 'Can’t insert a timeline' : 'Can’t insert slicers', () => engine.addSlicers(engine.state.sheet, slicerDialog.of, fields, timeline)).then((made) => made && setSlicerSel(made.names.at(-1) ?? null))
          }
          onClose={() => setSlicerDialog(null)}
        />
      )}
      {pivotDialog && (
        <PivotDialogs
          engine={engine}
          {...pivotDialog}
          onChange={(...ops) => pivotDialog.view && pivots.change(pivotDialog.view, ...ops)}
          onCreate={(source, place) => {
            const to = place === null ? null : pivotCell(place)
            if (place === null || to) void askPivot('Can’t make a PivotTable', (over) => engine.createPivot(source, to, over))
          }}
          onMove={(place) => {
            const to = pivotCell(place)
            if (to && pivotDialog.view) pivots.change(pivotDialog.view, { do: 'move', sheet: to[0], row: to[1], col: to[2] })
          }}
          onClose={() => {
            setPivotDialog(null)
            focusCells()
          }}
        />
      )}
      {sparkDialog && (
        <SparkDialog
          {...sparkDialog}
          onInsert={(data, to, kind) => changeSparks({ spark: 'add', data, to, kind })}
          onClose={() => {
            setSparkDialog(null)
            focusCells()
          }}
        />
      )}
      {sortPlan && (
        <SortDialog
          plan={sortPlan.plan}
          col={sortPlan.col}
          onClose={() => {
            setSortPlan(null)
            focusCells()
          }}
          onSort={(keys, header) => {
            const target = sortPlan
            setSortPlan(null)
            focusCells()
            sortFilter.sort(keys, { header, sheet: target.sheet, range: target.range })
          }}
        />
      )}
      {paged && !engine.state.csv && <PageEndsWatch engine={engine} onChange={setPageEnds} />}
      {headers && (
        <HeaderDialog
          engine={engine}
          setup={headers}
          name={engine.sheets[sheet]?.name ?? ''}
          setPage={setPage}
          onClose={() => {
            setHeaders(null)
            focusCells()
          }}
        />
      )}
      {newShape && <SheetShapeMenu anchor={newShape} draw={(w, h) => engine.doc.shapeOutlines(w, h) ?? '{}'} onPick={(shape, { square }) => insertShape(shape, square)} onClose={() => setNewShape(null)} />}
      {crop && <CropOverlay src={crop.src} frame={crop.frame} image={crop.image} onDone={endCrop} onCancel={() => endCrop()} />}
      {!menu && active && peek.card}
      {menu && <PopoverMenu anchor={menu} items={menu.items} onClose={() => setMenu(null)} />}
      {editing !== null && active && editorEl.current?.isConnected && (suggestions.length > 0 || callFn) && (
        <FormulaHelp
          anchor={editorEl.current}
          items={suggestions}
          index={Math.min(pick.index, Math.max(0, suggestions.length - 1))}
          call={callFn && call ? { fn: callFn, arg: call.arg } : null}
          onPick={acceptFunction}
          onHover={(index) => setPick({ index, moved: true })}
        />
      )}
    </Workbench>
  )
}

const SheetSidebar = memo(function SheetSidebar({
  engine,
  renamingSheet,
  restoreSheetFocus,
  onOpenSheet,
  onSheetMenu,
  onHiddenMenu,
  onFinishRename,
  onStartRename,
  onAddSheet,
}: {
  engine: SheetsEngine
  renamingSheet: number | null
  restoreSheetFocus: React.MutableRefObject<number | null>
  onOpenSheet: (i: number) => void
  onSheetMenu: (i: number, x: number, y: number) => void
  onHiddenMenu: (x: number, y: number) => void
  onFinishRename: (i: number, name?: string) => void
  onStartRename: (i: number) => void
  onAddSheet: () => void
}) {
  const places = usePlaces(engine)
  const { sheets, sheet, csv } = useEngineSelector(
    engine,
    (e) => ({ sheets: e.sheets, sheet: e.state.sheet, csv: e.state.csv }),
    { sheets: engine.sheets, sheet: 0, csv: false },
  )
  return (
    <nav className="list ed-list" aria-label="Sheets">
      <Section
        title="Sheets"
        actions={
          !csv && (
            <>
              {sheets.some((s) => s.hidden && !s.veryHidden) && (
                <IconButton
                  label="Show a hidden sheet"
                  size="sm"
                  onClick={(e) => {
                    const r = e.currentTarget.getBoundingClientRect()
                    onHiddenMenu(r.left, r.bottom + 4)
                  }}
                >
                  <Eye size={14} />
                </IconButton>
              )}
              <IconButton label="Add sheet" size="sm" onClick={onAddSheet}>
                <Plus size={14} />
              </IconButton>
            </>
          )
        }
      >
      {sheets.map((s, i) => !s.hidden && (renamingSheet === i ? (
        <TextField
          key={`${i}-${s.name}`}
          aria-label="Sheet name"
          autoFocus
          defaultValue={s.name}
          onFocus={(e) => e.currentTarget.select()}
          onBlur={(e) => onFinishRename(i, e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || (e.key !== 'Enter' && e.key !== 'Escape')) return
            e.preventDefault()
            e.stopPropagation()
            restoreSheetFocus.current = i
            onFinishRename(i, e.key === 'Enter' ? e.currentTarget.value : undefined)
          }}
        />
      ) : (
        <button
          key={`${i}-${s.name}`}
          type="button"
          className={`list-item ${i === sheet ? 'active' : ''}`}
          ref={(el) => {
            if (el && restoreSheetFocus.current === i) {
              restoreSheetFocus.current = null
              el.focus()
            }
          }}
          onClick={() => onOpenSheet(i)}
          onDoubleClick={() => onStartRename(i)}
          onContextMenu={(e) => {
            e.preventDefault()
            onSheetMenu(i, e.clientX, e.clientY)
          }}
        >
          <span className="label">{s.name}</span>
          <PeerDots peers={places.filter((p) => (p.at as { sheet?: string } | null)?.sheet === s.name).map((p) => p.peer)} />
        </button>
      )))}
      </Section>
    </nav>
  )
})

const SheetFooterCount = memo(function SheetFooterCount({ engine }: { engine: SheetsEngine }) {
  const count = useEngineSelector(engine, (e) => e.sheets.length, 0)
  return <span>{count === 1 ? '1 sheet' : `${count} sheets`}</span>
})

const SheetFormulaBar = memo(function SheetFormulaBar({
  engine,
  editing,
  formulaInput,
  onFocus,
  onCaret,
  onEdit,
  onCommit,
  onLook,
  assistKey,
}: {
  engine: SheetsEngine
  editing: string | null
  formulaInput: React.RefObject<HTMLInputElement | null>
  onFocus: (el: HTMLInputElement) => void
  onCaret: (el: HTMLInputElement) => void
  onEdit: (text: string | null) => void
  onCommit: (text: string, move: 'down' | 'right' | 'up' | 'left' | 'none') => void
  onLook: (key: 'bold' | 'italic' | 'underline') => void
  assistKey: (e: React.KeyboardEvent) => boolean
}) {
  const { address, input } = useEngineSelector(
    engine,
    (e) => ({ address: e.cell?.address ?? '', input: e.cell?.input ?? '' }),
    { address: '', input: '' },
  )
  // A formula isn't prose.
  const nativeSpelling = useFieldSpelling(formulaInput, () => !formulaInput.current?.value.trimStart().startsWith('='), editing ?? input)
  return (
    <div className="formula-bar">
      <span className="formula-address">{address}</span>
      <span className="formula-fx">fx</span>
      <input
        ref={formulaInput}
        className="formula-input"
        data-engine-input=""
        aria-label="Cell contents"
        value={editing ?? input}
        spellCheck={nativeSpelling && !(editing ?? input).trimStart().startsWith('=')}
        onFocus={(e) => onFocus(e.currentTarget)}
        onSelect={(e) => onCaret(e.currentTarget)}
        onChange={(e) => onEdit(e.target.value)}
        onKeyDown={(e) => {
          if (assistKey(e)) {
            e.stopPropagation()
            return
          }
          const look = (isMac ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey && LOOK_KEYS[e.key.toLowerCase()]
          if (look) {
            e.preventDefault()
            onLook(look)
          } else if (e.key === 'Enter') {
            e.preventDefault()
            onCommit(editing ?? input, 'down')
          } else if (e.key === 'Escape') {
            e.preventDefault()
            onEdit(null)
          } else if (e.key === 'Tab') {
            e.preventDefault()
            onCommit(editing ?? input, 'right')
          }
          e.stopPropagation()
        }}
      />
    </div>
  )
})

/** The average, count and sum of several selected cells, once the selection has settled: adding up
 * a long column on every step of a drag would hold the drag up. */
function SelectionStatsReadout({ engine }: { engine: SheetsEngine }) {
  const key = useEngineSelector(
    engine,
    (e) => {
      const { r0, c0, r1, c1 } = e.range
      return r1 > r0 || c1 > c0 ? [e.revision, e.state.sheet, r0, c0, r1, c1].join() : ''
    },
    '',
  )
  const [stats, setStats] = useState<SelectionStats | null>(null)
  useEffect(() => {
    if (!key) return setStats(null)
    const timer = setTimeout(() => !engine.disposed && setStats(engine.selectionStats()), 80)
    return () => clearTimeout(timer)
  }, [engine, key])
  if (!key || !stats?.count) return null
  return (
    <>
      <span className="readout" data-stats="" role="status">
        {stats.average !== null && <span>Average {stats.average}</span>}
        <span>Count {stats.count.toLocaleString()}</span>
        {stats.sum !== null && <span>Sum {stats.sum}</span>}
      </span>
      <span className="sep" />
    </>
  )
}

const SheetCanvasBar = memo(function SheetCanvasBar({
  engine,
  zoom,
  onRun,
  onZoomStep,
}: {
  engine: SheetsEngine
  zoom: number
  onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown
  onZoomStep: (dir: 'in' | 'out' | 'fit' | 'reset') => void
}) {
  const { canUndo, canRedo, sheetName, circularTarget, circularLabel } = useEngineSelector(
    engine,
    (e) => {
      const st = e.state
      const c = st.circular.find((x) => x.sheet === st.sheet) ?? st.circular[0] ?? null
      return {
        canUndo: st.canUndo,
        canRedo: st.canRedo,
        sheetName: e.sheets[st.sheet]?.name ?? '',
        circularTarget: c ? `${c.sheet}:${c.row}:${c.col}` : '',
        circularLabel: c ? circularName(e, c) : '',
      }
    },
    { canUndo: false, canRedo: false, sheetName: '', circularTarget: '', circularLabel: '' },
  )
  return (
    <CanvasBar>
      <UndoRedoButtons canUndo={canUndo} canRedo={canRedo} onUndo={() => onRun({ cmd: 'undo' })} onRedo={() => onRun({ cmd: 'redo' })} />
      <span className="sep" />
      <span className="readout">{sheetName}</span>
      <span className="sep" />
      {circularTarget && (
        <>
          <button
            type="button"
            className="readout circular"
            title="A formula refers to its own cell. Click to go to it."
            onClick={() => {
              const st = engine.state
              const c = st.circular.find((x) => x.sheet === st.sheet) ?? st.circular[0]
              if (c) engine.run({ cmd: 'select', sheet: c.sheet, anchor: [c.row, c.col], focus: [c.row, c.col] })
            }}
          >
            Circular reference: {circularLabel}
          </button>
          <span className="sep" />
        </>
      )}
      <SelectionStatsReadout engine={engine} />
      <PageColorsButton />
      <ZoomControls
        zoom={zoom}
        canZoomOut={zoom > ZOOM_STEPS[0] + 0.001}
        canZoomIn={zoom < ZOOM_STEPS[ZOOM_STEPS.length - 1] - 0.001}
        onZoomOut={() => onZoomStep('out')}
        onZoomIn={() => onZoomStep('in')}
        onReset={() => onZoomStep('fit')}
        resetLabel={`Actual size (${keyLabel('Mod+0')})`}
      />
    </CanvasBar>
  )
})

const keepKeysInCells = (e: React.MouseEvent) => {
  if ((e.target as Element).closest('button') && document.activeElement?.matches('.sg-input, .sg-editor, .formula-input')) e.preventDefault()
}

const SheetInspector = memo(function SheetInspector({
  engine,
  path,
  object,
  chartNote,
  onPickPictures,
  onOpenShapeMenu,
  onTextBox,
  onSparks,
  onFormat,
  onRun,
  onOpenChartTypeMenu,
  onOpenFreezeMenu,
  setPage,
  onBreaksMenu,
  onGroupMenu,
  onHeaders,
  sortFilter,
  pivots,
  onMerge,
  onOpenBordersMenu,
  letterLook,
  draftComment,
  noteAsked,
  comments,
  linkAsked,
  onAskLink,
  onCancelLink,
  links,
}: {
  engine: SheetsEngine
  path: string | null
  /** The controls of the chart, shapes or slicer selected on the sheet. */
  object: React.ReactNode
  chartNote: string | null
  onPickPictures: () => void
  onOpenShapeMenu: (x: number, y: number) => void
  onTextBox: () => void
  onSparks: (op: SparkOp) => string | null
  onFormat: (patch: Record<string, unknown>) => void
  onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown
  onOpenChartTypeMenu: (x: number, y: number) => void
  onOpenFreezeMenu: (x: number, y: number) => void
  setPage: SetPage
  onBreaksMenu: (x: number, y: number) => void
  onGroupMenu: (x: number, y: number) => void
  onHeaders: () => void
  sortFilter: SortFilterActions
  pivots: PivotActions
  onMerge: () => void
  onOpenBordersMenu: (x: number, y: number) => void
  /** How the letters selected in the cell being typed in look. */
  letterLook: TextLook | null
  draftComment: DraftComment | null
  noteAsked: { id: string } | null
  comments: CommentActions
  linkAsked: number
  onAskLink: () => void
  onCancelLink: () => void
  links: { open: (link: { address: string }) => void; set: (typed: string | null) => void }
}) {
  const csv = useEngineSelector(engine, (e) => e.state.csv, false)
  const inPivot = useEngineSelector(engine, (e) => !!e.pivotAt(), false)
  const sparked = useEngineSelector(engine, (e) => !!e.cell?.spark, false)
  const tabled = useEngineSelector(engine, (e) => !!e.cell?.table, false)
  const commented = useEngineSelector(engine, (e) => e.commentsOf(e.state.sheet).length > 0, false)
  const link = useEngineSelector(engine, (e) => ({ is: !!e.cell?.link, at: `${e.state.sheet}:${e.state.focus.join()}` }), { is: false, at: '' })
  // The cell a link was asked for on, until another is picked: its field shows, and only then takes the keyboard.
  const asked = useRef({ times: 0, at: '' })
  if (asked.current.times !== linkAsked) asked.current = { times: linkAsked, at: linkAsked ? link.at : '' }
  else if (asked.current.at !== link.at) asked.current.at = ''
  const asking = asked.current.at ? linkAsked : 0
  const linking = link.is || !!asking
  const inserts = (icons: boolean) => (
    <InsertBlock icons={icons}>
      <ActGrid icons={icons}>
        <Act
          icon={<ChartColumn size={15} />}
          label="Chart"
          aria-label="Insert chart"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            onOpenChartTypeMenu(r.left, r.bottom + 4)
          }}
        />
        <Act icon={<ImageIcon size={15} />} label="Picture" aria-label="Insert picture…" onClick={onPickPictures} />
        <Act
          icon={<ShapesIcon size={15} />}
          label="Shape"
          aria-label="Insert shape"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            onOpenShapeMenu(r.left, r.bottom + 4)
          }}
        />
        <Act icon={<Type size={15} />} label="Text box" aria-label="Insert text box" onClick={onTextBox} />
        <Act icon={<Link size={15} />} label="Link" active={link.is} title={withKeys('Add or edit link', 'xlsx.link')} onClick={onAskLink} />
        <Act icon={<MessageSquarePlus size={15} />} label="Comment" aria-label="Insert comment" title={withKeys('Add comment', 'xlsx.comment')} onClick={() => comments.add(false)} />
      </ActGrid>
      {chartNote && <p className="ed-empty">{chartNote}</p>}
    </InsertBlock>
  )
  // Their blocks need the room.
  const compact = inPivot || sparked || tabled || linking
  return (
    <TabbedBlocks
      kind="xlsx"
      names={tabled ? { 'sort-filter': 'Table' } : undefined}
      asked={[draftComment, noteAsked, linkAsked]}
      edit={
        object && (
          <>
            {object}
            {inserts(true)}
          </>
        )
      }
      aside={[...(inPivot ? ['rows-columns'] : []), ...(commented || draftComment ? [] : ['comments'])]}
      blocks={{
        pivot: inPivot && <PivotPanel engine={engine} actions={pivots} />,
        sparklines: sparked && <SparkPanel engine={engine} onChange={onSparks} />,
        cells: (
          <CellNumberFormatSection engine={engine} onFormat={onFormat}>
            <CellTextSection engine={engine} letters={letterLook} onFormat={onFormat} onOpenBordersMenu={onOpenBordersMenu} />
            <CellAlignFields engine={engine} onFormat={onFormat} onMerge={onMerge} />
          </CellNumberFormatSection>
        ),
        comments: !csv && <CommentsSectionShell engine={engine} draft={draftComment} editing={noteAsked} actions={comments} />,
        link: !csv && linking && <LinkSection engine={engine} asked={asking} onCancel={onCancelLink} onOpen={links.open} onSet={links.set} />,
        'sort-filter': <DataSection engine={engine} actions={sortFilter} onRun={onRun} onPivot={() => pivots.open({ kind: 'create' })} onSlicers={pivots.slicers} />,
        chart: !csv && inserts(compact),
        'table-more': !csv && tabled && <LazyTableOptions engine={engine} onRun={onRun} />,
        'alt-table': !csv && tabled && <LazyTableAltText engine={engine} onRun={onRun} />,
        conditional: !csv && <ConditionalSectionShell engine={engine} onRun={onRun} />,
        validation: !csv && <ValidationSectionShell engine={engine} onRun={onRun} />,
        'rows-columns': <RowsColumnsSection engine={engine} onRun={onRun} onOpenFreezeMenu={onOpenFreezeMenu} onGroupMenu={onGroupMenu} />,
        'page-setup': !csv && <PageSetupSectionShell engine={engine} setPage={setPage} onBreaksMenu={onBreaksMenu} onHeaders={onHeaders} />,
        sheet: !csv && <SheetMetaSection engine={engine} onRun={onRun} />,
        encoding: csv && <EncodingSection engine={engine} onRun={onRun} />,
        check: <CheckSection doc={{ kind: 'xlsx', engine }} />,
        file: (
          <Section title="File">
            <p className="ed-empty">{path ? path.replace(/^\/Users\/[^/]+/, '~') : 'Not saved yet'}</p>
          </Section>
        ),
      }}
    />
  )
})

/** Not a format: the choice to type one. */
const TYPED = '\0'

/** The Cells block: its head names the selected cells, then the number format; the text tools come in as children. */
const CellNumberFormatSection = memo(function CellNumberFormatSection({
  engine,
  onFormat,
  children,
}: {
  engine: SheetsEngine
  onFormat: (patch: Record<string, unknown>) => void
  children: React.ReactNode
}) {
  const { title, numberFormat } = useEngineSelector(
    engine,
    (e) => {
      const r = e.range
      const n = (r.r1 - r.r0 + 1) * (r.c1 - r.c0 + 1)
      return {
        title: n > 1 ? `${columnName(r.c0)}${r.r0 + 1}:${columnName(r.c1)}${r.r1 + 1}` : (e.cell?.address ?? ''),
        numberFormat: e.cell?.numberFormat ?? '',
      }
    },
    { title: '', numberFormat: '' },
  )
  // The workbook's own can be read again only once there are more.
  const count = useEngineSelector(engine, (e) => e.numberFormatCount, 0)
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const own = useMemo(() => (JSON.parse(engine.doc.numberFormats()) as string[]).filter((code) => !NUMBER_FORMATS.some((f) => f.value === code)), [engine, count])
  const options = useMemo(() => [...NUMBER_FORMATS, ...own.map((code) => ({ value: code, label: code })), { value: TYPED, label: 'Custom…' }], [own])
  const [typing, setTyping] = useState<string | null>(null)
  useEffect(() => setTyping(null), [title])
  const finish = (typed: string) => {
    const out = formatCode(typed)
    if ('error' in out) return void showDialog({ kind: 'info', title: 'Can’t use this format', message: out.error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
    setTyping(null)
    if (out.code !== numberFormat) onFormat({ numberFormat: out.code })
  }
  return (
    <Section title="Cells" actions={<span className="block-count">{title}</span>}>
      <SelectField
        value={typing !== null ? TYPED : options.some((f) => f.value === numberFormat) ? numberFormat : null}
        placeholder={numberFormat || 'Custom'}
        options={options}
        onChange={(v) => {
          setTyping(v === TYPED ? numberFormat : null)
          if (v !== TYPED) onFormat({ numberFormat: v })
        }}
      />
      {typing !== null && (
        <TextField
          autoFocus
          aria-label="Number format"
          defaultValue={typing}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              // It would press the button of what `finish` may open.
              e.preventDefault()
              finish(e.currentTarget.value)
            }
            if (e.key === 'Escape') setTyping(null)
          }}
        />
      )}
      {children}
    </Section>
  )
})

const CellTextSection = memo(function CellTextSection({
  engine,
  letters,
  onFormat,
  onOpenBordersMenu,
}: {
  engine: SheetsEngine
  letters: TextLook | null
  onFormat: (patch: Record<string, unknown>) => void
  onOpenBordersMenu: (x: number, y: number) => void
}) {
  const cell = useEngineSelector(
    engine,
    (e) => ({
      font: e.cell?.font ?? 'Calibri',
      size: e.cell?.size ?? 11,
      bold: !!e.cell?.bold,
      italic: !!e.cell?.italic,
      underline: !!e.cell?.underline,
      strike: !!e.cell?.strike,
      color: e.cell?.color ?? null,
      fill: e.cell ? JSON.stringify(cellFill(e.cell)) : 'null',
      csv: e.state.csv,
    }),
    { font: 'Calibri', size: 11, bold: false, italic: false, underline: false, strike: false, color: null as string | null, fill: 'null', csv: false },
  )
  const t = letters ? { ...cell, font: letters.font ?? cell.font, size: letters.size ?? cell.size, bold: !!letters.bold, italic: !!letters.italic, underline: !!letters.underline, strike: !!letters.strike, color: letters.color ?? null } : cell
  const fill = useMemo(() => JSON.parse(t.fill) as FillLook | null, [t.fill])
  const fontOptions = useMemo(
    () => [...new Set([...(t.font ? [t.font] : []), ...FONTS])].map((f) => ({ value: f, label: f })),
    [t.font],
  )
  return (
    <>
      <div className="ed-font-row">
        <SelectField value={t.font} options={fontOptions} onChange={(f) => onFormat({ font: f })} />
        <NumberField label={<span className="sr-label">Font size</span>} value={t.size} precision={1} step={1} min={1} max={409} onCommit={(v) => onFormat({ size: v })} />
      </div>
      <Tools>
        {!t.csv && <FormatPainter engine={engine} />}
        <IconButton label={`Bold (${keyLabel('Mod+B')})`} active={t.bold} onClick={() => onFormat({ bold: !t.bold })}>
          <Bold size={15} />
        </IconButton>
        <IconButton label={`Italic (${keyLabel('Mod+I')})`} active={t.italic} onClick={() => onFormat({ italic: !t.italic })}>
          <Italic size={15} />
        </IconButton>
        <IconButton label={`Underline (${keyLabel('Mod+U')})`} active={t.underline} onClick={() => onFormat({ underline: !t.underline })}>
          <Underline size={15} />
        </IconButton>
        <IconButton label="Strikethrough" active={t.strike} onClick={() => onFormat({ strike: !t.strike })}>
          <Strikethrough size={15} />
        </IconButton>
        {letters && (
          <>
            <IconButton label="Superscript" active={letters.vert === 'super'} onClick={() => onFormat({ vert: letters.vert === 'super' ? null : 'super' })}>
              <Superscript size={15} />
            </IconButton>
            <IconButton label="Subscript" active={letters.vert === 'sub'} onClick={() => onFormat({ vert: letters.vert === 'sub' ? null : 'sub' })}>
              <Subscript size={15} />
            </IconButton>
          </>
        )}
      </Tools>
      <ColorDots value={t.color} colors={TEXT_COLORS} label="Text color" theme={t.csv ? undefined : engine.theme} onChange={(color) => onFormat({ color })} />
      <CellFillFields look={fill} accent={engine.theme.find((c) => c[0] === 'accent1')?.[1] ?? '#4472C4'} theme={t.csv ? undefined : engine.theme} onChange={(look) => onFormat(fillPatch(look))}>
        <Act
          icon={<Grid2x2 size={15} />}
          label="Borders"
          aria-haspopup="menu"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            onOpenBordersMenu(r.left, r.bottom + 4)
          }}
        />
      </CellFillFields>
    </>
  )
})

/** The lines people reach for, by Excel's names. It has seven more, which stay in a file that has them. */
const BORDER_LINES = [
  { value: 'thin', label: 'Thin' },
  { value: 'medium', label: 'Medium' },
  { value: 'thick', label: 'Thick' },
  { value: 'dashed', label: 'Dashed' },
  { value: 'dotted', label: 'Dotted' },
  { value: 'double', label: 'Double' },
]

const CellAlignFields = memo(function CellAlignFields({
  engine,
  onFormat,
  onMerge,
}: {
  engine: SheetsEngine
  onFormat: (patch: Record<string, unknown>) => void
  onMerge: () => void
}) {
  const { align, valign, wrap, shrink, merged, borderColor, borderStyle, csv } = useEngineSelector(
    engine,
    (e) => ({
      align: (e.cell?.align as 'left' | 'center' | 'right' | null) ?? null,
      valign: (e.cell?.valign as 'top' | 'center' | 'bottom' | null) ?? 'bottom',
      wrap: !!e.cell?.wrap,
      shrink: !!e.cell?.shrink,
      merged: !!e.cell?.merged,
      borderColor: e.cell?.borderColor ?? null,
      borderStyle: e.cell?.borderStyle ?? null,
      csv: e.state.csv,
    }),
    { align: null as 'left' | 'center' | 'right' | null, valign: 'bottom' as 'top' | 'center' | 'bottom', wrap: false, shrink: false, merged: false, borderColor: null as string | null, borderStyle: null as string | null, csv: false },
  )
  return (
    <>
      <Tools>
        {(
          [
            ['left', 'Align left', <AlignLeft size={15} key="l" />],
            ['center', 'Center', <AlignCenter size={15} key="c" />],
            ['right', 'Align right', <AlignRight size={15} key="r" />],
          ] as const
        ).map(([value, label, icon]) => (
          <IconButton key={value} label={label} active={align === value} onClick={() => onFormat({ align: value })}>
            {icon}
          </IconButton>
        ))}
        {(
          [
            ['top', 'Top', <AlignVerticalJustifyStart size={15} key="t" />],
            ['center', 'Middle', <AlignVerticalJustifyCenter size={15} key="m" />],
            ['bottom', 'Bottom', <AlignVerticalJustifyEnd size={15} key="b" />],
          ] as const
        ).map(([value, label, icon]) => (
          <IconButton key={value} label={label} active={valign === value} onClick={() => onFormat({ valign: value })}>
            {icon}
          </IconButton>
        ))}
        <IconButton label={merged ? 'Unmerge' : 'Merge'} title={merged ? 'Unmerge cells' : 'Merge cells'} active={merged} onClick={onMerge}>
          <Merge size={15} />
        </IconButton>
        <IconButton label="Wrap" title="Wrap text" active={wrap} onClick={() => onFormat({ wrap: !wrap })}>
          <WrapText size={15} />
        </IconButton>
        <IconButton label="Shrink" title="Shrink text to fit its cell" active={shrink} onClick={() => onFormat({ shrink: !shrink })}>
          <Shrink size={15} />
        </IconButton>
      </Tools>
      {borderColor && (
        <div className="ed-pair">
          <SelectField value={BORDER_LINES.some((l) => l.value === borderStyle) ? borderStyle : null} placeholder="Other" options={BORDER_LINES} onChange={(style) => onFormat({ borderStyle: style })} />
          <ColorField value={borderColor} label="Border color" theme={csv ? undefined : engine.theme} onChange={(hex) => onFormat({ borderColor: hex })} />
        </div>
      )}
    </>
  )
})

const RowsColumnsSection = memo(function RowsColumnsSection({
  engine,
  onRun,
  onOpenFreezeMenu,
  onGroupMenu,
}: {
  engine: SheetsEngine
  onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown
  onOpenFreezeMenu: (x: number, y: number) => void
  onGroupMenu: (x: number, y: number) => void
}) {
  const { frozen, csv } = useEngineSelector(engine, (e) => ({ frozen: e.geometryOf(e.state.sheet).info.frozen.some(Boolean), csv: e.state.csv }), { frozen: false, csv: false })
  return (
    <Section title="Rows and columns">
      <ActGrid fit>
        <Act icon={<ArrowUpToLine size={15} />} label="Row above" title="Insert row above" onClick={() => onRun({ cmd: 'shiftRows', sheet: engine.state.sheet, at: engine.range.r0, n: 1 })} />
        <Act icon={<ArrowDownToLine size={15} />} label="Row below" title="Insert row below" onClick={() => onRun({ cmd: 'shiftRows', sheet: engine.state.sheet, at: engine.range.r1 + 1, n: 1 })} />
        <Act icon={<ArrowLeftToLine size={15} />} label="Column left" title="Insert column left" onClick={() => onRun({ cmd: 'shiftCols', sheet: engine.state.sheet, at: engine.range.c0, n: 1 })} />
        <Act icon={<ArrowRightToLine size={15} />} label="Column right" title="Insert column right" onClick={() => onRun({ cmd: 'shiftCols', sheet: engine.state.sheet, at: engine.range.c1 + 1, n: 1 })} />
        <DeleteLinesActs engine={engine} onRun={onRun} />
        {!csv && <HideLinesActs engine={engine} onRun={onRun} />}
        {!csv && (
          <>
            <Act
              icon={<ListTree size={15} />}
              label="Group"
              title="Group rows or columns"
              aria-haspopup="menu"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                onGroupMenu(r.left, r.bottom + 4)
              }}
            />
            <Act
              icon={<Snowflake size={15} />}
              label="Freeze panes"
              active={frozen}
              title="Keep rows or columns visible while scrolling"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                onOpenFreezeMenu(r.left, r.bottom + 4)
              }}
            />
          </>
        )}
      </ActGrid>
      {csv && <SheetSizeFields engine={engine} onRun={onRun} />}
    </Section>
  )
})

/** How many rows and columns the sheet has. */
function SheetSizeFields({ engine, onRun }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown }) {
  const { rows, cols } = useEngineSelector(
    engine,
    (e) => {
      const { rows, cols } = e.geometryOf(e.state.sheet).info
      return { rows, cols }
    },
    { rows: 0, cols: 0 },
  )
  return (
    <div className="grid-2">
      <NumberField label="Rows" value={rows} min={1} max={1048576} onCommit={(nextRows) => onRun({ cmd: 'sheetSize', sheet: engine.state.sheet, rows: nextRows, cols: engine.geometryOf(engine.state.sheet).info.cols })} />
      <NumberField label="Columns" value={cols} min={1} max={16384} onCommit={(nextCols) => onRun({ cmd: 'sheetSize', sheet: engine.state.sheet, rows: engine.geometryOf(engine.state.sheet).info.rows, cols: nextCols })} />
    </div>
  )
}

/** The delete-rows and delete-columns actions, named for one line or several, so only they follow the selection's size. */
const DeleteLinesActs = memo(function DeleteLinesActs({ engine, onRun }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown }) {
  const { manyRows, manyCols } = useEngineSelector(
    engine,
    (e) => ({ manyRows: e.range.r1 > e.range.r0, manyCols: e.range.c1 > e.range.c0 }),
    { manyRows: false, manyCols: false },
  )
  return (
    <>
      <Act icon={<Minus size={15} />} label={manyRows ? 'Delete rows' : 'Delete row'} onClick={() => { const r = engine.range; onRun({ cmd: 'deleteVisibleRows', sheet: engine.state.sheet, from: r.r0, to: r.r1 }) }} />
      <Act icon={<Minus size={15} />} label={manyCols ? 'Delete columns' : 'Delete column'} onClick={() => { const r = engine.range; onRun({ cmd: 'shiftCols', sheet: engine.state.sheet, at: r.c0, n: -(r.c1 - r.c0 + 1) }) }} />
    </>
  )
})

/** Hiding the selection's rows or columns, and showing those hidden in it or right beside it. */
const HideLinesActs = memo(function HideLinesActs({ engine, onRun }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown }) {
  const { manyRows, manyCols, allRows, allCols, rows, cols } = useEngineSelector(
    engine,
    (e) => {
      const { r0, c0, r1, c1 } = e.range
      const g = e.geometryOf(e.state.sheet)
      return { manyRows: r1 > r0, manyCols: c1 > c0, allRows: r0 === 0 && r1 === g.info.rows - 1, allCols: c0 === 0 && c1 === g.info.cols - 1, rows: g.hidesAny(true, r0, r1), cols: g.hidesAny(false, c0, c1) }
    },
    { manyRows: false, manyCols: false, allRows: false, allCols: false, rows: false, cols: false },
  )
  const hide = (rows: boolean, hide: boolean) => {
    const targetSheet = engine.state.sheet
    const { r0, c0, r1, c1 } = engine.range
    const editRevision = engine.editRevision
    const title = `Can’t ${hide ? 'hide' : 'show'} these ${rows ? 'rows' : 'columns'}`
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const out = onRun({ cmd: 'hideLines', sheet: targetSheet, rows, from: rows ? r0 : c0, to: rows ? r1 : c1, hide }) as { error?: string } | null
        if (out?.error) void showDialog({ kind: 'info', title, message: out.error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
      },
      () => void showDialog({ kind: 'info', title, message: 'Check your internet connection and try again.', buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' }),
    )
  }
  return (
    <>
      <Act icon={<EyeOff size={15} />} label={manyRows ? 'Hide rows' : 'Hide row'} disabled={allRows} onClick={() => hide(true, true)} />
      <Act icon={<EyeOff size={15} />} label={manyCols ? 'Hide columns' : 'Hide column'} disabled={allCols} onClick={() => hide(false, true)} />
      {(rows || cols) && (
        <>
          <Act icon={<Eye size={15} />} label="Show rows" title="Show the hidden rows" disabled={!rows} onClick={() => hide(true, false)} />
          <Act icon={<Eye size={15} />} label="Show columns" title="Show the hidden columns" disabled={!cols} onClick={() => hide(false, false)} />
        </>
      )}
    </>
  )
})

const SheetMetaSection = memo(function SheetMetaSection({
  engine,
  onRun,
}: {
  engine: SheetsEngine
  onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown
}) {
  const [protecting, setProtecting] = useState<number | null>(null)
  const [naming, setNaming] = useState(false)
  const { sheet, name, count, isProtected, password, locked, hidden, rtl } = useEngineSelector(
    engine,
    (e) => {
      const p = e.protectionOf()
      return { sheet: e.state.sheet, name: e.sheets[e.state.sheet]?.name ?? '', count: e.sheets.filter((s) => !s.hidden).length, isProtected: !!p, password: !!p?.password, locked: !!e.cell?.locked, hidden: !!e.cell?.hidden, rtl: !!e.geometryOf(e.state.sheet).info.rtl }
    },
    { sheet: 0, name: '', count: 1, isProtected: false, password: false, locked: true, hidden: false, rtl: false },
  )
  return (
    <Section title="Sheet">
      <TextField
        key={`${sheet}-${name}`}
        defaultValue={name}
        aria-label="Sheet name"
        onKeyDown={(e) => {
          if (e.key === 'Enter') onRun({ cmd: 'renameSheet', sheet, name: e.currentTarget.value })
        }}
        onBlur={(e) => onRun({ cmd: 'renameSheet', sheet, name: e.currentTarget.value })}
      />
      <BlockRow end={<Switch label="Right to left" checked={rtl} onChange={(on) => onRun({ cmd: 'rightToLeft', sheet, on })} />}>Right to left</BlockRow>
      <SheetSizeFields engine={engine} onRun={onRun} />
      {!isProtected && (
        <>
          <Checkbox label="Lock the selected cells" checked={locked} onChange={(to) => onRun({ cmd: 'format', sheet, range: engine.range, patch: { locked: to } })} />
          <Checkbox label="Hide their formulas" checked={hidden} onChange={(to) => onRun({ cmd: 'format', sheet, range: engine.range, patch: { hidden: to } })} />
        </>
      )}
      <ActGrid columns={1}>
        <Act icon={<Tag size={15} />} label="Names…" title="Manage named ranges and formulas" onClick={() => void engine.loadCommands().then(() => setNaming(true), () => void showDialog({ kind: 'info', title: 'Can’t open the names', message: 'Check your internet connection and try again.', buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' }))} />
        <Act
          icon={isProtected ? <LockOpen size={15} /> : <Lock size={15} />}
          label={isProtected ? 'Unprotect sheet' : 'Protect sheet…'}
          title={isProtected ? undefined : 'Prevent edits to locked cells and hide protected formulas'}
          onClick={() => {
            const targetSheet = sheet
            const editRevision = engine.editRevision
            engine.afterCommands(
              () => {
                if (engine.editRevision !== editRevision || engine.state.sheet !== targetSheet) return
                if (isProtected && !password) onRun({ cmd: 'protect', sheet: targetSheet, draft: { on: false } })
                else setProtecting(targetSheet)
              },
              () => void showDialog({ kind: 'info', title: 'Can’t change protection', message: 'Check your internet connection and try again.', buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' }),
            )
          }}
        />
      </ActGrid>
      {naming && <NamesDialog engine={engine} onClose={() => setNaming(false)} />}
      {protecting !== null && <ProtectDialog engine={engine} sheet={protecting} onClose={() => setProtecting(null)} />}
      <Button variant="danger" block disabled={count <= 1} onClick={() => onRun({ cmd: 'deleteSheet', sheet })}>
        <Trash2 size={14} /> Delete sheet
      </Button>
    </Section>
  )
})

const ENCODINGS: Record<string, string> = {
  'utf-8': 'Unicode (UTF-8)',
  'windows-1252': 'Western European (Windows-1252)',
  shift_jis: 'Japanese (Shift-JIS)',
}

/** The encoding a CSV file is read in. For one that isn't Unicode, it's a guess. */
const EncodingSection = memo(function EncodingSection({
  engine,
  onRun,
}: {
  engine: SheetsEngine
  onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown
}) {
  const { encoding, encodings } = useEngineSelector(
    engine,
    (e) => ({ encoding: e.state.encoding, encodings: e.state.encodings.join() }),
    { encoding: null as string | null, encodings: '' },
  )
  if (!encodings) return null
  return (
    <Section title="Text encoding">
      <SelectField
        value={encoding}
        options={encodings.split(',').map((value) => ({ value, label: ENCODINGS[value] ?? value }))}
        onChange={(value) => {
          const out = onRun({ cmd: 'setEncoding', encoding: value }) as { error?: string } | null
          if (out?.error) void showDialog({ kind: 'info', title: 'Can’t change the encoding', message: out.error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
        }}
      />
      <p className="ed-empty">If letters look wrong, try another. The file saves in the one you pick.</p>
    </Section>
  )
})

/** A cell in a circular reference as Excel's status bar names it: `A1`, or `Sheet2!A1` on another sheet. */
function circularName(engine: SheetsEngine, c: { sheet: number; row: number; col: number }) {
  const cell = `${columnName(c.col)}${c.row + 1}`
  return c.sheet === engine.state.sheet ? cell : `${quoteSheet(engine.sheets[c.sheet]?.name ?? '')}!${cell}`
}

const CELL_FILL_KINDS = [
  { value: 'none', label: 'None' },
  { value: 'color', label: 'Color' },
  { value: 'gradient', label: 'Gradient' },
  { value: 'pattern', label: 'Pattern' },
]

/** Plain cell fill (none/color) rendered inline; gradient/pattern lazy-loads `LookFields.tsx`. */
function CellFillFields({ look, accent, theme, onChange, children }: { look: FillLook | null; accent: string; theme?: ThemeColors; onChange: (look: FillLook) => void; /** Goes beside it. */ children: React.ReactNode }) {
  if (look?.kind === 'gradient' || look?.kind === 'pattern') {
    return (
      <>
        {children}
        <LazyFillFields cell label="Fill" look={look} kinds={['none', 'color', 'gradient', 'pattern']} accent={accent} theme={theme} onChange={onChange} />
      </>
    )
  }
  const change = (to: string) => {
    const main = look?.kind === 'color' ? look.hex : accent
    const plain = '#FFFFFF'
    if (to === 'none') onChange({ kind: 'none' })
    else if (to === 'color') onChange({ kind: 'color', hex: main })
    else if (to === 'gradient') onChange({ kind: 'gradient', stops: [[0, main], [100, main.slice(0, 7).toUpperCase() === accent.toUpperCase() ? plain : accent]], angle: 90, from: 'center', turns: true })
    else if (to === 'pattern') onChange({ kind: 'pattern', preset: 'lightUp', fore: accent, back: main.slice(0, 7).toUpperCase() === accent.toUpperCase() ? plain : main })
  }
  return (
    <>
      <div className="ed-pair">
        <SelectField label="Fill" value={look?.kind ?? null} placeholder="Mixed" options={CELL_FILL_KINDS} onChange={change} />
        {children}
      </div>
      {look?.kind === 'color' && <ColorField value={look.hex} label="Fill color" theme={theme} onChange={(to) => onChange({ kind: 'color', hex: `#${to}` })} />}
      {!look && <ColorField value={null} label="Fill color" theme={theme} onChange={(hex) => onChange({ kind: 'color', hex: `#${hex}` })} />}
    </>
  )
}

const CommentsSectionShell = memo(function CommentsSectionShell({ engine, draft, editing, actions }: { engine: SheetsEngine; draft: DraftComment | null; editing: { id: string } | null; actions: CommentActions }) {
  const hasAny = useEngineSelector(engine, (e) => e.commentsOf(e.state.sheet).length > 0, false)
  if (hasAny || draft) return <LazyCommentsSection engine={engine} draft={draft} editing={editing} actions={actions} />
  return (
    <Section
      title="Comments"
      actions={
        <span className="block-head-end">
          <Count n={0} />
          <IconButton
            label={withKeys('Add comment', 'xlsx.comment')}
            size="sm"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => actions.add(false)}
          >
            <MessageSquarePlus size={14} />
          </IconButton>
        </span>
      }
    />
  )
})

const DataSection = memo(function DataSection({ engine, actions, onRun, onPivot, onSlicers }: { engine: SheetsEngine; actions: SortFilterActions; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown; onPivot: () => void; onSlicers: () => void }) {
  const table = useEngineSelector(engine, (e) => e.cell?.table?.range ?? '', '')
  const { on, active, at, csv } = useEngineSelector(
    engine,
    (e) => {
      const [r, c] = e.state.anchor
      const filters = e.geometryOf(e.state.sheet).info.filters
      const f = filters?.find((f) => r >= f.row && r <= f.r1 && c >= f.c0 && c <= f.c1) ?? filters?.[0]
      return { on: !!f, active: !!f?.active.length, at: f ? `${f.row},${f.c0}` : '', csv: e.state.csv }
    },
    { on: false, active: false, at: '', csv: false },
  )
  const [row, col] = at.split(',').map(Number)
  const quick = (desc: boolean) => actions.sort([{ col: engine.state.anchor[1], desc }])
  const preload = () => {
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
  }
  return (
    <Section title={table ? 'Table' : 'Data'} actions={table && <span className="block-count">{table}</span>}>
      {table && <LazyTableStyle engine={engine} />}
      <div onPointerEnter={preload} onFocus={preload}>
      <ActGrid fit>
        <Act icon={<ArrowDownAZ size={15} />} label="Sort A to Z" title="Sort rows by this column, lowest first" onClick={() => quick(false)} />
        <Act icon={<ArrowDownZA size={15} />} label="Sort Z to A" title="Sort rows by this column, highest first" onClick={() => quick(true)} />
        <Act icon={<ArrowUpDown size={15} />} label="Sort by…" title="Sort by more than one column" onClick={actions.openSort} />
        {!csv && (
          <Act
            icon={<Funnel size={15} />}
            label="Filter"
            active={on}
            title={on ? 'Remove filters and show all rows' : 'Add filter buttons to the first row'}
            onClick={actions.toggleFilter}
          />
        )}
        {active && <Act icon={<FunnelX size={15} />} label="Show all" title="Clear every column’s filter" onClick={() => actions.clearFilter(row, col)} />}
        {active && <Act icon={<RotateCw size={15} />} label="Reapply" title="Filter again after changing cells" onClick={() => actions.reapplyFilter(row, col)} />}
        {!csv && <MakeTableActs engine={engine} onRun={onRun} onPivot={onPivot} onSlicers={onSlicers} />}
      </ActGrid>
      </div>
    </Section>
  )
})

/** Makes a table or PivotTable of the picked cells, or slicers for the table they're in. */
const MakeTableActs = memo(function MakeTableActs({ engine, onRun, onPivot, onSlicers }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown; onPivot: () => void; onSlicers: () => void }) {
  const tabled = useEngineSelector(engine, (e) => !!e.cell?.table, false)
  const failed = (message: string) => void showDialog({ kind: 'info', title: 'Can’t make a table', message, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
  const make = () => {
    const { sheet } = engine.state
    const range = engine.range
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const out = onRun({ cmd: 'createTable', sheet, range }) as { error?: string } | null
        if (out?.error) failed(out.error)
      },
      () => failed('Check your internet connection and try again.'),
    )
  }
  return (
    <>
      {tabled ? (
        <Act icon={<Funnel size={15} />} label="Slicers…" aria-label="Insert slicers…" title="Filter the table with buttons" onClick={onSlicers} />
      ) : (
        <Act icon={<Table2 size={15} />} label="Make table" title="Use the first row as headers" onClick={make} />
      )}
      <Act icon={<Sheet size={15} />} label="PivotTable…" title="Summarize data by category" onClick={onPivot} />
    </>
  )
})

const ConditionalSectionShell = memo(function ConditionalSectionShell({ engine, onRun }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown }) {
  const sheet = useEngineSelector(engine, (e) => e.state.sheet, 0)
  return (
    <Section title="Conditional formatting">
      <LazyConditionalRules key={sheet} engine={engine} onRun={onRun} />
    </Section>
  )
})

const ValidationSectionShell = memo(function ValidationSectionShell({ engine, onRun }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown }) {
  return (
    <Section title="Data validation">
      <LazyValidationRule engine={engine} onRun={onRun} />
    </Section>
  )
})

const PageSetupSectionShell = memo(function PageSetupSectionShell(props: { engine: SheetsEngine; setPage: SetPage; onBreaksMenu: (x: number, y: number) => void; onHeaders: () => void }) {
  return (
    <Section title="Page setup">
      <LazyPageFields {...props} />
    </Section>
  )
})
