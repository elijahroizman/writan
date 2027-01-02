import type { PdfAnnotationObject } from '@embedpdf/models'
import { markPart } from '../../lib/replay'
import { PdfAnnotationName, PdfAnnotationSubtype, PdfBlendMode, PdfStandardFont, PdfTextAlignment, PdfVerticalAlignment } from '@embedpdf/models'
import {
  ArrowDownToLine,
  ArrowUpToLine,
  Copy,
  FileOutput,
  FilePen,
  FilePlus2,
  Highlighter,
  ImagePlus,
  MessageSquarePlus,
  Minus,
  MousePointer2,
  MoveHorizontal,
  PenLine,
  Plus,
  Redo2,
  RotateCcw,
  RotateCw,
  Scaling,
  ScanText,
  Signature,
  SquareDashed,
  StepForward,
  Stamp,
  Trash2,
  Type,
  Undo2,
} from 'lucide-react'
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import type { EditorProps } from '../../App'
import { CanvasBar, FindBar, formatZoom, Workbench, PageColorsButton } from '../../components/Workbench'
import { Act, ActGrid, Count, InspectorBlocks, Tools } from '../blocks'
import { OpenFailed } from '../../components/OpenFailed'
import type { MenuEntry } from '../../components/ui'
import { PasswordPrompt } from '../../components/PasswordPrompt'
import { CenterState, IconButton, inGroups, LinkButton, PopoverMenu, Section, Segmented, Switch } from '../../components/ui'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../../lib/editorFocus'
import { useOcrPacks } from '../../lib/ocr/packs'
import { usePictureDrops } from '../../lib/pictureDrops'
import * as platform from '../../lib/platform'
import { keyLabel } from '../../lib/keys'
import { keysFor, withKeys } from '../../state/shortcuts'
import { formatVersionSize } from '../../state/modals'
import { copyKeptOut } from '../../state/keptOut'
import { usePdfToWord } from '../../state/pdfToWord'
import { isOwnFile, registerEditor, saveNear, useWorkspace } from '../../state/workspace'
import { documentFailed, documentReady, documentWaiting } from '../../lib/analytics/documents'
import { isCancelled, PdfEngine, Priority } from './engine/client'
import { scriptsOf } from './scripts'
import { fieldFilled, fillable, matchIds, type Annot, type AttachedFile, type Box, type DocMeta, type Layers, type MarkRef, type Match, type NoteText, type OutlineItem, type PageInfo, type RemovedMarks } from './engine/protocol'
import { DocStore, drawBitmap } from './engine/store'
import { History } from './history'
import { pdfDate } from './notes'
import { type AnnotLocator, encodeWalImage, locatorForAnnot, PdfRecoveryJournal, replayPdfWal, uniqueAnnotMatch } from './recoveryWal'
import type { OcrProgress } from './ocr'
import { isScannedPage, recognizePages, searchPageText } from './ocr'
import { Outline, Thumbnails } from './Sidebar'
import { AttachedFiles, openAttached, saveAttached } from './AttachedFiles'
import { LayerList } from './LayerList'
import type { SavedSignature, SignChoice } from './signatures'
import { markPng, PlaceLayer, pngBytes, SignaturePad, SignPanel, useSignatures } from './signatures'
import type { AnnotationActions, CommentDraft, Stroke } from './viewer/layers'
import { AnnotationLayer, DraftLayer, DrawLayer, InkPreview, SearchLayer, TextDraft, TextLayer, TextToolLayer } from './viewer/layers'
import { idRange, rangeBoxes, type PageText } from './text/model'
import type { TextSelection } from './text/selection'
import { useTextSelection } from './text/useTextSelection'
import type { PageSlot, ViewerHandle } from './viewer/Viewer'
import { openAt, Viewer } from './viewer/Viewer'
import './pdf.css'
import { track } from '../../state/analytics'
import { askName } from '../../state/name'

const HIGHLIGHT_COLORS = ['#FFFF98', '#53FFBC', '#80EBFF', '#FFCBE6', '#FF4F5F']
const INK_COLORS = ['#000000', '#E5484D', '#2F6FED', '#1F9D55', '#F5A524']
/** Drawing pauses longer than this finish the drawing (strokes before it become one annotation). */
const INK_IDLE_MS = 1200
/** Background tabs let go of their page drawings after this long. */
const SLEEP_AFTER_MS = 30_000

type ToolId = 'select' | 'highlight' | 'comment' | 'text' | 'draw' | 'image' | 'sign'
const TOOLS: { id: ToolId; label: string; icon: React.ReactNode; hint: string }[] = [
  { id: 'select', label: 'Select', icon: <MousePointer2 size={15} />, hint: 'Select text and annotations' },
  { id: 'highlight', label: 'Highlight', icon: <Highlighter size={15} />, hint: 'Select text to highlight it' },
  { id: 'comment', label: 'Add comment', icon: <MessageSquarePlus size={15} />, hint: 'Comment on the selected text, or click where a note goes' },
  { id: 'text', label: 'Text', icon: <Type size={15} />, hint: 'Click on a page to add text' },
  { id: 'draw', label: 'Draw', icon: <PenLine size={15} />, hint: 'Draw freehand on a page, or sign your name' },
  { id: 'image', label: 'Image', icon: <ImagePlus size={15} />, hint: 'Place an image on a page' },
  { id: 'sign', label: 'Sign', icon: <Signature size={15} />, hint: 'Pick a signature, initials or mark, then click where it goes' },
]

/** Default widths, in points, of a placed signature and initials. */
const SIGNATURE_WIDTH = { signature: 150, initials: 54 }
const MARK_SIZE = 14
/** A note on the page: the size and color of the ones other readers make. */
const NOTE_SIZE = 20
const NOTE_COLOR = '#FFD100'

/** A search in progress: what it has found on the pages it has been through. */
interface FindRun {
  query: string
  hits: Map<number, Match[]>
  searched: Set<number>
  done: boolean
}

interface FindState {
  query: string
  /** Matches per page key. */
  hits: Map<number, Match[]>
  done: boolean
}

const EMPTY_STROKES: Stroke[] = []

interface PdfPageOverlayProps {
  store: DocStore
  index: number
  page: PageInfo
  unit: number
  hits: Match[] | undefined
  currentHit: number
  selection: TextSelection | null
  pendingInk: Stroke[]
  tool: ToolId
  selectedId: string | null
  inkColor: string
  inkThickness: number
  fontSize: number
  draftAt: { x: number; y: number } | null
  comment: CommentDraft | null
  actions: AnnotationActions
  onAddStroke(key: number, stroke: Stroke): void
  onPlaceOnPage(key: number, x: number, y: number): void
  onStartDraft(key: number, x: number, y: number): void
  onFinishDraft(key: number, text: string, box: Box): void
  onPlaceNote(key: number, x: number, y: number): void
  onAddComment(draft: CommentDraft, text: string, stay: boolean): void
  onCommentDone(draft: CommentDraft): void
}

const PdfPageOverlay = memo(function PdfPageOverlay({
  store,
  index,
  page: p,
  unit,
  hits,
  currentHit,
  selection,
  pendingInk,
  tool,
  selectedId,
  inkColor,
  inkThickness,
  fontSize,
  draftAt,
  comment,
  actions,
  onAddStroke,
  onPlaceOnPage,
  onStartDraft,
  onFinishDraft,
  onPlaceNote,
  onAddComment,
  onCommentDone,
}: PdfPageOverlayProps) {
  return (
    <>
      {hits && <SearchLayer store={store} index={index} page={p} matches={hits} current={currentHit} />}
      {selection && <TextLayer store={store} index={index} page={p} selection={selection} />}
      <AnnotationLayer
        store={store}
        index={index}
        page={p}
        rev={0}
        unit={unit}
        interactive={tool === 'select' || tool === 'highlight'}
        selectable={tool === 'select'}
        selectedId={selectedId}
        actions={actions}
      />
      {tool === 'draw' ? (
        <DrawLayer unit={unit} color={inkColor} width={inkThickness} strokes={pendingInk} onStroke={(stroke) => onAddStroke(p.key, stroke)} />
      ) : (
        pendingInk.length > 0 && (
          <div className="tool-layer passive">
            <InkPreview strokes={pendingInk} color={inkColor} width={inkThickness} />
          </div>
        )
      )}
      {tool === 'sign' && <PlaceLayer unit={unit} onPlace={(x, y) => onPlaceOnPage(p.key, x, y)} />}
      {tool === 'comment' && <PlaceLayer unit={unit} onPlace={(x, y) => onPlaceNote(p.key, x, y)} />}
      {comment && <DraftLayer draft={comment} page={p} unit={unit} actions={actions} onSubmit={onAddComment} onDone={onCommentDone} />}
      {tool === 'text' && <TextToolLayer unit={unit} onPlace={(x, y) => onStartDraft(p.key, x, y)} />}
      {draftAt && (
        <TextDraft
          key={`${draftAt.x},${draftAt.y}`}
          x={draftAt.x}
          y={draftAt.y}
          unit={unit}
          fontSize={fontSize}
          color={inkColor}
          onDone={(text, box) => onFinishDraft(p.key, text, box)}
        />
      )}
    </>
  )
})

/** Text as a comment in a PDF keeps it, with a carriage return between lines. */
const pdfText = (text: string) => text.replace(/\r\n?|\n/g, '\r')
const toRect = (b: Box) => ({ origin: { x: b.x, y: b.y }, size: { width: b.w, height: b.h } })
const union = (boxes: Box[]): Box => {
  const x = Math.min(...boxes.map((b) => b.x))
  const y = Math.min(...boxes.map((b) => b.y))
  return { x, y, w: Math.max(...boxes.map((b) => b.x + b.w)) - x, h: Math.max(...boxes.map((b) => b.y + b.h)) - y }
}
const isEditable = (el: EventTarget | null) => el instanceof HTMLElement && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName))

export default function PdfEditor({ tab, active, visible = false }: EditorProps) {
  const wordJob = usePdfToWord((s) => s.jobs[tab.id])
  const viewer = useRef<ViewerHandle>(null)
  const storeRef = useRef<DocStore | null>(null)
  const tabRef = useRef(tab)
  tabRef.current = tab
  const [store, setStore] = useState<DocStore | null>(null)
  const selection = useTextSelection(store, viewer)
  const selectionRef = useRef(selection)
  selectionRef.current = selection
  const [pages, setPages] = useState<PageInfo[]>([])
  const [meta, setMeta] = useState<DocMeta>({})
  const [hasForm, setHasForm] = useState(false)
  /** How many files are attached to the document itself. */
  const [docFiles, setDocFiles] = useState(0)
  /** Layers switched since the file opened: true for shown. */
  const [layerChanges, setLayerChanges] = useState<Layers>({})
  /** The PDF has layers: the engine saw some in the file, or the page check found one. */
  const [hasLayers, setHasLayers] = useState(false)
  const [pad, setPad] = useState<SavedSignature['kind'] | null>(null)
  const [showFields, setShowFields] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [password, setPassword] = useState<{ retry: boolean } | null>(null)
  const [page, setPage] = useState(0)
  const [zoom, setZoom] = useState(1)
  const [tool, setTool] = useState<ToolId>('select')
  const [highlightColor, setHighlightColor] = useState(HIGHLIGHT_COLORS[0])
  const [inkColor, setInkColor] = useState(INK_COLORS[0])
  const [inkThickness, setInkThickness] = useState(2)
  const [fontSize, setFontSize] = useState(12)
  const [sideTab, setSideTab] = useState<'pages' | 'outline'>('pages')
  const [findOpen, setFindOpen] = useState(false)
  const [find, setFind] = useState<FindState | null>(null)
  /** The current match: its page and its number there, so it stays put as matches arrive. */
  const [findAt, setFindAt] = useState<{ key: number; n: number } | null>(null)
  const [menu, setMenu] = useState<{ x: number; y: number; index?: number } | null>(null)
  const [selected, setSelected] = useState<{ key: number; id: string } | null>(null)
  const selectedRef = useRef(selected)
  selectedRef.current = selected
  const [ink, setInk] = useState<{ key: number; strokes: Stroke[]; /** Those before, until the page shows them. */ drying?: Stroke[]; committing?: boolean } | null>(null)
  const [draft, setDraft] = useState<{ key: number; x: number; y: number } | null>(null)
  const [comment, setComment] = useState<CommentDraft | null>(null)
  // For autosave's busy(): what's on screen, so updated once React commits it.
  const draftRef = useRef(draft)
  useLayoutEffect(() => {
    draftRef.current = draft
  }, [draft])
  const [awake, setAwake] = useState(true)
  const [, setHistoryVersion] = useState(0)
  const history = useRef(new History())
  const fieldsDirty = useRef(false)
  const recoveredDirtyRef = useRef(false)
  /** The file has a certificate signature, and the user hasn't agreed to a save that makes it invalid. */
  const signedRef = useRef(false)
  /** The file lets comments be added and changed. */
  const mayComment = useRef(true)
  /** Finishes the comment being written, if there is one. */
  const openNote = useRef<(() => void) | null>(null)
  const walRef = useRef(new PdfRecoveryJournal())
  const pdfRevisionRef = useRef(0)
  const inFlightOpsRef = useRef(0)
  const recoveryOpsRef = useRef(tab.recoveryOps)
  recoveryOpsRef.current = tab.recoveryOps
  const isDocDirty = () => history.current.dirty || fieldsDirty.current || recoveredDirtyRef.current
  /** What's being typed in a form field: the page's `nth`. It can be off the screen, when it's scrolled away or `back` from a crash and not shown yet. */
  const typing = useRef<{ key: number; nth: number; annot: Annot; text: string; back?: boolean } | null>(null)
  const isUnsaved = () => isDocDirty() || inFlightOpsRef.current > 0 || !!typing.current
  /** The file was damaged and opened repaired (recover.ts): saving it writes the repaired file, not the bytes it came from. */
  const repairedRef = useRef(false)
  /** Features already counted in this tab, so each counts once per document. */
  const counted = useRef(new Set<'pdf_form_fill' | 'pdf_sign' | 'ocr'>())
  const countOnce = (feature: 'pdf_form_fill' | 'pdf_sign' | 'ocr') => {
    if (counted.current.has(feature)) return
    counted.current.add(feature)
    track('feature_used', { feature, kind: 'pdf' })
  }
  const passwordRef = useRef('')
  /** The document as last saved (or as opened), for reopening a suspended engine. */
  const cleanBytes = useRef<Uint8Array | null>(null)
  const lastWritten = useRef<Uint8Array | null>(null)
  const markDirty = useWorkspace((s) => s.markDirty)
  /** Keys of the pages that are scans, whose text is recognized in the background. */
  const statsCacheRef = useRef(new Map<string, boolean>())
  const scannedKeysRef = useRef(new Set<number>())
  const ocrActiveRef = useRef(false)
  /** Scanned pages a finished run couldn't read: not tried again until the languages change. */
  const ocrGaveUpRef = useRef(new Set<number>())
  const [ocrKick, setOcrKick] = useState(0)
  const [ocrProgress, setOcrProgress] = useState<OcrProgress | null>(null)
  /** Whether any of the pages is a scan, as the page check has found so far. */
  const [hasScans, setHasScans] = useState(false)
  /** What saving a searchable copy is doing now. It reads the scans itself, so the background doesn't meanwhile. */
  const [copying, setCopying] = useState<string | null>(null)
  const copyJob = useRef<AbortController | null>(null)

  /** The files that marks on each page hold, by page key, as the page check found: only pages with some, and gone with the store. */
  const fileMarksRef = useRef(new Map<number, AttachedFile[]>())
  const [fileMarksVersion, setFileMarksVersion] = useState(0)

  useEffect(() => {
    statsCacheRef.current.clear()
    scannedKeysRef.current.clear()
    ocrGaveUpRef.current.clear()
    fileMarksRef.current.clear()
    return () => copyJob.current?.abort()
  }, [store])

  // Once per list of pages: check page stats outward in small chunks so rendering and search win.
  const pageKeys = pages.map((p) => p.key).join(',')
  useEffect(() => {
    if (!store || !pageKeys) return
    const job = new AbortController()
    const currentPages = store.pages
    const cachedSet = new Set<number>()
    const unchecked: number[] = []
    for (const p of currentPages) {
      const hit = statsCacheRef.current.get(`${p.key}:${p.rotation}`)
      if (hit === undefined) unchecked.push(p.key)
      else if (hit) cachedSet.add(p.key)
    }
    scannedKeysRef.current = cachedSet
    setHasScans(cachedSet.size > 0)
    if (cachedSet.size && !ocrActiveRef.current) setOcrKick((k) => k + 1)
    if (!unchecked.length) return () => job.abort()

    const center = Math.max(0, Math.min(currentPages.length - 1, pageRef.current))
    const keyIndex = new Map(currentPages.map((p, i) => [p.key, i]))
    unchecked.sort((a, b) => Math.abs((keyIndex.get(a) ?? 0) - center) - Math.abs((keyIndex.get(b) ?? 0) - center))

    const STATS_BATCH = 16
    void (async () => {
      // The worker answers for as many of a batch as it does quickly; the rest go in the next one.
      for (let i = 0; i < unchecked.length; ) {
        if (job.signal.aborted) return
        const chunk = unchecked.slice(i, i + STATS_BATCH)
        try {
          const stats = await store.engine.call('pageTextStatsBatch', [chunk], { priority: Priority.thumbnails + 5, signal: job.signal })
          if (job.signal.aborted) return
          i += Math.max(1, stats.length)
          let added = false
          let found = false
          for (let j = 0; j < stats.length; j++) {
            const p = currentPages[stats[j].index]
            if (!p) continue
            const { files } = stats[j]
            if (files || fileMarksRef.current.has(p.key)) {
              if (files) fileMarksRef.current.set(p.key, files)
              else fileMarksRef.current.delete(p.key)
              found = true
            }
            const scanned = isScannedPage(stats[j])
            statsCacheRef.current.set(`${p.key}:${p.rotation}`, scanned)
            if (scanned && !scannedKeysRef.current.has(p.key)) {
              scannedKeysRef.current.add(p.key)
              setHasScans(true)
              added = true
            }
          }
          if (added && !ocrActiveRef.current) setOcrKick((k) => k + 1)
          if (found) setFileMarksVersion((v) => v + 1)
        } catch {
          return
        }
      }
    })()
    return () => job.abort()
  }, [store, pageKeys])

  /** Look for layers in a file whose objects are packed, after the pages are drawn and checked. */
  const findLayers = async (s: DocStore) => {
    try {
      const found = await s.engine.call('hasLayers', [], { priority: Priority.thumbnails + 6 })
      if (!found || storeRef.current !== s) return
      setHasLayers(true)
      // Drawn again: marks in a layer the file hides show until its layers are known.
      s.setLayers(s.layers ?? {})
    } catch (err) {
      if (!isCancelled(err)) console.warn(err)
    }
  }

  /** Pages from other PDFs can bring layers, or take them away again. */
  const inserted = useRef(false)
  useEffect(() => {
    if (!store || !inserted.current) return
    let live = true
    store.engine.call('hasLayers', []).then(
      (found) => live && setHasLayers(found),
      (err) => !isCancelled(err) && console.warn(err),
    )
    return () => {
      live = false
    }
  }, [store, pageKeys])

  const refreshDirty = useCallback(() => {
    markDirty(tab.id, isUnsaved())
    setHistoryVersion((v) => v + 1)
  }, [markDirty, tab.id])

  // ── Engine lifecycle: one PDFium worker per tab, gone when the tab closes.
  const openWith = useCallback(
    async (pw: string) => {
      const s = storeRef.current
      if (!s) return
      setError(null)
      try {
        const bytes = tab.bytes ?? new Uint8Array()
        const result = await s.engine.call('open', [bytes.slice().buffer, pw])
        if (storeRef.current !== s) return
        if (result.pages.length === 0) throw new Error('This PDF has no pages.')
        passwordRef.current = pw
        setPassword(null)
        history.current = new History()
        cameBack.current.clear()
        inserted.current = false
        fieldsDirty.current = false
        // A copy of a tab with changes has them in its bytes, but not in a file.
        recoveredDirtyRef.current = !!tab.startsDirty && !!tab.dirty
        signedRef.current = result.signed
        mayComment.current = result.comments
        cleanBytes.current = null
        lastWritten.current = null
        typing.current = null
        walRef.current.reset()
        walRef.current.clearCache()
        pdfRevisionRef.current++
        let openedPages = result.pages
        const pendingOps = recoveryOpsRef.current
        let whole = true
        if (pendingOps?.length) {
          const replay = await replayPdfWal(s.engine, openedPages, pendingOps)
          if (storeRef.current !== s) return
          openedPages = replay.pages
          if (replay.applied > 0) {
            recoveredDirtyRef.current = true
            pdfRevisionRef.current++
          }
          whole = !replay.failed
          if (replay.failed) {
            markPart(tab.id)
            walRef.current.invalidate()
            await platform.showError(
              replay.applied
                ? 'Writan recovered some edits, but could not restore the remaining changes. Check the PDF before saving.'
                : 'Writan opened the last snapshot without your later edits. Check the PDF before saving.',
              'PDF recovery was incomplete',
            )
            if (storeRef.current !== s) return
          } else walRef.current.reset()
          await s.engine.drawing
          if (storeRef.current !== s) return
          useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId, { keepBytes: true })
        }
        // What a crash left half typed is open again in its field, for the person to enter or drop.
        const { openEntry } = tabRef.current
        if (openEntry) {
          const [index, nth, text] = JSON.parse(openEntry) as [number, number, string]
          const page = openedPages[index]
          // With some edits missing, another field could be in its place.
          const annots = whole && page ? await s.engine.call('annotations', [page.key]).catch(() => []) : []
          if (storeRef.current !== s) return
          const annot = annots.filter((a) => a.field)[nth]
          if (annot?.field?.kind === 'text') {
            typing.current = { key: page.key, nth, annot, text, back: true }
            openAt(tab.id, index, (annot.box.y - 100) / page.height)
          }
          useWorkspace.setState((st) => ({ tabs: st.tabs.map((t) => (t.id === tab.id ? { ...t, openEntry: undefined } : t)) }))
        }
        s.setPages(openedPages)
        setMeta(result.meta)
        setHasForm(result.hasForm)
        setDocFiles(result.attachments)
        setLayerChanges({})
        setHasLayers(result.layered === 'yes')
        if (result.layered === 'maybe') void findLayers(s)
        // With the store, so the form fields aren't counted once without pages and again with them.
        setPages(openedPages)
        setStore(s)
        documentReady(tab.id)
        const r = result.recovered
        repairedRef.current = !!r
        if (r) {
          const pages = `${r.pages} page${r.pages === 1 ? '' : 's'}`
          if (r.lost) {
            const lost = r.lost === 1 ? 'One page' : `${r.lost} pages`
            void platform.showMessage(`Part of “${tab.title}” is missing, as when a download stops before it’s done. Writan opened ${r.pages === 1 ? 'the page that was whole' : `the ${pages} that were whole`}. ${lost} couldn’t be read. Save a copy to keep what’s here.`, 'This PDF is incomplete')
          } else if (r.cut) {
            void platform.showMessage(`“${tab.title}” ends before it should, as when a download stops before it’s done. ${r.pages === 1 ? 'Its page was whole, and Writan opened it. Save a copy to keep it.' : `Its ${pages} were whole, and Writan opened them. Save a copy to keep them.`}`, 'This PDF was cut off')
          } else void platform.showMessage(`“${tab.title}” was damaged, and Writan repaired it to open it. ${r.pages === 1 ? 'Its page is all there.' : `Its ${pages} are all there.`}`, 'This PDF was repaired')
        }
      } catch (err) {
        if (isCancelled(err)) return
        const code = (err as { code?: number }).code
        if (code === 4) documentWaiting(tab.id)
        else documentFailed(tab.id, 'parse')
        if (code === 4) setPassword({ retry: pw !== '' })
        else setError(code === 3 || code === 2 ? 'The file is damaged or isn’t a PDF.' : (err as Error).message)
      }
    },
    [tab.id, tab.bytes, tab.loadId],
  )

  useEffect(() => {
    let s: DocStore | null = null
    let cancelled = false
    void PdfEngine.create().then((engine) => {
      if (cancelled) return engine.destroy()
      engine.onMissingLetters = (letters) => {
        const some = [...letters]
        void platform.showMessage(
          `What you typed is saved, but ${some.length > 1 ? 'these letters don’t' : 'this letter doesn’t'} show in the PDF. ${platform.isTauri ? 'Install a font that has them, then delete the text and type it again.' : 'The Writan app can use the fonts on your computer.'}`,
          `Writan has no font for “${some.slice(0, 12).join('')}${some.length > 12 ? '…' : ''}”`,
        )
      }
      engine.onBlankText = (letters) => {
        const scripts = scriptsOf(letters)
        void platform.showMessage(
          `The PDF doesn’t include the font for ${scripts ? `its ${scripts} text` : 'some of its text'}, and this computer has no font that can show it. ${scripts ? 'Install one' : 'Install the PDF’s fonts'}, then open the PDF again.`,
          'Some text in this PDF can’t be shown',
        )
      }
      s = new DocStore(engine)
      storeRef.current = s
      void openWith('')
    })
    return () => {
      cancelled = true
      s?.destroy()
      storeRef.current = null
      walRef.current.reset()
      walRef.current.clearCache()
    }
  }, [openWith])

  useEffect(() => {
    if (!store) return
    setPages(store.pages)
    return store.subscribe(() => setPages(store.pages))
  }, [store])

  // ── Everything that changes the document goes through here, one at a time.
  const queue = useRef(Promise.resolve())
  const [busy, setBusy] = useState(false)
  const run = useCallback((fn: () => Promise<void>) => {
    inFlightOpsRef.current++
    // It counts as a change from now, so closing the tab asks about it.
    markDirty(tab.id, true)
    const next = queue.current.then(async () => {
      setBusy(true)
      try {
        await fn()
      } catch (err) {
        if (!isCancelled(err)) await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t change the PDF')
      } finally {
        inFlightOpsRef.current = Math.max(0, inFlightOpsRef.current - 1)
        setBusy(false)
        refreshDirty()
      }
    })
    queue.current = next
    return next
  }, [markDirty, refreshDirty, tab.id])

  /** Do something, remember how to undo it, and mark the tab edited. */
  const perform = useCallback(
    (doIt: () => Promise<void>, undo: () => Promise<void>, redo: () => Promise<void> = doIt) =>
      run(async () => {
        await doIt()
        history.current.push({ undo, redo })
        pdfRevisionRef.current++
        refreshDirty()
      }),
    [run, refreshDirty],
  )

  const call = useCallback(<T,>(fn: (s: DocStore) => Promise<T>) => fn(storeRef.current!), [])
  /** The keys that deleted pages have since undo or redo brought them back, by the ones they had. */
  const cameBack = useRef(new Map<number, number>())
  const indexOfKey = (key: number) => {
    const pages = storeRef.current?.pages ?? []
    for (let i = 0; i < 1000; i++) {
      const index = pages.findIndex((p) => p.key === key)
      const now = cameBack.current.get(key)
      if (index >= 0 || now === undefined) return index
      key = now
    }
    return -1
  }
  /**
   * Call `fn`, which draws these pages again, once their text is ready to be. That can take a font
   * from the computer, and the edit is in by then, so what's on the pages is read again at once.
   */
  const onceDrawn = (keys: number[], fn: () => void) => {
    const drawing = storeRef.current?.engine.drawingOn(keys)
    if (!drawing) return fn()
    storeRef.current?.reread(keys)
    void drawing.then(fn)
  }
  /** Draw a page again, once its text is ready to be. */
  const touch = (key: number, highlight?: Box, field?: string) => onceDrawn([key], () => storeRef.current?.touch(indexOfKey(key), highlight, field))
  const setDocPages = (p: PageInfo[]) => storeRef.current!.setPages(p)

  const undo = useCallback(
    async () => {
      if (!history.current.canUndo && !inFlightOpsRef.current) return
      await run(async () => {
        if (await history.current.undo()) pdfRevisionRef.current++
        refreshDirty()
      })
    },
    [run, refreshDirty],
  )
  const redo = useCallback(
    async () => {
      if (!history.current.canRedo && !inFlightOpsRef.current) return
      await run(async () => {
        if (await history.current.redo()) pdfRevisionRef.current++
        refreshDirty()
      })
    },
    [run, refreshDirty],
  )

  // ── Page operations: in place in PDFium, so they're instant even on big files.
  const keyAt = (index: number) => storeRef.current!.pages[index].key
  const goToKey = (key: number) => requestAnimationFrame(() => viewer.current?.goTo(Math.max(0, indexOfKey(key))))

  const rotatePage = (index: number, turns: number) => {
    const key = keyAt(index)
    const rotate = (t: number) => async () => {
      const pageIdx = indexOfKey(key)
      const pages = await call((s) => s.engine.call('rotate', [[key], t]))
      viewer.current?.hold(indexOfKey(key))
      setDocPages(pages)
      if (pageIdx >= 0) walRef.current.record({ t: 'rotate', pages: [pageIdx], turns: t })
      else walRef.current.invalidate()
    }
    void perform(rotate(turns), rotate(-turns))
  }

  const movePage = (from: number, to: number) => {
    if (from === to || to < 0 || to >= pages.length) return
    const key = keyAt(from)
    const move = (at: number) => async () => {
      const current = indexOfKey(key)
      setDocPages(await call((s) => s.engine.call('move', [key, at])))
      if (current >= 0) walRef.current.record({ t: 'movePage', from: current, to: at })
      else walRef.current.invalidate()
      goToKey(key)
    }
    void perform(move(to), move(from))
  }

  /**
   * Add pages with `add` (which returns the new page list and where the new pages are). Undo deletes
   * them, and redo brings those same pages back, with what was filled in on them.
   */
  const addPages = (add: () => Promise<{ pages: PageInfo[]; at: number; count: number; wal?: () => void }>) => {
    let added: number[] = []
    let at: number[] = []
    let token = 0
    void perform(
      async () => {
        const r = await add()
        setDocPages(r.pages)
        added = r.pages.slice(r.at, r.at + r.count).map((p) => p.key)
        if (r.wal) r.wal()
        else walRef.current.invalidate()
        goToKey(added[0])
      },
      async () => {
        // In the pages' order now: they can have moved.
        const order = added.map((key) => ({ key, index: indexOfKey(key) })).sort((a, b) => a.index - b.index)
        added = order.map((p) => p.key)
        at = order.flatMap((p) => (p.index >= 0 ? [p.index] : []))
        const r = await call((s) => s.engine.call('deletePages', [added]))
        token = r.token
        setDocPages(r.pages)
        if (at.length === added.length && at.length > 0) walRef.current.record({ t: 'deletePages', indices: at })
        else walRef.current.invalidate()
      },
      async () => {
        const restored = await call((s) => s.engine.call('restorePages', [token]))
        setDocPages(restored)
        // They come from the engine's copies of deleted pages, which a recovered document doesn't have.
        walRef.current.invalidate()
        added.forEach((key, i) => cameBack.current.set(key, restored[at[i]].key))
        added = at.map((i) => restored[i].key)
        goToKey(added[0])
      },
    )
  }

  const duplicatePage = (index: number) => {
    const key = keyAt(index)
    addPages(async () => {
      const pageIdx = indexOfKey(key)
      const copy = await call((s) => s.engine.call('duplicate', [key]))
      const p = copy.pages
      return {
        pages: p,
        at: p.findIndex((x) => x.key === key) + 1,
        count: 1,
        wal: () => {
          if (pageIdx >= 0) walRef.current.record({ t: 'duplicatePage', page: pageIdx, ...(Object.keys(copy.names).length && { names: copy.names }) })
          else walRef.current.invalidate()
        },
      }
    })
  }

  const insertBlank = (afterIndex: number) => {
    const key = keyAt(Math.max(0, afterIndex))
    addPages(async () => {
      const ref = storeRef.current!.pages.find((p) => p.key === key)!
      const at = indexOfKey(key) + 1
      const [w, h] = ref.rotation % 2 ? [ref.height, ref.width] : [ref.width, ref.height]
      return {
        pages: await call((s) => s.engine.call('insertBlank', [at, w, h])),
        at,
        count: 1,
        wal: () => walRef.current.record({ t: 'insertBlank', at, width: w, height: h }),
      }
    })
  }

  const insertFromFile = async (afterIndex: number) => {
    const files = (await platform.pickFiles()).filter((f) => f.name.toLowerCase().endsWith('.pdf'))
    if (!files.length) return
    const key = keyAt(afterIndex)
    // One step for all the files, in the order picked, so one undo takes them all out.
    addPages(async () => {
      const at = indexOfKey(key) + 1
      inserted.current = true
      const r = await call((s) => s.engine.call('insertPdfs', [at, files.map((f) => ({ name: f.name, bytes: f.bytes.slice().buffer }))]))
      return { pages: r.pages, at, count: r.count }
    })
  }

  const deletePage = (index: number) => {
    if (pages.length <= 1) return
    let keys = [keyAt(index)]
    let token = 0
    const doIt = async () => {
      const indices = keys.map(indexOfKey).filter((i) => i >= 0).sort((a, b) => a - b)
      const r = await call((s) => s.engine.call('deletePages', [keys]))
      token = r.token
      setDocPages(r.pages)
      if (indices.length === keys.length && indices.length > 0) walRef.current.record({ t: 'deletePages', indices })
      else walRef.current.invalidate()
    }
    void perform(doIt, async () => {
      const restored = await call((s) => s.engine.call('restorePages', [token]))
      setDocPages(restored)
      // Restored pages come from PDFium's in-memory trashDoc; fall back to full snapshot.
      walRef.current.invalidate()
      // Restored pages are copies with new keys.
      cameBack.current.set(keys[0], restored[index].key)
      keys = [restored[index].key]
      goToKey(keys[0])
    })
  }

  const extract = async (indices: number[]) => {
    try {
      const keys = indices.map(keyAt)
      await queue.current
      const bytes = new Uint8Array(await call((s) => s.engine.call('extract', [keys])))
      const name = `${tab.title} (page${indices.length > 1 ? 's' : ''} ${indices.map((i) => i + 1).join(', ')})`
      const path = await platform.pickSavePath(name, 'pdf', saveNear(tab))
      if (path) await writeCopy(path, bytes)
    } catch (err) {
      await platform.showError(String(err), 'Couldn’t extract the pages')
    }
  }

  /** Write a copy of the document, or part of it, but never over the file it's from. True once it's written. */
  const writeCopy = async (path: string, bytes: Uint8Array) => {
    if (await isOwnFile(tabRef.current, path)) {
      await platform.showMessage('A copy can’t replace the PDF you have open. Choose another name for it.', 'Nothing was saved')
      return false
    }
    copyKeptOut({ tab: tab.id }, { file: path })
    await platform.writeFile(path, bytes)
    return true
  }

  const pageMenu = (index: number): MenuEntry[] => [
    { label: 'Rotate right', onSelect: () => rotatePage(index, 1) },
    { label: 'Rotate left', onSelect: () => rotatePage(index, -1) },
    { label: 'Duplicate', onSelect: () => duplicatePage(index), separatorBefore: true },
    { label: 'Insert blank page after', onSelect: () => insertBlank(index) },
    { label: 'Insert pages from file…', onSelect: () => void insertFromFile(index) },
    { label: 'Extract as PDF…', onSelect: () => void extract([index]), separatorBefore: true },
    ...(pages.length > 1 ? [{ label: 'Delete page', danger: true, onSelect: () => deletePage(index), separatorBefore: true }] : []),
  ]

  /** What a right-click on a page offers, for the text or the place that was clicked. */
  const textMenu = (x: number, y: number): MenuEntry[] => {
    const sel = selectionRef.current
    const none = !sel || sel.empty
    const at = viewer.current?.locate(x, y)
    const key = at && pages[at.index]?.key
    return inGroups([
      [
        { label: 'Copy', shortcut: 'Mod+C', disabled: none, onSelect: () => (viewer.current?.scroller()?.focus({ preventScroll: true }), document.execCommand('copy')) },
        { label: 'Select all', shortcut: 'Mod+A', onSelect: () => sel?.selectAll() },
      ],
      [
        { label: 'Highlight', disabled: none, onSelect: () => void highlightSelection() },
        {
          label: 'Add comment',
          shortcut: keysFor('pdf.comment'),
          onSelect: () => {
            if (!none) selectTool('comment')
            else if (at && key != null && mayStart()) placeNote(key, at.x, at.y)
          },
        },
      ],
    ])
  }
  const onPagesMenu = (e: React.MouseEvent) => {
    // A field or a comment being written keeps the web view's menu, with its spelling.
    if ((e.target as Element).closest('input, textarea, select, [contenteditable]')) return
    e.preventDefault()
    selectionRef.current?.pickAt(e.clientX, e.clientY)
    setMenu({ x: e.clientX, y: e.clientY })
  }

  // ── Annotations

  /** Resolves once a page has been redrawn, so a preview can stay up until the real thing shows. */
  const afterRender = (key: number) =>
    new Promise<void>((resolve) => {
      let timer = window.setTimeout(late, 1500)
      function late() {
        // Its text can still be waiting for a font.
        const drawing = storeRef.current?.engine.drawingOn([key])
        if (drawing) void drawing.then(() => (timer = window.setTimeout(late, 1500)))
        else done()
      }
      function done() {
        window.clearTimeout(timer)
        document.removeEventListener('pagerendered', onRendered)
        resolve()
      }
      function onRendered(e: Event) {
        if ((e as CustomEvent<{ key: number }>).detail.key === key && !storeRef.current?.engine.drawingOn([key])) done()
      }
      document.addEventListener('pagerendered', onRendered)
    })

  const createAnnot = (key: number, annot: PdfAnnotationObject, image?: ArrayBuffer, select = false) => {
    let id = ''
    let token = 0
    // Encode image before `engine.call` transfers/detaches the ArrayBuffer.
    const imageB64 = encodeWalImage(image)
    return perform(
      async () => {
        const pageIdx = indexOfKey(key)
        id = await call((s) => s.engine.call('createAnnotation', [key, annot, image ?? null], { priority: Priority.action }))
        if (pageIdx < 0 || imageB64 === null) {
          walRef.current.invalidate()
        } else {
          walRef.current.rememberCreated(key, id)
          walRef.current.record({
            t: 'createAnnot',
            page: pageIdx,
            annot: { ...annot, id, pageIndex: pageIdx },
            ...(imageB64 ? { imageB64 } : {}),
          })
        }
        const { origin, size } = annot.rect
        touch(key, annot.type === PdfAnnotationSubtype.HIGHLIGHT ? { ...origin, w: size.width, h: size.height } : undefined)
        if (select) {
          setTool('select')
          setSelected({ key, id })
        }
      },
      async () => {
        const pageIdx = indexOfKey(key)
        const target = { ...annot, id, pageIndex: pageIdx }
        token = await call((s) => s.engine.call('removeAnnotation', [key, target]))
        if (pageIdx >= 0) walRef.current.record({ t: 'removeAnnot', page: pageIdx, target: locatorForAnnot(target) })
        else walRef.current.invalidate()
        touch(key)
      },
      async () => {
        const pageIdx = indexOfKey(key)
        id = await call((s) => s.engine.call('restoreAnnotation', [token]))
        if (pageIdx < 0 || imageB64 === null) {
          walRef.current.invalidate()
        } else {
          walRef.current.rememberCreated(key, id)
          walRef.current.record({
            t: 'createAnnot',
            page: pageIdx,
            annot: { ...annot, id, pageIndex: pageIdx },
            ...(imageB64 ? { imageB64 } : {}),
          })
        }
        touch(key)
      },
    )
  }

  // Check the pre-edit page while the target and any identical siblings still exist.
  const recoveryTarget = async (key: number, index: number, annot: Annot | PdfAnnotationObject) => {
    if (index < 0) return null
    const target = locatorForAnnot(annot)
    if (walRef.current.createdHere(key, target.id)) return target
    const list = await call((s) => s.getAnnotations(index)).catch(() => [])
    return uniqueAnnotMatch(list, target)?.id === target.id ? target : null
  }

  /** Changing what a comment says, and changing it back. */
  const noteEdit = (key: number, { id, num }: MarkRef, text: NoteText) => {
    let before: NoteText = {}
    const write = async (to: NoteText) => {
      const pageIdx = indexOfKey(key)
      const target = await markTarget(key, { id, num })
      const was = await call((s) => s.engine.call('setNote', [key, { id, num }, to]))
      if (target) walRef.current.record({ t: 'setNote', page: pageIdx, target, text: to })
      else walRef.current.invalidate()
      touch(key)
      return was
    }
    return {
      write: async () => {
        before = await write(text)
      },
      undo: async () => {
        await write(before)
      },
    }
  }

  /** Taking marks off a page, and putting them back. */
  const marksRemoval = (key: number, refs: MarkRef[]) => {
    const marks = refs.map(({ id, num }) => ({ id, num }))
    const removal = nextRemoval.current++
    let removed: RemovedMarks | null = null
    return {
      remove: async () => {
        const pageIdx = indexOfKey(key)
        const targets: AnnotLocator[] = []
        for (const mark of marks) {
          const target = await markTarget(key, mark)
          if (target) targets.push(target)
        }
        removed = await call((s) => s.engine.call('removeMarks', [key, marks]))
        if (targets.length === marks.length) walRef.current.record({ t: 'removeMarks', page: pageIdx, targets, removal })
        else walRef.current.invalidate()
        touch(key)
      },
      restore: async () => {
        const pageIdx = indexOfKey(key)
        await call((s) => s.engine.call('restoreMarks', [key, removed!]))
        if (walRef.current.canRestore(removal)) walRef.current.record({ t: 'restoreMarks', page: pageIdx, removal })
        else walRef.current.invalidate()
        touch(key)
      },
    }
  }
  const nextRemoval = useRef(1)

  /** `recoveryTarget` for a mark as it is on the page now. */
  const markTarget = async (key: number, ref: MarkRef) => {
    const index = indexOfKey(key)
    if (index < 0) return null
    const list = await call((s) => s.getAnnotations(index)).catch(() => [])
    const annot = list.find((a) => a.id === ref.id && a.num === ref.num)
    return annot ? recoveryTarget(key, index, annot) : null
  }

  // Set below, once the signing helpers exist; the actions are made once and must see the latest.
  const signIntoRef = useRef<(key: number, annot: Annot) => Promise<void>>(async () => {})
  const actions = useMemo<AnnotationActions>(
    () => ({
      select: (sel) => {
        if (sel) selectionRef.current?.clear()
        setSelected(sel)
      },
      update: (index, before, after) => {
        const key = keyAt(index)
        const apply = (from: PdfAnnotationObject, to: PdfAnnotationObject) => async () => {
          const pageIdx = indexOfKey(key)
          const target = await recoveryTarget(key, pageIdx, from)
          await call((s) => s.engine.call('updateAnnotation', [key, to, from]))
          if (target) {
            walRef.current.record({
              t: 'updateAnnot',
              page: pageIdx,
              target,
              annot: { ...to, pageIndex: pageIdx },
            })
          } else {
            walRef.current.invalidate()
          }
          touch(key)
        }
        void perform(apply(before, after), apply(after, before))
      },
      remove: (index, { marks, clear }) => {
        const key = keyAt(index)
        if (clear) {
          const edit = noteEdit(key, clear, { modified: pdfDate(new Date()) })
          const rest = marks.length ? marksRemoval(key, marks) : null
          void perform(
            async () => {
              await rest?.remove()
              await edit.write()
            },
            async () => {
              await edit.undo()
              await rest?.restore()
            },
          )
          return
        }
        if (marks.some((m) => m.id === selectedRef.current?.id)) {
          setSelected(null)
          // The mark had the focus: keys go to the pages again.
          viewer.current?.scroller()?.focus({ preventScroll: true })
        }
        const { remove, restore } = marksRemoval(key, marks)
        void perform(remove, restore)
      },
      editNote: (index, annot, text) => {
        const edit = noteEdit(keyAt(index), annot, { contents: pdfText(text), modified: pdfDate(new Date()) })
        void perform(edit.write, edit.undo)
      },
      reply: (index, annot, text, author) => {
        const key = keyAt(index)
        const reply = { id: crypto.randomUUID(), author, contents: pdfText(text), date: pdfDate(new Date()) }
        let added: ReturnType<typeof marksRemoval> | null = null
        void perform(
          async () => {
            const pageIdx = indexOfKey(key)
            const target = await recoveryTarget(key, pageIdx, annot)
            const mark = await call((s) => s.engine.call('addReply', [key, { id: annot.id, num: annot.num }, reply]))
            added = marksRemoval(key, [mark])
            walRef.current.rememberCreated(key, mark.id)
            if (target) walRef.current.record({ t: 'addReply', page: pageIdx, target, reply })
            else walRef.current.invalidate()
            touch(key)
          },
          () => added!.remove(),
          () => added!.restore(),
        )
      },
      writing: (finish) => {
        openNote.current = finish
      },
      signer: () => askName('Your comments are signed with it.'),
      mayChange: (key, id) => mayComment.current || walRef.current.createdHere(key, id),
      refuse: (why) => void platform.showMessage(why, 'Nothing was changed'),
      setField: (index, annot, value) => {
        const key = keyAt(index)
        countOnce('pdf_form_fill')
        void run(async () => {
          const pageIdx = indexOfKey(key)
          const target = await recoveryTarget(key, pageIdx, annot)
          const filled = await call((s) => s.engine.call('setField', [key, annot.raw, value]))
          if (!filled) return
          if (target) walRef.current.record({ t: 'setField', page: pageIdx, target, value })
          else walRef.current.invalidate()
          pdfRevisionRef.current++
          fieldsDirty.current = true
          refreshDirty()
          touch(key, undefined, annot.field?.name)
          if (filled === 'drawn') return
          const shown = await call((s) => s.engine.call('drawField', [key, annot.raw])).catch((err) => {
            if (!isCancelled(err)) console.error('Drawing an answer failed', err)
            return []
          })
          // This page has its answer already, unless its letters needed a font.
          const undrawn = !!storeRef.current?.engine.drawingOn([key])
          const answer = 'text' in value && annot.field ? { group: annot.field.name, filled: !!value.text.trim() } : undefined
          const again = undrawn ? shown : shown.filter((k) => k !== key)
          onceDrawn(again, () => storeRef.current?.touchAll(again, answer))
        })
      },
      typing: (index, nth, annot, text) => {
        const same = !!typingIn(index, nth)
        if (text === null) {
          if (!same) return
          typing.current = null
        } else {
          if (!same) finishTyping()
          typing.current = { key: keyAt(index), nth, annot, text }
        }
        markDirty(tab.id, isUnsaved())
      },
      typedIn: (index, nth) => {
        const at = typingIn(index, nth)
        if (!at) return null
        // Scrolled back to, only when nothing else has the keyboard since.
        const free = document.activeElement === document.body || (at.back && !isEditable(document.activeElement))
        const focus = !!free && useWorkspace.getState().activeId === tab.id && canAutoFocusEditor()
        if (focus) at.back = false
        return { text: at.text, focus }
      },
      signField: (index, annot) => {
        void signIntoRef.current(keyAt(index), annot)
      },
      openLink: (link) => {
        if (link.url) {
          if (/^(https?:|mailto:)/i.test(link.url)) void platform.openExternal(link.url)
        } else if (link.page !== undefined) viewer.current?.goTo(link.page, link.y)
      },
      openFile: (file) => {
        if (storeRef.current) void openAttached(storeRef.current, file, tabRef.current)
      },
      saveFile: (file) => {
        if (storeRef.current) void saveAttached(storeRef.current, file, tabRef.current)
      },
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [perform, run, refreshDirty],
  )

  const typingIn = (index: number, nth: number) => {
    const at = typing.current
    return at?.nth === nth && indexOfKey(at.key) === index ? at : null
  }
  /** Puts what's being typed in its field, when that's off the screen or doesn't have the keyboard. */
  const finishTyping = () => {
    const at = typing.current
    typing.current = null
    const index = at ? indexOfKey(at.key) : -1
    if (at && index >= 0) actions.setField(index, at.annot, { text: at.text })
  }

  /** They went to something else, which a field that's off the screen doesn't notice. One back from a crash waits until they've seen it. */
  const leaveField = (to?: Element) => {
    const at = typing.current
    if (at && to?.getAttribute('data-annot') === at.annot.id) at.back = false
    else if (!at?.back) finishTyping()
  }

  /**
   * The selected text as highlights, one for each page, and nothing selected any more. They cover
   * exactly the selected glyphs: one quad per line, saved as standard Highlight annotations that
   * other readers show too.
   */
  const takeHighlights = async (): Promise<CommentDraft['marks']> => {
    const s = storeRef.current
    const sel = selectionRef.current
    if (!s || !sel || sel.empty) return []
    const ranges = await sel.pages()
    sel.clear()
    return ranges.flatMap((r) => {
      const boxes = rangeBoxes(r.text, r.start, r.end)
      const key = s.pages[r.index]?.key
      if (!boxes.length || key === undefined) return []
      const box = union(boxes)
      const annot = {
        type: PdfAnnotationSubtype.HIGHLIGHT,
        id: '',
        pageIndex: r.index,
        rect: toRect(box),
        segmentRects: boxes.map(toRect),
        strokeColor: highlightColor,
        color: highlightColor,
        opacity: 1,
        blendMode: PdfBlendMode.Multiply,
      } as PdfAnnotationObject
      return [{ key, box, annot }]
    })
  }
  const highlightSelection = useCallback(async () => {
    for (const { key, annot } of await takeHighlights()) void createAnnot(key, annot)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [highlightColor])

  // Comments: on the selected text, or on a place on a page. Nothing is in the PDF until one is written.
  const mayStart = () => {
    if (!mayComment.current) actions.refuse('This PDF doesn’t allow comments to be added.')
    return mayComment.current
  }
  const startComment = async (marks: CommentDraft['marks']) => {
    const author = await actions.signer()
    if (!author) return
    setSelected(null)
    setComment({ author, marks })
    // On a page that isn't shown there'd be no card.
    viewer.current?.reveal(Math.max(0, indexOfKey(marks[0].key)), marks[0].box)
  }
  const placeNote = (key: number, x: number, y: number) => {
    setTool('select')
    const index = indexOfKey(key)
    const p = storeRef.current?.pages[index]
    if (!p) return
    const within = (at: number, size: number) => Math.max(0, Math.min(at - NOTE_SIZE / 2, size - NOTE_SIZE))
    const box = { x: within(x, p.width), y: within(y, p.height), w: NOTE_SIZE, h: NOTE_SIZE }
    const annot = {
      type: PdfAnnotationSubtype.TEXT,
      id: '',
      pageIndex: index,
      rect: toRect(box),
      name: PdfAnnotationName.Comment,
      strokeColor: NOTE_COLOR,
      color: NOTE_COLOR,
      opacity: 1,
      // As other readers write them: it prints, and keeps its size and stays upright.
      flags: ['print', 'noZoom', 'noRotate'],
    } as PdfAnnotationObject
    void startComment([{ key, box, annot }])
  }
  /** Puts it in the PDF, as one step. Text that runs over several pages has it on the first. */
  const addComment = ({ author, marks }: CommentDraft, text: string, stay: boolean) => {
    const date = pdfDate(new Date())
    const notes = marks.map((m, i) => ({ ...m, note: { id: crypto.randomUUID(), author, contents: i ? '' : pdfText(text), date } }))
    let added: ReturnType<typeof marksRemoval>[] = []
    void perform(
      async () => {
        added = []
        try {
          for (const { key, box, annot, note } of notes) {
            const pageIdx = indexOfKey(key)
            const mark = await call((s) => s.engine.call('addComment', [key, annot, note], { priority: Priority.action }))
            added.push(marksRemoval(key, [mark]))
            walRef.current.rememberCreated(key, mark.id)
            if (pageIdx >= 0) walRef.current.record({ t: 'addComment', page: pageIdx, annot: { ...annot, id: note.id, pageIndex: pageIdx }, note })
            else walRef.current.invalidate()
            touch(key, annot.type === PdfAnnotationSubtype.HIGHLIGHT ? box : undefined)
          }
        } catch (err) {
          // All of it or none: what's in without a step couldn't be undone.
          for (const mark of added) await mark.remove()
          throw err
        }
      },
      async () => {
        for (const mark of added) await mark.remove()
      },
      async () => {
        for (const mark of added) await mark.restore()
      },
    )
    if (stay) setSelected({ key: marks[0].key, id: notes[0].note.id })
  }
  const commentDone = (draft: CommentDraft) => {
    setComment((now) => (now === draft ? null : now))
    // Keys go to the pages again.
    requestAnimationFrame(() => document.activeElement === document.body && viewer.current?.scroller()?.focus({ preventScroll: true }))
  }

  // Highlight tool: selecting text highlights it.
  useEffect(() => {
    if (!selection || tool !== 'highlight' || !active) return
    selection.onSelected = () => void highlightSelection()
    return () => {
      selection.onSelected = null
    }
  }, [selection, tool, active, highlightSelection])

  // Drawing: strokes collect into one annotation until a pause, another page, or another tool.
  const inkTimer = useRef(0)
  const inkRef = useRef(ink)
  inkRef.current = ink
  const commitInk = useCallback(() => {
    window.clearTimeout(inkTimer.current)
    const session = inkRef.current
    if (!session || session.committing || !session.strokes.length) return
    setInk({ ...session, committing: true })
    const half = inkThickness / 2
    const points = session.strokes.flat()
    const box = union(points.map((p) => ({ x: p.x - half, y: p.y - half, w: inkThickness, h: inkThickness })))
    void createAnnot(session.key, {
      type: PdfAnnotationSubtype.INK,
      id: '',
      pageIndex: indexOfKey(session.key),
      rect: toRect(box),
      inkList: session.strokes.map((s) => ({ points: s })),
      strokeColor: inkColor,
      color: inkColor,
      strokeWidth: inkThickness,
      opacity: 1,
    } as PdfAnnotationObject).then(async () => {
      await afterRender(session.key)
      setInk((cur) => (cur === null || cur.committing ? null : { ...cur, drying: undefined }))
    })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [inkColor, inkThickness])

  const addStroke = (key: number, stroke: Stroke) => {
    if (inkRef.current && inkRef.current.key !== key) commitInk()
    const last = inkRef.current?.key === key ? inkRef.current : { key, strokes: [] }
    const session = last.committing ? { key, strokes: [], drying: [...(last.drying ?? []), ...last.strokes] } : last
    const next = { ...session, strokes: [...session.strokes, stroke] }
    inkRef.current = next
    setInk(next)
    window.clearTimeout(inkTimer.current)
    inkTimer.current = window.setTimeout(commitInk, INK_IDLE_MS)
  }

  // Text tool
  const finishDraft = (key: number, text: string, box: Box) => {
    if (!text.trim()) {
      setDraft(null)
      return
    }
    void createAnnot(key, {
      type: PdfAnnotationSubtype.FREETEXT,
      id: '',
      pageIndex: indexOfKey(key),
      rect: toRect(box),
      contents: text,
      fontFamily: PdfStandardFont.Helvetica,
      fontSize,
      fontColor: inkColor,
      textAlign: PdfTextAlignment.Left,
      verticalAlign: PdfVerticalAlignment.Top,
      opacity: 1,
    } as PdfAnnotationObject).then(async () => {
      await afterRender(key)
      setDraft((d) => (d?.key === key && d.x === box.x ? null : d))
    })
  }

  // Image tool: pick a picture, drop it in the middle of the current page, selected so it can be moved.
  const placeImage = async () => {
    const key = storeRef.current?.pages[page]?.key
    const file = (await platform.pickImages())[0]
    setTool('select')
    if (key !== undefined && file) await addImage(file, key)
  }
  /** Puts a picture on a page, with its middle at a point or the page's own. */
  const addImage = async (file: File, key: number, at?: { x: number; y: number }) => {
    try {
      const { bytes, width, height } = await imageForPdf(file)
      const target = storeRef.current?.pages[indexOfKey(key)]
      if (!target) return
      const scale = Math.min(1, (target.width * 0.5) / (width * 0.75), (target.height * 0.5) / (height * 0.75))
      const w = width * 0.75 * scale
      const h = height * 0.75 * scale
      const within = (middle: number, size: number, all: number) => Math.max(0, Math.min(middle - size / 2, all - size))
      const box = { x: within(at?.x ?? target.width / 2, w, target.width), y: within(at?.y ?? target.height / 2, h, target.height), w, h }
      await createAnnot(target.key, { type: PdfAnnotationSubtype.STAMP, id: '', pageIndex: indexOfKey(key), rect: toRect(box) } as PdfAnnotationObject, bytes, true)
    } catch (err) {
      await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t add the picture')
    }
  }

  // Pictures dropped on a page go there.
  const dropImages = async (read: () => Promise<File[]>, clientX: number, clientY: number) => {
    const at = viewer.current?.locate(clientX, clientY)
    const key = at ? storeRef.current?.pages[at.index]?.key : undefined
    if (!at || key === undefined) return
    const files = await read().catch((err) => void platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t add the picture'))
    for (const [i, file] of (files ?? []).entries()) await addImage(file, key, { x: at.x + i * 12, y: at.y + i * 12 })
  }
  usePictureDrops(() => stageRef.current, (...drop) => void dropImages(...drop), !!store, '.pdf-pages .page')

  // Sign tool: what's picked in the inspector goes where you click, or fills a signature field.
  /** A signature field clicked before there was a signature to put in it; filled once one is made. */
  const pendingField = useRef<{ key: number; box: Box } | null>(null)

  const place = async (key: number, choice: SignChoice, at: { x: number; y: number } | { fit: Box }) => {
    const s = storeRef.current
    const target = s?.pages.find((p) => p.key === key)
    if (!s || !target) return
    countOnce('pdf_sign')
    const index = indexOfKey(key)
    /** w × h placed with its left edge and middle at the click, or centered in a field. */
    const boxFor = (w: number, h: number): Box => {
      if ('fit' in at) {
        const f = at.fit
        const scale = Math.min((f.w * 0.94) / w, (f.h * 0.86) / h)
        return { x: f.x + (f.w - w * scale) / 2, y: f.y + (f.h - h * scale) / 2, w: w * scale, h: h * scale }
      }
      const x = Math.max(0, Math.min(at.x, target.width - w))
      const y = Math.max(0, Math.min(at.y - h / 2, target.height - h))
      return { x, y, w, h }
    }
    if (choice.type === 'date') {
      const text = new Date().toLocaleDateString()
      const size = 'fit' in at ? Math.max(6, Math.min(fontSize, at.fit.h * 0.6)) : fontSize
      const w = text.length * size * 0.56 + 4
      const h = size * 1.3
      const box = 'fit' in at ? { x: at.fit.x + 2, y: at.fit.y + (at.fit.h - h) / 2, w, h } : boxFor(w, h)
      await createAnnot(
        key,
        {
          type: PdfAnnotationSubtype.FREETEXT,
          id: '',
          pageIndex: index,
          rect: toRect(box),
          contents: text,
          fontFamily: PdfStandardFont.Helvetica,
          fontSize: size,
          fontColor: inkColor,
          textAlign: PdfTextAlignment.Left,
          verticalAlign: PdfVerticalAlignment.Middle,
          opacity: 1,
        } as PdfAnnotationObject,
        undefined,
        true,
      )
      return
    }
    let image: { bytes: ArrayBuffer; w: number; h: number }
    if (choice.type === 'saved') {
      const sig = useSignatures.getState().list.find((x) => x.id === choice.id)
      if (!sig) return
      const w = SIGNATURE_WIDTH[sig.kind]
      image = { bytes: pngBytes(sig.png), w, h: (w * sig.height) / sig.width }
    } else {
      const mark = markPng(choice.type, inkColor)
      image = { bytes: mark.bytes, w: MARK_SIZE, h: MARK_SIZE }
    }
    const box = boxFor(image.w, image.h)
    await createAnnot(key, { type: PdfAnnotationSubtype.STAMP, id: '', pageIndex: index, rect: toRect(box) } as PdfAnnotationObject, image.bytes, true)
  }

  /** Clicked a signature field: sign it with the picked signature, or the newest one, or make one. */
  const signInto = async (key: number, annot: Annot) => {
    const { choice, list } = useSignatures.getState()
    const pick: SignChoice | null =
      choice?.type === 'saved' && list.some((x) => x.id === choice.id) ? choice : list.find((x) => x.kind === 'signature') ? { type: 'saved', id: list.find((x) => x.kind === 'signature')!.id } : null
    if (!pick) {
      pendingField.current = { key, box: annot.box }
      setPad('signature')
      return
    }
    await place(key, pick, { fit: annot.box })
  }

  signIntoRef.current = signInto

  const placeOnPage = (key: number, x: number, y: number) => {
    const { choice, list } = useSignatures.getState()
    if (!choice) {
      // Nothing picked yet: the newest signature, or make the first one.
      const first = list.find((x) => x.kind === 'signature') ?? list[0]
      if (!first) {
        setPad('signature')
        return
      }
      useSignatures.getState().choose({ type: 'saved', id: first.id })
      void place(key, { type: 'saved', id: first.id }, { x, y })
      return
    }
    void place(key, choice, { x, y })
  }

  const padClosed = (saved: SavedSignature | null) => {
    setPad(null)
    const field = pendingField.current
    pendingField.current = null
    if (saved && field) void place(field.key, { type: 'saved', id: saved.id }, { fit: field.box })
    else if (saved && tool !== 'sign') setTool('sign')
  }

  // ── Forms

  const [formStats, setFormStats] = useState<{ total: number; filled: number } | null>(null)
  const revTick = useSyncExternalStore(
    useCallback((cb) => (store ? store.subscribeRev(cb) : () => {}), [store]),
    useCallback(() => store?.revTick() ?? 0, [store]),
  )
  // Recount after each change; a field's widgets and a radio group's buttons count once. Only
  // pages that changed are read again (DocStore.formFields).
  useEffect(() => {
    if (!hasForm || !store) return
    const job = new AbortController()
    store
      .formFields(store.pages.map((_, i) => i), job.signal)
      .then((pages) => {
        if (job.signal.aborted) return
        const groups = new Map<string, boolean>()
        for (const fields of pages) for (const f of fields) groups.set(f.group, (groups.get(f.group) ?? false) || f.filled)
        let filled = 0
        for (const v of groups.values()) if (v) filled++
        setFormStats({ total: groups.size, filled })
      })
      .catch((err) => {
        if (!isCancelled(err)) console.warn(err)
      })
    return () => job.abort()
  }, [hasForm, store, pages, revTick])

  /**
   * Go to the first empty field on the current page or the next page that has one, and put the
   * cursor in it. Picking the select tool leaves any field first, so the search doesn't skip it.
   */
  const nextEmptyField = async () => {
    selectTool('select')
    const s = storeRef.current
    if (!s || !s.pages.length) return
    const order = s.pages.map((_, offset) => (page + offset) % s.pages.length)
    const forms = await s.formFields(order)
    const at = forms.findIndex((fields) => fields.some((f) => !f.filled))
    if (at === -1) return
    const index = order[at]
    // Scroll there now, so the page draws while its annotations, which focusing needs, come.
    viewer.current?.reveal(index, forms[at].find((f) => !f.filled)!.box)
    const target = (await s.getAnnotations(index, undefined, Priority.action)).find((a) => fillable(a.field) && !fieldFilled(a.field))
    if (!target) return
    viewer.current?.reveal(index, target.box)
    // The page's fields appear once it's drawn.
    for (let tries = 0; tries < 75; tries++) {
      await new Promise((r) => setTimeout(r, 16))
      const el = stageRef.current?.querySelector<HTMLElement>(`[data-annot="${CSS.escape(target.id)}"]`)
      if (el) {
        el.focus({ preventScroll: true })
        return
      }
    }
  }

  const saveFlattened = async () => {
    try {
      commitInk()
      await queue.current
      // Transferring the saved buffer itself would detach the editor's clean copy.
      const saved = !isDocDirty() ? cleanBytes.current : null
      const bytes = new Uint8Array(await call((s) => s.engine.call('flatten', [saved?.slice().buffer, s.layers ?? {}], { priority: Priority.action })))
      const path = await platform.pickSavePath(`${tab.title} (flattened)`, 'pdf', saveNear(tab))
      if (path) await writeCopy(path, bytes)
    } catch (err) {
      await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t make a flattened copy')
    }
  }

  /** Save a copy with the text of the scanned pages in it, for other apps to find and select. */
  const saveSearchable = async () => {
    const s = storeRef.current
    if (!s?.pages.length || copyJob.current) return
    const job = new AbortController()
    const { signal } = job
    copyJob.current = job
    setCopying('Reading scans…')
    const idOf = (p: PageInfo) => `${p.key}:${p.rotation}`
    // The page check may not have got to every page yet.
    const checked = new Map(statsCacheRef.current)
    try {
      const { searchableCopy } = await import('./searchable')
      const copy = await searchableCopy({
        store: s,
        password: passwordRef.current,
        signal,
        current: () => pageRef.current,
        scans: async () => {
          const unchecked = s.pages.filter((p) => !checked.has(idOf(p)))
          for (let i = 0; i < unchecked.length; ) {
            const some = unchecked.slice(i, i + 16)
            const stats = await s.engine.call('pageTextStatsBatch', [some.map((p) => p.key)], { priority: Priority.search, signal })
            stats.forEach((stat, j) => checked.set(idOf(some[j]), isScannedPage(stat)))
            i += Math.max(1, stats.length)
          }
          return s.pages.filter((p) => checked.get(idOf(p)))
        },
        bytes: async (rewritten) => {
          await commitPending()
          const clean = !rewritten && !repairedRef.current && !isDocDirty()
          return clean ? (cleanBytes.current ?? tabRef.current.bytes ?? new Uint8Array()) : new Uint8Array(await s.engine.call('save', []))
        },
        dropSignature: () =>
          platform.confirmDialog('The text can’t be added without breaking the certificate signature, so the copy leaves the signature out. The PDF you have open keeps it.', {
            title: 'Save a copy without the signature?',
            okLabel: 'Continue',
          }),
        onProgress: (progress) => {
          setOcrProgress(progress)
          if (progress) setCopying(`Reading scans ${progress.done}/${progress.total}…`)
        },
        onPage: recognizedPage,
        onWriting: () => setCopying('Making the copy…'),
      })
      signal.throwIfAborted()
      const { unread } = copy
      const skipped = !unread.length ? '' : unread.length > 8 ? `${unread.length} pages couldn’t be read.` : `${unread.length === 1 ? 'Page' : 'Pages'} ${unread.join(', ')} couldn’t be read.`
      if (!copy.bytes) {
        if (!copy.words) await platform.showMessage(skipped || 'Writan found no text on this PDF’s scanned pages. If it’s in another language, choose that in Settings › Scanned PDFs.', 'Nothing was saved')
        return
      }
      const path = await platform.pickSavePath(`${tabRef.current.title} (searchable)`, 'pdf', saveNear(tabRef.current))
      if (!path) return
      if ((await writeCopy(path, copy.bytes)) && skipped) await platform.showMessage(`${skipped} The copy has the text of the others.`, 'Some pages have no text')
    } catch (err) {
      if (!signal.aborted && !isCancelled(err)) await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t make a searchable copy')
    } finally {
      copyJob.current = null
      setCopying(null)
      setOcrProgress(null)
    }
  }
  const selectToolRef = useRef<(id: ToolId) => void>(() => {})
  const saveSearchableRef = useRef(saveSearchable)
  saveSearchableRef.current = saveSearchable

  const selectTool = (id: ToolId) => {
    commitInk()
    ;(document.activeElement as HTMLElement | null)?.blur?.()
    setSelected(null)
    if (id === 'comment') {
      if (!mayStart()) return
      // With text selected, the comment goes on that.
      if (selectionRef.current && !selectionRef.current.empty) {
        setTool('select')
        // (Pages without text can be selected too.)
        void takeHighlights().then((marks) => (marks.length ? startComment(marks) : setTool((now) => (now === 'select' ? 'comment' : now))))
        return
      }
    }
    // Picking Highlight with text already selected highlights it right away.
    if (id === 'highlight') void highlightSelection()
    else selectionRef.current?.clear()
    if (id === 'image') {
      setTool('image')
      void placeImage()
      return
    }
    setTool(id)
  }
  selectToolRef.current = selectTool

  // ── Find

  const findJob = useRef<AbortController | null>(null)
  /** The search in progress: its query and the hits it has collected so far. */
  const findRun = useRef<FindRun | null>(null)
  /** Show the matches `run` has collected (a page's own come first, then any recognized on it). */
  const showFound = (run: FindRun) => {
    if (findRun.current === run) setFind({ query: run.query, hits: new Map(run.hits), done: run.done })
  }
  const runFind = useCallback(
    (query: string) => {
      findJob.current?.abort()
      const s = storeRef.current
      if (!query.trim() || !s) {
        findRun.current = null
        setFind(null)
        return
      }
      const job = new AbortController()
      findJob.current = job
      const hits = new Map<number, Match[]>()
      const run: FindRun = { query, hits, searched: new Set(), done: false }
      findRun.current = run
      setFind({ query, hits, done: false })
      setFindAt(null)
      const order = s.pages.map((_, i) => (i + page) % s.pages.length)
      let lastFlush = performance.now()
      // Pages the worker has their text for are ruled out quickly, so a batch can be long; the
      // worker answers for as many as it does in a short time, and the rest go in the next one.
      const SEARCH_BATCH = 256
      void (async () => {
        for (let start = 0; start < order.length; ) {
          if (job.signal.aborted) return
          const firstHit = !hits.size
          const batchIndices = order.slice(start, start + SEARCH_BATCH)
          const batchPages: PageInfo[] = []
          const batchKeys: number[] = []
          /** For each page in the batch, how far along `order` it is, counted from `start`. */
          const batchEnds: number[] = []
          batchIndices.forEach((idx, at) => {
            const p = s.pages[idx]
            if (p) {
              batchPages.push(p)
              batchKeys.push(p.key)
              batchEnds.push(at + 1)
            }
          })
          if (!batchKeys.length) break
          const ownByKey = new Map<number, Match[]>()
          let searched = batchKeys.length
          try {
            const res = await s.engine.call('searchBatch', [batchKeys, query, false, firstHit], { priority: Priority.search, signal: job.signal })
            for (const item of res.hits) ownByKey.set(item.key, item.matches)
            searched = Math.max(1, Math.min(batchKeys.length, res.searched))
          } catch {
            // A page batch that couldn't be searched still has any text recognized on it.
            if (job.signal.aborted) return
          }
          start += searched === batchKeys.length ? batchIndices.length : batchEnds[searched - 1]
          for (const p of batchPages.slice(0, searched)) {
            const own = ownByKey.get(p.key) ?? []
            let recognized = s.ocrText(p)
            if (!recognized && s.ocrEvictedMatches(p, query)) {
              await recognizePages({
                store: s,
                pages: [p],
                current: () => pageRef.current,
                signal: job.signal,
                onProgress: () => {},
                onPage: () => {},
              }).catch(() => {})
              if (job.signal.aborted) return
              recognized = s.ocrText(p)
            }
            const found = recognized ? [...own, ...searchPageText(recognized, query)] : own
            if (found.length) hits.set(p.key, found)
            run.searched.add(p.key)
          }
          if ((firstHit && hits.size) || performance.now() - lastFlush > 120) {
            lastFlush = performance.now()
            showFound(run)
          }
        }
        if (job.signal.aborted) return
        run.done = true
        showFound(run)
      })()
    },
    [page],
  )

  /** Matches in document order: [page index, match number on that page]. */
  const matchList = useMemo(() => {
    const list: [number, number][] = []
    if (!find) return list
    pages.forEach((p, i) => {
      const h = find.hits.get(p.key)
      if (h) for (let m = 0; m < h.length; m++) list.push([i, m])
    })
    return list
  }, [find, pages])

  /** The current match's place in the list; -1 before there is one. */
  const findIndex = findAt ? matchList.findIndex(([i, n]) => pages[i]?.key === findAt.key && n === findAt.n) : -1
  const selectMatch = (n: number) => {
    const m = matchList[n]
    if (m) setFindAt({ key: pages[m[0]].key, n: m[1] })
  }

  // Jump to the first match at or after the current page as soon as there is one.
  useEffect(() => {
    if (findAt || !matchList.length) return
    const first = Math.max(0, matchList.findIndex(([i]) => i >= page))
    selectMatch(first)
    revealMatch(first)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [matchList, findAt])

  const revealMatch = (n: number) => {
    const m = matchList[n]
    if (!m || !find) return
    const boxes = find.hits.get(pages[m[0]].key)?.[m[1]]?.boxes
    if (boxes?.length) viewer.current?.reveal(m[0], union(boxes))
  }
  const stepMatch = (dir: 1 | -1) => {
    if (!matchList.length) return
    const n = (Math.max(0, findIndex) + dir + matchList.length) % matchList.length
    selectMatch(n)
    revealMatch(n)
  }

  // A scanned page whose text was just recognized adds its matches to the search that's open.
  const recognizedPage = useCallback((p: PageInfo) => {
    const run = findRun.current
    const recognized = storeRef.current?.ocrText(p)
    // A page the search hasn't been through yet takes its recognized text then.
    if (!run || !recognized || !run.searched.has(p.key)) return
    const extra = searchPageText(recognized, run.query)
    if (!extra.length) return
    run.hits.set(p.key, [...(run.hits.get(p.key) ?? []), ...extra])
    showFound(run)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // Page edits move or reshape pages, so search again.
  const layoutSig = useMemo(() => pages.map((p) => `${p.key}:${p.rotation}`).join(','), [pages])
  const lastSig = useRef(layoutSig)
  useEffect(() => {
    if (lastSig.current === layoutSig) return
    lastSig.current = layoutSig
    if (find) runFind(find.query)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [layoutSig])

  // Recognize the text of scanned pages in the background, nearest the page on screen first.
  const pageRef = useRef(page)
  pageRef.current = page
  // Choosing other languages reads the scans again.
  const ocrLangs = useOcrPacks((s) => s.selectedLangs.join('+'))
  const readWith = useRef(ocrLangs)
  useEffect(() => {
    if (store && readWith.current !== ocrLangs) {
      store.clearOcr()
      ocrGaveUpRef.current.clear()
      // The open search loses the matches read with the old languages.
      if (findRun.current) runFind(findRun.current.query)
    }
    readWith.current = ocrLangs
    if (!store || !awake || copyJob.current) {
      ocrActiveRef.current = false
      return
    }
    const scanned = scannedKeysRef.current
    if (!scanned.size) {
      ocrActiveRef.current = false
      return
    }
    const gaveUp = ocrGaveUpRef.current
    const todo = store.pages.filter((p) => scanned.has(p.key) && !gaveUp.has(p.key) && !store.hasOcrRecognized(p))
    if (!todo.length) {
      ocrActiveRef.current = false
      return
    }
    const job = new AbortController()
    const completed = new Set<number>()
    ocrActiveRef.current = true
    countOnce('ocr')
    void recognizePages({
      store,
      pages: todo,
      current: () => pageRef.current,
      signal: job.signal,
      onProgress: setOcrProgress,
      onPage: (p) => {
        completed.add(p.key)
        recognizedPage(p)
      },
    })
      .catch((err) => {
        if (!job.signal.aborted) console.warn('Text recognition stopped', err)
        setOcrProgress(null)
      })
      .finally(() => {
        ocrActiveRef.current = false
        if (job.signal.aborted) return
        // A run that ended without reading a page gave up on it (or couldn't start at all).
        for (const p of todo) if (!completed.has(p.key) && !store.hasOcrRecognized(p)) gaveUp.add(p.key)
        if (store.pages.some((p) => scannedKeysRef.current.has(p.key) && !gaveUp.has(p.key) && !store.hasOcrRecognized(p))) {
          setOcrKick((k) => k + 1)
        }
      })
    return () => {
      job.abort()
      ocrActiveRef.current = false
      setOcrProgress(null)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [store, awake, layoutSig, ocrLangs, ocrKick, copying === null])

  // ── Shell integration
  /**
   * Finish a drawing or an entry that's still being made, and wait for it to reach the engine. Not
   * for the drawing of its text, whose font may still be loading: the engine's save waits for that.
   */
  const commitPending = async () => {
    commitInk()
    openNote.current?.()
    // Only on the pages: an autosave mustn't take the focus from a dialog or the find bar.
    const focus = document.activeElement as HTMLElement | null
    if (stageRef.current?.contains(focus)) focus?.blur()
    finishTyping()
    await queue.current
  }
  const saveBytes = async () => {
    // Rewriting an unchanged PDF breaks digital signatures and can alter unsupported content.
    // The clean bytes also cover repeated saves after an edit and undo back to the saved state.
    // A damaged file that opened repaired saves the repaired file, once, which then counts as clean.
    if (repairedRef.current && !isDocDirty()) {
      const repaired = new Uint8Array(await call((s) => s.engine.call('save', [])))
      repairedRef.current = false
      cleanBytes.current = repaired
      return repaired
    }
    if (!isDocDirty()) {
      return cleanBytes.current ?? tab.bytes ?? new Uint8Array()
    }
    return new Uint8Array(await call((s) => s.engine.call('save', [])))
  }
  const openEntry = () => {
    const at = typing.current
    // Until the PDF is open, it's still what the last crash left.
    if (!at) return tabRef.current.openEntry ?? null
    const index = indexOfKey(at.key)
    return index < 0 ? null : JSON.stringify([index, at.nth, at.text])
  }
  useEffect(
    () =>
      registerEditor(tab.id, {
        getRevision: () => pdfRevisionRef.current,
        takeRecoveryDelta: () => walRef.current.takeDelta(),
        resetRecoveryJournal: () => walRef.current.reset(),
        getBytes: async () => {
          await commitPending()
          const bytes = await saveBytes()
          lastWritten.current = bytes
          return bytes
        },
        commitPending,
        breaksSignature: (bytes) => signedRef.current && (bytes ? bytes !== (cleanBytes.current ?? tab.bytes) : isDocDirty()),
        allowBrokenSignature: () => {
          signedRef.current = false
        },
        getPassword: () => passwordRef.current,
        getLayers: () => storeRef.current?.layers ?? {},
        // Autosave waits while you're drawing or typing into a form field or text box, since
        // saving commits them (getBytes above) and would take the focus away mid-word.
        busy: () => {
          const focus = document.activeElement
          return inFlightOpsRef.current > 0 || !!(inkRef.current && !inkRef.current.committing) || !!draftRef.current || !!openNote.current || !!typing.current || !!tabRef.current.openEntry || (isEditable(focus) && !!stageRef.current?.contains(focus))
        },
        beforeSnapshot: async () => {
          const engine = storeRef.current?.engine
          while (engine?.drawing || inFlightOpsRef.current > 0) {
            await queue.current
            await engine?.drawing
          }
        },
        // Without the field or drawing that's still open. An operation on its way would be both in these
        // bytes and in the journal after them, so until it's through there are none.
        get committedBytes() {
          return inFlightOpsRef.current > 0 ? undefined : saveBytes
        },
        // None while something else is being made, which nothing keeps.
        get openEntry() {
          return inkRef.current || draftRef.current || openNote.current ? undefined : openEntry
        },
        markSaved: () => {
          const written = lastWritten.current
          lastWritten.current = null
          cleanBytes.current = written && written !== tab.bytes ? written : null
          history.current.markSaved()
          fieldsDirty.current = false
          recoveredDirtyRef.current = false
          walRef.current.reset()
          pdfRevisionRef.current++
          refreshDirty()
        },
        find: () => setFindOpen(true),
        get actions() {
          return {
            ...(storeRef.current?.pages.length && { 'pdf.comment': () => selectToolRef.current('comment') }),
            ...(scannedKeysRef.current.size && { 'ocr-document': () => void saveSearchableRef.current() }),
          }
        },
        zoom: (dir) => {
          if (dir === 'in') viewer.current?.step(1)
          else if (dir === 'out') viewer.current?.step(-1)
          else viewer.current?.setZoom(1)
        },
        print: async () => {
          await queue.current
          const s = storeRef.current
          await s?.engine.drawing
          if (s) await printPdf(s)
        },
        preview: async () => {
          const s = storeRef.current
          // Not worth waking it for: its card can wait until it's looked at.
          return s && !s.engine.asleep && !passwordRef.current ? (await import('../../lib/previews/draw')).pdfPreview(s) : null
        },
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tab.id, tab.bytes],
  )

  // Undo/redo and deleting the selected annotation from the keyboard.
  useEffect(() => {
    if (!active) return
    const onKey = (e: KeyboardEvent) => {
      if (isEditable(e.target)) return
      const mod = platform.isMac ? e.metaKey : e.ctrlKey
      const key = e.key.toLowerCase()
      if (mod && key === 'z') {
        e.preventDefault()
        void (e.shiftKey ? redo() : undo())
      } else if (mod && key === 'y' && !platform.isMac) {
        e.preventDefault()
        void redo()
      } else if (e.key === 'Escape') {
        if (selected) setSelected(null)
        else if (tool !== 'select') selectTool('select')
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, undo, redo, selected, tool])

  // Background tabs give their page drawings back after a while; they redraw when shown. One in
  // split view's other pane is still on screen, so it stays awake.
  useEffect(() => {
    if (active || visible) {
      setAwake(true)
      return
    }
    commitInk()
    openNote.current?.()
    leaveField()
    let shown = false
    let timer = 0
    const sleepLater = () => {
      if (!shown) timer = window.setTimeout(() => void sleep(), SLEEP_AFTER_MS)
    }
    const sleep = async () => {
      setAwake(false)
      await queue.current
      const s = storeRef.current
      await s?.engine.drawing
      if (shown) return
      // Still opening, unsaved, or at work on something: look again later.
      if (!s?.pages.length || isUnsaved() || s.engine.busy || copyJob.current) return sleepLater()
      // With nothing unsaved, stop the engine too; it reopens the file when the tab is shown.
      history.current = new History()
      refreshDirty()
      s.engine.suspend(cleanBytes.current ?? tabRef.current.bytes ?? new Uint8Array(), passwordRef.current, (r) => {
        s.reopened(r.pages)
        // The engine starts over, also in knowing about layers.
        if (r.layered === 'maybe') void findLayers(s)
        // Its layers have the numbers of the file now. One that was inserted and undone is gone.
        if (s.layers)
          s.engine.call('layers', []).then(
            (list) => switchLayers((from) => Object.fromEntries(Object.entries(from).filter(([id]) => list.some((l) => l.id === Number(id))))),
            () => switchLayers(() => ({})),
          )
        // Something else needed the file, such as Home's preview of it: the tab is still in the background.
        sleepLater()
      })
    }
    sleepLater()
    return () => {
      shown = true
      window.clearTimeout(timer)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, visible])

  // Arrow keys and Page Down scroll the pages as soon as the tab is shown.
  const stageRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!active || !store) return
    const focus = () => stageRef.current?.querySelector<HTMLElement>('.pdf-container')?.focus({ preventScroll: true })
    if (canAutoFocusEditor()) focus()
    return registerActiveEditorFocus(focus)
  }, [active, store])

  const onPageChange = useCallback((i: number) => setPage(i), [])
  const onZoomChange = useCallback((z: number) => setZoom(z), [])

  const pageOpsRef = useRef({ addStroke, finishDraft, placeOnPage, placeNote, addComment, commentDone })
  pageOpsRef.current = { addStroke, finishDraft, placeOnPage, placeNote, addComment, commentDone }
  const onAddStroke = useCallback((key: number, stroke: Stroke) => pageOpsRef.current.addStroke(key, stroke), [])
  const onFinishDraft = useCallback((key: number, text: string, box: Box) => pageOpsRef.current.finishDraft(key, text, box), [])
  const onPlaceOnPage = useCallback((key: number, x: number, y: number) => pageOpsRef.current.placeOnPage(key, x, y), [])
  const onPlaceNote = useCallback((key: number, x: number, y: number) => pageOpsRef.current.placeNote(key, x, y), [])
  const onAddComment = useCallback((draft: CommentDraft, text: string, stay: boolean) => pageOpsRef.current.addComment(draft, text, stay), [])
  const onCommentDone = useCallback((draft: CommentDraft) => pageOpsRef.current.commentDone(draft), [])
  const onStartDraft = useCallback((key: number, x: number, y: number) => {
    ;(document.activeElement as HTMLElement | null)?.blur?.()
    setDraft({ key, x, y })
  }, [])

  const currentMatch = matchList[findIndex]
  // The current match is selected, so it can be copied or highlighted.
  const matchPage = currentMatch?.[0]
  const matchNumber = currentMatch?.[1]
  const matchJob = useRef(0)
  useEffect(() => {
    const s = storeRef.current
    const m = matchPage === undefined || matchNumber === undefined ? undefined : find?.hits.get(pages[matchPage]?.key)?.[matchNumber]
    if (!s || !selection || !m || matchPage === undefined) return
    // A later match takes over; closing the search doesn't.
    const job = ++matchJob.current
    const select = (text: PageText) => {
      const r = job === matchJob.current && idRange(text, matchIds(m))
      if (r) selection.set({ page: matchPage, pos: r[0] }, { page: matchPage, pos: r[1], end: true })
    }
    const now = s.textOf(matchPage)
    if (now) select(now)
    else s.getText(matchPage).then(select, () => {})
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selection, matchPage, matchNumber, find?.query])

  const renderPage = useCallback(
    ({ index, page: p, unit }: PageSlot) => {
      const s = storeRef.current!
      const hits = find?.hits.get(p.key)
      return (
        <PdfPageOverlay
          store={s}
          index={index}
          page={p}
          unit={unit}
          hits={hits}
          currentHit={hits && currentMatch && currentMatch[0] === index ? currentMatch[1] : -1}
          selection={selection}
          pendingInk={ink?.key !== p.key ? EMPTY_STROKES : ink.drying ? [...ink.drying, ...ink.strokes] : ink.strokes}
          tool={tool}
          selectedId={selected?.key === p.key ? selected.id : null}
          inkColor={inkColor}
          inkThickness={inkThickness}
          fontSize={fontSize}
          draftAt={draft?.key === p.key ? { x: draft.x, y: draft.y } : null}
          comment={comment?.marks.some((m) => m.key === p.key) ? comment : null}
          actions={actions}
          onAddStroke={onAddStroke}
          onPlaceOnPage={onPlaceOnPage}
          onStartDraft={onStartDraft}
          onFinishDraft={onFinishDraft}
          onPlaceNote={onPlaceNote}
          onAddComment={onAddComment}
          onCommentDone={onCommentDone}
        />
      )
    },
    [find, currentMatch, selection, ink, tool, selected, inkColor, inkThickness, fontSize, draft, comment, actions, onAddStroke, onPlaceOnPage, onStartDraft, onFinishDraft, onPlaceNote, onAddComment, onCommentDone],
  )

  const numPages = pages.length
  const markFiles = useMemo(
    () => pages.flatMap((p) => fileMarksRef.current.get(p.key) ?? []),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [pages, fileMarksVersion],
  )
  const fileCount = docFiles + markFiles.length
  // One switch at a time, each on what the last one left. The switches and the pages change together, once the engine has.
  const switching = useRef(Promise.resolve())
  const switchLayers = (change: (from: Layers) => Layers) => {
    switching.current = switching.current.then(async () => {
      const s = storeRef.current
      if (!s) return
      const next = change(s.layers ?? {})
      try {
        await s.engine.call('switchLayers', [next])
        if (storeRef.current !== s) return
        s.setLayers(next)
        setLayerChanges(next)
      } catch (err) {
        if (!isCancelled(err)) await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t switch the layer')
      }
    })
  }
  const currentPage = pages[page]
  const hist = history.current

  const left = (
    <div className="ed-side-block">
      <div className="sidebar-tabs">
        <Segmented
          value={sideTab}
          onChange={setSideTab}
          options={[
            { value: 'pages', label: 'Pages' },
            { value: 'outline', label: 'Outline' },
          ]}
        />
      </div>
      {store &&
        awake &&
        (sideTab === 'pages' ? (
          <Thumbnails
            store={store}
            pages={pages}
            current={page}
            onSelect={(n) => viewer.current?.goTo(n)}
            onMenu={(index, x, y) => setMenu({ index, x, y })}
            onMove={movePage}
          />
        ) : (
          <Outline
            store={store}
            pages={layoutSig}
            onNavigate={(item: OutlineItem) => {
              if (item.page !== undefined) viewer.current?.goTo(item.page, item.y)
              else if (item.url && /^(https?:|mailto:)/i.test(item.url)) void platform.openExternal(item.url)
            }}
          />
        ))}
    </div>
  )

  const right = (
    <InspectorBlocks
      kind="pdf"
      blocks={{
        annotate: (
          <Section title="Annotate">
            <Tools label="Annotation tools">
              {TOOLS.filter((t) => t.id !== 'sign').map((t) => (
                <IconButton key={t.id} label={t.id === 'comment' ? withKeys(t.label, 'pdf.comment') : t.label} active={tool === t.id} onClick={() => selectTool(t.id)} disabled={!store}>
                  {t.icon}
                </IconButton>
              ))}
            </Tools>
            {tool === 'highlight' && (
              <div className="color-dots" role="group" aria-label="Highlight color">
                {HIGHLIGHT_COLORS.map((c) => (
                  <button key={c} type="button" aria-label={`Highlight color ${c}`} className={`color-dot ${highlightColor === c ? 'on' : ''}`} style={{ background: c }} onClick={() => setHighlightColor(c)} />
                ))}
              </div>
            )}
            {(tool === 'draw' || tool === 'text') && (
              <>
                <div className="color-dots" role="group" aria-label="Color">
                  {INK_COLORS.map((c) => (
                    <button key={c} type="button" aria-label={`Color ${c}`} className={`color-dot ${inkColor === c ? 'on' : ''}`} style={{ background: c }} onClick={() => setInkColor(c)} />
                  ))}
                </div>
                {tool === 'draw' ? (
                  <label className="slider-row">
                    <span>Thickness</span>
                    <input type="range" min={1} max={20} value={inkThickness} onChange={(e) => setInkThickness(Number(e.currentTarget.value))} />
                    <span className="value">{inkThickness}</span>
                  </label>
                ) : (
                  <label className="slider-row">
                    <span>Size</span>
                    <input type="range" min={6} max={72} value={fontSize} onChange={(e) => setFontSize(Number(e.currentTarget.value))} />
                    <span className="value">{fontSize}</span>
                  </label>
                )}
              </>
            )}
          </Section>
        ),
        sign: (
          <Section
            title="Sign"
            actions={
              <IconButton label="Sign" size="sm" active={tool === 'sign'} disabled={!store} onClick={() => selectTool(tool === 'sign' ? 'select' : 'sign')}>
                <Signature size={14} />
              </IconButton>
            }
          >
            <div
              className="pdf-sign"
              onClickCapture={() => {
                // Picking a signature or mark puts it on the next page clicked.
                if (store && tool !== 'sign') selectTool('sign')
              }}
            >
              <SignPanel onNew={setPad} />
            </div>
          </Section>
        ),
        form: hasForm && (
          <Section title="Form" actions={formStats && <span className="block-count">{formStats.filled} of {formStats.total} filled</span>}>
            <ActGrid columns={1}>
              <Act icon={<StepForward size={15} />} label="Next empty" disabled={!store} onClick={() => void nextEmptyField()} />
              <div className="act">
                <SquareDashed size={15} />
                <span className="act-label">Show fields</span>
                <Switch label="Show fields" checked={showFields} onChange={setShowFields} />
              </div>
              <Act icon={<Stamp size={15} />} label="Save flattened copy…" disabled={!store} onClick={() => void saveFlattened()} title="A copy whose fields, signatures and marks are part of the page, so they can’t be changed" />
            </ActGrid>
          </Section>
        ),
        attachments: store && fileCount > 0 && (
          <Section title="Attached files" actions={<Count n={fileCount} />}>
            <AttachedFiles store={store} own={docFiles} marks={markFiles} pageOf={(key) => pages.findIndex((p) => p.key === key)} tab={tab} />
          </Section>
        ),
        layers: store && hasLayers && (
          <Section title="Layers" collapsible defaultOpen={false}>
            <LayerList store={store} pages={pageKeys} changes={layerChanges} onChange={switchLayers} />
          </Section>
        ),
        page: (
          <Section title={numPages ? `Page ${page + 1}` : 'Page'}>
            <Tools>
              <IconButton label="Rotate left" disabled={!store} onClick={() => rotatePage(page, -1)}>
                <RotateCcw size={15} />
              </IconButton>
              <IconButton label="Rotate right" disabled={!store} onClick={() => rotatePage(page, 1)}>
                <RotateCw size={15} />
              </IconButton>
              <IconButton label="Move up" disabled={!store || page <= 0} onClick={() => movePage(page, page - 1)}>
                <ArrowUpToLine size={15} />
              </IconButton>
              <IconButton label="Move down" disabled={!store || page >= numPages - 1} onClick={() => movePage(page, page + 1)}>
                <ArrowDownToLine size={15} />
              </IconButton>
            </Tools>
            <ActGrid>
              <Act icon={<Copy size={15} />} label="Duplicate" disabled={!store} onClick={() => duplicatePage(page)} />
              <Act icon={<FilePlus2 size={15} />} label="Insert" title="Insert pages from file…" disabled={!store} onClick={() => void insertFromFile(page)} />
              <Act icon={<FileOutput size={15} />} label="Extract" title="Extract page as PDF…" disabled={!store} onClick={() => void extract([page])} />
              <Act icon={<Trash2 size={15} />} label="Delete" disabled={!store || numPages <= 1} onClick={() => deletePage(page)} />
              {!hasForm && (
                <Act
                  className="wide"
                  icon={<Stamp size={15} />}
                  label="Save flattened copy…"
                  disabled={!store}
                  onClick={() => void saveFlattened()}
                  title="A copy whose annotations, signatures and marks are part of the page, so they can’t be changed"
                />
              )}
            </ActGrid>
          </Section>
        ),
        edit: (
          <Section title="Edit">
            <ActGrid columns={1}>
              <Act
                icon={<FilePen size={15} />}
                label={wordJob ? 'Converting…' : 'Edit as Word document'}
                disabled={!store || !!wordJob}
                title="Opens an editable Word copy in a new tab. The PDF stays as it is."
                onClick={() => void usePdfToWord.getState().start(tab.id)}
              />
              {hasScans && (
                <Act
                  icon={<ScanText size={15} />}
                  label="Save searchable copy…"
                  disabled={!store || copying !== null}
                  title="A copy with the text of the scanned pages in it, so any app can find, select and copy it"
                  onClick={() => void saveSearchable()}
                />
              )}
            </ActGrid>
            {wordJob && (
              <p className="ed-empty" role="status">
                {wordJob.status} <LinkButton onClick={() => usePdfToWord.getState().cancel(tab.id)}>Cancel</LinkButton>
              </p>
            )}
            {copying !== null && (
              <p className="ed-empty" role="status">
                {copying} <LinkButton onClick={() => copyJob.current?.abort()}>Cancel</LinkButton>
              </p>
            )}
          </Section>
        ),
        document: (
          <Section title="Document" collapsible>
            <dl className="stats">
              {meta.title && (
                <>
                  <dt>Title</dt>
                  <dd className="ellipsis" title={meta.title}>
                    {meta.title}
                  </dd>
                </>
              )}
              {meta.author && (
                <>
                  <dt>Author</dt>
                  <dd className="ellipsis">{meta.author}</dd>
                </>
              )}
              <dt>Pages</dt>
              <dd>{numPages}</dd>
              {currentPage && (
                <>
                  <dt>Page size</dt>
                  <dd>{pageSizeName(currentPage.width, currentPage.height)}</dd>
                </>
              )}
              <dt>File size</dt>
              <dd>{formatVersionSize(tab.bytes?.byteLength ?? 0)}</dd>
              {meta.version && (
                <>
                  <dt>PDF version</dt>
                  <dd>{meta.version}</dd>
                </>
              )}
              {meta.producer && (
                <>
                  <dt>Created with</dt>
                  <dd className="wrap">{meta.producer}</dd>
                </>
              )}
            </dl>
          </Section>
        ),
      }}
    />
  )

  return (
    // A file that didn't open has no pages to show or tools to use.
    <Workbench tab={tab} left={error ? undefined : left} right={error ? undefined : right} leftFooter={numPages ? (
      <span>
        {numPages === 1 ? '1 page' : `${numPages} pages`}
        {ocrProgress && <span className="faint" title="Recognizing the text of scanned pages so it can be found and selected"> · Reading scans {ocrProgress.done}/{ocrProgress.total}</span>}
      </span>
    ) : undefined}>
      <div ref={stageRef} className={`pdf-stage tool-${tool} ${hasForm && showFields ? 'show-fields' : ''}`} onFocus={(e) => leaveField(e.target)}>
        {store && (
          <Viewer ref={viewer} store={store} pages={pages} awake={awake} onPageChange={onPageChange} onZoomChange={onZoomChange} renderPage={renderPage} positionKey={tab.id} onContextMenu={onPagesMenu} />
        )}
      </div>
      {!store && !error && !password && <CenterState spinner />}
      {error && (
        <OpenFailed tabId={tab.id} what="PDF" why={error} />
      )}
      {password && <PasswordPrompt what="PDF" name={tab.title} active={active} retry={password.retry} onSubmit={(pw) => void openWith(pw)} />}
      <FindBar
        open={findOpen}
        onClose={() => {
          setFindOpen(false)
          runFind('')
        }}
        onQuery={runFind}
        onNext={() => stepMatch(1)}
        onPrev={() => stepMatch(-1)}
        // Scans still being read can add matches.
        count={find ? ((find.done && !ocrProgress) || matchList.length ? matchList.length : null) : null}
        current={matchList.length ? Math.max(0, findIndex) : null}
        searching={!!find && !find.done}
        placeholder="Find in PDF"
      />
      {store && (
        <CanvasBar>
          <IconButton label={`Undo (${keyLabel('Mod+Z')})`} size="sm" disabled={!hist.canUndo || busy} onClick={() => void undo()}>
            <Undo2 size={14} />
          </IconButton>
          <IconButton label={`Redo (${keyLabel('Mod+Shift+Z')})`} size="sm" disabled={!hist.canRedo || busy} onClick={() => void redo()}>
            <Redo2 size={14} />
          </IconButton>
          <span className="sep" />
          <input
            className="readout"
            aria-label="Page number"
            key={page}
            defaultValue={page + 1}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                const n = Number(e.currentTarget.value)
                if (Number.isInteger(n) && n >= 1 && n <= numPages) viewer.current?.goTo(n - 1)
                else e.currentTarget.value = String(page + 1)
                e.currentTarget.blur()
              }
            }}
          />
          <span className="faint" style={{ paddingRight: 8 }}>
            / {numPages}
          </span>
          <span className="sep" />
          <PageColorsButton pdf />
          <IconButton label={`Zoom out (${keyLabel('Mod+-')})`} size="sm" onClick={() => viewer.current?.step(-1)}>
            <Minus size={14} />
          </IconButton>
          <IconButton label={`Actual size (${keyLabel('Mod+0')})`} size="sm" className="readout" aria-label={formatZoom(zoom)} onClick={() => viewer.current?.setZoom(1)}>
            {formatZoom(zoom)}
          </IconButton>
          <IconButton label={`Zoom in (${keyLabel('Mod++')})`} size="sm" onClick={() => viewer.current?.step(1)}>
            <Plus size={14} />
          </IconButton>
          <span className="sep" />
          <IconButton label="Fit width" size="sm" onClick={() => viewer.current?.setZoom('page-width')}>
            <MoveHorizontal size={14} />
          </IconButton>
          <IconButton label="Fit page" size="sm" onClick={() => viewer.current?.setZoom('page-fit')}>
            <Scaling size={14} />
          </IconButton>
        </CanvasBar>
      )}
      {menu && <PopoverMenu anchor={menu} items={menu.index === undefined ? textMenu(menu.x, menu.y) : pageMenu(menu.index)} onClose={() => setMenu(null)} />}
      {pad && <SignaturePad kind={pad} onClose={padClosed} />}
    </Workbench>
  )
}

function pageSizeName(w: number, h: number) {
  const [a, b] = [Math.min(w, h), Math.max(w, h)]
  const near = (x: number, y: number) => Math.abs(x - y) < 3
  if (near(a, 612) && near(b, 792)) return 'US Letter'
  if (near(a, 612) && near(b, 1008)) return 'US Legal'
  if (near(a, 595) && near(b, 842)) return 'A4'
  if (near(a, 420) && near(b, 595)) return 'A5'
  if (near(a, 842) && near(b, 1191)) return 'A3'
  return `${Math.round((w / 72) * 25.4)} × ${Math.round((h / 72) * 25.4)} mm`
}

/** PNG and JPEG go into the PDF as they are; anything else is converted to PNG. */
async function imageForPdf(file: File): Promise<{ bytes: ArrayBuffer; width: number; height: number }> {
  const { openAsImage } = await import('../../lib/images/decode')
  const { img, bytes, type } = await openAsImage(new Uint8Array(await file.arrayBuffer()), file.name)
  const width = img.naturalWidth || 300
  const height = img.naturalHeight || 300
  if (type === 'image/png' || type === 'image/jpeg') return { bytes: bytes.slice().buffer, width, height }
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  canvas.getContext('2d')!.drawImage(img, 0, 0, width, height)
  const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, 'image/png'))
  canvas.width = canvas.height = 0
  if (!blob) throw new Error('The image couldn’t be read.')
  return { bytes: await blob.arrayBuffer(), width, height }
}

/** Draw each page into the print area, one at a time, then open the system print panel. */
async function printPdf(store: DocStore) {
  const root = document.getElementById('print-root')!
  for (const img of root.querySelectorAll('img')) URL.revokeObjectURL(img.src)
  root.innerHTML = ''
  const canvas = document.createElement('canvas')
  const urls: string[] = []
  let scheduled = false
  const revokeAll = () => {
    for (const u of urls) URL.revokeObjectURL(u)
    urls.length = 0
  }
  try {
    for (const p of store.pages) {
      // 150 dpi is plenty for paper and keeps a long document's print job a sensible size.
      const bitmap = await store.engine.call('render', [p.key, 150 / 72, null, null, null, store.layers], { priority: Priority.action })
      canvas.width = bitmap.width
      canvas.height = bitmap.height
      drawBitmap(canvas, bitmap)
      const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, 'image/jpeg', 0.92))
      const div = document.createElement('div')
      div.className = 'print-page'
      const img = new Image()
      if (blob) {
        const url = URL.createObjectURL(blob)
        urls.push(url)
        img.src = url
      } else {
        img.src = canvas.toDataURL()
      }
      div.appendChild(img)
      root.appendChild(div)
    }
    await Promise.all(Array.from(root.querySelectorAll('img')).map((img) => img.decode().catch(() => {})))
    const { schedulePrintCleanup } = await import('../../lib/print')
    schedulePrintCleanup(revokeAll)
    scheduled = true
    window.print()
  } finally {
    canvas.width = canvas.height = 0
    if (!scheduled) revokeAll()
  }
}
