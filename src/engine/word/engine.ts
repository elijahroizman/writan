// A Word document open in the engine: the WebAssembly document, the state the toolbar and
// inspector read, and what the page view needs to draw. Commands go in; after each one the
// layout, the selection and the state are brought up to date and subscribers hear about it.

import { host, onFontsChanged, preloadFonts } from '../host'
import { expectKind, holdEngine, loadEngine, timer } from '../load'
import { BASE_FONTS } from '../preload'
import { MediaCache, StyleSheet } from '../paint'
import { LATEX_MATH_PREFIX } from '../../math/latexTag'
import { renderLazyLatexTag } from '../../math/lazyLatex'
import type { WordDoc } from '../wasm/office_wasm'

export interface WordState {
  bold: boolean
  italic: boolean
  underline: boolean
  strike: boolean
  superscript: boolean
  subscript: boolean
  font: string | null
  size: number | null
  color: string | null
  highlight: string | null
  style: string | null
  align: 'left' | 'center' | 'right' | 'justify' | null
  /** The paragraph runs right to left. */
  rtl: boolean
  list: 'bullet' | 'numbered' | null
  lineSpacing: number | null
  canUndo: boolean
  canRedo: boolean
  dirty: boolean
  hasSelection: boolean
  table: { rows: number; columns: number } | null
  image: {
    widthEmu: number
    heightEmu: number
    crop: { left: number; top: number; right: number; bottom: number }
    canCrop: boolean
    canResize: boolean
    rotationDegrees: number
    media: string
  } | null
  headerFooter: 'header' | 'footer' | null
  /** The footnote or endnote being edited, by index. */
  note: number | null
  link: string | null
  linkTag?: string
  mathTag?: string
  /** Edits are recorded as tracked changes (the document's setting). */
  tracking: boolean
  /** Tracked changes show with their marks, not as the text would be with them accepted. */
  markup: boolean
  page: { current: number; total: number }
}

/** A tracked change in the body. */
export interface Revision {
  id: string
  kind: 'insertion' | 'deletion' | 'movedFrom' | 'movedTo' | 'formatting' | 'paragraph' | 'row'
  author: string
  date?: string
  text: string
  /** The author's color on the page (`#RRGGBB`). */
  color: string
}

export interface Overlay {
  caret?: [number, number, number, number]
  rects: [number, number, number, number, number][]
  image?: [number, number, number, number, number]
  /** (page, x, y, width, height, set, id) */
  marks?: [number, number, number, number, number, string, string][]
  /** The paragraph holding the caret, one box per page: (page, x, y, width, height). */
  paragraph?: [number, number, number, number, number][]
}

const EMPTY_STATE: WordState = {
  bold: false,
  italic: false,
  underline: false,
  strike: false,
  superscript: false,
  subscript: false,
  font: null,
  size: null,
  color: null,
  highlight: null,
  style: null,
  align: null,
  rtl: false,
  list: null,
  lineSpacing: null,
  canUndo: false,
  canRedo: false,
  dirty: false,
  hasSelection: false,
  table: null,
  image: null,
  headerFooter: null,
  note: null,
  link: null,
  tracking: false,
  markup: true,
  page: { current: 1, total: 1 },
}

let sheets = 0

/** Screen View's layout: the width to lay the text out to and the margin beside it, in the
 * layout's pixels (see crates/office-word/src/view/screen.rs). */
export interface ScreenView {
  width: number
  margin: number
}

/** The text around the caret, for a phone's keyboard (see `caretContext` in the engine). */
export interface CaretContext {
  path: number[]
  text: string
  /** Where the caret is in `text`, in UTF-16 units. */
  offset: number
  prev: { path: number[]; text: string } | null
}

export class WordEngine {
  /** Set while the document is shared (collab/session.ts): hears about every change, to send it. */
  collab: { changed(): void } | null = null
  readonly doc: WordDoc
  readonly styles: StyleSheet
  readonly media: MediaCache
  /** Every page's size, in pixels. */
  sizes: [number, number][] = []
  state: WordState = EMPTY_STATE
  overlay: Overlay = { rects: [] }
  /** Goes up when pages must be drawn again. */
  revision = 0
  /** Goes up on every change, selection included: what React subscribes to. */
  tick = 0
  /** The page view's text field, which takes the keyboard. */
  input: HTMLTextAreaElement | null = null
  /** Maps between the screen and page coordinates, set by the page view. */
  pagePoint: ((clientX: number, clientY: number) => { page: number; x: number; y: number }) | null = null
  toClient: ((page: number, x: number, y: number) => { x: number; y: number }) | null = null
  /** Colors for each set of marks (find's matches, comments), or a wavy underline (spelling). */
  markStyles: Record<string, { color: string; activeColor?: string; activeId?: string; squiggle?: boolean }> = { search: { color: 'rgba(255, 210, 63, 0.55)' } }
  /** The 1-based page most visible in the viewport (updated by the page view on scroll). */
  visiblePage = 1
  /** Goes up when a picture arrives after the pages were drawn (an equation, a converted metafile), so they draw again. */
  mediaVersion = 0
  /** Laid out to a screen's width (Screen View), or null on the document's pages. */
  screen: ScreenView | null = null
  private listeners = new Set<() => void>()
  private visiblePageListeners = new Set<() => void>()
  private revisionList: { revision: number; list: Revision[] } | null = null
  private stopFonts: () => void
  private disposed = false
  private progressive = false
  private progressiveTimer: number | null = null
  private release: () => void

  private constructor(doc: WordDoc, release: () => void) {
    this.doc = doc
    this.release = release
    this.styles = new StyleSheet(`w${++sheets}s`)
    const late = () => {
      if (this.disposed) return
      this.mediaVersion++
      this.tick++
      for (const f of this.listeners) f()
    }
    this.media = new MediaCache((id) => {
      if (id.startsWith(LATEX_MATH_PREFIX)) return renderLazyLatexTag(id, late)
      const bytes = this.doc.media(id)
      return bytes ? { bytes, type: this.doc.mediaType(id) ?? 'image/png' } : null
    }, late)
    this.stopFonts = onFontsChanged(() => {
      if (this.disposed) return
      this.finishProgressive()
      this.styles.remeasure()
      this.doc.fontsChanged()
      this.refresh(true)
    })
  }

  /**
   * Opens a Word file, or a new document for `null`. `progressive`, for the editor only: a large
   * document lays out its first blocks, paints them, and completes shortly after (see
   * finishProgressive). Everyone else (export, version preview, agents) gets the whole layout.
   */
  static async open(bytes: Uint8Array | null, { progressive = false, screen = null as ScreenView | null } = {}): Promise<WordEngine> {
    const t = timer()
    const release = holdEngine()
    let e: WordEngine | undefined
    try {
      const engine = await loadEngine()
      expectKind(bytes, 'word')
      t('engine')
      await preloadFonts(BASE_FONTS)
      t('fonts')
      const doc = new engine.WordDoc(bytes ?? new Uint8Array(), host)
      t('read')
      const fonts = (JSON.parse(doc.documentFonts()) as string[]).slice(0, 12).map((f) => `"${f.replace(/"/g, '')}"`)
      if (fonts.length) await preloadFonts(fonts)
      t('doc fonts')
      // Screen View is set before the first layout, so the document isn't laid out twice.
      if (screen) doc.setScreenView(JSON.stringify(screen))
      const progressiveSizes = progressive ? doc.startProgressive(100) : 'null'
      e = new WordEngine(doc, release)
      e.screen = screen
      e.progressive = progressiveSizes !== 'null'
      e.refresh(true, e.progressive ? progressiveSizes : undefined)
      t('layout')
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

  subscribeVisiblePage = (f: () => void) => {
    this.visiblePageListeners.add(f)
    return () => {
      this.visiblePageListeners.delete(f)
    }
  }

  getTick = () => this.tick

  getVisiblePage = () => this.visiblePage

  /** Updates the 1-based viewport-visible page without triggering full editor state listeners. */
  setVisiblePage(page: number) {
    if (this.disposed) return
    const total = Math.max(1, this.state.page.total)
    const next = Math.max(1, Math.min(page, total))
    if (next === this.visiblePage) return
    this.visiblePage = next
    for (const f of this.visiblePageListeners) f()
  }

  /** Handles host-owned undo payloads (comments). Set by the document editor. */
  externalSteps?: (payloads: string[], direction: 'undo' | 'redo') => void

  /** Runs a command; returns its result. */
  run<T = unknown>(cmd: Record<string, unknown> & { cmd: string }): T {
    const overlayOnly = cmd.cmd === 'setMarks'
    if (!overlayOnly) this.finishProgressive()
    const out = JSON.parse(this.doc.command(JSON.stringify(cmd))) as T
    let external: string[] = []
    if ((cmd.cmd === 'undo' || cmd.cmd === 'redo') && out === true) external = JSON.parse(this.doc.takeExternalSteps()) as string[]
    if (overlayOnly && this.progressive) this.refreshOverlay()
    else this.refresh()
    if (external.length) this.externalSteps?.(external, cmd.cmd as 'undo' | 'redo')
    return out
  }

  /** Marks and caret geometry changed while the rest of the document is still being laid out. */
  private refreshOverlay() {
    if (this.disposed) return
    this.overlay = JSON.parse(this.doc.overlay())
    const state = JSON.parse(this.doc.state()) as WordState & { pages: number }
    const page = this.overlay.caret?.[0] ?? this.overlay.image?.[0] ?? this.overlay.rects[0]?.[0] ?? this.state.page.current - 1
    state.page = { current: Math.min(page, state.pages - 1) + 1, total: state.pages }
    this.state = state
    this.tick++
    for (const f of this.listeners) f()
  }

  /** The body's tracked changes, in document order. */
  revisions(): Revision[] {
    if (this.revisionList?.revision !== this.revision) this.revisionList = { revision: this.revision, list: JSON.parse(this.doc.revisions()) as Revision[] }
    return this.revisionList.list
  }

  /** Accepts or rejects every tracked change, as one undoable change; returns how many there were. */
  resolveRevisions(accept: boolean): number {
    return this.run<number>({ cmd: 'resolveRevisions', accept })
  }

  /** Accepts or rejects one tracked change, as one undoable change; returns how many marks went. */
  resolveRevision(index: number, accept: boolean): number {
    return this.run<number>({ cmd: 'resolveRevision', index, accept })
  }

  /** Turns recording tracked changes on or off, as `author` (saved with the document). */
  setTracking(on: boolean, author: string) {
    this.run({ cmd: 'setAuthor', name: author })
    this.run({ cmd: 'setTracking', on })
  }

  /** Says whose edits these are, for the tracked changes they make. */
  setAuthor(name: string) {
    this.run({ cmd: 'setAuthor', name })
  }

  /** Shows tracked changes with their marks, or the text as it would be with them all accepted. */
  showMarkup(show: boolean) {
    this.run({ cmd: 'showMarkup', show })
  }

  /** Selects a tracked change's text on the page; false if it has nowhere to go. */
  selectRevision(index: number): boolean {
    return this.run<boolean>({ cmd: 'selectRevision', index })
  }

  /** Brings layout, overlay and state up to date and tells subscribers. */
  refresh(force = false, sizesOverride?: string) {
    if (this.disposed) return
    const before = this.revision
    const sizes = sizesOverride ?? this.doc.layout()
    const revision = this.doc.revision()
    if (force || revision !== before) {
      this.sizes = JSON.parse(sizes)
      this.revision = force ? Math.max(revision, before + 1) : revision
    }
    this.overlay = JSON.parse(this.doc.overlay())
    const state = JSON.parse(this.doc.state()) as WordState & { pages: number }
    // The page the caret (or selected picture) is on.
    const page = this.overlay.caret?.[0] ?? this.overlay.image?.[0] ?? this.overlay.rects[0]?.[0] ?? this.state.page.current - 1
    state.page = { current: Math.min(page, state.pages - 1) + 1, total: state.pages }
    this.state = state
    const maxPage = Math.max(1, state.pages)
    if (this.visiblePage > maxPage) {
      this.visiblePage = maxPage
      for (const f of this.visiblePageListeners) f()
    }
    this.tick++
    for (const f of this.listeners) f()
    this.collab?.changed()
  }

  /** Finishes laying out a large document whose first blocks opened progressively. */
  finishProgressive() {
    if (!this.progressive) return
    this.progressive = false
    if (this.progressiveTimer !== null) window.clearTimeout(this.progressiveTimer)
    this.progressiveTimer = null
    const sizes = this.doc.layoutComplete()
    if (sizes !== 'null') this.refresh(true, sizes)
  }

  /** Lets the first progressive pages paint, then lays out the rest of the document. */
  progressivePainted() {
    if (!this.progressive || this.progressiveTimer !== null) return
    this.scheduleProgressive()
  }

  private scheduleProgressive() {
    // Give the partial pages a real chance to reach the screen before the rest of a large
    // document takes the main thread again. An edit or close cancels this timer.
    this.progressiveTimer = window.setTimeout(() => {
      this.progressiveTimer = null
      this.finishProgressive()
    }, 400)
  }

  /** Draws a page: its items, with new paint styles added to the style sheet. `null` when it's
   * drawn the same as last time (unless `force`, for a page the view dropped). */
  paint(page: number, force = true) {
    const p = JSON.parse(this.doc.paint(page, force))
    if (!p) return null
    this.styles.add(p.styles)
    return p as { width: number; height: number; items: import('../paint').PaintItem[] }
  }

  /** Draws a page for printing/exporting without making the editor's page view count it as drawn. */
  paintStandalone(page: number) {
    const p = JSON.parse(this.doc.paintStandalone(page))
    this.styles.add(p.styles)
    return p as { width: number; height: number; items: import('../paint').PaintItem[] }
  }

  focus() {
    this.input?.focus({ preventScroll: true })
  }

  /** Lays the document out to a screen's width, or (`null`) on its pages again. A view only:
   * the document, its page setup and what's saved don't change. */
  setScreenView(screen: ScreenView | null) {
    const same = (a: ScreenView | null, b: ScreenView | null) => a === b || (!!a && !!b && Math.abs(a.width - b.width) < 0.01 && Math.abs(a.margin - b.margin) < 0.01)
    if (this.disposed || same(screen, this.screen)) return
    this.finishProgressive()
    this.screen = screen
    this.doc.setScreenView(JSON.stringify(screen))
    this.refresh(true)
  }

  /** The caret's paragraph and the one before it; null while something is selected. */
  caretContext(): CaretContext | null {
    return JSON.parse(this.doc.caretContext()) as CaretContext | null
  }

  /** Where the caret is, for the others while shared (collab/session.ts). */
  presence(): string {
    return this.doc.collabPresence()
  }

  /** Where someone else's caret and selection show, from their `presence`. */
  remoteOverlay(at: unknown): Pick<Overlay, 'caret' | 'rects'> {
    return (JSON.parse(this.doc.remoteOverlay(JSON.stringify(at))) as Overlay | null) ?? { rects: [] }
  }

  save(): Uint8Array {
    return this.doc.save()
  }

  insertLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][]) {
    this.doc.insertLinkedTable(tag, JSON.stringify(rows))
    this.refresh()
  }

  updateLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][]): boolean {
    const ok = this.doc.updateLinkedTable(tag, JSON.stringify(rows))
    if (ok) this.refresh()
    return ok
  }

  insertLinkedImage(tag: string, bytes: Uint8Array, contentType: string, width: number, height: number, name: string) {
    this.doc.insertLinkedImage(tag, bytes, contentType, width, height, name)
    this.refresh()
  }

  updateLinkedImage(tag: string, bytes: Uint8Array, contentType: string): boolean {
    const ok = this.doc.updateLinkedImage(tag, bytes, contentType)
    if (ok) this.refresh()
    return ok
  }

  clearLinkTag(tag: string): boolean {
    const ok = this.doc.clearLinkTag(tag)
    if (ok) this.refresh()
    return ok
  }

  linkedTags(): string[] {
    return JSON.parse(this.doc.linkedTags()) as string[]
  }

  insertMath(tag: string, ommlXml: string): boolean {
    const ok = this.doc.insertMath(tag, ommlXml)
    if (ok) this.refresh()
    return ok
  }

  updateSelectedMath(tag: string, ommlXml: string): boolean {
    const ok = this.doc.updateSelectedMath(tag, ommlXml)
    if (ok) this.refresh()
    return ok
  }

  dispose() {
    this.disposed = true
    if (this.progressiveTimer !== null) window.clearTimeout(this.progressiveTimer)
    this.stopFonts()
    this.styles.dispose()
    this.media.dispose()
    this.listeners.clear()
    this.visiblePageListeners.clear()
    try {
      this.doc.free()
    } finally {
      this.release()
    }
  }
}
