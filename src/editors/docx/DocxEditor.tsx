import { replayLog } from '../../lib/replay'
import {
  AlignCenter,
  AlignJustify,
  AlignLeft,
  AlignRight,
  ArrowDownToLine,
  ArrowLeftToLine,
  ArrowRightToLine,
  ArrowUpToLine,
  Asterisk,
  type LucideIcon,
  Bold,
  Bookmark,
  Captions,
  CaseUpper,
  Crop,
  FileSpreadsheet,
  Grid2x2,
  Image as ImageIcon,
  Images,
  IndentDecrease,
  IndentIncrease,
  Italic,
  Pencil,
  Link,
  List,
  ListChevronsUpDown,
  ListEnd,
  ListOrdered,
  Milestone,
  Minus,
  PilcrowLeft,
  PilcrowRight,
  RefreshCw,
  RemoveFormatting,
  SeparatorHorizontal,
  TableOfContents,
  TextCursorInput,
  Sigma,
  Square,
  SquareDashed,
  Strikethrough,
  Subscript,
  Superscript,
  Table,
  Trash2,
  Underline,
  Quote,
  LibraryBig,
  MessageSquarePlus,
} from 'lucide-react'
import type { ReactNode } from 'react'
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { EditorProps } from '../../App'
import type { Rect } from '../../components/CropOverlay'
import { CropOverlay } from '../../components/CropOverlay'
import { CanvasBar, FindBar, UndoRedoButtons, Workbench, ZoomControls, PageColorsButton } from '../../components/Workbench'
import { Button, IconButton, normalizeHex, NumberField, PopoverMenu, Section, SelectField, TableSizePicker, ThemeColorsButton } from '../../components/ui'
import { plainColor } from '../../lib/themeColors'
import { Act, ActGrid, ColorDots, ColorPicks, FormatPainter, InsertBlock, painterActions, TabbedBlocks, TEXT_COLORS, ToolRow, Tools } from '../blocks'
import { AltTextSection, finishAltText } from '../AltText'
import { CheckSection } from '../../check/CheckSection'
import type { CommentEditor } from '../../engine/word/comments'
import { commentEditor } from '../../engine/word/comments'
import type { ControlKind, Restriction as RestrictionKind, WordEngine } from '../../engine/word/engine'
import { wordPdfSnapshot } from '../../engine/word/pdf'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../../lib/editorFocus'
import { LinkedExcelSection } from '../../links/LinkedExcelSection'
import type { ExcelLink, ExcelLinksController, LinkedDocumentTarget } from '../../links/excelLinks'
import { findOpenWorkbook, useExcelLinks } from '../../links/excelLinks'
const ControlSections = lazy(() => import('./Controls'))
const ControlChoices = lazy(() => import('./Controls').then((m) => ({ default: m.ControlChoices })))
const WatermarkDialog = lazy(() => import('./WatermarkDialog').then((m) => ({ default: m.WatermarkDialog })))
const ReferenceDialogs = lazy(() => import('./References').then((m) => ({ default: m.ReferenceDialogs })))
const LatexMathModal = lazy(() => import('../../math/LatexMathModal').then((m) => ({ default: m.LatexMathModal })))
const LinkExcelModal = lazy(() => import('../../links/LinkExcelModal').then((m) => ({ default: m.LinkExcelModal })))
const MathInspectorSection = lazy(() => import('../../math/MathInspectorSection').then((m) => ({ default: m.MathInspectorSection })))
const ShapeSections = lazy(() => import('./Shapes').then((m) => ({ default: m.ShapeSections })))
const TableCells = lazy(() => import('./TableCells').then((m) => ({ default: m.TableCells })))
const TableWidths = lazy(() => import('./TableCells').then((m) => ({ default: m.TableWidths })))

import type { LatexMathSpec } from '../../math/latexTag'
import { encodeLatexTag, normalizeHexColor, parseLatexTag } from '../../math/latexTag'
import { itemsHtml } from '../../engine/paint'
import {
  DocxEditor,
  ImageInsertTrigger,
  slotCommand,
  useDocumentOutline,
  useDocumentSearch,
  useDocxEditor,
  useEditorCommand,
  useEditorEvent,
  useEditorState,
  useEditorValueCommand,
  useFontFamily,
  useHeaderFooterState,
  useHyperlinkPopup,
  useParagraphStyle,
  useParaIndents,
  useThemeColors,
  useVisiblePage,
  useWordSelector,
  useZoom,
} from '../../engine/word/react'
import { usePinchZoom } from '../../lib/pinch'
import { editPicture } from '../../lib/editPicture'
import { isMac, openExternal, showMessage } from '../../lib/platform'
import { keyLabel } from '../../lib/keys'
import { withKeys } from '../../state/shortcuts'
import { registerEditor, useWorkspace } from '../../state/workspace'
import { documentFailed, documentReady } from '../../lib/analytics/documents'
import { useShared } from '../../collab/useShared'
import { noteLeft, useCollab } from '../../collab/state'
import { followSharedEdits } from '../../lib/partHistory'
import { CommentPeek, CommentsSection, CommentStore, useComments } from './Comments'
import { askName, personName, useName } from '../../state/name'
import { CONTROLS } from './controlKinds'
import { changeLayout, useCommands, withCommands } from './useCommands'
import { IndentFields, LetterSpacing } from './fields'
import { ListMenu } from './ListMenu'
import { BreakMenu, HeaderFooterSection, PageSection } from './PageLayout'
import { ParagraphFormat } from './ParagraphFormat'
import type { ReferenceDialog } from './References'
import { NewShape, NewTextBox } from './NewShapes'
import { sortStyles, StyleMenu } from './StyleMenu'
import { Restriction } from './Restriction'
import { TableParts, TableStyles } from './TableStyles'
import { TrackedChanges, TrackSwitch, TRACKING_NEEDS_NAME } from './TrackedChanges'
import './docx.css'

// The link popover; the page view shows it beside the pages.
const POPUPS = { hyperlink: () => <LinkPopover /> }

export default function DocxTab({ tab, active }: EditorProps) {
  const markDirty = useWorkspace((s) => s.markDirty)
  const comments = useMemo(() => new CommentStore(), [tab.id])
  useEffect(() => () => comments.dispose(), [comments])
  const hostCache = useRef<{ engine: WordEngine; host: CommentEditor } | null>(null)
  const hostFor = useCallback((engine: WordEngine) => {
    if (hostCache.current?.engine !== engine) hostCache.current = { engine, host: commentEditor(engine) }
    return hostCache.current.host
  }, [])
  useEffect(
    () => () => {
      hostCache.current = null
    },
    [],
  )

  return (
    <DocxEditor.Root
      document={tab.bytes}
      loadId={tab.loadId}
      popups={POPUPS}
      onReady={(editor) => {
        if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) Object.assign(window, { __docxEditor: editor })
        comments.load(hostFor(editor), tab.bytes)
        editor.doc.recoveryStart()
        replayLog(editor, tab)
        useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
        if (personName()) editor.setAuthor(personName())
        documentReady(tab.id)
      }}
      onError={() => documentFailed(tab.id, 'parse')}
      onChange={(change) => {
        if (change.source === 'load') return
        markDirty(tab.id, change.revision !== 0)
      }}
    >
      <DocxWorkbench tab={tab} active={active} comments={comments} hostFor={hostFor} />
    </DocxEditor.Root>
  )
}

/** What a restricted document still lets people do. */
const RESTRICTED: Record<RestrictionKind, string> = {
  readOnly: 'This document is only for reading.',
  comments: 'This document only takes comments.',
  trackedChanges: 'This document only takes tracked changes.',
  forms: 'Only the form in this document can be filled in.',
}

/** What to do instead of typing in what's picked. */
const PICKED: Partial<Record<ControlKind, string>> = { checkBox: 'Click the box to check it.', dropDown: 'Pick one of its choices instead.', picture: 'Choose another picture in the inspector.' }

/** Whether they'd rather not give a name for tracked changes: then opening another tracked document doesn't ask again until Writan restarts. */
let declinedName = false
/** What tracked changes are signed when they'd rather not. */
const UNSIGNED = 'Author'

/** Signs tracked changes with the person's name, following it as it changes, and asks for it once if there's none: when they make their first tracked change, not when they open a document that tracks them. */
function useTrackedName(editor: WordEngine | null, active: boolean) {
  const name = useName((s) => s.name)
  const unsigned = useWordSelector((e) => e.state.unsigned, false)
  // What onReady signed with; setting it again would lay a large document out in full early.
  const signed = useRef<{ editor: WordEngine; name: string }>(null)
  useEffect(() => {
    if (!editor) return
    if (signed.current?.editor === editor && signed.current.name !== name) editor.setAuthor(name)
    signed.current = { editor, name }
  }, [editor, name])
  useEffect(() => {
    if (!editor || !active || !unsigned || name) return
    if (declinedName) return editor.setAuthor(UNSIGNED)
    void askName(TRACKING_NEEDS_NAME).then((given) => {
      if (given) return
      declinedName = true
      editor.setAuthor(UNSIGNED)
    })
  }, [editor, active, unsigned, name])
}

function DocxWorkbench({
  tab,
  active,
  comments,
  hostFor,
}: EditorProps & { comments: CommentStore; hostFor: (engine: WordEngine) => CommentEditor }) {
  const editor = useDocxEditor()
  useShared(tab.id, editor)
  useTrackedName(editor, active)
  // While shared, each change someone else makes is noted as theirs, for who changed a paragraph.
  const shared = useCollab((s) => !!s[tab.id])
  useEffect(() => {
    if (!shared || !editor) return
    let stop: (() => void) | null = null
    let live = true
    void import('../../collab/session').then((session) => {
      if (!live) return
      stop = followSharedEdits(tab.id, editor.doc, {
        onOthersChange: session.onOthersChange,
        onApplied: session.onApplied,
        peer: (id, client) => {
          const p = useCollab.getState()[id]?.peers.find((x) => x.client === client)
          const name = p?.name ?? session.nameOf(id, client)
          return name ? { name, ...(p?.agent ? { agent: p.agent } : {}) } : null
        },
      })
    })
    return () => {
      live = false
      stop?.()
    }
  }, [shared, editor, tab.id])
  // An edit the document doesn't allow says so.
  const refused = useWordSelector((e) => e.state.refused, 0)
  const refusals = useRef(refused)
  useEffect(() => {
    if (refused > refusals.current) noteLeft(tab.id, 'That can’t be changed', (editor?.state.control && !editor.state.control.locked && PICKED[editor.state.control.kind]) || (editor?.state.restriction && RESTRICTED[editor.state.restriction.kind]) || 'It’s locked in this document.')
    refusals.current = refused
  }, [refused, tab.id, editor])
  const totalPages = useEditorState((s) => s.page?.total ?? 0)
  const zoom = useZoom()
  const search = useDocumentSearch()
  const [findOpen, setFindOpen] = useState<false | 'find' | 'replace'>(false)
  const [mathModal, setMathModal] = useState<{ mode: 'insert' | 'edit'; initialSpec: LatexMathSpec } | null>(null)
  const editorRef = useRef<WordEngine | null>(null)
  editorRef.current = editor
  // Its document is freed as this editor goes (another version was loaded, say), and what still has its handle mustn't use it.
  useEffect(() => () => void (editorRef.current = null), [])
  const host = useMemo(() => (editor ? hostFor(editor) : null), [editor, hostFor])
  const hostRef = useRef<CommentEditor | null>(host)
  hostRef.current = host
  useLayoutEffect(() => {
    if (!editor) return
    comments.recorder = (payload) => editor.run({ cmd: 'recordExternal', payload })
    editor.externalSteps = (payloads, direction) => comments.applyExternal(payloads, direction, hostRef.current)
    return () => {
      if (editor.externalSteps) delete editor.externalSteps
      if (comments.recorder) delete comments.recorder
    }
  }, [editor, comments])
  useEffect(() => {
    if (!editor) return
    let revision = editor.editRevision
    let last = editor.state.dirty
    return editor.subscribe(() => {
      const next = editor.state.dirty
      if (editor.editRevision === revision && next === last) return
      revision = editor.editRevision
      last = next
      useWorkspace.getState().markDirty(tab.id, next)
    })
  }, [editor, tab.id])
  const zoomRef = useRef(zoom)
  zoomRef.current = zoom
  const stageRef = useRef<HTMLDivElement>(null)
  const { openAtCaret } = useHyperlinkPopup()
  const openLinkRef = useRef(openAtCaret)
  openLinkRef.current = openAtCaret
  const rightOpen = useWorkspace((s) => (s.split?.includes(tab.id) ? !!s.splitPanels[tab.id]?.right : s.rightOpen.docx))
  const rightOpenRef = useRef(rightOpen)
  rightOpenRef.current = rightOpen
  const [choices, setChoices] = useState<{ x: number; y: number } | null>(null)
  useEffect(() => {
    if (!editor) return
    editor.openControl = (at) => {
      if (editor.state.control?.kind !== 'date') return void withCommands(editor, 'Writan couldn’t open the choices', () => setChoices(at))
      // A day is picked in the inspector.
      if (!rightOpenRef.current) useWorkspace.getState().toggleRight('docx', tab.id)
      void openDay()
    }
    return () => void (editor.openControl = null)
  }, [editor, tab.id])
  const markDirty = useWorkspace((s) => s.markDirty)
  const [excelModalOpen, setExcelModalOpen] = useState(false)
  const excelTarget = useMemo<LinkedDocumentTarget | null>(
    () =>
      editor
        ? {
            insertLinkedTable: (tag, rows) => editor.insertLinkedTable(tag, rows),
            updateLinkedTable: (tag, rows) => editor.updateLinkedTable(tag, rows),
            insertLinkedImage: (tag, bytes, contentType, width, height, name) => editor.insertLinkedImage(tag, bytes, contentType, width, height, name),
            updateLinkedImage: async (tag, bytes, contentType) => {
              if (editor.updateLinkedImage(tag, bytes, contentType)) return true
              // With text around it, that takes code that comes with the first use.
              await editor.loadCommands()
              return !editor.disposed && editor.updateLinkedImage(tag, bytes, contentType)
            },
            clearLinkTag: (tag) => editor.clearLinkTag(tag),
            linkedTags: () => editor.linkedTags(),
            subscribe: editor.subscribe,
          }
        : null,
    [editor],
  )
  const linksChangedRef = useRef(false)
  const commentsVerAtReset = useRef(comments.getEditVersion())
  const excelLinks = useExcelLinks(
    excelTarget,
    tab.bytes,
    () => {
      linksChangedRef.current = true
      markDirty(tab.id, true)
    },
    tab.loadId,
  )
  const excelLinksRef = useRef(excelLinks)
  excelLinksRef.current = excelLinks
  useEffect(() => {
    if (!(import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS)) return
    Object.assign(window, { __docxLinks: excelLinks })
    return () => {
      const w = window as unknown as Record<string, unknown>
      if (w.__docxLinks === excelLinks) delete w.__docxLinks
    }
  }, [excelLinks])
  useEffect(() => {
    if (!(import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) || !editor) return
    return () => {
      const w = window as unknown as Record<string, unknown>
      if (w.__docxEditor === editor) delete w.__docxEditor
    }
  }, [editor])
  const openExcelSource = (link: ExcelLink) => {
    const open = findOpenWorkbook(link)
    if (open) useWorkspace.getState().activate(open.tabId)
    else if (link.workbookPath) void useWorkspace.getState().openPaths([link.workbookPath])
  }
  usePinchZoom(stageRef, {
    getZoom: () => zoomRef.current.zoom,
    setZoom: (z) => zoomRef.current.setZoom(z),
    target: () => stageRef.current?.querySelector<HTMLElement>('.docx-content-mount') ?? null,
    min: 0.25,
    max: 4,
  })

  // Starts keeping edits for crash recovery, on top of a saved copy.
  const startRecovery = useCallback(() => {
    commentsVerAtReset.current = comments.getEditVersion()
    editorRef.current?.doc.recoveryStart()
  }, [comments])

  useEffect(
    () =>
      registerEditor(tab.id, {
        prepareSave: finishAltText,
        commitPending: async () => finishAltText(),
        getRevision: () => `${editorRef.current?.editRevision}:${comments.getEditVersion()}`,
        wordPdfSnapshot: () => editorRef.current?.withFonts(() => wordPdfSnapshot(editorRef.current)),
        getBytes: async () => {
          const ed = editorRef.current
          const h = hostRef.current
          if (!ed || !h) throw new Error('The document is still loading.')
          const withComments = await comments.write(h, ed.save())
          return excelLinksRef.current.writeToBytes(withComments)
        },
        markSaved: () => {
          editorRef.current?.run({ cmd: 'markSaved' })
          linksChangedRef.current = false
          startRecovery()
        },
        takeRecoveryDelta: () => {
          const ed = editorRef.current
          if (!ed || linksChangedRef.current || comments.getEditVersion() !== commentsVerAtReset.current) return null
          const delta = ed.doc.recoveryTake()
          return delta === undefined ? null : delta
        },
        resetRecoveryJournal: () => {
          linksChangedRef.current = false
          startRecovery()
        },
        preview: async () => {
          const ed = editorRef.current
          return ed ? (await import('../../lib/previews/draw')).wordPreview(ed) : null
        },
        find: () => setFindOpen('find'),
        replace: () => setFindOpen('replace'),
        zoom: (dir) => {
          const z = zoomRef.current
          if (dir === 'in') z.zoomIn()
          else if (dir === 'out') z.zoomOut()
          else z.auto()
        },
        print: () => printPages(editorRef.current),
        actions: {
          ...painterActions(() => editorRef.current),
          'text.bold': () => runSlot(editorRef.current, 'text.bold'),
          'text.italic': () => runSlot(editorRef.current, 'text.italic'),
          'text.underline': () => runSlot(editorRef.current, 'text.underline'),
          'docx.link': () => {
            if (!editorRef.current?.state.hasSelection) return false
            openLinkRef.current()
          },
          'docx.comment': () => {
            const h = hostRef.current
            if (!h || !comments.begin(h)) return false
            // The comment is written in the inspector.
            if (!rightOpenRef.current) useWorkspace.getState().toggleRight('docx', tab.id)
          },
          'docx.header': () => openHeaderFooter(editorRef.current, 'header'),
          'docx.footer': () => openHeaderFooter(editorRef.current, 'footer'),
          'docx.footnote': () => insertNote(editorRef.current, 'footnote'),
          'docx.endnote': () => insertNote(editorRef.current, 'endnote'),
          'docx.section-break': () => changeLayout(editorRef.current, { change: 'break', start: 'nextPage' }),
          'docx.column-break': () => void editorRef.current?.runAndReveal({ cmd: 'columnBreak' }),
          'docx.watermark': () => openWatermarkRef.current(),
          'docx.contents': () => insertContents(editorRef.current),
          'docx.update-fields': () => updateFields(editorRef.current),
          'docx.caption': () => openReferenceRef.current('caption'),
          'docx.cross-reference': () => openReferenceRef.current('reference'),
          'docx.bookmark': () => openReferenceRef.current('bookmark'),
          'docx.figures': () => openReferenceRef.current('figures'),
          'docx.citation': () => openReferenceRef.current('citation'),
          'docx.bibliography': () => openReferenceRef.current('bibliography'),
          'docx.math': () => openMathModalRef.current(),
          'docx.track-changes': () => {
            const ed = editorRef.current
            if (!ed) return false
            ed.setTracking(!ed.state.tracking, personName())
          },
          'docx.markup': () => {
            const ed = editorRef.current
            if (!ed) return false
            ed.showMarkup(!ed.state.markup)
          },
        },
      }),
    [tab.id, comments, startRecovery],
  )

  // Comments follow their text as the document changes.
  const relocateTimer = useRef(0)
  useEditorEvent('change', () => {
    window.clearTimeout(relocateTimer.current)
    // One someone made or changed shows at once.
    if (hostRef.current && comments.changed(hostRef.current)) comments.relocate(hostRef.current)
    if (!comments.hasWork()) return
    relocateTimer.current = window.setTimeout(() => hostRef.current && comments.relocate(hostRef.current), 300)
  })
  useEffect(() => () => window.clearTimeout(relocateTimer.current), [])

  useEffect(() => {
    if (!active || !editor) return
    const focus = () => editorRef.current?.focus()
    if (canAutoFocusEditor()) focus()
    return registerActiveEditorFocus(focus)
  }, [active, editor])

  useLinks(stageRef)

  // Cropping the selected picture, on the page.
  const [crop, setCrop] = useState<PictureCrop | null>(null)
  const openMathModal = (forceEdit = false) => {
    const ed = editorRef.current
    if (!ed) return
    const existing = parseLatexTag(ed.state.mathTag)
    if (existing) {
      setMathModal({ mode: 'edit', initialSpec: existing })
      return
    }
    if (forceEdit) return
    let initialLatex = ''
    if (ed.state.hasSelection) {
      try {
        const res = ed.run<{ text?: string }>({ cmd: 'copy' })
        const selected = (res?.text ?? '').trim()
        if (selected && !selected.includes('\n') && selected.length <= 500) {
          initialLatex = selected
        }
      } catch {
        // Ignore selection read errors.
      }
    }
    const fontSizePt = ed.state.size ? Math.round((ed.state.size / 2) * 10) / 10 : 12
    const color = normalizeHexColor(plainColor(ed.state.color ?? ''), '#000000')
    setMathModal({ mode: 'insert', initialSpec: { latex: initialLatex, display: false, fontSizePt, color } })
  }
  const [watermark, setWatermark] = useState(false)
  const openWatermark = () => void withCommands(editorRef.current, 'Writan couldn’t open the watermark', () => setWatermark(true))
  const openWatermarkRef = useRef(openWatermark)
  openWatermarkRef.current = openWatermark
  const [reference, setReference] = useState<ReferenceDialog | null>(null)
  const openReference = (kind: ReferenceDialog) => void withCommands(editorRef.current, 'Writan couldn’t open that', () => setReference(kind))
  const openReferenceRef = useRef(openReference)
  openReferenceRef.current = openReference
  const openMathModalRef = useRef(openMathModal)
  openMathModalRef.current = openMathModal
  const startCrop = () => {
    const next = pictureCrop(editorRef.current)
    if (next) setCrop(next)
  }
  // The selected picture, in the Images editor; saving there puts it back here as one change.
  const editImage = () => {
    const media = editorRef.current?.state.image?.media
    const bytes = media && editorRef.current?.doc.media(media)
    if (!media || !bytes) return
    // Putting it back beside the text takes code that comes with the first use.
    void withCommands(editorRef.current, 'Writan couldn’t open the picture', () => {
      void editPicture(tab.id, { key: media, bytes, name: media }, (key, edited, type, reshape) => editorRef.current?.replaceMedia(key, edited, type, reshape) ?? null)
    })
  }
  const endCrop = (frame?: Rect, image?: Rect) => {
    const ed = editorRef.current
    setCrop(null)
    if (crop && ed && frame && image) applyCrop(ed, crop, frame, image)
    ed?.focus()
  }

  // Resting the pointer on commented text shows the comment.
  const [peek, setPeek] = useState<{ id: string; at: { left: number; top: number; bottom: number } } | null>(null)
  const peekTimer = useRef(0)
  const hoverFrame = useRef(0)
  const hoverPos = useRef<{ x: number; y: number } | null>(null)
  const hover = (e: React.MouseEvent) => {
    const h = hostRef.current
    if (!h || !comments.threads.length || e.buttons) {
      window.clearTimeout(peekTimer.current)
      cancelAnimationFrame(hoverFrame.current)
      hoverFrame.current = 0
      if (peek) setPeek(null)
      return
    }
    hoverPos.current = { x: e.clientX, y: e.clientY }
    if (hoverFrame.current) return
    hoverFrame.current = requestAnimationFrame(() => {
      hoverFrame.current = 0
      const pos = hoverPos.current
      const curHost = hostRef.current
      window.clearTimeout(peekTimer.current)
      if (!pos || !curHost || !comments.threads.length) return setPeek(null)
      const hit = comments.hitAt(curHost, pos.x, pos.y)
      if (!hit) return setPeek(null)
      if (peek?.id === hit.id) return
      const at = { left: hit.rect.left, top: hit.rect.top, bottom: hit.rect.top + hit.rect.height }
      peekTimer.current = window.setTimeout(() => setPeek({ id: hit.id, at }), peek ? 0 : 350)
    })
  }
  useEffect(
    () => () => {
      window.clearTimeout(peekTimer.current)
      cancelAnimationFrame(hoverFrame.current)
    },
    [],
  )

  const words = useWordCount(editor)
  const footer = [totalPages > 0 && (totalPages === 1 ? '1 page' : `${totalPages} pages`), words != null && (words === 1 ? '1 word' : `${words.toLocaleString()} words`)].filter((f): f is string => !!f)

  return (
    <Workbench
      tab={tab}
      left={<Outline />}
      leftFooter={footer.length ? footer.map((f) => <span key={f}>{f}</span>) : undefined}
      right={
        <Inspector
          tab={tab}
          comments={comments}
          host={host}
          onHeaderFooter={(position) => openHeaderFooter(editorRef.current, position)}
          onCrop={startCrop}
          onEditImage={editImage}
          excelLinks={excelLinks}
          onOpenExcelModal={() => setExcelModalOpen(true)}
          onOpenExcelSource={openExcelSource}
          onOpenMathModal={() => openMathModal(false)}
          onWatermark={openWatermark}
          onReference={openReference}
          onEditMathModal={() => openMathModal(true)}
        />
      }
    >
      <div
        className={`docx-stage ${crop ? 'cropping' : ''}`}
        ref={stageRef}
        onMouseMove={hover}
        onMouseLeave={() => {
          window.clearTimeout(peekTimer.current)
          setPeek(null)
        }}
        onDoubleClick={() => {
          const state = editorRef.current?.state
          if (state?.mathTag) openMathModal(true)
          else if (state?.image && !state.linkTag) editImage()
        }}
        onClick={(e) => {
          // Clicking commented text shows its thread.
          const h = hostRef.current
          if (!h || !comments.threads.length) return
          const id = comments.threadAt(h, e.clientX, e.clientY)
          if (id !== comments.active) comments.focus(h, id)
        }}
      >
        <DocxEditor.Viewport className="docx-viewport">
          <DocxEditor.Content />
        </DocxEditor.Viewport>
      </div>
      {peek && <CommentPeek store={comments} id={peek.id} at={peek.at} />}
      {crop && <CropOverlay src={crop.src} frame={crop.frame} image={crop.image} onDone={endCrop} onCancel={() => endCrop()} />}
      {excelModalOpen && (
        <Suspense fallback={null}>
          <LinkExcelModal open={excelModalOpen} onClose={() => setExcelModalOpen(false)} controller={excelLinks} targetLabel="Word" />
        </Suspense>
      )}
      {choices && editor && (
        <Suspense fallback={null}>
          <ControlChoices editor={editor} anchor={choices} onClose={() => setChoices(null)} />
        </Suspense>
      )}
      {watermark && editor && (
        <Suspense fallback={null}>
          <WatermarkDialog
            editor={editor}
            onClose={() => {
              setWatermark(false)
              editor.focus()
            }}
          />
        </Suspense>
      )}
      {reference && editor && (
        <Suspense fallback={null}>
          <ReferenceDialogs
            kind={reference}
            editor={editor}
            onClose={() => {
              setReference(null)
              editor.focus()
            }}
          />
        </Suspense>
      )}
      {mathModal && (
        <Suspense fallback={null}>
          <LatexMathModal
            open
            mode={mathModal.mode}
            targetLabel="Word"
            initialSpec={mathModal.initialSpec}
            onClose={() => {
              setMathModal(null)
              editorRef.current?.focus()
            }}
            onCommit={({ spec, omml, fingerprint, width, height }) => {
              const ed = editorRef.current
              if (!ed) return
              const tag = encodeLatexTag(spec, { width, height, fingerprint })
              if (mathModal.mode === 'edit') {
                ed.updateSelectedMath(tag, omml)
              } else {
                ed.insertMath(tag, omml)
              }
              ed.focus()
            }}
          />
        </Suspense>
      )}
      <FindBar
        open={!!findOpen}
        replacing={findOpen === 'replace'}
        onClose={() => {
          setFindOpen(false)
          search.clear()
          editorRef.current?.focus()
        }}
        onQuery={(q) => search.setQuery(q)}
        onNext={() => search.next()}
        onPrev={() => search.previous()}
        count={search.query ? search.matches.length : null}
        current={search.activeIndex >= 0 ? search.activeIndex : 0}
        onReplace={(text) => search.replaceCurrent(text)}
        onReplaceAll={(text) => search.replaceAll(text)}
      />
      <CanvasBar>
        <UndoRedo />
        <span className="sep" />
        <PageReadout total={totalPages} />
        <PageColorsButton />
        <ZoomControls zoom={zoom.zoom} canZoomOut={zoom.canZoomOut} canZoomIn={zoom.canZoomIn} onZoomOut={zoom.zoomOut} onZoomIn={zoom.zoomIn} onReset={zoom.auto} />
      </CanvasBar>
    </Workbench>
  )
}

function PageReadout({ total }: { total: number }) {
  const current = useVisiblePage()
  if (total <= 0) return null
  return (
    <>
      <span className="readout">
        {Math.min(current, total)} / {total}
      </span>
      <span className="sep" />
    </>
  )
}

function UndoRedo() {
  const undo = useEditorCommand('history.undo')
  const redo = useEditorCommand('history.redo')
  return <UndoRedoButtons canUndo={undo.isEnabled} canRedo={redo.isEnabled} onUndo={() => undo.execute()} onRedo={() => redo.execute()} />
}

/** Run a toggle command such as bold, for a keyboard shortcut. Answers false when it can't run. */
function runSlot(editor: WordEngine | null, slot: Parameters<typeof slotCommand>[1]) {
  const command = slotCommand(editor, slot)
  if (!editor || !command.isEnabled) return false
  command.execute()
}

/** Opens the calendar of the date control the caret is in, once its field is in the inspector. */
async function openDay() {
  for (let i = 0; i < 40; i++) {
    const field = document.querySelector<HTMLInputElement>('[data-control-day]')
    if (field) {
      field.focus()
      try {
        field.showPicker()
      } catch {
        // Too long after the click, or not here: the day can be typed.
      }
      return
    }
    await new Promise((done) => setTimeout(done, 50))
  }
}

/** Whether text is selected, kept current as the selection moves. */
function useHasSelectedText() {
  return useWordSelector((e) => e.state.hasSelection, false)
}

/** Edit the header or footer on the page in view, creating it if the page has none. */
function openHeaderFooter(editor: WordEngine | null, position: 'header' | 'footer') {
  if (!editor) return false
  const page = Math.max(0, editor.state.page.current - 1)
  const ok = editor.run<boolean>({ cmd: 'editHeaderFooter', page, which: position })
  editor.focus()
  return ok
}

/** Put a footnote or endnote in at the caret, ready to type its text. Only the document's body has notes. */
function insertNote(editor: WordEngine | null, kind: 'footnote' | 'endnote') {
  if (!editor) return false
  const ok = editor.runAndReveal<boolean>({ cmd: 'insertNote', kind })
  editor.focus()
  return ok
}

/** Put a table of contents in at the caret. Only the document's body has them. */
function insertContents(editor: WordEngine | null) {
  if (!editor || editor.state.headerFooter || editor.state.note !== null || editor.state.textBox) return false
  void withCommands(editor, 'Writan couldn’t add the table of contents', (editor) => {
    editor.runAndReveal({ cmd: 'insertContents' })
    editor.focus()
  })
}

/** Bring caption numbers, tables of contents and cross-references up to date, and say how that went. */
function updateFields(editor: WordEngine | null) {
  if (!editor) return false
  void withCommands(editor, 'Writan couldn’t update the fields', (editor) => fieldsUpdated(editor, editor.runAndReveal({ cmd: 'updateFields' })))
}

function fieldsUpdated(editor: WordEngine, { found, updated, missing, skipped, captions, tables, indexes, citations, bibliographies, tablesSkipped }: Record<'found' | 'updated' | 'missing' | 'skipped' | 'captions' | 'tables' | 'indexes' | 'citations' | 'bibliographies' | 'tablesSkipped', number>) {
  const count = (n: number, one: string, many: string) => (n === 1 ? `1 ${one}` : `${n} ${many}`)
  const some = (n: number) => count(n, 'cross-reference', 'cross-references')
  const did = [
    tables ? count(tables, 'table of contents or figures', 'tables of contents or figures') : '',
    indexes ? count(indexes, 'index', 'indexes') : '',
    citations ? count(citations, 'citation', 'citations') : '',
    bibliographies ? count(bibliographies, 'bibliography', 'bibliographies') : '',
    captions ? count(captions, 'caption number', 'caption numbers') : '',
    updated ? some(updated) : '',
  ].filter(Boolean)
  const nothing = !found && !tablesSkipped ? 'This document has no fields to update.' : !missing && !skipped && !tablesSkipped ? 'Every field is up to date.' : ''
  const said = [
    did.length ? `Updated ${new Intl.ListFormat('en', { type: 'conjunction' }).format(did)}.` : nothing,
    tablesSkipped ? `${count(tablesSkipped, 'table or index uses', 'tables or indexes use')} options Writan can’t follow, and ${tablesSkipped === 1 ? 'was' : 'were'} left as ${tablesSkipped === 1 ? 'it is' : 'they are'}. Update ${tablesSkipped === 1 ? 'it' : 'them'} in Word.` : '',
    missing ? `${some(missing)} ${missing === 1 ? 'points' : 'point'} to something that isn’t in the document any more, and ${missing === 1 ? 'keeps its' : 'keep their'} old text. ${missing === 1 ? 'It’s' : 'The first is'} selected.` : '',
    skipped ? `${some(skipped)} couldn’t be updated here. Update ${skipped === 1 ? 'it' : 'them'} in Word.` : '',
  ]
  void showMessage(said.filter(Boolean).join(' '), 'Update fields').then(() => editor.focus())
}

/** Words in the document body, recounted shortly after each edit. */
function useWordCount(editor: WordEngine | null) {
  const [words, setWords] = useState<number | null>(null)
  const timer = useRef(0)
  const recount = () => {
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => {
      if (editor) setWords(editor.doc.wordCount())
    }, 400)
  }
  useEditorEvent('change', recount)
  useEffect(() => {
    recount()
    return () => window.clearTimeout(timer.current)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editor])
  return words
}

function Outline() {
  const outline = useDocumentOutline()
  return (
    <Section title="Outline">
      {outline.isEmpty ? (
        <p className="ed-empty">No headings</p>
      ) : (
        <nav className="list ed-list" aria-label="Outline">
          {outline.items.map(({ heading, depth }) => (
            <button
              key={heading.blockId}
              type="button"
              className={`list-item outline-item ${outline.selectedBlockId === heading.blockId ? 'active' : ''}`}
              style={{ paddingLeft: 8 + depth * 14 }}
              onClick={() => outline.goTo(heading.blockId)}
            >
              <span className="label">{heading.text || 'Untitled heading'}</span>
            </button>
          ))}
        </nav>
      )}
    </Section>
  )
}

/** A toggle bound to one of the editor's command slots. */
function CommandButton({ slot, label, children }: { slot: Parameters<typeof useEditorCommand>[0]; label: string; children: ReactNode }) {
  const cmd = useEditorCommand(slot)
  return (
    <IconButton
      label={label}
      active={cmd.isActive}
      disabled={!cmd.isEnabled}
      onMouseDown={(e) => e.preventDefault() /* keep the caret in the document */}
      onClick={() => cmd.execute()}
    >
      {children}
    </IconButton>
  )
}

/** A `CommandButton` with its name. */
function CommandAct({ slot, ...act }: { slot: Parameters<typeof useEditorCommand>[0]; label: string; title?: string; icon: ReactNode }) {
  const cmd = useEditorCommand(slot)
  return <Act {...act} active={cmd.isActive} disabled={!cmd.isEnabled} onMouseDown={(e) => e.preventDefault()} onClick={() => cmd.execute()} />
}

const HIGHLIGHTS: { value: string; name: string; color: string }[] = [
  { value: 'yellow', name: 'Yellow', color: '#ffff00' },
  { value: 'green', name: 'Green', color: '#00ff00' },
  { value: 'cyan', name: 'Turquoise', color: '#00ffff' },
  { value: 'magenta', name: 'Pink', color: '#ff00ff' },
  { value: 'red', name: 'Red', color: '#ff4d4d' },
]

function ReferenceActions({ canInsert, onReference }: { canInsert: boolean; onReference: (kind: ReferenceDialog) => void }) {
  const editor = useDocxEditor()
  const inBox = useWordSelector((e) => e.state.textBox, false)
  const action = (Icon: LucideIcon, label: string, shortcut: string, hint: string, onClick: () => void, disabled = !canInsert) => (
    <Act icon={<Icon size={15} />} label={label} title={withKeys(hint, shortcut)} disabled={disabled} onMouseDown={(e) => e.preventDefault()} onClick={onClick} />
  )
  return (
    <ActGrid lead>
      {action(Asterisk, 'Footnote', 'docx.footnote', 'Insert a footnote (Esc to return)', () => insertNote(editor, 'footnote'))}
      {action(TableOfContents, 'Contents', 'docx.contents', 'Create a table of contents from headings', () => insertContents(editor))}
      {action(Captions, 'Caption', 'docx.caption', 'Caption the selected picture, table or equation', () => onReference('caption'), !canInsert && !inBox)}
      {action(Quote, 'Citation', 'docx.citation', 'Cite a source', () => onReference('citation'), !editor)}
      {action(ListEnd, 'Endnote', 'docx.endnote', 'Insert an endnote (Esc to return)', () => insertNote(editor, 'endnote'))}
      {action(Images, 'Table of figures', 'docx.figures', 'List captions by label', () => onReference('figures'))}
      {action(Milestone, 'Cross-reference', 'docx.cross-reference', 'Insert a cross-reference', () => onReference('reference'), !editor)}
      {action(LibraryBig, 'Bibliography', 'docx.bibliography', 'List cited sources', () => onReference('bibliography'))}
      {action(Bookmark, 'Bookmark', 'docx.bookmark', 'Bookmark the selection', () => onReference('bookmark'), !canInsert && !inBox)}
      {action(RefreshCw, 'Update fields', 'docx.update-fields', 'Refresh numbers, references and tables of contents', () => updateFields(editor), !editor)}
    </ActGrid>
  )
}

function Inspector({
  tab,
  comments,
  host,
  onHeaderFooter,
  onCrop,
  onEditImage,
  excelLinks,
  onOpenExcelModal,
  onOpenExcelSource,
  onOpenMathModal,
  onWatermark,
  onReference,
  onEditMathModal,
}: {
  tab: EditorProps['tab']
  comments: CommentStore
  host: CommentEditor | null
  onHeaderFooter: (position: 'header' | 'footer') => void
  onCrop: () => void
  onEditImage: () => void
  excelLinks: ExcelLinksController
  onOpenExcelModal: () => void
  onOpenExcelSource: (link: ExcelLink) => void
  onOpenMathModal: () => void
  onWatermark: () => void
  onReference: (kind: ReferenceDialog) => void
  onEditMathModal: () => void
}) {
  const style = useParagraphStyle()
  const family = useFontFamily()
  const size = useEditorValueCommand('font.size')
  const color = useEditorValueCommand('text.color')
  const theme = useThemeColors()
  const highlight = useEditorValueCommand('text.highlight')
  const spacing = useEditorValueCommand('list.lineSpacing')
  const alignLeft = useEditorCommand('alignment.left')
  const alignCenter = useEditorCommand('alignment.center')
  const alignRight = useEditorCommand('alignment.right')
  const alignJustify = useEditorCommand('alignment.justify')
  const pageBreak = useEditorCommand('insert.pageBreak')
  const editor = useDocxEditor()
  const backToDocument = () => editor?.focus()
  const [tableOpen, setTableOpen] = useState(false)
  const hasSelection = useHasSelectedText()
  const headerFooter = useHeaderFooterState()
  const canComment = useWordSelector((e) => !['readOnly', 'forms'].includes(e.state.restriction?.kind ?? ''), true)
  const inControl = useWordSelector((e) => !!e.state.control, false)
  const drawn = useWordSelector((e) => !!(e.state.image || e.state.drawing || e.state.textBox), false)
  const mathTag = useEditorState((s) => s.mathTag)
  const indents = useParaIndents()
  const letters = useEditorValueCommand('text.spacing')
  const alt = useEditorState((s) => s.alt)
  const decorates = useEditorState((s) => s.decorates)
  const ofTable = useEditorState((s) => !s.image && !s.drawing)
  const pictured = useEditorState((s) => !!s.image)
  const altText = alt && <AltTextSection alt={alt} decorates={decorates} onChange={(alt) => editor?.run({ cmd: 'altText', alt })} />

  const alignment = alignCenter.isActive ? 'center' : alignRight.isActive ? 'right' : alignJustify.isActive ? 'justify' : alignLeft.isActive ? 'left' : null
  const alignCommands = { left: alignLeft, center: alignCenter, right: alignRight, justify: alignJustify }

  const styleOptions = useMemo(() => sortStyles(style.options).map((o) => ({ value: o.styleId, label: o.name })), [style.options])

  const inTable = useWordSelector((e) => !!e.state.table, false)
  const onObject = useWordSelector((e) => !!(e.state.image || e.state.drawing), false)
  const selected = onObject ? 'object' : headerFooter?.editing ? 'margin' : drawn ? 'box' : inTable ? 'table' : ''
  useComments(comments)
  const tracked = useWordSelector((e) => e.state.tracking || e.revisions().length > 0, false)
  const commented = !!comments.draft || comments.threads.length > 0 || tracked
  // One that floats isn't in a paragraph.
  const floats = useWordSelector((e) => e.state.drawing, false)
  const aside = [...(commented ? [] : ['comments']), ...(onObject ? ['text', 'text-more'] : []), ...(floats ? ['paragraph', 'spacing'] : [])]
  // Everything to insert, or only icons for the most used while something's selected, whose controls need the room.
  const all = !selected
  const inserts = (
    <InsertBlock icons={!all}>
      <ActGrid icons={!all} lead>
        <Act icon={<Table size={15} />} label="Table" active={tableOpen} onClick={() => setTableOpen(!tableOpen)} aria-expanded={tableOpen} />
        <ImageInsertTrigger className="act" title="Image">
          <ImageIcon size={15} />
          <span className="act-label">Image</span>
        </ImageInsertTrigger>
        <NewShape editor={editor} />
        <NewTextBox editor={editor} />
        <LinkButton />
        <Act icon={<MessageSquarePlus size={15} />} label="Comment" aria-label="Insert comment" title={hasSelection ? withKeys('Add comment', 'docx.comment') : 'Select some text to comment on'} disabled={!hasSelection || !canComment || !host} onMouseDown={(e) => e.preventDefault()} onClick={() => host && comments.begin(host)} />
        <Act
          icon={<Sigma size={15} />}
          label="Equation"
          title={withKeys('Insert LaTeX math', 'docx.math')}
          disabled={!editor}
          onMouseDown={(e) => e.preventDefault()}
          onClick={onOpenMathModal}
        />
        <Act icon={<SeparatorHorizontal size={15} />} label="Page break" disabled={!pageBreak.isEnabled} onMouseDown={(e) => e.preventDefault()} onClick={() => pageBreak.execute()} />
        {all && (
          <>
            <BreakMenu disabled={!pageBreak.isEnabled} />
            <NewControl />
            <Act
              icon={<FileSpreadsheet size={15} />}
              label="From Excel"
              title="Link a live range or chart from an open Excel workbook"
              disabled={!editor}
              onMouseDown={(e) => e.preventDefault()}
              onClick={onOpenExcelModal}
            />
          </>
        )}
      </ActGrid>
      {tableOpen && (
        <TableSizePicker
          onPick={(rows, cols) => {
            setTableOpen(false)
            editor?.run({ cmd: 'insertTable', rows, cols })
            editor?.focus()
          }}
        />
      )}
    </InsertBlock>
  )

  return (
    <TabbedBlocks
      kind="docx"
      asked={[comments.draft, headerFooter?.editing]}
      aside={aside}
      names={{ image: pictured ? 'Image' : 'Shape' }}
      blocks={{
        text: (
          <>
            {inControl && (
              <Suspense fallback={null}>
                <ControlSections />
              </Suspense>
            )}
            <Section title="Text">
              <div className="ed-style-row">
                <SelectField value={style.value} options={styleOptions} onChange={style.setValue} onPicked={backToDocument} disabled={!style.isEnabled} placeholder="Style" />
                <StyleMenu value={style.value} options={style.options} />
              </div>
              <div className="ed-font-row">
                <SelectField value={family.value} options={family.options.map((f) => ({ value: f, label: f }))} onChange={family.setValue} onPicked={backToDocument} disabled={!family.isEnabled} placeholder="Font" />
                <NumberField
                  label={<span className="sr-label">Font size</span>}
                  // The editor speaks half-points (Word's unit); show points.
                  value={size.value != null ? Number(size.value) / 2 : null}
                  precision={1}
                  step={1}
                  min={1}
                  max={400}
                  disabled={!size.isEnabled}
                  onCommit={(v) => size.execute(Math.round(v * 2))}
                  onEnter={backToDocument}
                />
              </div>
              <ToolRow>
                <Tools label="Style">
                  <CommandButton slot="text.bold" label={`Bold (${keyLabel('Mod+B')})`}>
                    <Bold size={15} />
                  </CommandButton>
                  <CommandButton slot="text.italic" label={`Italic (${keyLabel('Mod+I')})`}>
                    <Italic size={15} />
                  </CommandButton>
                  <CommandButton slot="text.underline" label={`Underline (${keyLabel('Mod+U')})`}>
                    <Underline size={15} />
                  </CommandButton>
                  <CommandButton slot="text.strike" label="Strikethrough">
                    <Strikethrough size={15} />
                  </CommandButton>
                </Tools>
                <Tools label="Position">
                  <CommandButton slot="script.super" label="Superscript">
                    <Superscript size={15} />
                  </CommandButton>
                  <CommandButton slot="script.sub" label="Subscript">
                    <Subscript size={15} />
                  </CommandButton>
                </Tools>
                <Tools label="Formatting">
                  <FormatPainter engine={editor} />
                  <CommandButton slot="format.clear" label="Clear formatting">
                    <RemoveFormatting size={15} />
                  </CommandButton>
                </Tools>
              </ToolRow>
              <ColorPicks
                picks={[
                  {
                    label: 'Color',
                    color: `#${normalizeHex(color.value) ?? '000000'}`,
                    disabled: !color.isEnabled,
                    colors: <ColorDots value={color.value} colors={TEXT_COLORS} theme={theme} onChange={(hex) => color.execute(hex)} disabled={!color.isEnabled} label="Text color" />,
                  },
                  {
                    label: 'Highlight',
                    color: HIGHLIGHTS.find((h) => h.value === highlight.value)?.color ?? null,
                    disabled: !highlight.isEnabled,
                    colors: (
                      <div className="color-dots" role="group" aria-label="Highlight">
                        {HIGHLIGHTS.map((h) => (
                          <button
                            key={h.value}
                            type="button"
                            aria-label={`${h.name} highlight`}
                            aria-pressed={highlight.value === h.value}
                            title={highlight.value === h.value ? `${h.name} highlight (click to remove)` : `${h.name} highlight`}
                            className={`color-dot ${highlight.value === h.value ? 'on' : ''}`}
                            style={{ background: h.color }}
                            disabled={!highlight.isEnabled}
                            onMouseDown={(e) => e.preventDefault()}
                            onClick={() => highlight.execute(highlight.value === h.value ? 'none' : h.value)}
                          />
                        ))}
                      </div>
                    ),
                  },
                ]}
              />
            </Section>
          </>
        ),
        'text-more': (
          <Section title="Caps and letter spacing">
            <ActGrid>
              <CommandAct slot="text.smallCaps" label="Small caps" icon={<CaseUpper size={15} />} />
            </ActGrid>
            <LetterSpacing value={letters.value} onCommit={letters.execute} onEnter={backToDocument} disabled={!letters.isEnabled} />
          </Section>
        ),
        paragraph: (
          <Section title="Paragraph">
            <ToolRow>
              <Tools label="Alignment">
                {(
                  [
                    ['left', 'Align left', <AlignLeft size={15} key="l" />],
                    ['center', 'Center', <AlignCenter size={15} key="c" />],
                    ['right', 'Align right', <AlignRight size={15} key="r" />],
                    ['justify', 'Justify', <AlignJustify size={15} key="j" />],
                  ] as const
                ).map(([value, label, icon]) => (
                  <IconButton
                    key={value}
                    label={label}
                    active={alignment === value}
                    disabled={!alignCommands[value].isEnabled}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => alignCommands[value].execute()}
                  >
                    {icon}
                  </IconButton>
                ))}
              </Tools>
              <Tools label="Indent">
                <CommandButton slot="list.outdent" label="Decrease indent">
                  <IndentDecrease size={15} />
                </CommandButton>
                <CommandButton slot="list.indent" label="Increase indent">
                  <IndentIncrease size={15} />
                </CommandButton>
              </Tools>
            </ToolRow>
            <ToolRow>
              <Tools label="Lists">
                <CommandButton slot="list.bullet" label="Bulleted list">
                  <List size={15} />
                </CommandButton>
                <CommandButton slot="list.numbered" label="Numbered list">
                  <ListOrdered size={15} />
                </CommandButton>
                <ListMenu />
              </Tools>
              <SelectField
                label={<ListChevronsUpDown size={15} aria-label="Line spacing" />}
                value={spacing.value != null ? String(spacing.value) : null}
                options={(spacing.options.length ? spacing.options : [1, 1.15, 1.5, 2]).map((v) => ({ value: String(v), label: String(v) }))}
                onChange={(v) => spacing.execute(Number(v))}
                onPicked={backToDocument}
                disabled={!spacing.isEnabled}
                // Nothing set on the paragraph itself: it spaces lines as its style says.
                placeholder="From style"
              />
            </ToolRow>
          </Section>
        ),
        spacing: (
          <Section title="Indents and spacing">
            <IndentFields value={editor ? indents.value : null} set={indents.set} onEnter={backToDocument} />
            <ParagraphFormat>
              <CommandButton slot="direction.ltr" label="Left-to-right paragraph">
                <PilcrowRight size={15} />
              </CommandButton>
              <CommandButton slot="direction.rtl" label="Right-to-left paragraph">
                <PilcrowLeft size={15} />
              </CommandButton>
            </ParagraphFormat>
          </Section>
        ),
        insert: inserts,
        references: (
          <Section title="References">
            <ReferenceActions canInsert={pageBreak.isEnabled} onReference={onReference} />
          </Section>
        ),
        'header-footer': headerFooter?.editing && <HeaderFooterSection position={headerFooter.editing} />,
        equation: mathTag && (
          <Suspense fallback={null}>
            <MathInspectorSection mathTag={mathTag} onEdit={onEditMathModal} />
          </Suspense>
        ),
        image: drawn && (
          <>
            <ImageSection onCrop={onCrop} onEdit={onEditImage} />
            <Suspense fallback={null}>
              <ShapeSections />
            </Suspense>
          </>
        ),
        effects: drawn && (
          <Suspense fallback={null}>
            <ShapeSections effects />
          </Suspense>
        ),
        table: inTable && <TableSection />,
        'table-more': inTable && (
          <TableOptions />
        ),
        'alt-text': pictured && altText,
        'alt-shape': !pictured && !ofTable && altText,
        'alt-table': ofTable && altText,
        comments: (
          <CommentsSection store={comments} editor={host} canAdd={hasSelection} canComment={canComment}>
            <TrackedChanges />
          </CommentsSection>
        ),
        'linked-excel': (excelLinks.links.length > 0 || !!editor?.state.linkTag) && (
          <Section title="Linked Excel" collapsible>
            <LinkedExcelSection
              controller={excelLinks}
              activeTag={editor?.state.linkTag}
              onOpenInsert={onOpenExcelModal}
              onOpenSource={onOpenExcelSource}
            />
          </Section>
        ),
        page: <PageSection onWatermark={onWatermark} onHeaderFooter={onHeaderFooter} />,
        restriction: editor && (
          <Section title="Review">
            <TrackSwitch editor={editor} />
            <Restriction />
          </Section>
        ),
        check: editor && <CheckSection doc={{ kind: 'docx', engine: editor }} />,
        file: (
          <Section title="File">
            <p className="ed-empty">{tab.path ? tab.path.replace(/^\/Users\/[^/]+/, '~') : 'Not saved yet'}</p>
          </Section>
        ),
      }}
    />
  )
}

/** The button for a new content control. */
function NewControl() {
  const editor = useDocxEditor()
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const ready = useCommands('Writan couldn’t add the form control')
  return (
    <>
      <Act
        icon={<TextCursorInput size={15} />}
        label="Form control"
        title="Something to fill in, at the caret or around the selected text"
        disabled={!editor}
        onMouseDown={(e) => e.preventDefault()}
        onClick={(e) => {
          const { left, bottom } = e.currentTarget.getBoundingClientRect()
          ready(() => setMenu({ x: left, y: bottom + 4 }))
        }}
      />
      {menu && editor && (
        <PopoverMenu
          anchor={menu}
          onClose={() => setMenu(null)}
          items={(Object.keys(CONTROLS) as (keyof typeof CONTROLS)[]).map((kind) => ({ label: CONTROLS[kind], onSelect: () => void import('./Controls').then((m) => m.insertControl(editor, kind)) }))}
        />
      )}
    </>
  )
}

/** Opens the link popover for the selection, like ⌘K. */
function LinkButton() {
  const editor = useDocxEditor()
  const { openAtCaret } = useHyperlinkPopup()
  // A link needs words to sit on; the engine would otherwise insert the address as new text.
  const hasSelection = useHasSelectedText()
  const enabled = hasSelection && !!editor
  return (
    <Act
      icon={<Link size={15} />}
      label="Link"
      disabled={!enabled}
      title={enabled ? withKeys('Link', 'docx.link') : 'Select some text to link'}
      onMouseDown={(e) => e.preventDefault()}
      onClick={openAtCaret}
    />
  )
}

/**
 * The link popover. Addresses typed without a scheme ("example.com") get https:// (or mailto:)
 * before they're applied; the engine makes the linked text blue and underlined, as Word's
 * Hyperlink style does.
 */
function LinkPopover() {
  const editor = useDocxEditor()
  const { state, commitEdit, close } = useHyperlinkPopup()
  // Closed from its own buttons or keys: put the caret back in the document.
  const refocus = useRef(false)
  const wrapRef = useRef<HTMLDivElement>(null)
  // Put it under the selected words, inside the view.
  const isOpen = state.mode !== 'closed'
  useLayoutEffect(() => {
    const wrap = wrapRef.current
    if (!wrap) return
    delete wrap.dataset.placed
    if (!isOpen) return
    const pop = wrap.querySelector<HTMLElement>('.docx-hyperlink-popup')
    const parent = pop?.offsetParent
    const view = pop?.closest('.docx-viewport') ?? pop?.closest('.docx-stage')
    const target = selectionRect(editor)
    if (!pop || !parent || !view || !target) return
    const box = parent.getBoundingClientRect()
    const area = view.getBoundingClientRect()
    const left = Math.max(area.left + 8, Math.min(target.left, area.right - pop.offsetWidth - 8))
    const below = target.bottom + 6
    const top = below + pop.offsetHeight > area.bottom - 8 && target.top - area.top > pop.offsetHeight + 14 ? target.top - 6 - pop.offsetHeight : below
    wrap.style.setProperty('--link-left', `${left - box.left + (parent as HTMLElement).scrollLeft}px`)
    wrap.style.setProperty('--link-top', `${top - box.top + (parent as HTMLElement).scrollTop}px`)
    wrap.dataset.placed = ''
  }, [isOpen, editor])
  useEffect(() => {
    if (state.mode !== 'closed' || !refocus.current) return
    refocus.current = false
    editor?.focus()
  }, [state.mode, editor])
  const apply = () => {
    let url = state.url.trim()
    if (url && !url.startsWith('#') && !/^[a-z][a-z0-9+.-]*:/i.test(url)) url = /^[^\s@/]+@[^\s@/]+\.[^\s@/]+$/.test(url) ? `mailto:${url}` : `https://${url}`
    refocus.current = commitEdit(url)
  }
  return (
    <div
      ref={wrapRef}
      className="docx-link-popover"
      onMouseDown={(e) => e.stopPropagation()}
      onClickCapture={(e) => {
        if ((e.target as HTMLElement).closest('button')) refocus.current = true
      }}
      onKeyDownCapture={(e) => {
        if (e.key === 'Escape') {
          e.preventDefault()
          e.stopPropagation()
          refocus.current = true
          close()
        }
      }}
    >
      <DocxEditor.HyperLink onApply={apply} onOpen={openExternal} />
    </div>
  )
}

/** Where the selection (or caret) is on screen. */
function selectionRect(editor: WordEngine | null) {
  if (!editor?.toClient) return null
  const o = editor.overlay
  const rects = o.rects
  if (!rects.length) {
    if (!o.caret) return null
    const [page, x, y, h] = o.caret
    const tl = editor.toClient(page, x, y)
    const br = editor.toClient(page, x, y + h)
    return { left: tl.x, top: tl.y, bottom: br.y }
  }
  // Under the last line, from where the selection starts on it.
  const last = rects[rects.length - 1]
  const first = rects[0]
  const start = editor.toClient(last[0], rects.filter((r) => r[0] === last[0] && Math.abs(r[2] - last[2]) < 2).reduce((a, r) => Math.min(a, r[1]), last[1]), last[2])
  const top = editor.toClient(first[0], first[1], first[2])
  const bottom = editor.toClient(last[0], last[1], last[2] + last[4])
  return { left: start.x, top: top.y, bottom: bottom.y }
}

const EMU_PER_INCH = 914400

/** Shown while an image is selected: its size, which dragging a corner of the image also sets, cropping, and editing it in the Images editor. */
function ImageSection({ onCrop, onEdit }: { onCrop: () => void; onEdit: () => void }) {
  const editor = useDocxEditor()
  const image = useEditorState((s) => s.image)
  if (!editor || !image) return null
  // One in turned text has no frame to crop.
  const turned = !editor.overlay.image && !editor.overlay.drawing
  // A linked Excel chart is drawn again from its workbook, so editing it would be lost.
  const linked = !!editor.state.linkTag
  const ratio = image.widthEmu ? image.heightEmu / image.widthEmu : 1
  const run = (command: Record<string, unknown> & { cmd: string }) => {
    editor.run(command)
    editor.focus()
  }
  // Stays in the field, so the image stays selected for another change.
  const resize = (widthEmu: number, heightEmu: number) => editor.run({ cmd: 'imageSize', widthEmu: Math.round(widthEmu), heightEmu: Math.round(heightEmu) })
  return (
    <Section title="Image">
      <div className="grid-2">
        <NumberField
          label="W"
          suffix="in"
          value={image.widthEmu / EMU_PER_INCH}
          precision={2}
          step={0.25}
          min={0.1}
          max={50}
          disabled={!image.canResize}
          onCommit={(w) => resize(w * EMU_PER_INCH, w * EMU_PER_INCH * ratio)}
        />
        <NumberField
          label="H"
          suffix="in"
          value={image.heightEmu / EMU_PER_INCH}
          precision={2}
          step={0.25}
          min={0.1}
          max={50}
          disabled={!image.canResize}
          onCommit={(h) => resize((h * EMU_PER_INCH) / ratio, h * EMU_PER_INCH)}
        />
        <Button
          disabled={!image.canCrop || !!image.rotationDegrees || turned}
          title={image.rotationDegrees || turned ? 'A rotated picture can’t be cropped here' : image.canCrop ? 'Crop' : 'A flipped picture can’t be cropped here'}
          onMouseDown={(e) => e.preventDefault()}
          onClick={onCrop}
        >
          <Crop size={14} /> Crop
        </Button>
        <Button disabled={!image.canResize} onMouseDown={(e) => e.preventDefault()} onClick={() => run({ cmd: 'resetImageSize' })}>
          Original size
        </Button>
      </div>
      <div className="grid-2">
        <Button disabled={linked} title={linked ? 'A linked Excel chart is updated from its workbook' : 'Edit in the Images editor'} onMouseDown={(e) => e.preventDefault()} onClick={onEdit}>
          <Pencil size={14} /> Edit
        </Button>
        <Button variant="danger" onMouseDown={(e) => e.preventDefault()} onClick={() => run({ cmd: 'delete', word: false })}>
          <Trash2 size={14} /> Delete
        </Button>
      </div>
    </Section>
  )
}

const CELL_FILLS = ['FFFFFF', 'F2F2F2', 'D9D9D9', 'DCE6F2', 'DFF0D8', 'FCF3CF', 'F8D7DA', '1F2937']

/** Shown while the caret is in a table: its style, rows, columns, cells, shading and borders. */
function TableSection() {
  const editor = useDocxEditor()
  const table = useEditorState((s) => s.table)
  const theme = useThemeColors()
  const ready = useCommands('Writan couldn’t change the table')
  if (!editor || !table) return null
  const run = (op: string, color?: string | null) =>
    void ready(() => {
      editor.run({ cmd: 'table', op, color: color ?? null })
      editor.focus()
    })
  const line = (op: string, label: string, name: string, icon: ReactNode) => <Act icon={icon} label={label} title={name} aria-label={name} onMouseDown={(e) => e.preventDefault()} onClick={() => run(op)} />
  return (
    <Section title="Table" actions={<span className="block-count">{`${table.rows} × ${table.columns}`}</span>}>
      <TableStyles table={table} />
      <TableParts table={table} />
      <ActGrid fit>
        {line('insertRowAbove', 'Row above', 'Insert row above', <ArrowUpToLine size={15} />)}
        {line('insertRowBelow', 'Row below', 'Insert row below', <ArrowDownToLine size={15} />)}
        {line('insertColumnLeft', 'Column left', 'Insert column left', <ArrowLeftToLine size={15} />)}
        {line('insertColumnRight', 'Column right', 'Insert column right', <ArrowRightToLine size={15} />)}
        {line('deleteRow', 'Delete row', 'Delete row', <Minus size={15} />)}
        {line('deleteColumn', 'Delete column', 'Delete column', <Minus size={15} />)}
      </ActGrid>
      <Suspense fallback={null}>
        <TableCells table={table} />
      </Suspense>
      <div className="color-dots" role="group" aria-label="Cell shading">
        {CELL_FILLS.map((c) => (
          <button
            key={c}
            type="button"
            aria-label={`Shade #${c}`}
            className="color-dot"
            style={{ background: `#${c}` }}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => run('fill', c === 'FFFFFF' ? null : c)}
          />
        ))}
        <ThemeColorsButton theme={theme} value={null} onPick={(color) => run('fill', color)} />
      </div>
      <ActGrid columns={3}>
        <Act icon={<Grid2x2 size={15} />} label="All" title="All borders" onMouseDown={(e) => e.preventDefault()} onClick={() => run('bordersAll')} />
        <Act icon={<Square size={15} />} label="Outside" title="Outside borders" onMouseDown={(e) => e.preventDefault()} onClick={() => run('bordersOutside')} />
        <Act icon={<SquareDashed size={15} />} label="None" title="No borders" onMouseDown={(e) => e.preventDefault()} onClick={() => run('bordersNone')} />
      </ActGrid>
      <ActGrid columns={1}>
        <Act icon={<Trash2 size={15} />} label="Delete table" onMouseDown={(e) => e.preventDefault()} onClick={() => run('delete')} />
      </ActGrid>
    </Section>
  )
}

/** The rest of the table's settings: which of its parts look different, its columns' width and its header row. */
function TableOptions() {
  const table = useEditorState((s) => s.table)
  if (!table) return null
  return (
    <Section title="Table options">
      <TableParts table={table} more />
      <Suspense fallback={null}>
        <TableWidths table={table} />
      </Suspense>
    </Section>
  )
}

/** The selected picture on screen: the part that shows, the whole of it, and what it was cropped to. */
interface PictureCrop {
  src: string
  frame: Rect
  image: Rect
  crop: { left: number; top: number; right: number; bottom: number }
  /** EMUs per screen pixel at the current zoom, across and down. */
  scale: { x: number; y: number }
}

function pictureCrop(editor: WordEngine | null): PictureCrop | null {
  const picture = editor?.state.image
  const box = editor?.overlay.image ?? editor?.overlay.drawing
  if (!editor || !picture?.canCrop || picture.rotationDegrees || !box || !editor.toClient) return null
  const tl = editor.toClient(box[0], box[1], box[2])
  const br = editor.toClient(box[0], box[1] + box[3], box[2] + box[4])
  const frame = { x: tl.x, y: tl.y, width: br.x - tl.x, height: br.y - tl.y }
  const src = editor.media.url(picture.media)
  if (!src || !frame.width || !frame.height) return null
  const { left, top, right, bottom } = picture.crop
  const width = frame.width / Math.max(0.01, 1 - (left + right) / 100)
  const height = frame.height / Math.max(0.01, 1 - (top + bottom) / 100)
  const image = { x: frame.x - (left / 100) * width, y: frame.y - (top / 100) * height, width, height }
  return { src, frame, image, crop: picture.crop, scale: { x: picture.widthEmu / frame.width, y: picture.heightEmu / frame.height } }
}

/** Crop the picture to `frame`, a part of `image` (both on screen), in one undoable step. */
function applyCrop(editor: WordEngine, start: PictureCrop, frame: Rect, image: Rect) {
  const percent = (n: number) => Math.round(Math.min(100, Math.max(0, n * 100)) * 100) / 100
  const crop = {
    left: percent((frame.x - image.x) / image.width),
    top: percent((frame.y - image.y) / image.height),
    right: percent((image.x + image.width - frame.x - frame.width) / image.width),
    bottom: percent((image.y + image.height - frame.y - frame.height) / image.height),
  }
  const sides = ['left', 'top', 'right', 'bottom'] as const
  if (sides.every((side) => Math.abs(crop[side] - start.crop[side]) < 0.01)) return
  editor.run({
    cmd: 'cropImage',
    ...crop,
    widthEmu: Math.round(frame.width * start.scale.x),
    heightEmu: Math.round(frame.height * start.scale.y),
    // Beside the text, what's left of the picture stays where it is on the page.
    dx: Math.round((frame.x - start.frame.x) * start.scale.x),
    dy: Math.round((frame.y - start.frame.y) * start.scale.y),
  })
}

/** While ⌘ (Ctrl on Windows) is down, links in the document show a pointing hand: a click opens them. */
function useLinks(stageRef: React.RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    const stage = stageRef.current
    if (!stage) return
    const modifier = (e: KeyboardEvent) => (isMac ? e.metaKey : e.ctrlKey)
    const onKey = (e: KeyboardEvent) => stage.classList.toggle('follow-links', modifier(e))
    const onBlur = () => stage.classList.remove('follow-links')
    window.addEventListener('keydown', onKey)
    window.addEventListener('keyup', onKey)
    window.addEventListener('blur', onBlur)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('keyup', onKey)
      window.removeEventListener('blur', onBlur)
    }
  }, [stageRef])
}

/** Draw every page into the print root at its true size, then open the print panel. */
async function printPages(editor: WordEngine | null) {
  if (!editor) return
  // Printing needs every page, even when the document is still completing its progressive open.
  editor.finishProgressive()
  const root = document.getElementById('print-root')!
  root.innerHTML = ''
  const sizes = await editor.withFonts(() => editor.sizes)
  if (!sizes.length) return
  // Match the paper size of the document (layout is at 96 px per inch, as is CSS).
  const style = document.createElement('style')
  style.textContent = `@page { size: ${sizes[0][0]}px ${sizes[0][1]}px; margin: 0; }`
  root.appendChild(style)
  for (let i = 0; i < sizes.length; i++) {
    let p = await editor.withFonts(() => editor.paintStandalone(i))
    if (!(await editor.drewWhole().catch(() => true))) p = await editor.withFonts(() => editor.paintStandalone(i))
    // Printing cannot redraw after a metafile or TIFF is converted: wait for them.
    await editor.media.loadAll(p.items)
    // The tab closed meanwhile: its document is gone.
    if (editor.media.disposed) return
    const wrap = document.createElement('div')
    wrap.className = 'print-page docx-print-page'
    const page = document.createElement('div')
    page.className = 'docx-page'
    page.style.cssText = `position:relative;width:${p.width}px;height:${p.height}px;box-shadow:none`
    const content = document.createElement('div')
    content.className = 'docx-page-content'
    content.innerHTML = itemsHtml(p.items, editor.styles, editor.media.url)
    page.appendChild(content)
    wrap.appendChild(page)
    root.appendChild(wrap)
  }
  await Promise.all(Array.from(root.querySelectorAll('img')).map((img) => img.decode().catch(() => {})))
  const { schedulePrintCleanup } = await import('../../lib/print')
  schedulePrintCleanup()
  window.print()
}
